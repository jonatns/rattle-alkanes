//! Lexer for Rattle Alkanes (`.rt`) with Unicode mathematical operator support
//! (`≤`, `≥`, `≡`, `→`, `≠`) alongside ASCII equivalents.

use crate::ast::{Diagnostic, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    // Keywords
    Alkane,
    Storage,
    Const,
    Pub,
    Fn,
    Let,
    If,
    Else,
    Return,
    Requires,
    Ensures,
    True,
    False,
    // Literals & identifiers
    Ident(String),
    Int(u64),
    Str(String),
    // Punctuation
    Hash,
    Bang,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    ColonColon,
    Semi,
    Arrow,
    FatArrow,
    Eq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    AndAnd,
    OrOr,
    Eof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, Diagnostic> {
    let mut tokens = Vec::new();
    let chars: Vec<(usize, char)> = src.char_indices().collect();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;

    let advance = |i: &mut usize, line: &mut usize, col: &mut usize| -> Option<(usize, char)> {
        if *i >= chars.len() {
            return None;
        }
        let (off, ch) = chars[*i];
        *i += 1;
        if ch == '\n' {
            *line += 1;
            *col = 1;
        } else {
            *col += 1;
        }
        Some((off, ch))
    };

    while i < chars.len() {
        let (off, ch) = chars[i];
        let span = Span {
            line,
            col,
            offset: off,
        };

        if ch.is_whitespace() {
            advance(&mut i, &mut line, &mut col);
            continue;
        }

        // Line comments `// ...`
        if ch == '/' && i + 1 < chars.len() && chars[i + 1].1 == '/' {
            while i < chars.len() && chars[i].1 != '\n' {
                advance(&mut i, &mut line, &mut col);
            }
            continue;
        }

        // String literals `"..."`
        if ch == '"' {
            advance(&mut i, &mut line, &mut col);
            let mut value = String::new();
            let mut closed = false;
            while let Some((_, c)) = advance(&mut i, &mut line, &mut col) {
                if c == '"' {
                    closed = true;
                    break;
                }
                if c == '\\' {
                    let Some((_, esc)) = advance(&mut i, &mut line, &mut col) else {
                        return Err(Diagnostic::new(span, "unterminated string escape"));
                    };
                    match esc {
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        '\\' => value.push('\\'),
                        '"' => value.push('"'),
                        other => {
                            return Err(Diagnostic::new(
                                span,
                                format!("unsupported escape sequence '\\{other}'"),
                            ));
                        }
                    }
                } else {
                    value.push(c);
                }
            }
            if !closed {
                return Err(Diagnostic::new(span, "unterminated string literal"));
            }
            tokens.push(Token {
                kind: TokenKind::Str(value),
                span,
            });
            continue;
        }

        // Integer literals (supports `_` separators)
        if ch.is_ascii_digit() {
            let mut raw = String::new();
            while i < chars.len() && (chars[i].1.is_ascii_digit() || chars[i].1 == '_') {
                let (_, c) = advance(&mut i, &mut line, &mut col).unwrap();
                if c != '_' {
                    raw.push(c);
                }
            }
            let val = raw.parse::<u64>().map_err(|_| {
                Diagnostic::new(span, format!("integer literal `{raw}` overflows u64"))
                    .with_suggestion("keep literals within 0..=18446744073709551615")
            })?;
            tokens.push(Token {
                kind: TokenKind::Int(val),
                span,
            });
            continue;
        }

        // Identifiers & keywords
        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut ident = String::new();
            while i < chars.len() && (chars[i].1.is_ascii_alphanumeric() || chars[i].1 == '_') {
                let (_, c) = advance(&mut i, &mut line, &mut col).unwrap();
                ident.push(c);
            }
            let kind = match ident.as_str() {
                "alkane" => TokenKind::Alkane,
                "storage" => TokenKind::Storage,
                "const" => TokenKind::Const,
                "pub" => TokenKind::Pub,
                "fn" => TokenKind::Fn,
                "let" => TokenKind::Let,
                "if" => TokenKind::If,
                "else" => TokenKind::Else,
                "return" => TokenKind::Return,
                "requires" => TokenKind::Requires,
                "ensures" => TokenKind::Ensures,
                "true" => TokenKind::True,
                "false" => TokenKind::False,
                _ => TokenKind::Ident(ident),
            };
            tokens.push(Token { kind, span });
            continue;
        }

        // Unicode Rattle operators
        match ch {
            '≤' => {
                advance(&mut i, &mut line, &mut col);
                tokens.push(Token {
                    kind: TokenKind::Le,
                    span,
                });
                continue;
            }
            '≥' => {
                advance(&mut i, &mut line, &mut col);
                tokens.push(Token {
                    kind: TokenKind::Ge,
                    span,
                });
                continue;
            }
            '≡' => {
                advance(&mut i, &mut line, &mut col);
                tokens.push(Token {
                    kind: TokenKind::EqEq,
                    span,
                });
                continue;
            }
            '≠' => {
                advance(&mut i, &mut line, &mut col);
                tokens.push(Token {
                    kind: TokenKind::Ne,
                    span,
                });
                continue;
            }
            '→' => {
                advance(&mut i, &mut line, &mut col);
                tokens.push(Token {
                    kind: TokenKind::FatArrow,
                    span,
                });
                continue;
            }
            _ => {}
        }

        // Two-character ASCII operators
        let next = chars.get(i + 1).map(|(_, c)| *c);
        let two = match (ch, next) {
            (':', Some(':')) => Some(TokenKind::ColonColon),
            ('-', Some('>')) => Some(TokenKind::Arrow),
            ('=', Some('>')) => Some(TokenKind::FatArrow),
            ('=', Some('=')) => Some(TokenKind::EqEq),
            ('!', Some('=')) => Some(TokenKind::Ne),
            ('<', Some('=')) => Some(TokenKind::Le),
            ('>', Some('=')) => Some(TokenKind::Ge),
            ('&', Some('&')) => Some(TokenKind::AndAnd),
            ('|', Some('|')) => Some(TokenKind::OrOr),
            _ => None,
        };
        if let Some(kind) = two {
            advance(&mut i, &mut line, &mut col);
            advance(&mut i, &mut line, &mut col);
            tokens.push(Token { kind, span });
            continue;
        }

        // Single-character punctuation
        let one = match ch {
            '#' => TokenKind::Hash,
            '!' => TokenKind::Bang,
            '(' => TokenKind::LParen,
            ')' => TokenKind::RParen,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '[' => TokenKind::LBracket,
            ']' => TokenKind::RBracket,
            ',' => TokenKind::Comma,
            ':' => TokenKind::Colon,
            ';' => TokenKind::Semi,
            '=' => TokenKind::Eq,
            '<' => TokenKind::Lt,
            '>' => TokenKind::Gt,
            '+' => TokenKind::Plus,
            '-' => TokenKind::Minus,
            '*' => TokenKind::Star,
            '/' => TokenKind::Slash,
            '%' => TokenKind::Percent,
            _ => {
                return Err(Diagnostic::new(
                    span,
                    format!("unexpected character `{ch}`"),
                ));
            }
        };
        advance(&mut i, &mut line, &mut col);
        tokens.push(Token { kind: one, span });
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span {
            line,
            col,
            offset: src.len(),
        },
    });
    Ok(tokens)
}
