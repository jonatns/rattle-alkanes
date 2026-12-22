//! Static type checker, storage validator, and purity checker for Rattle Alkanes.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ast::*;

#[derive(Debug, Clone)]
pub struct CheckedContract {
    pub contract: Contract,
    pub(crate) info: CheckedInfo,
    pub storage_by_name: HashMap<String, StorageField>,
    pub consts_by_name: HashMap<String, u64>,
    pub fn_sigs: HashMap<String, (Vec<Type>, Type, bool)>, // (params, ret, is_pure_helper)
}

/// Types at the distinct source offsets of let bindings and if expressions.
/// Keep these decisions shared by the SMT and Wasm backends.
#[derive(Debug, Clone, Default)]
pub(crate) struct CheckedInfo {
    pub types: HashMap<usize, Type>,
    pub pools: crate::liquidity::Pools,
    pub uses_height: bool,
    pub errors: BTreeSet<String>,
}

struct FunctionContext<'a> {
    func: &'a FnDef,
    info: &'a mut CheckedInfo,
    in_ensures: bool,
}

pub fn check(contract: Contract) -> Result<CheckedContract, Diagnostic> {
    let mut storage_by_name = HashMap::new();
    let mut storage_keys = HashSet::new();
    for field in &contract.storage {
        if storage_by_name
            .insert(field.name.clone(), field.clone())
            .is_some()
        {
            return Err(Diagnostic::new(
                field.span,
                format!("duplicate storage field `{}`", field.name),
            ));
        }
        if !storage_keys.insert(field.key.clone()) {
            return Err(Diagnostic::new(
                field.span,
                format!("duplicate storage key `{}`", field.key),
            ));
        }
    }

    let mut consts_by_name = HashMap::new();
    for c in &contract.consts {
        if storage_by_name.contains_key(&c.name)
            || consts_by_name.insert(c.name.clone(), c.value).is_some()
        {
            return Err(Diagnostic::new(
                c.span,
                format!("duplicate constant or symbol `{}`", c.name),
            ));
        }
    }

    let mut fn_sigs = HashMap::new();
    let mut opcodes = HashSet::new();
    for func in &contract.functions {
        if ["block_height", "old", "transferred_self"].contains(&func.name.as_str()) {
            return Err(Diagnostic::new(
                func.span,
                format!("`{}` is a reserved intrinsic", func.name),
            ));
        }
        if let Some(op) = func.opcode {
            if !opcodes.insert(op) {
                return Err(Diagnostic::new(
                    func.span,
                    format!("duplicate opcode `{op}` on `{}`", func.name),
                ));
            }
            if !func.is_pub {
                return Err(Diagnostic::new(
                    func.span,
                    format!("opcode handler `{}` must be `pub fn`", func.name),
                ));
            }
            let inc = func.incoming.unwrap_or(0);
            if inc > 16 {
                return Err(Diagnostic::new(
                    func.span,
                    format!("`#[incoming({inc})]` exceeds maximum of 16 incoming transfers"),
                ));
            }
            let min_ctx = 112usize + inc as usize * 48 + func.params.len() * 16;
            if min_ctx > 4096 {
                return Err(Diagnostic::new(
                    func.span,
                    format!(
                        "opcode `{}` requires {min_ctx} context bytes, exceeding the 4096-byte context limit",
                        func.name
                    ),
                ));
            }
            for (pname, pty, pspan) in &func.params {
                if !matches!(pty, Type::U64 | Type::U128) {
                    return Err(Diagnostic::new(
                        *pspan,
                        format!(
                            "opcode parameter `{pname}` must have type `u64` or a liquidity operation's `u128`, found `{}`",
                            pty.rt_name()
                        ),
                    ));
                }
                // Rules name storage fields directly, so a parameter with the
                // same name would silently change what a rule talks about.
                if storage_by_name.contains_key(pname) {
                    return Err(Diagnostic::new(
                        *pspan,
                        format!("opcode parameter `{pname}` has the same name as a storage field"),
                    ));
                }
            }
        } else if func.incoming.is_some() {
            return Err(Diagnostic::new(
                func.span,
                "`#[incoming]` is only valid on `#[opcode]` entry points",
            ));
        }

        let is_pure = func.opcode.is_none();
        if is_pure {
            for (pname, pty, pspan) in &func.params {
                if *pty != Type::U64 && *pty != Type::Bool {
                    return Err(Diagnostic::new(
                        *pspan,
                        format!(
                            "pure helper parameter `{pname}` must have type `u64` or `bool`, found `{}`",
                            pty.rt_name()
                        ),
                    ));
                }
            }
            if func.ret != Type::U64 && func.ret != Type::Bool {
                return Err(Diagnostic::new(
                    func.span,
                    format!(
                        "pure helper `{}` must return `u64` or `bool`, found `{}`",
                        func.name,
                        func.ret.rt_name()
                    ),
                ));
            }
        }

        let param_types: Vec<Type> = func.params.iter().map(|(_, t, _)| *t).collect();
        if fn_sigs
            .insert(func.name.clone(), (param_types, func.ret, is_pure))
            .is_some()
        {
            return Err(Diagnostic::new(
                func.span,
                format!("duplicate function `{}`", func.name),
            ));
        }
    }

    if opcodes.is_empty() {
        return Err(Diagnostic::new(
            contract.span,
            "alkane contract must declare at least one `#[opcode(N)] pub fn`",
        ));
    }

    let mut checked = CheckedContract {
        contract,
        info: CheckedInfo::default(),
        storage_by_name,
        consts_by_name,
        fn_sigs,
    };

    let mut info = CheckedInfo::default();
    for func in &checked.contract.functions {
        if let Some(call) = crate::liquidity::check_call(&checked, func)? {
            if call.op.mutates() {
                info.uses_height = true;
                info.errors.insert("expired".into());
            }
            info.pools.insert(func, call)?;
        } else {
            if func.ret == Type::U128 || func.params.iter().any(|(_, ty, _)| *ty == Type::U128) {
                return Err(Diagnostic::new(
                    func.span,
                    "u128 words require a single liquidity pool operation",
                ));
            }
            check_function(&checked, func, &mut info)?;
        }
    }
    info.pools.validate(&checked.contract)?;
    check_pure_cycles(&checked)?;
    checked.info = info;

    Ok(checked)
}

