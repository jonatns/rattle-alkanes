//! Synthesize QF_NIA obligations for pure arithmetic, inline assertions,
//! postconditions and payouts. A proof covers the mathematical model under its
//! assumptions. How the host settles transfers still requires replay tests.
//!
//! Every token leaving a contract is covered by a rule. `transfer_self` needs
//! an `ensures` that mentions `transferred_self()`, and `pool::swap_with` must
//! never shrink the product of its reserves.

mod liquidity;

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::ast::*;
use crate::check::CheckedContract;
use crate::compiled::{self, Helpers, Value};

pub(crate) const U64_MODULUS: &str = "18446744073709551616"; // 2^64

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofObligation {
    pub name: String,
    pub fn_name: String,
    pub kind: String,
    pub description: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Pure,
    Handler,
    // Specifications and inlined helpers use mathematical arithmetic. Each
    // helper's own safety obligations are generated separately.
    Spec,
}

pub(crate) struct SmtEnv<'a> {
    checked: &'a CheckedContract,
    helpers: &'a Helpers<'a>,
    func: &'a FnDef,
    script: &'a mut String,
    obligations: &'a mut Vec<ProofObligation>,
    vars: HashMap<String, String>,
    storage: HashMap<String, String>,
    empty: HashMap<String, String>,
    entry: HashMap<String, String>,
    transferred: String,
    transfers: bool,
    /// Whether any rule mentions `transferred_self()`.
    payout_ruled: bool,
    decls: Vec<String>,
    pub(crate) assumptions: Vec<String>,
    // Claims already emitted for this function, usable by its compiled claim.
    checks: Vec<String>,
    /// Operands and results of each division in evaluation order.
    pub(crate) divisions: Vec<[String; 4]>,
    /// Where the compiled body's divisions start in `divisions`.
    compiled_from: Option<usize>,
    fresh: usize,
    check_index: usize,
    height_declared: bool,
    // In program order. The first taken return wins over later paths.
    returns: Vec<(String, Option<String>)>,
}

impl<'a> SmtEnv<'a> {
    fn new(
        checked: &'a CheckedContract,
        helpers: &'a Helpers<'a>,
        func: &'a FnDef,
        script: &'a mut String,
        obligations: &'a mut Vec<ProofObligation>,
    ) -> Self {
        Self {
            checked,
            helpers,
            func,
            script,
            obligations,
            vars: HashMap::new(),
            storage: HashMap::new(),
            empty: HashMap::new(),
            entry: HashMap::new(),
            transferred: "0".into(),
            transfers: false,
            payout_ruled: false,
            decls: Vec::new(),
            assumptions: Vec::new(),
            checks: Vec::new(),
            divisions: Vec::new(),
            compiled_from: None,
            fresh: 0,
            check_index: 0,
            height_declared: false,
            returns: Vec::new(),
        }
    }

    pub(crate) fn fresh_name(&mut self, prefix: &str) -> String {
        self.fresh += 1;
        // '$' cannot collide with a Rattle source identifier.
        format!("$tmp_{}_{prefix}", self.fresh)
    }

    fn declare(&mut self, name: &str, ty: Type) {
        let sort = if ty == Type::Bool { "Bool" } else { "Int" };
        self.decls.push(format!("(declare-const {name} {sort})"));
    }

    pub(crate) fn declare_u64_var(&mut self, name: &str) {
        self.declare(name, Type::U64);
        self.assumptions
            .push(format!("(and (>= {name} 0) (< {name} {U64_MODULUS}))"));
    }

    pub(crate) fn bind(&mut self, name: &str, ty: Type, term: &str) -> String {
        let sym = self.fresh_name(name);
        self.declare(&sym, ty);
        self.assumptions.push(format!("(= {sym} {term})"));
        sym
    }

