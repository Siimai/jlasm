use crate::diag::{Diagnostic, Span};
use crate::macro_exp::SourceLine;

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Ident(String),
    IntLit(i32),
    LongLit(i64),
    FloatLit(f32),
    DoubleLit(f64),
    StrLit(String),
    CharLit(char),
    Colon,
    Comma,
    Dot,
    Eq,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LAngle,
    RAngle,
    Arrow,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct LexedLine {
    pub line_num: usize,
    pub raw: String,
    pub tokens: Vec<Token>,
}

pub fn lex_lines(lines: &[SourceLine]) -> Result<Vec<LexedLine>, Diagnostic> {
    let mut out = Vec::with_capacity(lines.len());
    for sl in lines {
        let tokens = lex_line(sl.line_num, &sl.text)?;
        if !tokens.is_empty() {
            out.push(LexedLine {
                line_num: sl.line_num,
                raw: sl.text.clone(),
                tokens,
            });
        }
    }
    Ok(out)
}

pub fn lex_line(line_num: usize, text: &str) -> Result<Vec<Token>, Diagnostic> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut i = 0;

    // Skip leading whitespace; check for full-line '*' comment.
    while i < n && (chars[i] == ' ' || chars[i] == '\t' || chars[i] == '\r') {
        i += 1;
    }
    if i < n && (chars[i] == '*' || chars[i] == ';') {
        return Ok(tokens);
    }

    while i < n {
        let ch = chars[i];
        if ch == ' ' || ch == '\t' || ch == '\r' {
            i += 1;
            continue;
        }
        if ch == ';' {
            break;
        }

        let col = i + 1;
        let span = Span::new(line_num, col);

        match ch {
            ':' => {
                tokens.push(Token { kind: TokenKind::Colon, span });
                i += 1;
            }
            ',' => {
                tokens.push(Token { kind: TokenKind::Comma, span });
                i += 1;
            }
            '.' => {
                tokens.push(Token { kind: TokenKind::Dot, span });
                i += 1;
            }
            '=' => {
                tokens.push(Token { kind: TokenKind::Eq, span });
                i += 1;
            }
            '(' => {
                tokens.push(Token { kind: TokenKind::LParen, span });
                i += 1;
            }
            ')' => {
                tokens.push(Token { kind: TokenKind::RParen, span });
                i += 1;
            }
            '[' => {
                tokens.push(Token { kind: TokenKind::LBracket, span });
                i += 1;
            }
            ']' => {
                tokens.push(Token { kind: TokenKind::RBracket, span });
                i += 1;
            }
            '<' => {
                tokens.push(Token { kind: TokenKind::LAngle, span });
                i += 1;
            }
            '>' => {
                tokens.push(Token { kind: TokenKind::RAngle, span });
                i += 1;
            }
            '-' => {
                if i + 1 < n && chars[i + 1] == '>' {
                    tokens.push(Token { kind: TokenKind::Arrow, span });
                    i += 2;
                } else if i + 1 < n && chars[i + 1].is_ascii_digit() {
                    let (tok, next_i) = lex_number(&chars, i, line_num, col, text)?;
                    tokens.push(tok);
                    i = next_i;
                } else {
                    return Err(Diagnostic::error(
                        line_num,
                        Some(col),
                        Some(text.to_string()),
                        "Unexpected '-'",
                    ));
                }
            }
            '"' => {
                let (tok, next_i) = lex_string(&chars, i, line_num, col, text)?;
                tokens.push(tok);
                i = next_i;
            }
            '\'' => {
                let (tok, next_i) = lex_char(&chars, i, line_num, col, text)?;
                tokens.push(tok);
                i = next_i;
            }
            c if c.is_ascii_digit() => {
                let (tok, next_i) = lex_number(&chars, i, line_num, col, text)?;
                tokens.push(tok);
                i = next_i;
            }
            c if is_ident_start(c) => {
                let start = i;
                while i < n && is_ident_continue(chars[i]) {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                tokens.push(Token {
                    kind: TokenKind::Ident(s),
                    span,
                });
            }
            other => {
                return Err(Diagnostic::error(
                    line_num,
                    Some(col),
                    Some(text.to_string()),
                    format!("Unexpected character '{}'", other),
                ));
            }
        }
    }

    Ok(tokens)
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '$'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

fn lex_string(
    chars: &[char],
    start: usize,
    line_num: usize,
    col: usize,
    raw: &str,
) -> Result<(Token, usize), Diagnostic> {
    let mut i = start + 1;
    let mut out = String::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            return Ok((
                Token {
                    kind: TokenKind::StrLit(out),
                    span: Span::new(line_num, col),
                },
                i + 1,
            ));
        }
        if c == '\\' {
            i += 1;
            if i >= chars.len() {
                break;
            }
            match chars[i] {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '\'' => out.push('\''),
                '0' => out.push('\0'),
                'u' => {
                    if i + 4 >= chars.len() {
                        return Err(Diagnostic::error(
                            line_num,
                            Some(i + 1),
                            Some(raw.to_string()),
                            "Incomplete \\uXXXX unicode escape",
                        ));
                    }
                    let hex: String = chars[i + 1..i + 5].iter().collect();
                    let code = u32::from_str_radix(&hex, 16).map_err(|_| {
                        Diagnostic::error(
                            line_num,
                            Some(i + 1),
                            Some(raw.to_string()),
                            format!("Invalid unicode escape '\\u{}'", hex),
                        )
                    })?;
                    let ch = char::from_u32(code).ok_or_else(|| {
                        Diagnostic::error(
                            line_num,
                            Some(i + 1),
                            Some(raw.to_string()),
                            format!("Invalid unicode scalar '\\u{}'", hex),
                        )
                    })?;
                    out.push(ch);
                    i += 4;
                }
                other => {
                    return Err(Diagnostic::error(
                        line_num,
                        Some(i + 1),
                        Some(raw.to_string()),
                        format!("Unknown escape sequence '\\{}'", other),
                    ));
                }
            }
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    Err(Diagnostic::error(
        line_num,
        Some(col),
        Some(raw.to_string()),
        "Unterminated string literal",
    ))
}

fn lex_char(
    chars: &[char],
    start: usize,
    line_num: usize,
    col: usize,
    raw: &str,
) -> Result<(Token, usize), Diagnostic> {
    let mut i = start + 1;
    if i >= chars.len() {
        return Err(Diagnostic::error(
            line_num,
            Some(col),
            Some(raw.to_string()),
            "Unterminated character literal",
        ));
    }
    let ch = if chars[i] == '\\' {
        i += 1;
        if i >= chars.len() {
            return Err(Diagnostic::error(
                line_num,
                Some(col),
                Some(raw.to_string()),
                "Unterminated character literal",
            ));
        }
        let c = match chars[i] {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            '\\' => '\\',
            '\'' => '\'',
            '"' => '"',
            '0' => '\0',
            other => {
                return Err(Diagnostic::error(
                    line_num,
                    Some(i + 1),
                    Some(raw.to_string()),
                    format!("Unknown character escape '\\{}'", other),
                ));
            }
        };
        i += 1;
        c
    } else {
        let c = chars[i];
        i += 1;
        c
    };

    if i >= chars.len() || chars[i] != '\'' {
        return Err(Diagnostic::error(
            line_num,
            Some(col),
            Some(raw.to_string()),
            "Expected closing single quote in character literal",
        ));
    }
    Ok((
        Token {
            kind: TokenKind::CharLit(ch),
            span: Span::new(line_num, col),
        },
        i + 1,
    ))
}

fn lex_number(
    chars: &[char],
    start: usize,
    line_num: usize,
    col: usize,
    raw: &str,
) -> Result<(Token, usize), Diagnostic> {
    let mut i = start;
    let neg = if chars[i] == '-' {
        i += 1;
        true
    } else {
        false
    };

    // Check hex literal: 0x... / 0X...
    if i + 1 < chars.len() && chars[i] == '0' && (chars[i + 1] == 'x' || chars[i + 1] == 'X') {
        i += 2;
        let hex_start = i;
        while i < chars.len() && (chars[i].is_ascii_hexdigit() || chars[i] == '_') {
            i += 1;
        }
        let hex_str: String = chars[hex_start..i].iter().filter(|&&c| c != '_').collect();
        if hex_str.is_empty() {
            return Err(Diagnostic::error(
                line_num,
                Some(col),
                Some(raw.to_string()),
                "Expected hexadecimal digits after '0x'",
            ));
        }
        let is_long = if i < chars.len() && (chars[i] == 'L' || chars[i] == 'l') {
            i += 1;
            true
        } else {
            false
        };
        if is_long {
            let val = if neg {
                let mag = u64::from_str_radix(&hex_str, 16).map_err(|_| {
                    Diagnostic::error(line_num, Some(col), Some(raw.to_string()), "Invalid hex I64 literal")
                })?;
                if mag == (i64::MAX as u64) + 1 {
                    i64::MIN
                } else if mag <= i64::MAX as u64 {
                    -(mag as i64)
                } else {
                    return Err(Diagnostic::error(
                        line_num,
                        Some(col),
                        Some(raw.to_string()),
                        "Hex I64 literal out of range",
                    ));
                }
            } else {
                u64::from_str_radix(&hex_str, 16).map_err(|_| {
                    Diagnostic::error(line_num, Some(col), Some(raw.to_string()), "Invalid hex I64 literal")
                })? as i64
            };
            return Ok((
                Token {
                    kind: TokenKind::LongLit(val),
                    span: Span::new(line_num, col),
                },
                i,
            ));
        } else {
            let val = if neg {
                let mag = u32::from_str_radix(&hex_str, 16).map_err(|_| {
                    Diagnostic::error(line_num, Some(col), Some(raw.to_string()), "Invalid hex I32 literal")
                })?;
                if mag == (i32::MAX as u32) + 1 {
                    i32::MIN
                } else if mag <= i32::MAX as u32 {
                    -(mag as i32)
                } else {
                    return Err(Diagnostic::error(
                        line_num,
                        Some(col),
                        Some(raw.to_string()),
                        "Hex I32 literal out of range",
                    ));
                }
            } else {
                u32::from_str_radix(&hex_str, 16).map_err(|_| {
                    Diagnostic::error(line_num, Some(col), Some(raw.to_string()), "Invalid hex I32 literal")
                })? as i32
            };
            return Ok((
                Token {
                    kind: TokenKind::IntLit(val),
                    span: Span::new(line_num, col),
                },
                i,
            ));
        }
    }

    // Decimal integer or floating-point
    let mut is_float = false;
    while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
        i += 1;
    }
    if i < chars.len() && chars[i] == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit() {
        is_float = true;
        i += 1;
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
            i += 1;
        }
    }
    if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
        is_float = true;
        i += 1;
        if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
            i += 1;
        }
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
            i += 1;
        }
    }

    let num_end = i;
    let num_str: String = chars[start..num_end].iter().filter(|&&c| c != '_').collect();

    if i < chars.len() && (chars[i] == 'f' || chars[i] == 'F') {
        i += 1;
        let val: f32 = num_str.parse().map_err(|_| {
            Diagnostic::error(
                line_num,
                Some(col),
                Some(raw.to_string()),
                format!("Invalid F32 literal '{}'", num_str),
            )
        })?;
        return Ok((
            Token {
                kind: TokenKind::FloatLit(val),
                span: Span::new(line_num, col),
            },
            i,
        ));
    }
    if i < chars.len() && (chars[i] == 'd' || chars[i] == 'D') {
        i += 1;
        let val: f64 = num_str.parse().map_err(|_| {
            Diagnostic::error(
                line_num,
                Some(col),
                Some(raw.to_string()),
                format!("Invalid F64 literal '{}'", num_str),
            )
        })?;
        return Ok((
            Token {
                kind: TokenKind::DoubleLit(val),
                span: Span::new(line_num, col),
            },
            i,
        ));
    }
    if is_float {
        let val: f64 = num_str.parse().map_err(|_| {
            Diagnostic::error(
                line_num,
                Some(col),
                Some(raw.to_string()),
                format!("Invalid F64 literal '{}'", num_str),
            )
        })?;
        return Ok((
            Token {
                kind: TokenKind::DoubleLit(val),
                span: Span::new(line_num, col),
            },
            i,
        ));
    }
    if i < chars.len() && (chars[i] == 'L' || chars[i] == 'l') {
        i += 1;
        let val: i64 = num_str.parse().map_err(|_| {
            Diagnostic::error(
                line_num,
                Some(col),
                Some(raw.to_string()),
                format!("Invalid I64 literal '{}'", num_str),
            )
        })?;
        return Ok((
            Token {
                kind: TokenKind::LongLit(val),
                span: Span::new(line_num, col),
            },
            i,
        ));
    }

    let val: i32 = num_str.parse().map_err(|_| {
        Diagnostic::error(
            line_num,
            Some(col),
            Some(raw.to_string()),
            format!("Invalid I32 literal '{}' (use 'L' suffix for I64)", num_str),
        )
    })?;
    Ok((
        Token {
            kind: TokenKind::IntLit(val),
            span: Span::new(line_num, col),
        },
        i,
    ))
}
