//! Synthesize QF_NIA obligations for pure arithmetic, inline assertions and
//! scalar postconditions. A proof covers the mathematical model under its
//! assumptions. Runtime host behavior and transfer accounting require VM tests.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::ast::*;
use crate::check::CheckedContract;

const U64_MODULUS: &str = "18446744073709551616"; // 2^64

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

struct SmtEnv<'a> {
    checked: &'a CheckedContract,
    func: &'a FnDef,
    script: &'a mut String,
    obligations: &'a mut Vec<ProofObligation>,
    vars: HashMap<String, String>,
    storage: HashMap<String, String>,
    empty: HashMap<String, String>,
    decls: Vec<String>,
    assumptions: Vec<String>,
    fresh: usize,
    check_index: usize,
    height_declared: bool,
    // In program order. The first taken return wins over later paths.
    returns: Vec<(String, Option<String>)>,
}

impl<'a> SmtEnv<'a> {
    fn new(
        checked: &'a CheckedContract,
        func: &'a FnDef,
        script: &'a mut String,
        obligations: &'a mut Vec<ProofObligation>,
    ) -> Self {
        Self {
            checked,
            func,
            script,
            obligations,
            vars: HashMap::new(),
            storage: HashMap::new(),
            empty: HashMap::new(),
            decls: Vec::new(),
            assumptions: Vec::new(),
            fresh: 0,
            check_index: 0,
            height_declared: false,
            returns: Vec::new(),
        }
    }

    fn fresh_name(&mut self, prefix: &str) -> String {
        self.fresh += 1;
        // '$' cannot collide with a Rattle source identifier.
        format!("$tmp_{}_{prefix}", self.fresh)
    }

    fn declare(&mut self, name: &str, ty: Type) {
        let sort = if ty == Type::Bool { "Bool" } else { "Int" };
        self.decls.push(format!("(declare-const {name} {sort})"));
    }

    fn declare_u64_var(&mut self, name: &str) {
        self.declare(name, Type::U64);
        self.assumptions
            .push(format!("(and (>= {name} 0) (< {name} {U64_MODULUS}))"));
    }

