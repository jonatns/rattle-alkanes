//! Symbolic execution of the pure helpers in the emitted WebAssembly.
//!
//! The other claims reason about source code. This reads the final bytes back
//! and gives `smt.rs` what each helper computes, so it can also prove that the
//! bytes agree with the source. Codegen is therefore not trusted for helper
//! arithmetic. Handlers, storage and host calls are outside this check.

use std::collections::HashMap;

use wasmparser::{Operator, Parser, Payload, ValType};

use crate::ast::Type;
use crate::check::CheckedContract;
use crate::codegen::PURE_ERR_PTR;
use crate::smt::{SmtEnv, U64_MODULUS};

/// Decoded helper bodies, addressed the way `call` instructions address them.
pub(crate) struct Helpers<'w> {
    /// Name and argument count by function index.
    names: HashMap<u32, (String, usize)>,
    bodies: HashMap<String, Body<'w>>,
}

struct Body<'w> {
    locals: Vec<ValType>,
    code: Vec<Operator<'w>>,
}

impl<'w> Helpers<'w> {
    pub fn decode(
        wasm: &'w [u8],
        checked: &CheckedContract,
        indices: &HashMap<String, u32>,
    ) -> wasmparser::Result<Self> {
        let names: HashMap<_, _> = indices
            .iter()
            .map(|(name, index)| (*index, (name.clone(), checked.fn_sigs[name].0.len())))
            .collect();
        let mut bodies = HashMap::new();
        let mut index = 0;
        for payload in Parser::new(0).parse_all(wasm) {
            match payload? {
                Payload::ImportSection(imports) => index = imports.count(),
                Payload::CodeSectionEntry(body) => {
                    if let Some((name, _)) = names.get(&index) {
                        let mut locals = Vec::new();
                        for group in body.get_locals_reader()? {
                            let (count, ty) = group?;
                            locals.extend(std::iter::repeat_n(ty, count as usize));
                        }
                        let code = body
                            .get_operators_reader()?
                            .into_iter()
                            .collect::<wasmparser::Result<_>>()?;
                        bodies.insert(name.clone(), Body { locals, code });
                    }
                    index += 1;
                }
                _ => {}
            }
        }
        Ok(Self { names, bodies })
    }
}

/// A symbolic value. An `i32` is either a truth value or a known constant.
#[derive(Clone, PartialEq)]
pub(crate) enum Value {
    Int(String),
    Bool(String),
    Const(i32),
}

impl Value {
    fn int(self) -> Result<String, String> {
        match self {
            Value::Int(term) => Ok(term),
            _ => Err("expected an i64".into()),
        }
    }

    fn truth(self) -> Result<String, String> {
        match self {
            Value::Bool(term) => Ok(term),
            Value::Const(value) => Ok((value != 0).to_string()),
            Value::Int(_) => Err("expected an i32".into()),
        }
    }

    /// The SMT term, reading an `i32` as a Boolean.
    pub fn term(self) -> Result<String, String> {
        match self {
            Value::Int(term) => Ok(term),
            other => other.truth(),
        }
    }
}

/// What a helper's bytes compute.
pub(crate) struct Outcome {
    pub value: String,
    /// Conditions that must all hold for the call to succeed with `value`.
    pub succeeds: Vec<String>,
}

#[derive(Clone)]
struct State {
    path: String,
    locals: Vec<Value>,
    stack: Vec<Value>,
}

impl State {
    fn pop(&mut self) -> Result<Value, String> {
        self.stack.pop().ok_or_else(|| "empty stack".into())
    }
}

struct Machine<'m, 'w, 'a> {
    helpers: &'m Helpers<'w>,
    code: &'m [Operator<'w>],
    pos: usize,
    env: &'m mut SmtEnv<'a>,
    returns: Vec<(String, Value)>,
    succeeds: Vec<String>,
    /// Product symbols with their operands, to state how each one divides.
    products: HashMap<String, (String, String)>,
}

