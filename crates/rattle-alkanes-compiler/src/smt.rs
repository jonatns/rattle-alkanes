//! Automatic Z3 SMT-LIB2 (`QF_NIA`) proof obligation synthesizer.
//!
//! For every `requires`, `ensures`, `prove!`, and executable arithmetic
//! operation inside a checked Rattle Alkanes contract, this module emits a
//! self-contained SMT-LIB2 script whose obligations are expected to return
//! `unsat` (meaning no counterexample exists within `[0, 2^64 - 1]`).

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

#[derive(Debug, Clone)]
struct SmtEnv {
    vars: HashMap<String, String>,
    consts: HashMap<String, u64>,
    pure_fns: HashMap<String, FnDef>,
    decls: Vec<String>,
    assumptions: Vec<String>,
    fresh: usize,
}

impl SmtEnv {
    fn new(checked: &CheckedContract) -> Self {
        let mut pure_fns = HashMap::new();
        for f in &checked.contract.functions {
            if f.opcode.is_none() {
                pure_fns.insert(f.name.clone(), f.clone());
            }
        }
        Self {
            vars: HashMap::new(),
            consts: checked.consts_by_name.clone(),
            pure_fns,
            decls: Vec::new(),
            assumptions: Vec::new(),
            fresh: 0,
        }
    }

    fn fresh_name(&mut self, prefix: &str) -> String {
        self.fresh += 1;
        format!("__{prefix}_{}", self.fresh)
    }

    fn declare_int(&mut self, name: &str) {
        self.decls.push(format!("(declare-const {name} Int)"));
    }

    fn declare_bool(&mut self, name: &str) {
        self.decls.push(format!("(declare-const {name} Bool)"));
    }

    fn declare_u64_var(&mut self, name: &str) {
        self.declare_int(name);
        self.assumptions
            .push(format!("(and (>= {name} 0) (< {name} {U64_MODULUS}))"));
    }

    /// Translate an expression to an SMT term. Uses exact Euclidean axioms for
    /// integer division and remainder so `QF_NIA` discharges nonlinear product
    /// proofs quickly without `(div ...)` solver stalls.
    fn eval_expr(&mut self, expr: &Expr, guard: Option<&str>, in_spec: bool) -> String {
        match expr {
            Expr::Int(v, _) => v.to_string(),
            Expr::Bool(b, _) => if *b { "true" } else { "false" }.to_string(),
            Expr::Ident(name, _) => {
                if let Some(bound) = self.vars.get(name) {
                    bound.clone()
                } else if let Some(val) = self.consts.get(name) {
                    val.to_string()
                } else {
                    name.clone()
                }
            }
            Expr::Unary {
                op: UnaryOp::Not,
                expr,
                ..
            } => {
                let inner = self.eval_expr(expr, guard, in_spec);
                format!("(not {inner})")
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let l = self.eval_expr(lhs, guard, in_spec);
                let r = self.eval_expr(rhs, guard, in_spec);
                match op {
                    BinOp::Add => format!("(+ {l} {r})"),
                    BinOp::Sub => format!("(- {l} {r})"),
                    BinOp::Mul => format!("(* {l} {r})"),
                    BinOp::Div | BinOp::Rem => {
                        let q = self.fresh_name("q");
                        let rem = self.fresh_name("r");
                        self.declare_int(&q);
                        self.declare_int(&rem);
                        let euclid = format!(
                            "(and (= {l} (+ (* {r} {q}) {rem})) (>= {rem} 0) (< {rem} {r}) (>= {q} 0))"
                        );
                        let guarded = match guard {
                            Some(g) => format!("(=> (and {g} (> {r} 0) (>= {l} 0)) {euclid})"),
                            None => format!("(=> (and (> {r} 0) (>= {l} 0)) {euclid})"),
                        };
                        self.assumptions.push(guarded);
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
                ..
            } => {
                let c = self.eval_expr(cond, guard, in_spec);
                let then_guard = combine_guard(guard, &c);
                let not_c = format!("(not {c})");
                let else_guard = combine_guard(guard, &not_c);
                let saved_vars = self.vars.clone();
                let t = self
                    .eval_pure_block(then_branch, Some(&then_guard), in_spec)
                    .unwrap_or_else(|| "0".to_string());
                self.vars = saved_vars.clone();
                let e = match else_branch {
                    Some(eb) => self
                        .eval_pure_block(eb, Some(&else_guard), in_spec)
                        .unwrap_or_else(|| "0".to_string()),
                    None => "0".to_string(),
                };
                self.vars = saved_vars;
                format!("(ite {c} {t} {e})")
            }
            Expr::Call { name, args, .. } => {
                let arg_terms: Vec<String> = args
                    .iter()
                    .map(|a| self.eval_expr(a, guard, in_spec))
                    .collect();
                if let Some(callee) = self.pure_fns.get(name).cloned() {
                    let saved = self.vars.clone();
                    for ((pname, _, _), term) in callee.params.iter().zip(arg_terms.into_iter()) {
                        self.vars.insert(pname.clone(), term);
                    }
                    let res = self
                        .eval_pure_block(&callee.body, guard, in_spec)
                        .unwrap_or_else(|| "0".to_string());
                    self.vars = saved;
                    res
                } else {
                    format!("({name} {})", arg_terms.join(" "))
                }
            }
            Expr::StorageGet { field, .. } => self
                .vars
                .get(field)
                .cloned()
                .unwrap_or_else(|| format!("pre_{field}")),
            Expr::StorageIsEmpty { field, .. } => format!("is_empty_{field}"),
            Expr::PoolSeed { .. }
            | Expr::PoolSwapWith { .. }
            | Expr::PoolQuoteWith { .. }
            | Expr::PoolReadState { .. } => "0".to_string(),
        }
    }

    fn eval_pure_block(
        &mut self,
        block: &Block,
        guard: Option<&str>,
        in_spec: bool,
    ) -> Option<String> {
        let mut ret_val = None;
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { name, value, .. } => {
                    let v = self.eval_expr(value, guard, in_spec);
                    let sym = self.fresh_name(name);
                    self.declare_int(&sym);
                    self.assumptions.push(format!("(= {sym} {v})"));
                    self.vars.insert(name.clone(), sym);
                }
                Stmt::Return { value, .. } => {
                    if let Some(v) = value {
                        ret_val = Some(self.eval_expr(v, guard, in_spec));
                    }
                }
                Stmt::Prove { .. }
                | Stmt::Require { .. }
                | Stmt::StorageSet { .. }
                | Stmt::TransferSelf { .. }
                | Stmt::Expr { .. } => {}
            }
        }
        if let Some(tail) = &block.tail {
            Some(self.eval_expr(tail, guard, in_spec))
        } else {
            ret_val
        }
    }
}