fn check_function(
    ctx: &CheckedContract,
    func: &FnDef,
    info: &mut CheckedInfo,
) -> Result<(), Diagnostic> {
    let state = &mut FunctionContext {
        func,
        info,
        in_ensures: false,
    };
    let mut env: HashMap<String, Type> = HashMap::new();
    for name in ctx.consts_by_name.keys() {
        env.insert(name.clone(), Type::U64);
    }
    for (pname, pty, pspan) in &func.params {
        if env.insert(pname.clone(), *pty).is_some() {
            return Err(Diagnostic::new(
                *pspan,
                format!("duplicate parameter `{pname}`"),
            ));
        }
    }

    // Check requires/ensures clauses (allow scalar storage names in spec context + `result` in ensures).
    let fields = ctx.contract.storage.iter();
    let scalars = fields
        .filter(|field| field.ty == StorageType::U64)
        .map(|field| (field.name.clone(), Type::U64));
    let mut spec_env = env.clone();
    spec_env.extend(scalars.clone());
    if func.opcode.is_some() && !func.requires.is_empty() {
        state.info.errors.insert("precondition failed".to_string());
    }
    for req in &func.requires {
        let ty = check_expr(ctx, req, &spec_env, state, true)?;
        if ty != Type::Bool {
            return Err(Diagnostic::new(
                req.span(),
                "requires clause must evaluate to `bool`",
            ));
        }
    }
    let mut ensures_env = spec_env;
    if func.ret != Type::Void {
        ensures_env.insert("result".into(), func.ret);
    }
    state.in_ensures = true;
    let mut rules: Vec<_> = func.ensures.iter().map(|e| (e, &ensures_env)).collect();
    // Contract rules hold for every opcode, so they see only shared names.
    let contract_env = ctx
        .consts_by_name
        .keys()
        .map(|name| (name.clone(), Type::U64))
        .chain(scalars)
        .collect();
    if func.opcode.is_some() {
        rules.extend(ctx.contract.ensures.iter().map(|e| (e, &contract_env)));
    }
    for (rule, names) in rules {
        if check_expr(ctx, rule, names, state, true)? != Type::Bool {
            return Err(Diagnostic::new(
                rule.span(),
                "ensures clause must evaluate to `bool`",
            ));
        }
    }
    state.in_ensures = false;

    let is_pure = func.opcode.is_none();
    let body_ty = check_block(ctx, &func.body, &env, state, is_pure)?;
    if body_ty != func.ret {
        return Err(Diagnostic::new(
            func.body.span,
            format!(
                "function `{}` declares return type `{}` but body evaluates to `{}`",
                func.name,
                func.ret.rt_name(),
                body_ty.rt_name()
            ),
        ));
    }
    Ok(())
}

