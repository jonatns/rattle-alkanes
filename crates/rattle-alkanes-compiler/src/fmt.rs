//! Deterministic canonical formatter for Rattle Alkanes (`.rt`) contracts.

use std::fmt::Write as _;

use crate::ast::*;

pub fn format_contract(contract: &Contract) -> String {
    let mut out = String::new();
    if contract.total {
        let _ = writeln!(out, "#![total]\n");
    }
    let _ = writeln!(out, "alkane {} {{", contract.name);

    if !contract.storage.is_empty() {
        let _ = writeln!(out, "    storage {{");
        for field in &contract.storage {
            let _ = writeln!(
                out,
                "        {}: {} = {:?},",
                field.name,
                field.ty.rt_name(),
                field.key
            );
        }
        let _ = writeln!(out, "    }}");
    }

    if !contract.consts.is_empty() {
        if !contract.storage.is_empty() {
            out.push('\n');
        }
        for c in &contract.consts {
            let _ = writeln!(
                out,
                "    const {}: {} = {};",
                c.name,
                c.ty.rt_name(),
                c.value
            );
        }
    }

    if !contract.ensures.is_empty() {
        out.push('\n');
        for rule in &contract.ensures {
            let _ = writeln!(out, "    ensures {{ {} }}", fmt_expr(rule));
        }
    }

    for func in &contract.functions {
        out.push('\n');
        format_fn(&mut out, func);
    }

    let _ = writeln!(out, "}}");
    out
}

fn format_fn(out: &mut String, f: &FnDef) {
    if let Some(op) = f.opcode {
        let _ = writeln!(out, "    #[opcode({op})]");
    }
    if let Some(inc) = f.incoming {
        let _ = writeln!(out, "    #[incoming({inc})]");
    }
    let vis = if f.is_pub { "pub " } else { "" };
    let params: Vec<String> = f
        .params
        .iter()
        .map(|(n, t, _)| format!("{n}: {}", t.rt_name()))
        .collect();
    let ret = if f.ret == Type::Void {
        String::new()
    } else {
        format!(" -> {}", f.ret.rt_name())
    };
    let _ = write!(out, "    {vis}fn {}({}){ret}", f.name, params.join(", "));
    if f.requires.is_empty() && f.ensures.is_empty() {
        out.push(' ');
    } else {
        out.push('\n');
        for req in &f.requires {
            let _ = writeln!(out, "        requires {{ {} }}", fmt_expr(req));
        }
        for ens in &f.ensures {
            let _ = writeln!(out, "        ensures {{ {} }}", fmt_expr(ens));
        }
        out.push_str("    ");
    }
    format_block(out, &f.body, 1);
    out.push('\n');
}

fn format_block(out: &mut String, block: &Block, indent: usize) {
    let pad = "    ".repeat(indent + 1);
    let close_pad = "    ".repeat(indent);
    out.push_str("{\n");
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { name, value, .. } => {
                let _ = writeln!(out, "{pad}let {name} = {};", fmt_expr(value));
            }
            Stmt::Require { cond, message, .. } => {
                let _ = writeln!(out, "{pad}require!({}, {:?});", fmt_expr(cond), message);
            }
            Stmt::Prove { cond, .. } => {
                let _ = writeln!(out, "{pad}prove! {{ {} }};", fmt_expr(cond));
            }
            Stmt::StorageSet { field, value, .. } => {
                let _ = writeln!(out, "{pad}storage::set({field}, {});", fmt_expr(value));
            }
            Stmt::TransferSelf { amount, .. } => {
                let _ = writeln!(out, "{pad}transfer_self({});", fmt_expr(amount));
            }
            Stmt::Return { value, .. } => match value {
                Some(v) => {
                    let _ = writeln!(out, "{pad}return {};", fmt_expr(v));
                }
                None => {
                    let _ = writeln!(out, "{pad}return;");
                }
            },
            Stmt::Expr { expr, .. } => {
                let _ = writeln!(out, "{pad}{};", fmt_expr(expr));
            }
        }
    }
    if let Some(tail) = &block.tail {
        let _ = writeln!(out, "{pad}{}", fmt_expr(tail));
    }
    let _ = write!(out, "{close_pad}}}");
}

