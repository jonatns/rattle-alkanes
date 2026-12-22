//! Recursive-descent parser for Rattle Alkanes (`.rt`).

use crate::ast::*;
use crate::lexer::{Token, TokenKind, tokenize};

const MAX_EXPR_DEPTH: usize = 32;

pub fn parse(src: &str) -> Result<Contract, Diagnostic> {
    let tokens = tokenize(src)?;
    let mut p = Parser {
        tokens,
        pos: 0,
        depth: 0,
    };
    p.parse_contract()
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or_else(|| {
            self.tokens
                .last()
                .expect("token stream always ends with Eof")
        })
    }

    fn peek_next(&self) -> Option<&Token> {
        self.tokens.get(self.pos + 1)
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if &self.peek().kind == kind {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &TokenKind, label: &str) -> Result<Token, Diagnostic> {
        if &self.peek().kind == expected {
            Ok(self.advance())
        } else {
            let tok = self.peek();
            Err(Diagnostic::new(
                tok.span,
                format!("expected {label}, found `{:?}`", tok.kind),
            ))
        }
    }

    fn expect_ident(&mut self, label: &str) -> Result<(String, Span), Diagnostic> {
        let tok = self.advance();
        match tok.kind {
            TokenKind::Ident(s) => Ok((s, tok.span)),
            other => Err(Diagnostic::new(
                tok.span,
                format!("expected {label}, found `{other:?}`"),
            )),
        }
    }

    fn expect_int(&mut self, label: &str) -> Result<(u64, Span), Diagnostic> {
        let tok = self.advance();
        match tok.kind {
            TokenKind::Int(v) => Ok((v, tok.span)),
            other => Err(Diagnostic::new(
                tok.span,
                format!("expected {label}, found `{other:?}`"),
            )),
        }
    }

    fn expect_str(&mut self, label: &str) -> Result<(String, Span), Diagnostic> {
        let tok = self.advance();
        match tok.kind {
            TokenKind::Str(s) => Ok((s, tok.span)),
            other => Err(Diagnostic::new(
                tok.span,
                format!("expected {label}, found `{other:?}`"),
            )),
        }
    }

    fn parse_contract(&mut self) -> Result<Contract, Diagnostic> {
        let mut total = false;
        // Optional inner attribute `#![total]`
        while self.peek().kind == TokenKind::Hash
            && matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::Bang))
        {
            self.advance(); // #
            self.advance(); // !
            self.expect(&TokenKind::LBracket, "`[`")?;
            let (attr, span) = self.expect_ident("attribute name")?;
            if attr != "total" {
                return Err(
                    Diagnostic::new(span, format!("unknown crate attribute `#![{attr}]`"))
                        .with_suggestion("supported crate attribute is `#![total]`"),
                );
            }
            total = true;
            self.expect(&TokenKind::RBracket, "`]`")?;
        }

        let start = self.expect(&TokenKind::Alkane, "`alkane`")?.span;
        let (name, _) = self.expect_ident("contract name")?;
        self.expect(&TokenKind::LBrace, "`{`")?;

        let mut storage = Vec::new();
        let mut consts = Vec::new();
        let mut ensures = Vec::new();
        let mut functions = Vec::new();

        while self.peek().kind != TokenKind::RBrace && self.peek().kind != TokenKind::Eof {
            match self.peek().kind {
                TokenKind::Storage => {
                    storage.extend(self.parse_storage_block()?);
                }
                TokenKind::Const => {
                    consts.push(self.parse_const_def()?);
                }
                TokenKind::Ensures => ensures.push(self.parse_ensures()?),
                TokenKind::Hash | TokenKind::Pub | TokenKind::Fn => {
                    functions.push(self.parse_fn_def()?);
                }
                _ => {
                    let tok = self.peek();
                    return Err(Diagnostic::new(
                        tok.span,
                        format!("unexpected token `{:?}` inside alkane `{name}`", tok.kind),
                    )
                    .with_suggestion(
                        "expected `storage { ... }`, `const ...`, `ensures { ... }`, or a function definition",
                    ));
                }
            }
        }

        self.expect(&TokenKind::RBrace, "`}`")?;
        self.expect(&TokenKind::Eof, "end of file")?;

        Ok(Contract {
            total,
            name,
            storage,
            consts,
            ensures,
            functions,
            span: start,
        })
    }

    fn parse_storage_block(&mut self) -> Result<Vec<StorageField>, Diagnostic> {
        self.expect(&TokenKind::Storage, "`storage`")?;
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut fields = Vec::new();
        while self.peek().kind != TokenKind::RBrace && self.peek().kind != TokenKind::Eof {
            let (name, span) = self.expect_ident("storage field name")?;
            self.expect(&TokenKind::Colon, "`:`")?;
            let (ty_name, ty_span) =
                self.expect_ident("storage type (`u64`, `pool_pair` or `liquidity_pool`)")?;
            let ty = match ty_name.as_str() {
                "u64" => StorageType::U64,
                "pool_pair" => StorageType::PoolPair,
                "liquidity_pool" => StorageType::LiquidityPool,
                _ => {
                    return Err(Diagnostic::new(
                        ty_span,
                        format!("unsupported storage type `{ty_name}`"),
                    )
                    .with_suggestion("use `u64`, `pool_pair` or `liquidity_pool`"));
                }
            };
            self.expect(&TokenKind::Eq, "`=`")?;
            let (key, key_span) = self.expect_str("storage key string (e.g. \"/count\")")?;
            if key.is_empty() || key.len() > 64 {
                return Err(Diagnostic::new(
                    key_span,
                    "storage key must be 1..=64 bytes",
                ));
            }
            fields.push(StorageField {
                name,
                ty,
                key,
                span,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace, "`}`")?;
        Ok(fields)
    }

    fn parse_const_def(&mut self) -> Result<ConstDef, Diagnostic> {
        let span = self.expect(&TokenKind::Const, "`const`")?.span;
        let (name, _) = self.expect_ident("constant name")?;
        self.expect(&TokenKind::Colon, "`:`")?;
        let ty = self.parse_type()?;
        if ty != Type::U64 {
            return Err(Diagnostic::new(span, "only `u64` constants are supported"));
        }
        self.expect(&TokenKind::Eq, "`=`")?;
        let (value, _) = self.expect_int("u64 constant value")?;
        self.expect(&TokenKind::Semi, "`;`")?;
        Ok(ConstDef {
            name,
            ty,
            value,
            span,
        })
    }

    fn parse_fn_def(&mut self) -> Result<FnDef, Diagnostic> {
        let mut opcode = None;
        let mut incoming = None;
        let start_span = self.peek().span;

        while self.eat(&TokenKind::Hash) {
            self.expect(&TokenKind::LBracket, "`[`")?;
            let (attr, attr_span) = self.expect_ident("attribute (`opcode` or `incoming`)")?;
            self.expect(&TokenKind::LParen, "`(`")?;
            let (val, val_span) = self.expect_int("non-negative integer")?;
            let val_u32 = u32::try_from(val)
                .map_err(|_| Diagnostic::new(val_span, "attribute integer exceeds u32"))?;
            self.expect(&TokenKind::RParen, "`)`")?;
            self.expect(&TokenKind::RBracket, "`]`")?;
            match attr.as_str() {
                "opcode" => {
                    if opcode.replace(val_u32).is_some() {
                        return Err(Diagnostic::new(
                            attr_span,
                            "duplicate `#[opcode]` attribute",
                        ));
                    }
                }
                "incoming" => {
                    if incoming.replace(val_u32).is_some() {
                        return Err(Diagnostic::new(
                            attr_span,
                            "duplicate `#[incoming]` attribute",
                        ));
                    }
                }
                _ => {
                    return Err(Diagnostic::new(
                        attr_span,
                        format!("unknown attribute `#[{attr}]`"),
                    )
                    .with_suggestion(
                        "supported attributes are `#[opcode(N)]` and `#[incoming(N)]`",
                    ));
                }
            }
        }

        let is_pub = self.eat(&TokenKind::Pub);
        let fn_span = self.expect(&TokenKind::Fn, "`fn`")?.span;
        let (name, _) = self.expect_ident("function name")?;
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();
        while self.peek().kind != TokenKind::RParen && self.peek().kind != TokenKind::Eof {
            let (pname, pspan) = self.expect_ident("parameter name")?;
            self.expect(&TokenKind::Colon, "`:`")?;
            let pty = self.parse_type()?;
            params.push((pname, pty, pspan));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "`)`")?;

        let ret = if self.eat(&TokenKind::Arrow) {
            self.parse_type()?
        } else {
            Type::Void
        };

        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        loop {
            if self.eat(&TokenKind::Requires) {
                self.expect(&TokenKind::LBrace, "`{`")?;
                requires.push(self.parse_expr()?);
                self.expect(&TokenKind::RBrace, "`}`")?;
            } else if self.peek().kind == TokenKind::Ensures {
                ensures.push(self.parse_ensures()?);
            } else {
                break;
            }
        }

        let body = self.parse_block()?;
        Ok(FnDef {
            name,
            is_pub,
            opcode,
            incoming,
            params,
            ret,
            requires,
            ensures,
            body,
            span: if start_span.offset < fn_span.offset {
                start_span
            } else {
                fn_span
            },
        })
    }

    fn parse_ensures(&mut self) -> Result<Expr, Diagnostic> {
        self.expect(&TokenKind::Ensures, "`ensures`")?;
        self.expect(&TokenKind::LBrace, "`{`")?;
        let rule = self.parse_expr()?;
        self.expect(&TokenKind::RBrace, "`}`")?;
        Ok(rule)
    }

    fn parse_type(&mut self) -> Result<Type, Diagnostic> {
        if self.eat(&TokenKind::LParen) {
            self.expect(&TokenKind::RParen, "`)`")?;
            return Ok(Type::Void);
        }
        let (name, span) = self.expect_ident("type (`u64`, `u128`, `bool`, `bytes`)")?;
        match name.as_str() {
            "u64" => Ok(Type::U64),
            "u128" => Ok(Type::U128),
            "bool" => Ok(Type::Bool),
            "bytes" => Ok(Type::Bytes),
            _ => Err(Diagnostic::new(span, format!("unknown type `{name}`"))
                .with_suggestion("supported types are `u64`, `u128`, `bool`, `bytes`, or `()`")),
        }
    }

    fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        let span = self.expect(&TokenKind::LBrace, "`{`")?.span;
        let mut stmts = Vec::new();
        let mut tail = None;

        while self.peek().kind != TokenKind::RBrace && self.peek().kind != TokenKind::Eof {
            // `let name = expr;`
            if self.eat(&TokenKind::Let) {
                let (name, lspan) = self.expect_ident("local variable name")?;
                self.expect(&TokenKind::Eq, "`=`")?;
                let value = self.parse_expr()?;
                self.expect(&TokenKind::Semi, "`;`")?;
                stmts.push(Stmt::Let {
                    name,
                    value,
                    span: lspan,
                });
                continue;
            }

            // `return [expr];`
            if self.eat(&TokenKind::Return) {
                let rspan = self.peek().span;
                let value = if self.peek().kind == TokenKind::Semi {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.expect(&TokenKind::Semi, "`;`")?;
                stmts.push(Stmt::Return { value, span: rspan });
                continue;
            }

            // `require!(cond, "message");`
            if matches!(&self.peek().kind, TokenKind::Ident(s) if s == "require")
                && matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::Bang))
            {
                let rspan = self.advance().span;
                self.advance(); // !
                self.expect(&TokenKind::LParen, "`(`")?;
                let cond = self.parse_expr()?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let (message, _) = self.expect_str("revert message string")?;
                self.expect(&TokenKind::RParen, "`)`")?;
                self.expect(&TokenKind::Semi, "`;`")?;
                stmts.push(Stmt::Require {
                    cond,
                    message,
                    span: rspan,
                });
                continue;
            }

            // `prove! { cond };`
            if matches!(&self.peek().kind, TokenKind::Ident(s) if s == "prove")
                && matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::Bang))
            {
                let pspan = self.advance().span;
                self.advance(); // !
                self.expect(&TokenKind::LBrace, "`{`")?;
                let cond = self.parse_expr()?;
                self.expect(&TokenKind::RBrace, "`}`")?;
                self.eat(&TokenKind::Semi);
                stmts.push(Stmt::Prove { cond, span: pspan });
                continue;
            }

            // `storage::set(field, expr);`
            if self.peek().kind == TokenKind::Storage
                && matches!(
                    self.peek_next().map(|t| &t.kind),
                    Some(TokenKind::ColonColon)
                )
                && matches!(
                    self.tokens.get(self.pos + 2).map(|t| &t.kind),
                    Some(TokenKind::Ident(s)) if s == "set"
                )
            {
                let sspan = self.advance().span; // storage
                self.advance(); // ::
                self.advance(); // set
                self.expect(&TokenKind::LParen, "`(`")?;
                let (field, _) = self.expect_ident("storage field name")?;
                self.expect(&TokenKind::Comma, "`,`")?;
                let value = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "`)`")?;
                self.expect(&TokenKind::Semi, "`;`")?;
                stmts.push(Stmt::StorageSet {
                    field,
                    value,
                    span: sspan,
                });
                continue;
            }

            // `transfer_self(expr);`
            if matches!(&self.peek().kind, TokenKind::Ident(s) if s == "transfer_self")
                && matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::LParen))
            {
                let tspan = self.advance().span;
                self.advance(); // (
                let amount = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "`)`")?;
                self.expect(&TokenKind::Semi, "`;`")?;
                stmts.push(Stmt::TransferSelf {
                    amount,
                    span: tspan,
                });
                continue;
            }

            // Expression statement or tail expression
            let expr = self.parse_expr()?;
            if self.eat(&TokenKind::Semi) {
                let espan = expr.span();
                stmts.push(Stmt::Expr { expr, span: espan });
            } else if self.peek().kind == TokenKind::RBrace {
                tail = Some(Box::new(expr));
                break;
            } else if matches!(expr, Expr::If { .. }) {
                // A conditional statement can be followed by another statement.
                stmts.push(Stmt::Expr {
                    span: expr.span(),
                    expr,
                });
            } else {
                let tok = self.peek();
                return Err(Diagnostic::new(
                    tok.span,
                    format!(
                        "expected `;` or `}}` after expression, found `{:?}`",
                        tok.kind
                    ),
                ));
            }
        }

        self.expect(&TokenKind::RBrace, "`}`")?;
        Ok(Block { stmts, tail, span })
    }

    fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        if self.depth >= MAX_EXPR_DEPTH {
            return Err(Diagnostic::new(
                self.peek().span,
                format!("expression nesting exceeds maximum depth of {MAX_EXPR_DEPTH}"),
            ));
        }
        self.depth += 1;
        let res = self.parse_implies();
        self.depth -= 1;
        res
    }

    fn parse_implies(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_or()?;
        while self.eat(&TokenKind::FatArrow) {
            let rhs = self.parse_or()?;
            let span = lhs.span();
            lhs = Expr::Binary {
                op: BinOp::Implies,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_and()?;
        while self.eat(&TokenKind::OrOr) {
            let rhs = self.parse_and()?;
            let span = lhs.span();
            lhs = Expr::Binary {
                op: BinOp::Or,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_cmp()?;
        while self.eat(&TokenKind::AndAnd) {
            let rhs = self.parse_cmp()?;
            let span = lhs.span();
            lhs = Expr::Binary {
                op: BinOp::And,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_cmp(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::Ne => BinOp::Ne,
                TokenKind::Lt => BinOp::Lt,
                TokenKind::Le => BinOp::Le,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::Ge => BinOp::Ge,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_add()?;
            let span = lhs.span();
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_mul()?;
            let span = lhs.span();
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Rem,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_unary()?;
            let span = lhs.span();
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, Diagnostic> {
        if self.peek().kind == TokenKind::Bang {
            if self.depth >= MAX_EXPR_DEPTH {
                return Err(Diagnostic::new(
                    self.peek().span,
                    format!("expression nesting exceeds maximum depth of {MAX_EXPR_DEPTH}"),
                ));
            }
            let span = self.advance().span;
            self.depth += 1;
            let expr = self.parse_unary();
            self.depth -= 1;
            return Ok(Expr::Unary {
                op: UnaryOp::Not,
                expr: Box::new(expr?),
                span,
            });
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Int(v) => {
                self.advance();
                Ok(Expr::Int(v, tok.span))
            }
            TokenKind::True => {
                self.advance();
                Ok(Expr::Bool(true, tok.span))
            }
            TokenKind::False => {
                self.advance();
                Ok(Expr::Bool(false, tok.span))
            }
            TokenKind::LParen => {
                self.advance();
                let expr = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "`)`")?;
                Ok(expr)
            }
            TokenKind::If => {
                self.advance();
                let cond = self.parse_expr()?;
                let then_branch = self.parse_block()?;
                // Lower an else-if to a single-expression block so every pass
                // shares the normal branch scoping and path conditions.
                let else_branch = if !self.eat(&TokenKind::Else) {
                    None
                } else if self.peek().kind == TokenKind::If {
                    Some(Block {
                        span: self.peek().span,
                        stmts: Vec::new(),
                        tail: Some(Box::new(self.parse_primary()?)),
                    })
                } else {
                    Some(self.parse_block()?)
                };
                Ok(Expr::If {
                    cond: Box::new(cond),
                    then_branch,
                    else_branch,
                    span: tok.span,
                })
            }
            TokenKind::Storage => {
                self.advance();
                self.expect(&TokenKind::ColonColon, "`::`")?;
                let (method, mspan) = self.expect_ident("storage method (`get` or `is_empty`)")?;
                self.expect(&TokenKind::LParen, "`(`")?;
                let (field, _) = self.expect_ident("storage field name")?;
                self.expect(&TokenKind::RParen, "`)`")?;
                match method.as_str() {
                    "get" => Ok(Expr::StorageGet {
                        field,
                        span: tok.span,
                    }),
                    "is_empty" => Ok(Expr::StorageIsEmpty {
                        field,
                        span: tok.span,
                    }),
                    _ => Err(Diagnostic::new(
                        mspan,
                        format!("unknown storage method `storage::{method}`"),
                    )
                    .with_suggestion("use `storage::get`, `storage::set`, or `storage::is_empty`")),
                }
            }
            TokenKind::Ident(ref s)
                if s == "pool"
                    && matches!(
                        self.peek_next().map(|t| &t.kind),
                        Some(TokenKind::ColonColon)
                    ) =>
            {
                self.advance(); // pool
                self.advance(); // ::
                let (method, mspan) = self.expect_ident("pool intrinsic")?;
                self.expect(&TokenKind::LParen, "`(`")?;
                let (field, field_span) = self.expect_ident("pool storage field name")?;
                let expr = match method.as_str() {
                    "initialize" | "swap" | "quote" | "state" | "add_liquidity"
                    | "remove_liquidity" => {
                        let mut args = vec![Expr::Ident(field, field_span)];
                        while self.eat(&TokenKind::Comma) {
                            args.push(self.parse_expr()?);
                        }
                        Expr::Call {
                            name: format!("pool::{method}"),
                            args,
                            span: tok.span,
                        }
                    }
                    "seed" => {
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let max_reserve = self.parse_expr()?;
                        Expr::PoolSeed {
                            field,
                            max_reserve: Box::new(max_reserve),
                            span: tok.span,
                        }
                    }
                    "read_state" => Expr::PoolReadState {
                        field,
                        span: tok.span,
                    },
                    "swap_with" => {
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let min_out = self.parse_expr()?;
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let max_reserve = self.parse_expr()?;
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let (quote_fn, _) = self.expect_ident("quote function name")?;
                        Expr::PoolSwapWith {
                            field,
                            min_out: Box::new(min_out),
                            max_reserve: Box::new(max_reserve),
                            quote_fn,
                            span: tok.span,
                        }
                    }
                    "quote_with" => {
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let dir = self.parse_expr()?;
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let amount_in = self.parse_expr()?;
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let max_reserve = self.parse_expr()?;
                        self.expect(&TokenKind::Comma, "`,`")?;
                        let (quote_fn, _) = self.expect_ident("quote function name")?;
                        Expr::PoolQuoteWith {
                            field,
                            dir: Box::new(dir),
                            amount_in: Box::new(amount_in),
                            max_reserve: Box::new(max_reserve),
                            quote_fn,
                            span: tok.span,
                        }
                    }
                    _ => {
                        return Err(Diagnostic::new(
                            mspan,
                            format!("unknown pool intrinsic `pool::{method}`"),
                        )
                        .with_suggestion("check the pool operation and its storage type"));
                    }
                };
                self.expect(&TokenKind::RParen, "`)`")?;
                Ok(expr)
            }
            TokenKind::Ident(name) => {
                self.advance();
                if self.eat(&TokenKind::LParen) {
                    let mut args = Vec::new();
                    while self.peek().kind != TokenKind::RParen
                        && self.peek().kind != TokenKind::Eof
                    {
                        args.push(self.parse_expr()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RParen, "`)`")?;
                    let span = tok.span;
                    match name.as_str() {
                        "block_height" | "transferred_self" if !args.is_empty() => Err(
                            Diagnostic::new(span, format!("`{name}()` takes no arguments")),
                        ),
                        "block_height" => Ok(Expr::BlockHeight(span)),
                        "transferred_self" => Ok(Expr::TransferredSelf(span)),
                        "old" => match args.as_slice() {
                            [Expr::Ident(field, _)] => Ok(Expr::Old {
                                field: field.clone(),
                                span,
                            }),
                            _ => Err(Diagnostic::new(
                                span,
                                "`old(...)` takes the name of one storage field",
                            )),
                        },
                        _ => Ok(Expr::Call { name, args, span }),
                    }
                } else {
                    Ok(Expr::Ident(name, tok.span))
                }
            }
            other => Err(Diagnostic::new(
                tok.span,
                format!("unexpected token `{other:?}` in expression"),
            )),
        }
    }
}