fn check_block(
    ctx: &CheckedContract,
    block: &Block,
    env: &HashMap<String, Type>,
    state: &mut FunctionContext<'_>,
    is_pure: bool,
) -> Result<Type, Diagnostic> {
    let mut local_env = env.clone();
    let mut returned = false;
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { name, value, span } => {
                let ty = check_expr(ctx, value, &local_env, state, is_pure)?;
                if ty == Type::Void || ty == Type::Bytes {
                    return Err(Diagnostic::new(
                        value.span(),
                        format!(
                            "cannot bind `{}` expression to local `{name}`",
                            ty.rt_name()
                        ),
                    ));
                }
                state.info.types.insert(span.offset, ty);
                local_env.insert(name.clone(), ty);
            }
            Stmt::Require {
                cond,
                span,
                message,
            } => {
                state.info.errors.insert(message.clone());
                if is_pure {
                    return Err(Diagnostic::new(
                        *span,
                        "`require!` is only allowed inside `#[opcode]` entry points",
                    ));
                }
                let ty = check_expr(ctx, cond, &local_env, state, false)?;
                if ty != Type::Bool {
                    return Err(Diagnostic::new(
                        cond.span(),
                        "`require!` condition must be `bool`",
                    ));
                }
            }
            Stmt::Prove { cond, .. } => {
                let ty = check_expr(ctx, cond, &local_env, state, true)?;
                if ty != Type::Bool {
                    return Err(Diagnostic::new(
                        cond.span(),
                        "`prove!` condition must be `bool`",
                    ));
                }
            }
            Stmt::StorageSet { field, value, span } => {
                if is_pure {
                    return Err(Diagnostic::new(
                        *span,
                        "`storage::set` is forbidden inside pure helper functions",
                    ));
                }
                let Some(sf) = ctx.storage_by_name.get(field) else {
                    return Err(Diagnostic::new(
                        *span,
                        format!("unknown storage field `{field}`"),
                    ));
                };
                if sf.ty != StorageType::U64 {
                    return Err(Diagnostic::new(
                        *span,
                        format!(
                            "`storage::set` only supports `u64` fields, not `{}`",
                            sf.ty.rt_name()
                        ),
                    ));
                }
                let vty = check_expr(ctx, value, &local_env, state, false)?;
                if vty != Type::U64 {
                    return Err(Diagnostic::new(
                        value.span(),
                        "storage::set value must be `u64`",
                    ));
                }
            }
            Stmt::TransferSelf { amount, span } => {
                if ctx
                    .contract
                    .storage
                    .iter()
                    .any(|field| field.ty == StorageType::LiquidityPool)
                {
                    return Err(Diagnostic::new(
                        *span,
                        "only liquidity operations can issue pool shares",
                    ));
                }
                if is_pure {
                    return Err(Diagnostic::new(
                        *span,
                        "`transfer_self` is forbidden inside pure helper functions",
                    ));
                }
                let aty = check_expr(ctx, amount, &local_env, state, false)?;
                if aty != Type::U64 {
                    return Err(Diagnostic::new(
                        amount.span(),
                        "`transfer_self` amount must be `u64`",
                    ));
                }
            }
            Stmt::Return { value, span } => {
                let actual = match value {
                    Some(expr) => check_expr(ctx, expr, &local_env, state, is_pure)?,
                    None => Type::Void,
                };
                if actual != state.func.ret {
                    return Err(Diagnostic::new(
                        *span,
                        format!(
                            "return type mismatch: expected `{}`, found `{}`",
                            state.func.ret.rt_name(),
                            actual.rt_name()
                        ),
                    ));
                }
                returned = true;
            }
            Stmt::Expr { expr, .. } => {
                let _ = check_expr(ctx, expr, &local_env, state, is_pure)?;
            }
        }
    }

    if let Some(tail) = &block.tail {
        check_expr(ctx, tail, &local_env, state, is_pure)
    } else if returned {
        Ok(state.func.ret)
    } else {
        Ok(Type::Void)
    }
}

