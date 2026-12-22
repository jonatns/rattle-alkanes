//! Abstract syntax tree and diagnostics for Rattle Alkanes (`.rt`).

use serde::{Deserialize, Serialize};

/// 1-based line and column source location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Span {
    pub line: usize,
    pub col: usize,
    pub offset: usize,
}

/// Structured compiler error or warning with location and optional fix hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub line: usize,
    pub col: usize,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

impl Diagnostic {
    pub fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            line: span.line,
            col: span.col,
            message: message.into(),
            suggestion: None,
        }
    }

    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}:{}: {}", self.line, self.col, self.message)?;
        if let Some(hint) = &self.suggestion {
            write!(f, "\n  hint: {hint}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Diagnostic {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Type {
    U64,
    /// Full-width calldata or result word for a liquidity operation.
    U128,
    Bool,
    Bytes,
    Void,
}

impl Type {
    pub fn abi_name(self) -> &'static str {
        match self {
            Type::U64 | Type::U128 => "u128",
            Type::Bool => "bool",
            Type::Bytes => "Vec<u8>",
            Type::Void => "void",
        }
    }

    pub fn rt_name(self) -> &'static str {
        match self {
            Type::U64 => "u64",
            Type::U128 => "u128",
            Type::Bool => "bool",
            Type::Bytes => "bytes",
            Type::Void => "()",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StorageType {
    /// 16-byte little-endian unsigned scalar (low u64 used by contract).
    U64,
    /// 96-byte Alkanes constant-product pool pair (`asset_a(32) | bal_a(16) | asset_b(32) | bal_b(16)`).
    PoolPair,
    /// Two 48-byte transfers followed by 16 bytes of outstanding LP shares.
    LiquidityPool,
}

impl StorageType {
    pub fn byte_len(self) -> u32 {
        match self {
            StorageType::U64 => 16,
            StorageType::PoolPair => 96,
            StorageType::LiquidityPool => 112,
        }
    }

    pub fn rt_name(self) -> &'static str {
        match self {
            StorageType::U64 => "u64",
            StorageType::PoolPair => "pool_pair",
            StorageType::LiquidityPool => "liquidity_pool",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageField {
    pub name: String,
    pub ty: StorageType,
    pub key: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstDef {
    pub name: String,
    pub ty: Type,
    pub value: u64,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contract {
    pub total: bool,
    pub name: String,
    pub storage: Vec<StorageField>,
    pub consts: Vec<ConstDef>,
    /// Rules every opcode handler must satisfy, such as payout conservation.
    pub ensures: Vec<Expr>,
    pub functions: Vec<FnDef>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnDef {
    pub name: String,
    pub is_pub: bool,
    pub opcode: Option<u32>,
    pub incoming: Option<u32>,
    pub params: Vec<(String, Type, Span)>,
    pub ret: Type,
    pub requires: Vec<Expr>,
    pub ensures: Vec<Expr>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    Let {
        name: String,
        value: Expr,
        span: Span,
    },
    Require {
        cond: Expr,
        message: String,
        span: Span,
    },
    Prove {
        cond: Expr,
        span: Span,
    },
    StorageSet {
        field: String,
        value: Expr,
        span: Span,
    },
    TransferSelf {
        amount: Expr,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Implies,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Int(u64, Span),
    Bool(bool, Span),
    Ident(String, Span),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        span: Span,
    },
    If {
        cond: Box<Expr>,
        then_branch: Block,
        else_branch: Option<Block>,
        span: Span,
    },
    Call {
        name: String,
        args: Vec<Expr>,
        span: Span,
    },
    BlockHeight(Span),
    /// `old(field)`: a scalar field's value when the call started. Spec only.
    Old {
        field: String,
        span: Span,
    },
    /// `transferred_self()`: this contract's own tokens paid out so far by
    /// `transfer_self` in this call. Spec only.
    TransferredSelf(Span),
    StorageGet {
        field: String,
        span: Span,
    },
    StorageIsEmpty {
        field: String,
        span: Span,
    },
    PoolSeed {
        field: String,
        max_reserve: Box<Expr>,
        span: Span,
    },
    PoolSwapWith {
        field: String,
        min_out: Box<Expr>,
        max_reserve: Box<Expr>,
        quote_fn: String,
        span: Span,
    },
    PoolQuoteWith {
        field: String,
        dir: Box<Expr>,
        amount_in: Box<Expr>,
        max_reserve: Box<Expr>,
        quote_fn: String,
        span: Span,
    },
    PoolReadState {
        field: String,
        span: Span,
    },
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Int(_, s)
            | Expr::Bool(_, s)
            | Expr::Ident(_, s)
            | Expr::Unary { span: s, .. }
            | Expr::Binary { span: s, .. }
            | Expr::If { span: s, .. }
            | Expr::Call { span: s, .. }
            | Expr::BlockHeight(s)
            | Expr::Old { span: s, .. }
            | Expr::TransferredSelf(s)
            | Expr::StorageGet { span: s, .. }
            | Expr::StorageIsEmpty { span: s, .. }
            | Expr::PoolSeed { span: s, .. }
            | Expr::PoolSwapWith { span: s, .. }
            | Expr::PoolQuoteWith { span: s, .. }
            | Expr::PoolReadState { span: s, .. } => *s,
        }
    }
}