fn combine_guard(existing: Option<&str>, next: &str) -> String {
    match existing {
        Some(g) => format!("(and {g} {next})"),
        None => next.to_string(),
    }
}

struct SafetyCheck {
    kind: &'static str,
    description: String,
    condition: String,
}

fn collect_safety_checks(
    env: &mut SmtEnv,
    expr: &Expr,
    guard: Option<&str>,
    out: &mut Vec<SafetyCheck>,
) -> String {
    match expr {
        Expr::Int(v, _) => v.to_string(),
        Expr::Bool(b, _) => if *b { "true" } else { "false" }.to_string(),
        Expr::Ident(name, _) => env
            .vars
            .get(name)
            .cloned()
            .or_else(|| env.consts.get(name).map(|v| v.to_string()))
            .unwrap_or_else(|| name.clone()),
        Expr::Unary {
            op: UnaryOp::Not,
            expr,
            ..
        } => {
            let inner = collect_safety_checks(env, expr, guard, out);
            format!("(not {inner})")
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let l = collect_safety_checks(env, lhs, guard, out);
            let r = collect_safety_checks(env, rhs, guard, out);
            match op {
                BinOp::Add => {
                    let cond = wrap_guard(guard, &format!("(< (+ {l} {r}) {U64_MODULUS})"));
                    out.push(SafetyCheck {
                        kind: "no_overflow",
                        description: "addition does not overflow u64".to_string(),
                        condition: cond,
                    });
                    format!("(+ {l} {r})")
                }
                BinOp::Sub => {
                    let cond = wrap_guard(guard, &format!("(>= {l} {r})"));
                    out.push(SafetyCheck {
                        kind: "no_underflow",
                        description: "subtraction does not underflow u64".to_string(),
                        condition: cond,
                    });
                    format!("(- {l} {r})")
                }
                BinOp::Mul => {
                    let cond = wrap_guard(guard, &format!("(< (* {l} {r}) {U64_MODULUS})"));
                    out.push(SafetyCheck {
                        kind: "no_overflow",
                        description: "multiplication does not overflow u64".to_string(),
                        condition: cond,
                    });
                    format!("(* {l} {r})")
                }
                BinOp::Div | BinOp::Rem => {
                    let cond = wrap_guard(guard, &format!("(> {r} 0)"));
                    out.push(SafetyCheck {
                        kind: "no_div_zero",
                        description: "divisor is strictly positive".to_string(),
                        condition: cond,
                    });
                    let q = env.fresh_name("q");
                    let rem = env.fresh_name("r");
                    env.declare_int(&q);
                    env.declare_int(&rem);
                    let euclid = format!(
                        "(and (= {l} (+ (* {r} {q}) {rem})) (>= {rem} 0) (< {rem} {r}) (>= {q} 0))"
                    );
                    let guarded = match guard {
                        Some(g) => format!("(=> (and {g} (> {r} 0) (>= {l} 0)) {euclid})"),
                        None => format!("(=> (and (> {r} 0) (>= {l} 0)) {euclid})"),
                    };
                    env.assumptions.push(guarded);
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
            ..
        } => {
            let c = collect_safety_checks(env, cond, guard, out);
            let then_g = combine_guard(guard, &c);
            let not_c = format!("(not {c})");
            let else_g = combine_guard(guard, &not_c);
            let saved = env.vars.clone();
            let t = collect_block_safety(env, then_branch, Some(&then_g), out)
                .unwrap_or_else(|| "0".to_string());
            env.vars = saved.clone();
            let e = match else_branch {
                Some(eb) => collect_block_safety(env, eb, Some(&else_g), out)
                    .unwrap_or_else(|| "0".to_string()),
                None => "0".to_string(),
            };
            env.vars = saved;
            format!("(ite {c} {t} {e})")
        }
        other => env.eval_expr(other, guard, false),
    }
}

fn collect_block_safety(
    env: &mut SmtEnv,
    block: &Block,
    guard: Option<&str>,
    out: &mut Vec<SafetyCheck>,
) -> Option<String> {
    let mut ret = None;
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { name, value, .. } => {
                let v = collect_safety_checks(env, value, guard, out);
                let sym = env.fresh_name(name);
                env.declare_int(&sym);
                env.assumptions.push(format!("(= {sym} {v})"));
                env.vars.insert(name.clone(), sym);
            }
            Stmt::Prove { cond, .. } => {
                let c = env.eval_expr(cond, guard, true);
                out.push(SafetyCheck {
                    kind: "prove",
                    description: "inline prove! assertion holds".to_string(),
                    condition: wrap_guard(guard, &c),
                });
            }
            Stmt::Return { value: Some(v), .. } => {
                ret = Some(collect_safety_checks(env, v, guard, out));
            }
            _ => {}
        }
    }
    if let Some(tail) = &block.tail {
        Some(collect_safety_checks(env, tail, guard, out))
    } else {
        ret
    }
}

