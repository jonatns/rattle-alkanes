//! Static type checker, storage validator, and purity checker for Rattle Alkanes.

use std::collections::{HashMap, HashSet};

use crate::ast::*;

#[derive(Debug, Clone)]
pub struct CheckedContract {
    pub contract: Contract,
    pub storage_by_name: HashMap<String, StorageField>,
    pub consts_by_name: HashMap<String, u64>,
    pub fn_sigs: HashMap<String, (Vec<Type>, Type, bool)>, // (params, ret, is_pure_helper)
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
            for (pname, pty, pspan) in &func.params {
                if *pty != Type::U64 {
                    return Err(Diagnostic::new(
                        *pspan,
                        format!(
                            "opcode parameter `{pname}` must have type `u64`, found `{}`",
                            pty.rt_name()
                        ),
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
        if is_pure && func.ret != Type::U64 && func.ret != Type::Bool {
            return Err(Diagnostic::new(
                func.span,
                format!(
                    "pure helper `{}` must return `u64` or `bool`, found `{}`",
                    func.name,
                    func.ret.rt_name()
                ),
            ));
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

    let checked = CheckedContract {
        contract,
        storage_by_name,
        consts_by_name,
        fn_sigs,
    };

    for func in &checked.contract.functions {
        check_function(&checked, func)?;
    }

    Ok(checked)
}

fn check_function(ctx: &CheckedContract, func: &FnDef) -> Result<(), Diagnostic> {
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
    let mut spec_env = env.clone();
    for field in &ctx.contract.storage {
        if field.ty == StorageType::U64 {
            spec_env.insert(field.name.clone(), Type::U64);
        }
    }
    for req in &func.requires {
        let ty = check_expr(ctx, req, &spec_env, Type::Bool, true)?;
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
    for ens in &func.ensures {
        let ty = check_expr(ctx, ens, &ensures_env, Type::Bool, true)?;
        if ty != Type::Bool {
            return Err(Diagnostic::new(
                ens.span(),
                "ensures clause must evaluate to `bool`",
            ));
        }
    }

    let is_pure = func.opcode.is_none();
    let body_ty = check_block(ctx, &func.body, &mut env, func.ret, is_pure)?;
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
    env: &mut HashMap<String, Type>,
    fn_ret: Type,
    is_pure: bool,
) -> Result<Type, Diagnostic> {
    let mut local_env = env.clone();
    let mut returned = false;
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { name, value, .. } => {
                let ty = check_expr(ctx, value, &local_env, fn_ret, is_pure)?;
                if ty == Type::Void || ty == Type::Bytes {
                    return Err(Diagnostic::new(
                        value.span(),
                        format!(
                            "cannot bind `{}` expression to local `{name}`",
                            ty.rt_name()
                        ),
                    ));
                }
                local_env.insert(name.clone(), ty);
            }
            Stmt::Require { cond, span, .. } => {
                if is_pure {
                    return Err(Diagnostic::new(
                        *span,
                        "`require!` is only allowed inside `#[opcode]` entry points",
                    ));
                }
                let ty = check_expr(ctx, cond, &local_env, fn_ret, false)?;
                if ty != Type::Bool {
                    return Err(Diagnostic::new(
                        cond.span(),
                        "`require!` condition must be `bool`",
                    ));
                }
            }
            Stmt::Prove { cond, .. } => {
                let ty = check_expr(ctx, cond, &local_env, fn_ret, true)?;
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
                let vty = check_expr(ctx, value, &local_env, fn_ret, false)?;
                if vty != Type::U64 {
                    return Err(Diagnostic::new(
                        value.span(),
                        "storage::set value must be `u64`",
                    ));
                }
            }
            Stmt::TransferSelf { amount, span } => {
                if is_pure {
                    return Err(Diagnostic::new(
                        *span,
                        "`transfer_self` is forbidden inside pure helper functions",
                    ));
                }
                let aty = check_expr(ctx, amount, &local_env, fn_ret, false)?;
                if aty != Type::U64 {
                    return Err(Diagnostic::new(
                        amount.span(),
                        "`transfer_self` amount must be `u64`",
                    ));
                }
            }
            Stmt::Return { value, span } => {
                let actual = match value {
                    Some(expr) => check_expr(ctx, expr, &local_env, fn_ret, is_pure)?,
                    None => Type::Void,
                };
                if actual != fn_ret {
                    return Err(Diagnostic::new(
                        *span,
                        format!(
                            "return type mismatch: expected `{}`, found `{}`",
                            fn_ret.rt_name(),
                            actual.rt_name()
                        ),
                    ));
                }
                returned = true;
            }
            Stmt::Expr { expr, .. } => {
                let _ = check_expr(ctx, expr, &local_env, fn_ret, is_pure)?;
            }
        }
    }

    if let Some(tail) = &block.tail {
        check_expr(ctx, tail, &local_env, fn_ret, is_pure)
    } else if returned {
        Ok(fn_ret)
    } else {
        Ok(Type::Void)
    }
}

fn check_expr(
    ctx: &CheckedContract,
    expr: &Expr,
    env: &HashMap<String, Type>,
    fn_ret: Type,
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
            let ty = check_expr(ctx, expr, env, fn_ret, is_pure)?;
            if ty != Type::Bool {
                return Err(Diagnostic::new(*span, "`!` requires a `bool` operand"));
            }
            Ok(Type::Bool)
        }
        Expr::Binary { op, lhs, rhs, span } => {
            let lt = check_expr(ctx, lhs, env, fn_ret, is_pure)?;
            let rt = check_expr(ctx, rhs, env, fn_ret, is_pure)?;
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
            let ct = check_expr(ctx, cond, env, fn_ret, is_pure)?;
            if ct != Type::Bool {
                return Err(Diagnostic::new(
                    cond.span(),
                    "`if` condition must be `bool`",
                ));
            }
            let mut env_copy = env.clone();
            let then_ty = check_block(ctx, then_branch, &mut env_copy, fn_ret, is_pure)?;
            match else_branch {
                Some(eb) => {
                    let mut env_copy2 = env.clone();
                    let else_ty = check_block(ctx, eb, &mut env_copy2, fn_ret, is_pure)?;
                    if then_ty != else_ty {
                        return Err(Diagnostic::new(
                            *span,
                            format!(
                                "`if` branches return different types: `{}` vs `{}`",
                                then_ty.rt_name(),
                                else_ty.rt_name()
                            ),
                        ));
                    }
                    Ok(then_ty)
                }
                None => {
                    if then_ty != Type::Void {
                        return Err(Diagnostic::new(
                            *span,
                            "`if` without `else` must evaluate to `()`",
                        ));
                    }
                    Ok(Type::Void)
                }
            }
        }
        Expr::Call { name, args, span } => {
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
                let got = check_expr(ctx, arg, env, fn_ret, is_pure)?;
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
            if check_expr(ctx, max_reserve, env, fn_ret, false)? != Type::U64 {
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
            if check_expr(ctx, min_out, env, fn_ret, false)? != Type::U64 {
                return Err(Diagnostic::new(min_out.span(), "min_out must be `u64`"));
            }
            if check_expr(ctx, max_reserve, env, fn_ret, false)? != Type::U64 {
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
            if check_expr(ctx, dir, env, fn_ret, false)? != Type::U64 {
                return Err(Diagnostic::new(dir.span(), "direction must be `u64`"));
            }
            if check_expr(ctx, amount_in, env, fn_ret, false)? != Type::U64 {
                return Err(Diagnostic::new(amount_in.span(), "amount_in must be `u64`"));
            }
            if check_expr(ctx, max_reserve, env, fn_ret, false)? != Type::U64 {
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