    fn bind(&mut self, name: &str, ty: Type, term: &str) -> String {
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
        let _ = writeln!(script, "; --- {name}: {description} ---\n(push)");
        for decl in &self.decls {
            let _ = writeln!(script, "  {decl}");
        }
        for assumption in &self.assumptions {
            let _ = writeln!(script, "  (assert {assumption})");
        }
        let _ = writeln!(script, "  (assert (not {claim}))");
        let _ = writeln!(script, "  (echo \"CLAIM: {name}\")\n  (check-sat)\n(pop)\n");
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
        self.emit(
            kind,
            self.check_index,
            description,
            &wrap_guard(self.live_guard(guard).as_deref(), condition),
        );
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
                        // Exact Euclidean division avoids nonlinear (div ...) stalls.
                        let q = self.fresh_name("q");
                        let rem = self.fresh_name("r");
                        self.declare(&q, Type::U64);
                        self.declare(&rem, Type::U64);
                        let euclid = format!(
                            "(and (= {l} (+ (* {r} {q}) {rem})) (>= {rem} 0) (< {rem} {r}) (>= {q} 0))"
                        );
                        let domain = combine_guard(guard, &format!("(and (> {r} 0) (>= {l} 0))"));
                        self.assumptions.push(format!("(=> {domain} {euclid})"));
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
                let callee = self
                    .checked
                    .contract
                    .functions
                    .iter()
                    .find(|f| &f.name == name)
                    .unwrap();
                let saved = std::mem::take(&mut self.vars);
                for ((param, _, _), term) in callee.params.iter().zip(terms) {
                    self.vars.insert(param.clone(), term);
                }
                if mode != Mode::Spec {
                    for (idx, req) in callee.requires.iter().enumerate() {
                        let req_term = self.eval_expr(req, guard, Mode::Spec);
                        self.check(
                            "call_requires",
                            &format!("precondition #{} of `{name}` holds at call site", idx + 1),
                            guard,
                            &req_term,
                        );
                    }
                }
                let result = self.eval_body(&callee.body, guard, Mode::Spec);
                self.vars = saved;
                result.expect("checked pure helper returns a value")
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
            Expr::PoolQuoteWith { .. } | Expr::PoolSwapWith { .. } => {
                // The pool adapter is outside the scalar SMT model.
                let out = self.fresh_name("pool_result");
                self.declare_u64_var(&out);
                out
            }
            Expr::PoolSeed { .. } | Expr::PoolReadState { .. } => "0".into(),
        }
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
                    self.assumptions
                        .push(wrap_guard(self.live_guard(guard).as_deref(), &term));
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
                Stmt::TransferSelf { amount: expr, .. } | Stmt::Expr { expr, .. } => {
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
        let mode = if func.opcode.is_some() {
            for field in &self.checked.contract.storage {
                if field.ty == StorageType::U64 {
                    let pre = format!("$pre_{}", field.name);
                    self.declare_u64_var(&pre);
                    self.storage.insert(field.name.clone(), pre);
                }
                let empty = format!("$empty_{}", field.name);
                self.declare(&empty, Type::Bool);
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

pub fn generate_smt(checked: &CheckedContract) -> (String, Vec<ProofObligation>) {
    let mut script = String::new();
    let mut obligations = Vec::new();
    let _ = writeln!(
        script,
        "; Auto-synthesized Z3 SMT-LIB2 (QF_NIA) proofs for alkane `{}`",
        checked.contract.name
    );
    let _ = writeln!(
        script,
        "; Total mode: {} | Every CLAIM below expects `unsat` (no counterexample in [0, 2^64)).",
        checked.contract.total
    );
    let _ = writeln!(script, "(set-logic QF_NIA)\n");

    for func in &checked.contract.functions {
        if func.opcode.is_none()
            || !func.ensures.is_empty()
            || checked.info.handlers_with_proofs.contains(&func.name)
            || handler_calls_constrained_helper(checked, func)
        {
            SmtEnv::new(checked, func, &mut script, &mut obligations).generate();
        }
    }

    (script, obligations)
}

fn handler_calls_constrained_helper(checked: &CheckedContract, func: &FnDef) -> bool {
    fn block_calls(checked: &CheckedContract, b: &Block) -> bool {
        for s in &b.stmts {
            let hit = match s {
                Stmt::Let { value, .. }
                | Stmt::StorageSet { value, .. }
                | Stmt::Expr { expr: value, .. } => expr_calls(checked, value),
                Stmt::Require { cond, .. } | Stmt::Prove { cond, .. } => expr_calls(checked, cond),
                Stmt::TransferSelf { amount, .. } => expr_calls(checked, amount),
                Stmt::Return { value: Some(v), .. } => expr_calls(checked, v),
                Stmt::Return { value: None, .. } => false,
            };
            if hit {
                return true;
            }
        }
        b.tail.as_deref().is_some_and(|t| expr_calls(checked, t))
    }
    fn expr_calls(checked: &CheckedContract, e: &Expr) -> bool {
        match e {
            Expr::Unary { expr, .. } => expr_calls(checked, expr),
            Expr::Binary { lhs, rhs, .. } => expr_calls(checked, lhs) || expr_calls(checked, rhs),
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                expr_calls(checked, cond)
                    || block_calls(checked, then_branch)
                    || else_branch
                        .as_ref()
                        .is_some_and(|eb| block_calls(checked, eb))
            }
            Expr::Call { name, args, .. } => {
                let callee_has_req = checked
                    .contract
                    .functions
                    .iter()
                    .any(|f| &f.name == name && !f.requires.is_empty());
                callee_has_req || args.iter().any(|a| expr_calls(checked, a))
            }
            _ => false,
        }
    }
    block_calls(checked, &func.body)
}