fn check_expr(
    ctx: &CheckedContract,
    expr: &Expr,
    env: &HashMap<String, Type>,
    state: &mut FunctionContext<'_>,
    is_pure: bool,
) -> Result<Type, Diagnostic> {
    match expr {
        Expr::Int(_, _) => Ok(Type::U64),
        Expr::Bool(_, _) => Ok(Type::Bool),
        Expr::Ident(name, span) => env.get(name).copied().ok_or_else(|| {
            Diagnostic::new(*span, format!("undefined variable or constant `{name}`"))
        }),
        Expr::Unary {
            op: UnaryOp::Not,
            expr,
            span,
        } => {
            let ty = check_expr(ctx, expr, env, state, is_pure)?;
            if ty != Type::Bool {
                return Err(Diagnostic::new(*span, "`!` requires a `bool` operand"));
            }
            Ok(Type::Bool)
        }
        Expr::Binary { op, lhs, rhs, span } => {
            let lt = check_expr(ctx, lhs, env, state, is_pure)?;
            let rt = check_expr(ctx, rhs, env, state, is_pure)?;
            match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                    if lt != Type::U64 || rt != Type::U64 {
                        return Err(Diagnostic::new(
                            *span,
                            "arithmetic operators require `u64` operands",
                        ));
                    }
                    Ok(Type::U64)
                }
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                    if lt != Type::U64 || rt != Type::U64 {
                        return Err(Diagnostic::new(
                            *span,
                            "ordering comparisons require `u64` operands",
                        ));
                    }
                    Ok(Type::Bool)
                }
                BinOp::Eq | BinOp::Ne => {
                    if lt != rt || lt == Type::Void || lt == Type::Bytes {
                        return Err(Diagnostic::new(
                            *span,
                            "equality requires matching scalar operands",
                        ));
                    }
                    Ok(Type::Bool)
                }
                BinOp::And | BinOp::Or | BinOp::Implies => {
                    if lt != Type::Bool || rt != Type::Bool {
                        return Err(Diagnostic::new(
                            *span,
                            "boolean operators require `bool` operands",
                        ));
                    }
                    Ok(Type::Bool)
                }
            }
        }
        Expr::If {
            cond,
            then_branch,
            else_branch,
            span,
        } => {
            let ct = check_expr(ctx, cond, env, state, is_pure)?;
            if ct != Type::Bool {
                return Err(Diagnostic::new(
                    cond.span(),
                    "`if` condition must be `bool`",
                ));
            }
            let then_ty = check_block(ctx, then_branch, env, state, is_pure)?;
            let else_ty = match else_branch {
                Some(eb) => check_block(ctx, eb, env, state, is_pure)?,
                None => Type::Void,
            };
            // A direct return exits the function and contributes no value to
            // the enclosing expression. Only fall-through paths must agree.
            let exits =
                |block: &Block| block.stmts.iter().any(|s| matches!(s, Stmt::Return { .. }));
            let ty = if then_ty == else_ty || else_branch.as_ref().is_some_and(exits) {
                then_ty
            } else if exits(then_branch) {
                else_ty
            } else if else_branch.is_none() {
                return Err(Diagnostic::new(
                    *span,
                    "`if` without `else` must evaluate to `()`",
                ));
            } else {
                return Err(Diagnostic::new(
                    *span,
                    format!(
                        "`if` branches return different types: `{}` vs `{}`",
                        then_ty.rt_name(),
                        else_ty.rt_name()
                    ),
                ));
            };
            state.info.types.insert(span.offset, ty);
            Ok(ty)
        }
        Expr::Call { name, args, span } => {
            if name.starts_with("pool::") {
                return Err(Diagnostic::new(
                    *span,
                    "a liquidity operation must be the only expression in its opcode handler",
                ));
            }
            let Some((params, ret, target_is_pure)) = ctx.fn_sigs.get(name) else {
                return Err(Diagnostic::new(*span, format!("unknown function `{name}`")));
            };
            if !*target_is_pure {
                return Err(Diagnostic::new(
                    *span,
                    format!("cannot directly call opcode entry point `{name}`"),
                ));
            }
            if args.len() != params.len() {
                return Err(Diagnostic::new(
                    *span,
                    format!(
                        "`{name}` expects {} argument(s), got {}",
                        params.len(),
                        args.len()
                    ),
                ));
            }
            for (arg, expected) in args.iter().zip(params.iter()) {
                let got = check_expr(ctx, arg, env, state, is_pure)?;
                if got != *expected {
                    return Err(Diagnostic::new(
                        arg.span(),
                        format!(
                            "argument type mismatch in `{name}`: expected `{}`, got `{}`",
                            expected.rt_name(),
                            got.rt_name()
                        ),
                    ));
                }
            }
            Ok(*ret)
        }
        Expr::BlockHeight(span) => {
            state.info.uses_height |= !is_pure;
            if state.func.opcode.is_none() {
                return Err(Diagnostic::new(
                    *span,
                    "`block_height()` is only allowed in opcode handlers, not pure helpers",
                ));
            }
            Ok(Type::U64)
        }
        Expr::Old { span, .. } | Expr::TransferredSelf(span)
            if !state.in_ensures || state.func.opcode.is_none() =>
        {
            Err(Diagnostic::new(
                *span,
                "`old(...)` and `transferred_self()` are only allowed in `ensures` rules for opcodes",
            ))
        }
        Expr::TransferredSelf(_) => Ok(Type::U64),
        Expr::Old { field, span } => match ctx.storage_by_name.get(field).map(|f| f.ty) {
            Some(StorageType::U64) => Ok(Type::U64),
            Some(_) => Err(Diagnostic::new(
                *span,
                "`old(...)` only supports `u64` fields",
            )),
            None => Err(Diagnostic::new(
                *span,
                format!("unknown storage field `{field}`"),
            )),
        },
        Expr::StorageGet { field, span } => {
            if is_pure {
                return Err(Diagnostic::new(
                    *span,
                    "`storage::get` is forbidden inside pure helper functions",
                ));
            }
            let Some(sf) = ctx.storage_by_name.get(field) else {
                return Err(Diagnostic::new(
                    *span,
                    format!("unknown storage field `{field}`"),
                ));
            };
            if sf.ty != StorageType::U64 {
                return Err(Diagnostic::new(
                    *span,
                    "`storage::get` only supports `u64` fields",
                ));
            }
            Ok(Type::U64)
        }
        Expr::StorageIsEmpty { field, span } => {
            if is_pure {
                return Err(Diagnostic::new(
                    *span,
                    "`storage::is_empty` is forbidden inside pure helper functions",
                ));
            }
            if !ctx.storage_by_name.contains_key(field) {
                return Err(Diagnostic::new(
                    *span,
                    format!("unknown storage field `{field}`"),
                ));
            }
            Ok(Type::Bool)
        }
        Expr::PoolSeed {
            field,
            max_reserve,
            span,
        } => {
            require_pool_field(ctx, field, *span, is_pure)?;
            if check_expr(ctx, max_reserve, env, state, false)? != Type::U64 {
                return Err(Diagnostic::new(
                    max_reserve.span(),
                    "max_reserve must be `u64`",
                ));
            }
            Ok(Type::Void)
        }
        Expr::PoolReadState { field, span } => {
            require_pool_field(ctx, field, *span, is_pure)?;
            Ok(Type::Bytes)
        }
        Expr::PoolSwapWith {
            field,
            min_out,
            max_reserve,
            quote_fn,
            span,
        } => {
            require_pool_field(ctx, field, *span, is_pure)?;
            if check_expr(ctx, min_out, env, state, false)? != Type::U64 {
                return Err(Diagnostic::new(min_out.span(), "min_out must be `u64`"));
            }
            if check_expr(ctx, max_reserve, env, state, false)? != Type::U64 {
                return Err(Diagnostic::new(
                    max_reserve.span(),
                    "max_reserve must be `u64`",
                ));
            }
            require_quote_fn(ctx, quote_fn, *span)?;
            Ok(Type::U64)
        }
        Expr::PoolQuoteWith {
            field,
            dir,
            amount_in,
            max_reserve,
            quote_fn,
            span,
        } => {
            require_pool_field(ctx, field, *span, is_pure)?;
            if check_expr(ctx, dir, env, state, false)? != Type::U64 {
                return Err(Diagnostic::new(dir.span(), "direction must be `u64`"));
            }
            if check_expr(ctx, amount_in, env, state, false)? != Type::U64 {
                return Err(Diagnostic::new(amount_in.span(), "amount_in must be `u64`"));
            }
            if check_expr(ctx, max_reserve, env, state, false)? != Type::U64 {
                return Err(Diagnostic::new(
                    max_reserve.span(),
                    "max_reserve must be `u64`",
                ));
            }
            require_quote_fn(ctx, quote_fn, *span)?;
            Ok(Type::U64)
        }
    }
}