pub(crate) fn run(
    helpers: &Helpers<'_>,
    name: &str,
    args: Vec<Value>,
    env: &mut SmtEnv<'_>,
) -> Result<Outcome, String> {
    let body = helpers.bodies.get(name).ok_or("missing compiled body")?;
    let mut locals = args;
    for ty in &body.locals {
        locals.push(match ty {
            ValType::I64 => Value::Int("0".into()),
            ValType::I32 => Value::Const(0),
            _ => return Err("unexpected local type".into()),
        });
    }
    let mut machine = Machine {
        helpers,
        code: &body.code,
        pos: 0,
        env,
        returns: Vec::new(),
        succeeds: Vec::new(),
        products: HashMap::new(),
    };
    let entry = State {
        path: "true".into(),
        locals,
        stack: Vec::new(),
    };
    if let Some(mut end) = machine.block(entry)? {
        let value = end.pop()?;
        machine.returns.push((end.path, value));
    }
    if machine.pos != body.code.len() {
        return Err("trailing instructions".into());
    }
    let mut value = None;
    for (path, result) in machine.returns.into_iter().rev() {
        let term = result.term()?;
        value = Some(match value {
            Some(other) => format!("(ite {path} {term} {other})"),
            None => term,
        });
    }
    Ok(Outcome {
        value: value.ok_or("no result")?,
        succeeds: machine.succeeds,
    })
}

fn and(path: &str, cond: &str) -> String {
    match path {
        "true" => cond.to_owned(),
        _ => format!("(and {path} {cond})"),
    }
}

fn compare(op: &str, l: &str, r: &str) -> Value {
    Value::Bool(format!("({op} {l} {r})"))
}

fn merge(cond: &str, yes: Value, no: Value) -> Result<Value, String> {
    if yes == no {
        return Ok(yes);
    }
    Ok(match (yes, no) {
        (Value::Int(a), Value::Int(b)) => Value::Int(format!("(ite {cond} {a} {b})")),
        (a, b) => Value::Bool(format!("(ite {cond} {} {})", a.truth()?, b.truth()?)),
    })
}