    // Emit at the assertion site. A later require! must never prove an
    // earlier claim by making its counterexample unreachable.
    fn emit(&mut self, kind: &str, index: usize, description: &str, claim: &str) {
        let name = format!("{}.{kind}.{index}", self.func.name);
        self.obligations.push(ProofObligation {
            name: name.clone(),
            fn_name: self.func.name.clone(),
            kind: kind.into(),
            description: description.into(),
        });
        let script = &mut self.script;
        let _ = writeln!(script, "\n; --- {name}: {description} ---\n(push)");
        for decl in &self.decls {
            let _ = writeln!(script, "  {decl}");
        }
        for assumption in &self.assumptions {
            let _ = writeln!(script, "  (assert {assumption})");
        }
        let _ = writeln!(script, "  (assert (not {claim}))");
        let _ = writeln!(script, "  (echo \"CLAIM: {name}\")\n  (check-sat)\n(pop)");
    }

    // Later assertions, assumptions and writes apply only to paths that
    // have not already returned from this function.
    fn live_guard(&self, guard: Option<&str>) -> Option<String> {
        let mut live = guard.map(str::to_owned);
        for (path, _) in &self.returns {
            live = Some(combine_guard(live.as_deref(), &format!("(not {path})")));
        }
        live
    }

    // The runtime reverts unless `cond` holds, so later steps may rely on it.
    fn assume(&mut self, guard: Option<&str>, cond: &str) {
        let fact = wrap_guard(self.live_guard(guard).as_deref(), cond);
        self.assumptions.push(fact);
    }

    fn eval_body(&mut self, body: &Block, guard: Option<&str>, mode: Mode) -> Option<String> {
        let caller = std::mem::take(&mut self.returns);
        let mut result = self.eval_block(body, guard, mode);
        for (path, value) in std::mem::replace(&mut self.returns, caller)
            .into_iter()
            .rev()
        {
            if let Some(value) = value {
                result = Some(match result {
                    Some(other) => format!("(ite {path} {value} {other})"),
                    None => value,
                });
            }
        }
        result
    }

    fn check(&mut self, kind: &str, description: &str, guard: Option<&str>, condition: &str) {
        self.check_index += 1;
        let claim = wrap_guard(self.live_guard(guard).as_deref(), condition);
        self.emit(kind, self.check_index, description, &claim);
        self.checks.push(claim);
    }

    /// Exact Euclidean quotient and remainder. This avoids nonlinear `div`
    /// stalls and says nothing outside its domain.
    pub(crate) fn divide(&mut self, l: &str, r: &str, guard: Option<&str>) -> (String, String) {
        let q = self.fresh_name("q");
        let rem = self.fresh_name("r");
        self.declare(&q, Type::U64);
        self.declare(&rem, Type::U64);
        let domain = combine_guard(guard, &format!("(and (> {r} 0) (>= {l} 0))"));
        self.assumptions.push(format!(
            "(=> {domain} (and (= {l} (+ (* {r} {q}) {rem})) (>= {rem} 0) (< {rem} {r}) (>= {q} 0)))"
        ));
        // Codegen keeps evaluation order, so the nth compiled division mirrors
        // the nth in the source. Quotients are unique, which makes this true
        // for any pair. It only spares the solver from rediscovering it.
        let twin = self
            .compiled_from
            .and_then(|start| self.divisions.get(self.divisions.len() - start));
        if let Some([l2, r2, q2, rem2]) = twin {
            self.assumptions.push(format!(
                "(=> (and (= {l} {l2}) (= {r} {r2}) (> {r} 0) (>= {l} 0)) (and (= {q} {q2}) (= {rem} {rem2})))"
            ));
        }
        self.divisions
            .push([l.into(), r.into(), q.clone(), rem.clone()]);
        (q, rem)
    }