fn require_pool_field(
    ctx: &CheckedContract,
    field: &str,
    span: Span,
    is_pure: bool,
) -> Result<(), Diagnostic> {
    if is_pure {
        return Err(Diagnostic::new(
            span,
            "pool intrinsics are forbidden inside pure helper functions",
        ));
    }
    let Some(sf) = ctx.storage_by_name.get(field) else {
        return Err(Diagnostic::new(
            span,
            format!("unknown storage field `{field}`"),
        ));
    };
    if sf.ty != StorageType::PoolPair {
        return Err(Diagnostic::new(
            span,
            format!(
                "pool intrinsic requires `pool_pair` storage, `{field}` is `{}`",
                sf.ty.rt_name()
            ),
        ));
    }
    Ok(())
}

fn require_quote_fn(ctx: &CheckedContract, name: &str, span: Span) -> Result<(), Diagnostic> {
    let Some((params, ret, is_pure)) = ctx.fn_sigs.get(name) else {
        return Err(Diagnostic::new(
            span,
            format!("unknown quote function `{name}`"),
        ));
    };
    if !*is_pure || *params != vec![Type::U64, Type::U64, Type::U64] || *ret != Type::U64 {
        return Err(Diagnostic::new(
            span,
            format!("quote function `{name}` must be a pure `fn(u64, u64, u64) -> u64`"),
        ));
    }
    Ok(())
}