impl<'w> Machine<'_, 'w, '_> {
    fn next(&mut self) -> Result<Operator<'w>, String> {
        let op = self.code.get(self.pos).cloned().ok_or("missing `end`")?;
        self.pos += 1;
        Ok(op)
    }

    /// Run to the `else` or `end` that closes this block. `None` means every
    /// path through it returned.
    fn block(&mut self, mut state: State) -> Result<Option<State>, String> {
        loop {
            match self.next()? {
                Operator::End | Operator::Else => return Ok(Some(state)),
                Operator::Return => {
                    let value = state.pop()?;
                    self.returns.push((state.path, value));
                    self.skip()?;
                    return Ok(None);
                }
                Operator::If { .. } => match self.branch(state)? {
                    Some(joined) => state = joined,
                    None => {
                        self.skip()?;
                        return Ok(None);
                    }
                },
                op => self.step(op, &mut state)?,
            }
        }
    }

    /// Skip unreachable code up to the end of the current block.
    fn skip(&mut self) -> Result<(), String> {
        let mut depth = 0;
        loop {
            match self.next()? {
                Operator::If { .. } | Operator::Block { .. } | Operator::Loop { .. } => depth += 1,
                Operator::Else if depth == 0 => return Ok(()),
                Operator::End if depth == 0 => return Ok(()),
                Operator::End => depth -= 1,
                _ => {}
            }
        }
    }

    fn branch(&mut self, mut state: State) -> Result<Option<State>, String> {
        let cond = state.pop()?.truth()?;
        let cond = self.env.bind("test", Type::Bool, &cond);
        let (mut yes, mut no) = (state.clone(), state.clone());
        yes.path = and(&state.path, &cond);
        no.path = and(&state.path, &format!("(not {cond})"));
        let (yes_path, no_path) = (yes.path.clone(), no.path.clone());

        let yes = self.block(yes)?;
        let no = if matches!(self.code[self.pos - 1], Operator::Else) {
            self.block(no)?
        } else {
            Some(no)
        };
        let (yes, no) = match (yes, no) {
            (Some(yes), Some(no)) => (yes, no),
            (one, other) => return Ok(one.or(other)),
        };
        if yes.stack.len() != no.stack.len() {
            return Err("branches leave different stacks".into());
        }
        // Undo the split unless a nested path returned early.
        let path = if yes.path == yes_path && no.path == no_path {
            state.path
        } else {
            format!("(or {} {})", yes.path, no.path)
        };
        let join = |a: Vec<Value>, b: Vec<Value>| {
            a.into_iter()
                .zip(b)
                .map(|(a, b)| merge(&cond, a, b))
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Some(State {
            path,
            locals: join(yes.locals, no.locals)?,
            stack: join(yes.stack, no.stack)?,
        }))
    }

    fn step(&mut self, op: Operator<'_>, state: &mut State) -> Result<(), String> {
        use Operator as Op;
        let result = match op {
            Op::LocalGet { local_index } => state.locals[local_index as usize].clone(),
            Op::LocalSet { local_index } | Op::LocalTee { local_index } => {
                let value = state.pop()?;
                state.locals[local_index as usize] = value.clone();
                if matches!(op, Op::LocalSet { .. }) {
                    return Ok(());
                }
                value
            }
            Op::I64Const { value } => Value::Int((value as u64).to_string()),
            Op::I32Const { value } => Value::Const(value),
            Op::I32Eqz => Value::Bool(format!("(not {})", state.pop()?.truth()?)),
            Op::I32Eq | Op::I32Ne => {
                let (r, l) = (state.pop()?.truth()?, state.pop()?.truth()?);
                compare(
                    if matches!(op, Op::I32Eq) {
                        "="
                    } else {
                        "distinct"
                    },
                    &l,
                    &r,
                )
            }
            Op::I64Eqz => Value::Bool(format!("(= {} 0)", state.pop()?.int()?)),
            Op::I64Eq
            | Op::I64Ne
            | Op::I64LtU
            | Op::I64LeU
            | Op::I64GtU
            | Op::I64GeU
            | Op::I64Add
            | Op::I64Sub
            | Op::I64Mul
            | Op::I64DivU
            | Op::I64RemU => {
                let (r, l) = (state.pop()?.int()?, state.pop()?.int()?);
                match op {
                    Op::I64Eq => compare("=", &l, &r),
                    Op::I64Ne => compare("distinct", &l, &r),
                    Op::I64LtU => compare("<", &l, &r),
                    Op::I64LeU => compare("<=", &l, &r),
                    Op::I64GtU => compare(">", &l, &r),
                    Op::I64GeU => compare(">=", &l, &r),
                    _ => self.arithmetic(&op, l, r, &state.path),
                }
            }
            // A helper reports failure by storing an error message here.
            Op::I32Store { memarg } => {
                let (message, slot) = (state.pop()?, state.pop()?);
                if memarg.offset != 0
                    || slot != Value::Const(PURE_ERR_PTR as i32)
                    || !matches!(message, Value::Const(ptr) if ptr != 0)
                {
                    return Err("unexpected memory write".into());
                }
                self.succeeds.push(format!("(not {})", state.path));
                return Ok(());
            }
            // The claim demands that nothing on this path has failed.
            Op::I32Load { memarg } => {
                if memarg.offset != 0 || state.pop()? != Value::Const(PURE_ERR_PTR as i32) {
                    return Err("unexpected memory read".into());
                }
                Value::Bool("false".into())
            }
            Op::Call { function_index } => {
                // Each callee has its own claim, so here it is enough to use
                // its specified result and show that its preconditions hold.
                let names = &self.helpers.names;
                let (name, arity) = names.get(&function_index).ok_or("unexpected call")?;
                let at = state.stack.len().checked_sub(*arity);
                let args = state.stack.split_off(at.ok_or("missing arguments")?);
                let args: Vec<_> = args
                    .into_iter()
                    .map(Value::term)
                    .collect::<Result<_, _>>()?;
                for condition in self.env.preconditions(name, &args, Some(&state.path)) {
                    self.succeeds
                        .push(format!("(=> {} {condition})", state.path));
                }
                self.env.compiled_call(name, &args, &state.path)
            }
            other => return Err(format!("unsupported instruction {other:?}")),
        };
        state.stack.push(result);
        Ok(())
    }

    /// Wrapping u64 arithmetic over mathematical integers.
    fn arithmetic(&mut self, op: &Operator<'_>, l: String, r: String, path: &str) -> Value {
        let env = &mut *self.env;
        Value::Int(match op {
            Operator::I64Add => {
                let sum = format!("(+ {l} {r})");
                let wrapped =
                    format!("(ite (< {sum} {U64_MODULUS}) {sum} (- {sum} {U64_MODULUS}))");
                env.bind("sum", Type::U64, &wrapped)
            }
            Operator::I64Sub => {
                let wrapped =
                    format!("(ite (>= {l} {r}) (- {l} {r}) (+ (- {l} {r}) {U64_MODULUS}))");
                env.bind("difference", Type::U64, &wrapped)
            }
            Operator::I64Mul => {
                // A wrapped product may be any u64, which only makes the claim
                // harder to prove.
                let product = env.fresh_name("product");
                env.declare_u64_var(&product);
                env.assumptions.push(format!(
                    "(=> (< (* {l} {r}) {U64_MODULUS}) (= {product} (* {l} {r})))"
                ));
                self.products.insert(product.clone(), (l, r));
                product
            }
            _ => {
                self.succeeds.push(format!("(=> {path} (> {r} 0))"));
                let (q, rem) = env.divide(&l, &r, None);
                // An overflow check divides a * b by b again. The source has no
                // such division, so state its result and drop it from the list.
                if let Some((a, b)) = self.products.get(&l)
                    && *b == r
                {
                    env.divisions.pop();
                    env.assumptions.push(format!(
                        "(=> (and (> {r} 0) (= {l} (* {a} {b}))) (= {q} {a}))"
                    ));
                }
                if matches!(op, Operator::I64DivU) {
                    q
                } else {
                    rem
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{check, codegen, parser, smt, templates};
    use std::io::Write;
    use std::process::{Command, Stdio};

    /// Regenerate proofs after `tamper` edits the finished module, returning
    /// the refuted claims. `None` when Z3 is not installed.
    fn refuted(source: &str, tamper: impl Fn(&mut Vec<u8>)) -> Option<Vec<String>> {
        let checked = check::check(parser::parse(source).unwrap()).unwrap();
        let mut emitted = codegen::emit_audited_wasm(&checked).unwrap();
        tamper(&mut emitted.wasm);
        let (script, claims) = smt::generate_smt(&checked, &emitted.wasm, &emitted.helpers);
        let mut z3 = Command::new("z3")
            .args(["-in", "-smt2", "-t:10000"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        z3.stdin.take()?.write_all(script.as_bytes()).unwrap();
        let output = String::from_utf8(z3.wait_with_output().unwrap().stdout).unwrap();
        let verdicts: Vec<_> = output.lines().collect();
        assert_eq!(verdicts.len(), claims.len() * 2, "{output}");
        let refuted = claims
            .iter()
            .zip(verdicts.chunks(2))
            .filter_map(|(claim, v)| {
                assert!(matches!(v[1], "sat" | "unsat"), "{}: {}", claim.name, v[1]);
                (v[1] == "sat").then(|| claim.name.clone())
            });
        Some(refuted.collect())
    }

    /// Replace the first place `from` occurs.
    fn patch(from: &'static [u8], to: &'static [u8]) -> impl Fn(&mut Vec<u8>) {
        assert_eq!(from.len(), to.len());
        move |wasm| {
            let found = (0..wasm.len() - from.len()).find(|&at| wasm[at..].starts_with(from));
            wasm[found.unwrap()..][..to.len()].copy_from_slice(to);
        }
    }

    const KERNEL: &str = r#"alkane Kernel {
        fn guarded(a: u64, flag: bool) -> u64
            requires { a > 0 && a < 1000 }
        {
            if flag && a > 7 { return a * 3 - 1; }
            let half = a / 2;
            if half == 0 { 55 } else { half % 9 }
        }
        fn twice(a: u64) -> u64 requires { a < 999 } { guarded(a + 1, true) + guarded(a + 1, a == 4) }
        fn odd(a: u64) -> bool { !(a % 2 == 0) }
        #[opcode(0)] pub fn run(a: u64) -> u64 {
            require!(a < 999 && odd(a), "range");
            twice(a)
        }
    }"#;

    #[test]
    fn honest_bytes_match_their_source() {
        for source in templates::all_templates()
            .iter()
            .map(|t| t.source)
            .chain([KERNEL])
        {
            if let Some(refuted) = refuted(source, |_| {}) {
                assert_eq!(refuted, Vec::<String>::new());
            }
        }
    }

    #[test]
    fn altered_bytes_are_refuted() {
        // i64.const 55 -> 56, i64.rem_u by 9 -> i64.div_u, i64.gt_u 7 -> i64.lt_u
        for tamper in [
            patch(&[0x42, 55], &[0x42, 56]),
            patch(&[0x42, 7, 0x56], &[0x42, 7, 0x54]),
        ] {
            if let Some(refuted) = refuted(KERNEL, tamper) {
                assert_eq!(refuted, ["guarded.compiled.1"]);
            }
        }
        // The bounded pool fixture's 997 fee numerator becomes 996 in the bytes only.
        let fee = patch(&[0x42, 0xe5, 0x07], &[0x42, 0xe4, 0x07]);
        if let Some(refuted) = refuted(include_str!("../tests/fixtures/bounded_pool.rt"), fee) {
            assert_eq!(refuted, ["quote_math.compiled.1"]);
        }
    }

    #[test]
    fn unreadable_bytes_fail_closed() {
        // i64.const 55 -> memory.size, which helpers never use
        if let Some(refuted) = refuted(KERNEL, patch(&[0x42, 55, 0x05], &[0x3f, 0, 0x05])) {
            assert_eq!(refuted, ["guarded.compiled.1"]);
        }
    }
}