    fn eval_expr(&mut self, expr: &Expr, guard: Option<&str>, mode: Mode) -> String {
        match expr {
            Expr::Int(v, _) => v.to_string(),
            Expr::Bool(b, _) => b.to_string(),
            Expr::Ident(name, _) => self
                .vars
                .get(name)
                .or_else(|| self.storage.get(name))
                .cloned()
                .or_else(|| self.checked.consts_by_name.get(name).map(u64::to_string))
                .unwrap_or_else(|| name.clone()),
            Expr::Unary {
                op: UnaryOp::Not,
                expr,
                ..
            } => {
                let inner = self.eval_expr(expr, guard, mode);
                format!("(not {inner})")
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let l = self.eval_expr(lhs, guard, mode);
                let rhs_guard = match op {
                    BinOp::And | BinOp::Implies => Some(combine_guard(guard, &l)),
                    BinOp::Or => Some(combine_guard(guard, &format!("(not {l})"))),
                    _ => None,
                };
                let r = self.eval_expr(rhs, rhs_guard.as_deref().or(guard), mode);
                if mode == Mode::Pure {
                    match op {
                        BinOp::Add => self.check(
                            "no_overflow",
                            "addition does not overflow u64",
                            guard,
                            &format!("(< (+ {l} {r}) {U64_MODULUS})"),
                        ),
                        BinOp::Sub => self.check(
                            "no_underflow",
                            "subtraction does not underflow u64",
                            guard,
                            &format!("(>= {l} {r})"),
                        ),
                        BinOp::Mul => self.check(
                            "no_overflow",
                            "multiplication does not overflow u64",
                            guard,
                            &format!("(< (* {l} {r}) {U64_MODULUS})"),
                        ),
                        BinOp::Div | BinOp::Rem => self.check(
                            "no_div_zero",
                            "divisor is strictly positive",
                            guard,
                            &format!("(> {r} 0)"),
                        ),
                        _ => {}
                    }
                }
                match op {
                    BinOp::Add => format!("(+ {l} {r})"),
                    BinOp::Sub => format!("(- {l} {r})"),
                    BinOp::Mul => format!("(* {l} {r})"),
                    BinOp::Div | BinOp::Rem => {
                        let (q, rem) = self.divide(&l, &r, guard);
                        if matches!(op, BinOp::Div) { q } else { rem }
                    }
                    BinOp::Eq => format!("(= {l} {r})"),
                    BinOp::Ne => format!("(not (= {l} {r}))"),
                    BinOp::Lt => format!("(< {l} {r})"),
                    BinOp::Le => format!("(<= {l} {r})"),
                    BinOp::Gt => format!("(> {l} {r})"),
                    BinOp::Ge => format!("(>= {l} {r})"),
                    BinOp::And => format!("(and {l} {r})"),
                    BinOp::Or => format!("(or {l} {r})"),
                    BinOp::Implies => format!("(=> {l} {r})"),
                }
            }
            Expr::If {
                cond,
                then_branch,
                else_branch,
                span,
            } => {
                let c = self.eval_expr(cond, guard, mode);
                let then_guard = combine_guard(guard, &c);
                let else_guard = combine_guard(guard, &format!("(not {c})"));
                let t = self.eval_block(then_branch, Some(&then_guard), mode);
                let e = else_branch
                    .as_ref()
                    .and_then(|eb| self.eval_block(eb, Some(&else_guard), mode));
                match (t, e) {
                    (Some(t), Some(e)) => format!("(ite {c} {t} {e})"),
                    // Exiting branches have their own result in self.returns.
                    (Some(value), None) | (None, Some(value)) => value,
                    (None, None) if self.checked.info.types[&span.offset] == Type::Bool => {
                        "false".into()
                    }
                    (None, None) => "0".into(),
                }
            }
            Expr::Call { name, args, .. } => {
                let terms: Vec<_> = args
                    .iter()
                    .map(|arg| self.eval_expr(arg, guard, mode))
                    .collect();
                self.call(name, &terms, guard, mode)
            }
            Expr::Old { field, .. } => self.entry[field].clone(),
            // The checker only allows this inside `ensures`.
            Expr::TransferredSelf(_) => {
                self.payout_ruled = true;
                self.transferred.clone()
            }
            Expr::BlockHeight(_) => {
                // One unconstrained u64, stable throughout this invocation.
                if !self.height_declared {
                    self.declare_u64_var("$height");
                    self.height_declared = true;
                }
                "$height".into()
            }
            Expr::StorageGet { field, .. } => self.storage[field].clone(),
            Expr::StorageIsEmpty { field, .. } => self.empty[field].clone(),
            Expr::PoolSwapWith {
                min_out,
                max_reserve,
                quote_fn,
                ..
            } => {
                let min_out = self.eval_expr(min_out, guard, mode);
                let max = self.eval_expr(max_reserve, guard, mode);
                let dx = self.fresh_name("dx");
                self.declare_u64_var(&dx);
                let (x, y, out) = self.pool_price(quote_fn, &dx, &max, guard, mode);
                self.assume(guard, &format!("(and (> {out} 0) (>= {out} {min_out}))"));
                self.check(
                    "pool_product",
                    &format!("swaps priced by `{quote_fn}` never shrink the reserve product"),
                    guard,
                    &format!("(>= (* (+ {x} {dx}) (- {y} {out})) (* {x} {y}))"),
                );
                out
            }
            Expr::PoolQuoteWith {
                dir,
                amount_in,
                max_reserve,
                quote_fn,
                ..
            } => {
                self.eval_expr(dir, guard, mode);
                let dx = self.eval_expr(amount_in, guard, mode);
                let max = self.eval_expr(max_reserve, guard, mode);
                self.pool_price(quote_fn, &dx, &max, guard, mode).2
            }
            Expr::PoolSeed { max_reserve, .. } => {
                self.eval_expr(max_reserve, guard, mode);
                "0".into()
            }
            Expr::PoolReadState { .. } => "0".into(),
        }
    }