fn collect_calls_in_block(block: &Block, out: &mut Vec<(String, Span)>) {
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { value, .. }
            | Stmt::StorageSet { value, .. }
            | Stmt::Expr { expr: value, .. } => collect_calls_in_expr(value, out),
            Stmt::Require { cond, .. } | Stmt::Prove { cond, .. } => {
                collect_calls_in_expr(cond, out);
            }
            Stmt::TransferSelf { amount, .. } => collect_calls_in_expr(amount, out),
            Stmt::Return { value: Some(v), .. } => collect_calls_in_expr(v, out),
            Stmt::Return { value: None, .. } => {}
        }
    }
    if let Some(tail) = &block.tail {
        collect_calls_in_expr(tail, out);
    }
}

fn collect_calls_in_expr(expr: &Expr, out: &mut Vec<(String, Span)>) {
    match expr {
        Expr::Unary { expr, .. } => collect_calls_in_expr(expr, out),
        Expr::Binary { lhs, rhs, .. } => {
            collect_calls_in_expr(lhs, out);
            collect_calls_in_expr(rhs, out);
        }
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_calls_in_expr(cond, out);
            collect_calls_in_block(then_branch, out);
            if let Some(eb) = else_branch {
                collect_calls_in_block(eb, out);
            }
        }
        Expr::Call { name, args, span } => {
            out.push((name.clone(), *span));
            for a in args {
                collect_calls_in_expr(a, out);
            }
        }
        _ => {}
    }
}

fn check_pure_cycles(ctx: &CheckedContract) -> Result<(), Diagnostic> {
    let mut graph: HashMap<&str, Vec<(String, Span)>> = HashMap::new();
    for f in &ctx.contract.functions {
        if f.opcode.is_none() {
            let mut calls = Vec::new();
            for req in &f.requires {
                collect_calls_in_expr(req, &mut calls);
            }
            for ens in &f.ensures {
                collect_calls_in_expr(ens, &mut calls);
            }
            collect_calls_in_block(&f.body, &mut calls);
            graph.insert(f.name.as_str(), calls);
        }
    }

    // 0 = unvisited, 1 = active stack, 2 = done
    let mut state: HashMap<&str, u8> = HashMap::new();
    fn dfs<'a>(
        node: &'a str,
        graph: &'a HashMap<&'a str, Vec<(String, Span)>>,
        state: &mut HashMap<&'a str, u8>,
    ) -> Result<(), Diagnostic> {
        state.insert(node, 1);
        if let Some(edges) = graph.get(node) {
            for (callee, span) in edges {
                if let Some((&next, _)) = graph.get_key_value(callee.as_str()) {
                    match state.get(next).copied().unwrap_or(0) {
                        1 => {
                            return Err(Diagnostic::new(
                                *span,
                                format!(
                                    "recursive or cyclic pure helper call `{node}` -> `{next}` is forbidden"
                                ),
                            ));
                        }
                        0 => dfs(next, graph, state)?,
                        _ => {}
                    }
                }
            }
        }
        state.insert(node, 2);
        Ok(())
    }

    for &node in graph.keys() {
        if state.get(node).copied().unwrap_or(0) == 0 {
            dfs(node, &graph, &mut state)?;
        }
    }
    Ok(())
}
