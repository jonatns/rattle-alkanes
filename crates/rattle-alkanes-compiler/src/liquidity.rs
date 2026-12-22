//! Checked atomic liquidity operations. Both backends consume the same
//! operation, storage field and resolved constants, independent of ABI names.
use crate::{ast::*, check::CheckedContract};
use std::collections::{HashMap, HashSet};

pub(crate) const SCALE: u64 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PoolOp {
    Initialize(u64),
    Swap(u64),
    State,
    Quote(u64),
    Add,
    Remove,
}

impl PoolOp {
    pub fn mutates(self) -> bool {
        !matches!(self, Self::Quote(_) | Self::State)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PoolCall {
    pub field: String,
    pub op: PoolOp,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Pools {
    pub calls: HashMap<String, PoolCall>,
    pub lock: Option<u64>,
    pub quote_factor: Option<u64>,
}

impl Pools {
    pub fn insert(&mut self, f: &FnDef, call: PoolCall) -> Result<(), Diagnostic> {
        match call.op {
            PoolOp::Initialize(lock) if self.lock.replace(lock).is_some() => {
                return Err(Diagnostic::new(
                    f.span,
                    "duplicate liquidity pool initializer",
                ));
            }
            PoolOp::Quote(factor) if self.quote_factor.replace(factor).is_some() => {
                return Err(Diagnostic::new(f.span, "duplicate liquidity pool quote"));
            }
            _ => {}
        }
        self.calls.insert(f.name.clone(), call);
        Ok(())
    }

    pub fn validate(&self, contract: &Contract) -> Result<(), Diagnostic> {
        // All shares have the contract's AlkaneId. Two pools would accept
        // one another's shares, even with separate storage keys.
        let mut fields = contract
            .storage
            .iter()
            .filter(|f| f.ty == StorageType::LiquidityPool);
        if let Some(field) = fields.next() {
            if let Some(other) = fields.next() {
                return Err(Diagnostic::new(
                    other.span,
                    "a contract can issue shares for only one liquidity pool",
                ));
            }
            if self.lock.is_none() {
                return Err(Diagnostic::new(
                    field.span,
                    "liquidity_pool requires pool::initialize to set the share lock",
                ));
            }
            if self.quote_factor.is_none()
                && self
                    .calls
                    .values()
                    .any(|call| matches!(call.op, PoolOp::Swap(_)))
            {
                return Err(Diagnostic::new(
                    field.span,
                    "pool::swap requires a pool::quote for the same pool",
                ));
            }
        }
        Ok(())
    }
}

/// Each operation consumes the handler's entire incoming parcel exactly once.
/// A query is a tail expression, a mutation is the only statement. Reject
/// additional specs until their full semantics are supported by both backends.
pub(crate) fn check_call(ctx: &CheckedContract, f: &FnDef) -> Result<Option<PoolCall>, Diagnostic> {
    let (expr, tail) = match (f.body.stmts.as_slice(), f.body.tail.as_deref()) {
        ([Stmt::Expr { expr, .. }], None) => (expr, false),
        ([], Some(expr)) => (expr, true),
        _ => return Ok(None),
    };
    let Expr::Call { name, args, span } = expr else {
        return Ok(None);
    };
    let Some(method) = name.strip_prefix("pool::") else {
        return Ok(None);
    };
    let error = |msg: &str| Diagnostic::new(*span, format!("{name}: {msg}"));
    if f.opcode.is_none()
        || !f.requires.is_empty()
        || !f.ensures.is_empty()
        || !ctx.contract.ensures.is_empty()
    {
        return Err(error(
            "expected a dedicated opcode handler without additional proof clauses",
        ));
    }
    let Some((Expr::Ident(field, _), inputs)) = args.split_first() else {
        return Err(error("expected a liquidity_pool field"));
    };
    if !ctx
        .storage_by_name
        .get(field)
        .is_some_and(|s| s.ty == StorageType::LiquidityPool)
    {
        return Err(error("expected a liquidity_pool field"));
    }
    let (incoming, arity, ret, has_constant) = match method {
        "initialize" => (2, 1, Type::Void, true),
        "swap" => (1, 2, Type::Void, true),
        "state" => (0, 0, Type::Bytes, false),
        "quote" => (0, 2, Type::U128, true),
        "add_liquidity" => (2, 2, Type::Void, false),
        "remove_liquidity" => (1, 3, Type::Void, false),
        _ => return Err(error("unknown liquidity operation")),
    };
    if f.incoming.unwrap_or_default() != incoming {
        return Err(error(&format!("requires {incoming} incoming transfers")));
    }
    if f.ret != ret || tail != (ret != Type::Void) {
        return Err(error(&format!("expected a {} result", ret.rt_name())));
    }
    if f.params.len() != arity || inputs.len() != arity + usize::from(has_constant) {
        return Err(error(&format!(
            "expected {arity} calldata words{}",
            if has_constant { " and a constant" } else { "" }
        )));
    }
    let mut seen = HashSet::new();
    for ((param, ty, loc), input) in f.params.iter().zip(inputs) {
        if ctx.consts_by_name.contains_key(param) || !seen.insert(param) {
            return Err(Diagnostic::new(
                *loc,
                format!("duplicate parameter `{param}`"),
            ));
        }
        if *ty != Type::U128 || !matches!(input, Expr::Ident(id, _) if id == param) {
            return Err(error("forward all u128 parameters in declaration order"));
        }
    }
    let constant = || {
        match &inputs[arity] {
            Expr::Int(value, _) => Some(*value),
            Expr::Ident(id, _) => ctx.consts_by_name.get(id).copied(),
            _ => None,
        }
        .filter(|n| *n != 0)
        .ok_or_else(|| error("expected a positive u64 constant"))
    };
    let op = match method {
        "initialize" => PoolOp::Initialize(constant()?),
        "swap" | "quote" => {
            let factor = constant()?;
            if factor > SCALE {
                return Err(error("fee factor must be in 1..=1000"));
            }
            if method == "swap" {
                PoolOp::Swap(factor)
            } else {
                PoolOp::Quote(factor)
            }
        }
        "state" => PoolOp::State,
        "add_liquidity" => PoolOp::Add,
        "remove_liquidity" => PoolOp::Remove,
        _ => unreachable!(),
    };
    Ok(Some(PoolCall {
        field: field.clone(),
        op,
    }))
}