    /// Evaluate something about a helper with its parameters bound to `args`.
    fn within<T>(
        &mut self,
        name: &str,
        args: &[String],
        eval: impl FnOnce(&mut Self, &'a FnDef) -> T,
    ) -> T {
        let functions = &self.checked.contract.functions;
        let helper = functions.iter().find(|f| f.name == name).unwrap();
        let params = helper.params.iter().map(|(param, _, _)| param.clone());
        let bound = params.zip(args.iter().cloned()).collect();
        let saved = std::mem::replace(&mut self.vars, bound);
        let result = eval(self, helper);
        self.vars = saved;
        result
    }

    pub(crate) fn preconditions(
        &mut self,
        name: &str,
        args: &[String],
        guard: Option<&str>,
    ) -> Vec<String> {
        self.within(name, args, |env, helper| {
            let requires = helper.requires.iter();
            requires
                .map(|r| env.eval_expr(r, guard, Mode::Spec))
                .collect()
        })
    }

    /// The specified result of a helper, without checking its preconditions.
    fn inline(&mut self, name: &str, args: &[String], guard: Option<&str>) -> String {
        self.within(name, args, |env, helper| {
            env.eval_body(&helper.body, guard, Mode::Spec)
                .expect("checked pure helper returns a value")
        })
    }

    pub(crate) fn compiled_call(&mut self, name: &str, args: &[String], path: &str) -> Value {
        let term = self.inline(name, args, Some(path));
        match self.checked.fn_sigs[name].1 {
            Type::Bool => Value::Bool(term),
            _ => Value::Int(term),
        }
    }

    fn call(&mut self, name: &str, args: &[String], guard: Option<&str>, mode: Mode) -> String {
        if mode != Mode::Spec {
            let conditions = self.preconditions(name, args, guard);
            for (index, condition) in conditions.iter().enumerate() {
                self.check(
                    "call_requires",
                    &format!("precondition #{} of `{name}` holds at call site", index + 1),
                    guard,
                    condition,
                );
            }
        }
        self.inline(name, args, guard)
    }

    /// Price a trade against any reserves the pool adapter would accept.
    /// Returns the input reserve, the output reserve and the amount out.
    fn pool_price(
        &mut self,
        quote_fn: &str,
        dx: &str,
        max: &str,
        guard: Option<&str>,
        mode: Mode,
    ) -> (String, String, String) {
        let (x, y) = (
            self.fresh_name("reserve_in"),
            self.fresh_name("reserve_out"),
        );
        self.declare_u64_var(&x);
        self.declare_u64_var(&y);
        self.assume(
            guard,
            &format!("(and (> {x} 0) (> {y} 0) (> {dx} 0) (<= {y} {max}) (<= (+ {x} {dx}) {max}))"),
        );
        let term = self.call(quote_fn, &[x.clone(), y.clone(), dx.into()], guard, mode);
        let out = self.bind("pool_out", Type::U64, &term);
        self.assume(guard, &format!("(< {out} {y})"));
        (x, y, out)
    }

    fn eval_block(&mut self, block: &Block, guard: Option<&str>, mode: Mode) -> Option<String> {
        let saved = self.vars.clone();
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { name, value, span } => {
                    let term = self.eval_expr(value, guard, mode);
                    let sym = self.bind(name, self.checked.info.types[&span.offset], &term);
                    self.vars.insert(name.clone(), sym);
                }
                Stmt::Require { cond, .. } => {
                    let term = self.eval_expr(cond, guard, mode);
                    self.assume(guard, &term);
                }
                Stmt::Prove { cond, .. } => {
                    if mode != Mode::Spec {
                        let term = self.eval_expr(cond, guard, Mode::Spec);
                        self.check("prove", "inline prove! assertion holds", guard, &term);
                    }
                }
                Stmt::StorageSet { field, value, .. } => {
                    let term = self.eval_expr(value, guard, mode);
                    // Mutations survive the lexical scope only on the selected path.
                    let (value, empty) = if let Some(g) = self.live_guard(guard) {
                        (
                            format!("(ite {g} {term} {})", self.storage[field]),
                            format!("(and (not {g}) {})", self.empty[field]),
                        )
                    } else {
                        (term, "false".into())
                    };
                    let sym = self.bind(field, Type::U64, &value);
                    self.storage.insert(field.clone(), sym);
                    self.empty.insert(field.clone(), empty);
                }
                Stmt::Return { value, .. } => {
                    let result = value.as_ref().map(|v| self.eval_expr(v, guard, mode));
                    self.vars = saved;
                    if let Some(path) = guard {
                        self.returns.push((path.into(), result));
                        return None;
                    }
                    return result;
                }
                Stmt::TransferSelf { amount, .. } => {
                    let mut paid = self.eval_expr(amount, guard, mode);
                    if let Some(g) = self.live_guard(guard) {
                        paid = format!("(ite {g} {paid} 0)");
                    }
                    let total = format!("(+ {} {paid})", self.transferred);
                    self.transferred = self.bind("transferred", Type::U64, &total);
                    self.transfers = true;
                }
                Stmt::Expr { expr, .. } => {
                    self.eval_expr(expr, guard, mode);
                }
            }
        }
        let result = block
            .tail
            .as_ref()
            .map(|tail| self.eval_expr(tail, guard, mode));
        self.vars = saved;
        result
    }

    fn generate(&mut self) {
        let func = self.func;
        if let Some(call) = self.checked.info.pools.calls.get(&func.name) {
            self.liquidity(call.op);
            return;
        }
        let mode = if func.opcode.is_some() {
            for field in &self.checked.contract.storage {
                let empty = format!("$empty_{}", field.name);
                self.declare(&empty, Type::Bool);
                if field.ty == StorageType::U64 {
                    let pre = format!("$pre_{}", field.name);
                    self.declare_u64_var(&pre);
                    // Reading an empty scalar field returns zero.
                    self.assume(Some(&empty), &format!("(= {pre} 0)"));
                    self.storage.insert(field.name.clone(), pre.clone());
                    self.entry.insert(field.name.clone(), pre);
                }
                self.empty.insert(field.name.clone(), empty);
            }
            Mode::Handler
        } else {
            Mode::Pure
        };
        for (name, ty, _) in &func.params {
            let sym = format!("$arg_{name}");
            match ty {
                Type::U64 => self.declare_u64_var(&sym),
                Type::Bool => self.declare(&sym, *ty),
                _ => {}
            }
            self.vars.insert(name.clone(), sym);
        }
        for req in &func.requires {
            let assumption = self.eval_expr(req, None, Mode::Spec);
            self.assumptions.push(assumption);
        }
        self.divisions.clear();
        let result = self.eval_body(&func.body, None, mode);
        if let Some(term) = result
            && matches!(func.ret, Type::U64 | Type::Bool)
        {
            let sym = self.bind("result", func.ret, &term);
            self.vars.insert("result".into(), sym);
        }
        for (index, ens) in func.ensures.iter().enumerate() {
            let claim = self.eval_expr(ens, None, Mode::Spec);
            self.emit(
                "ensures",
                index + 1,
                &format!("postcondition #{} of `{}`", index + 1, func.name),
                &claim,
            );
        }
        match mode {
            Mode::Handler => self.contract_rules(),
            _ => self.compiled_claim(),
        }
    }

    /// The bytes on chain compute the same helper the other claims describe.
    fn compiled_claim(&mut self) {
        // The source arithmetic was just claimed not to overflow.
        self.assumptions.append(&mut self.checks);
        self.compiled_from = Some(self.divisions.len());
        let args = self.func.params.iter().map(|(name, ty, _)| {
            let symbol = format!("$arg_{name}");
            match ty {
                Type::Bool => Value::Bool(symbol),
                _ => Value::Int(symbol),
            }
        });
        let args = args.collect();
        let (description, claim) = match compiled::run(self.helpers, &self.func.name, args, self) {
            Ok(outcome) => (
                "compiled WASM returns the value these claims describe".into(),
                format!(
                    "(and (= {} {}) {})",
                    outcome.value,
                    self.vars["result"],
                    outcome.succeeds.join(" ")
                ),
            ),
            Err(reason) => (
                format!("compiled WASM could not be checked: {reason}"),
                "false".into(),
            ),
        };
        self.emit("compiled", 1, &description, &claim);
    }

    fn contract_rules(&mut self) {
        let rules = &self.checked.contract.ensures;
        // Contract rules name shared state only, never this handler's names.
        self.vars.clear();
        for (index, rule) in rules.iter().enumerate() {
            let claim = self.eval_expr(rule, None, Mode::Spec);
            self.emit(
                "contract_ensures",
                index + 1,
                &format!(
                    "contract rule #{} holds after `{}`",
                    index + 1,
                    self.func.name
                ),
                &claim,
            );
        }
        if self.transfers && !self.payout_ruled {
            let claim = format!("(= {} 0)", self.transferred);
            self.emit(
                "payout_rule",
                1,
                "no rule covers this payout. Add an `ensures` that mentions `transferred_self()`",
                &claim,
            );
        }
    }
}