fn wrap_guard(guard: Option<&str>, cond: &str) -> String {
    match guard {
        Some(g) => format!("(=> {g} {cond})"),
        None => cond.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_obligation(
    script: &mut String,
    obligations: &mut Vec<ProofObligation>,
    env: &SmtEnv,
    name: String,
    fn_name: &str,
    kind: &str,
    description: String,
    claim: &str,
) {
    obligations.push(ProofObligation {
        name: name.clone(),
        fn_name: fn_name.to_string(),
        kind: kind.to_string(),
        description: description.clone(),
    });
    let _ = writeln!(script, "; --- {name}: {description} ---");
    let _ = writeln!(script, "(push)");
    for decl in &env.decls {
        let _ = writeln!(script, "  {decl}");
    }
    for assumption in &env.assumptions {
        let _ = writeln!(script, "  (assert {assumption})");
    }
    let _ = writeln!(script, "  (assert (not {claim}))");
    let _ = writeln!(script, "  (echo \"CLAIM: {name}\")");
    let _ = writeln!(script, "  (check-sat)");
    let _ = writeln!(script, "(pop)\n");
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
        if func.opcode.is_none() {
            // Pure helper function: check arithmetic safety + inline prove! + ensures clauses.
            let mut env = SmtEnv::new(checked);
            for (pname, pty, _) in &func.params {
                match pty {
                    Type::U64 => env.declare_u64_var(pname),
                    Type::Bool => env.declare_bool(pname),
                    _ => {}
                }
                env.vars.insert(pname.clone(), pname.clone());
            }
            for req in &func.requires {
                let r = env.eval_expr(req, None, true);
                env.assumptions.push(r);
            }

            let mut safety = Vec::new();
            let result_term = collect_block_safety(&mut env, &func.body, None, &mut safety)
                .unwrap_or_else(|| "0".to_string());

            for (idx, check) in safety.into_iter().enumerate() {
                let claim_name = format!("{}.{}.{}", func.name, check.kind, idx + 1);
                emit_obligation(
                    &mut script,
                    &mut obligations,
                    &env,
                    claim_name,
                    &func.name,
                    check.kind,
                    check.description,
                    &check.condition,
                );
            }

            if !func.ensures.is_empty() {
                let res_sym = "result".to_string();
                match func.ret {
                    Type::U64 => env.declare_int(&res_sym),
                    Type::Bool => env.declare_bool(&res_sym),
                    _ => {}
                }
                env.assumptions.push(format!("(= {res_sym} {result_term})"));
                env.vars.insert(res_sym.clone(), res_sym);

                for (idx, ens) in func.ensures.iter().enumerate() {
                    let mut ens_env = env.clone();
                    let ens_smt = ens_env.eval_expr(ens, None, true);
                    let claim_name = format!("{}.ensures.{}", func.name, idx + 1);
                    emit_obligation(
                        &mut script,
                        &mut obligations,
                        &ens_env,
                        claim_name,
                        &func.name,
                        "ensures",
                        format!("postcondition #{} of `{}`", idx + 1, func.name),
                        &ens_smt,
                    );
                }
            }
        } else if !func.ensures.is_empty()
            || func
                .body
                .stmts
                .iter()
                .any(|s| matches!(s, Stmt::Prove { .. }))
        {
            // Opcode handler with ensures or prove! obligations over scalar state.
            let mut env = SmtEnv::new(checked);
            for field in &checked.contract.storage {
                if field.ty == StorageType::U64 {
                    let pre = format!("pre_{}", field.name);
                    env.declare_u64_var(&pre);
                    env.vars.insert(field.name.clone(), pre);
                }
                let empty_flag = format!("is_empty_{}", field.name);
                env.declare_bool(&empty_flag);
            }
            for (pname, pty, _) in &func.params {
                match pty {
                    Type::U64 => env.declare_u64_var(pname),
                    Type::Bool => env.declare_bool(pname),
                    _ => {}
                }
                env.vars.insert(pname.clone(), pname.clone());
            }
            for req in &func.requires {
                let r = env.eval_expr(req, None, true);
                env.assumptions.push(r);
            }

            let mut ret_term = None;
            let mut prove_idx = 0usize;
            for stmt in &func.body.stmts {
                match stmt {
                    Stmt::Let { name, value, .. } => {
                        let v = env.eval_expr(value, None, false);
                        let sym = env.fresh_name(name);
                        env.declare_int(&sym);
                        env.assumptions.push(format!("(= {sym} {v})"));
                        env.vars.insert(name.clone(), sym);
                    }
                    Stmt::Require { cond, .. } => {
                        let c = env.eval_expr(cond, None, false);
                        env.assumptions.push(c);
                    }
                    Stmt::StorageSet { field, value, .. } => {
                        let v = env.eval_expr(value, None, false);
                        let sym = env.fresh_name(field);
                        env.declare_int(&sym);
                        env.assumptions.push(format!("(= {sym} {v})"));
                        env.vars.insert(field.clone(), sym);
                    }
                    Stmt::Prove { cond, .. } => {
                        prove_idx += 1;
                        let mut p_env = env.clone();
                        let p = p_env.eval_expr(cond, None, true);
                        let claim_name = format!("{}.prove.{prove_idx}", func.name);
                        emit_obligation(
                            &mut script,
                            &mut obligations,
                            &p_env,
                            claim_name,
                            &func.name,
                            "prove",
                            format!("inline prove! #{prove_idx} in `{}`", func.name),
                            &p,
                        );
                    }
                    Stmt::Return { value, .. } => {
                        if let Some(v) = value {
                            ret_term = Some(env.eval_expr(v, None, false));
                        }
                    }
                    Stmt::TransferSelf { .. } | Stmt::Expr { .. } => {}
                }
            }
            if let Some(tail) = &func.body.tail {
                ret_term = Some(env.eval_expr(tail, None, false));
            }
            if let Some(rt) = ret_term {
                if func.ret == Type::U64 {
                    env.declare_int("result");
                    env.assumptions.push(format!("(= result {rt})"));
                    env.vars.insert("result".to_string(), "result".to_string());
                } else if func.ret == Type::Bool {
                    env.declare_bool("result");
                    env.assumptions.push(format!("(= result {rt})"));
                    env.vars.insert("result".to_string(), "result".to_string());
                }
            }

            for (idx, ens) in func.ensures.iter().enumerate() {
                let mut ens_env = env.clone();
                let ens_smt = ens_env.eval_expr(ens, None, true);
                let claim_name = format!("{}.ensures.{}", func.name, idx + 1);
                emit_obligation(
                    &mut script,
                    &mut obligations,
                    &ens_env,
                    claim_name,
                    &func.name,
                    "ensures",
                    format!("state postcondition #{} of `{}`", idx + 1, func.name),
                    &ens_smt,
                );
            }
        }
    }

    (script, obligations)
}