fn fmt_expr(expr: &Expr) -> String {
    match expr {
        Expr::Int(v, _) => v.to_string(),
        Expr::Bool(b, _) => b.to_string(),
        Expr::Ident(s, _) => s.clone(),
        Expr::Unary {
            op: UnaryOp::Not,
            expr,
            ..
        } => format!("!{}", fmt_atom(expr)),
        Expr::Binary { op, lhs, rhs, .. } => {
            let op_s = match op {
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                BinOp::Rem => "%",
                BinOp::Eq => "==",
                BinOp::Ne => "!=",
                BinOp::Lt => "<",
                BinOp::Le => "<=",
                BinOp::Gt => ">",
                BinOp::Ge => ">=",
                BinOp::And => "&&",
                BinOp::Or => "||",
                BinOp::Implies => "=>",
            };
            format!(
                "{} {op_s} {}",
                fmt_child(lhs, *op, false),
                fmt_child(rhs, *op, true)
            )
        }
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            let mut s = format!("if {} ", fmt_expr(cond));
            let t = fmt_inline_block(then_branch);
            s.push_str(&t);
            if let Some(eb) = else_branch {
                s.push_str(" else ");
                if eb.stmts.is_empty()
                    && let Some(nested @ Expr::If { .. }) = eb.tail.as_deref()
                {
                    s.push_str(&fmt_expr(nested));
                } else {
                    s.push_str(&fmt_inline_block(eb));
                }
            }
            s
        }
        Expr::Call { name, args, .. } => {
            let rendered: Vec<String> = args.iter().map(fmt_expr).collect();
            format!("{name}({})", rendered.join(", "))
        }
        Expr::BlockHeight(_) => "block_height()".into(),
        Expr::Old { field, .. } => format!("old({field})"),
        Expr::TransferredSelf(_) => "transferred_self()".into(),
        Expr::StorageGet { field, .. } => format!("storage::get({field})"),
        Expr::StorageIsEmpty { field, .. } => format!("storage::is_empty({field})"),
        Expr::PoolSeed {
            field, max_reserve, ..
        } => format!("pool::seed({field}, {})", fmt_expr(max_reserve)),
        Expr::PoolReadState { field, .. } => format!("pool::read_state({field})"),
        Expr::PoolSwapWith {
            field,
            min_out,
            max_reserve,
            quote_fn,
            ..
        } => format!(
            "pool::swap_with({field}, {}, {}, {quote_fn})",
            fmt_expr(min_out),
            fmt_expr(max_reserve)
        ),
        Expr::PoolQuoteWith {
            field,
            dir,
            amount_in,
            max_reserve,
            quote_fn,
            ..
        } => format!(
            "pool::quote_with({field}, {}, {}, {}, {quote_fn})",
            fmt_expr(dir),
            fmt_expr(amount_in),
            fmt_expr(max_reserve)
        ),
    }
}

fn fmt_inline_block(block: &Block) -> String {
    if block.stmts.is_empty() {
        if let Some(tail) = &block.tail {
            return format!("{{ {} }}", fmt_expr(tail));
        }
        return "{}".to_string();
    }
    let mut s = String::new();
    format_block(&mut s, block, 2);
    s
}

fn fmt_atom(expr: &Expr) -> String {
    match expr {
        Expr::Binary { .. } | Expr::If { .. } => format!("({})", fmt_expr(expr)),
        _ => fmt_expr(expr),
    }
}

fn prec(op: BinOp) -> u8 {
    match op {
        BinOp::Implies => 1,
        BinOp::Or => 2,
        BinOp::And => 3,
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 4,
        BinOp::Add | BinOp::Sub => 5,
        BinOp::Mul | BinOp::Div | BinOp::Rem => 6,
    }
}

fn fmt_child(expr: &Expr, parent: BinOp, is_rhs: bool) -> String {
    if let Expr::Binary { op, .. } = expr {
        let p = prec(parent);
        let c = prec(*op);
        if c < p || (is_rhs && c == p) {
            return format!("({})", fmt_expr(expr));
        }
    }
    fmt_expr(expr)
}