fn combine_guard(existing: Option<&str>, next: &str) -> String {
    match existing {
        Some(g) => format!("(and {g} {next})"),
        None => next.to_string(),
    }
}

fn wrap_guard(guard: Option<&str>, cond: &str) -> String {
    match guard {
        Some(g) => format!("(=> {g} {cond})"),
        None => cond.to_string(),
    }
}

pub(crate) fn generate_smt(
    checked: &CheckedContract,
    wasm: &[u8],
    indices: &HashMap<String, u32>,
) -> (String, Vec<ProofObligation>) {
    let helpers = Helpers::decode(wasm, checked, indices).expect("codegen validated this module");
    let mut script = String::new();
    let mut obligations = Vec::new();
    let _ = writeln!(
        script,
        "; Auto-synthesized Z3 SMT-LIB2 (QF_NIA) proofs for alkane `{}`",
        checked.contract.name
    );
    let _ = writeln!(
        script,
        "; Total mode: {} | Every CLAIM below expects `unsat` (no counterexample within the stated bounds).",
        checked.contract.total
    );
    let _ = writeln!(script, "(set-logic QF_NIA)");

    for func in &checked.contract.functions {
        SmtEnv::new(checked, &helpers, func, &mut script, &mut obligations).generate();
    }

    (script, obligations)
}
