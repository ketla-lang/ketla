use crate::source::{CompileError, Span};
use crate::types::{FloatSuffix, IntSuffix};

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    IntLit(i128, Option<IntSuffix>),
    FloatLit(f64, FloatSuffix),
    StringLit(String),
    BoolLit(bool),
    Ident(String),

    Import,
    Class,
    Byte,
    Short,
    Int,
    Long,
    Float,
    Double,
    Bool,
    Str,
    Void,
    Var,
    For,
    While,
    If,
    Else,
    Return,
    Main,

    // Reserved for M1.
    Pub,
    Prt,
    Stic,
    Inst,
    Fd,
    Fn,
    Me,
    Cuin,
    Init,
    New,
    Abs,
    Inherit,
    Impl,
    Svi,
    Interface,
    Super,
    Gen,
    Native,

    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Dot,
    Semicolon,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    Bang,
    Arrow,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    Newline,
    Eof,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn lex(src: &str) -> Result<Vec<Token>, CompileError> {
    Lexer::new(src).lex()
}

pub fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "import"
            | "class"
            | "byte"
            | "short"
            | "int"
            | "long"
            | "float"
            | "double"
            | "bool"
            | "str"
            | "void"
            | "var"
            | "for"
            | "while"
            | "if"
            | "else"
            | "return"
            | "main"
            | "pub"
            | "prt"
            | "stic"
            | "inst"
            | "fd"
            | "fn"
            | "me"
            | "cuin"
            | "init"
            | "new"
            | "abs"
            | "inherit"
            | "impl"
            | "implement"
            | "svi"
            | "interface"
            | "super"
            | "gen"
            | "native"
            | "true"
            | "false"
    )
}

pub fn is_valid_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return false;
    }
    !is_keyword(word)
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    paren_depth: isize,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            paren_depth: 0,
            tokens: Vec::new(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek_next(&self) -> Option<char> {
        let mut chars = self.src[self.pos..].chars();
        chars.next();
        chars.next()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn push_token(&mut self, kind: TokenKind, start: usize) {
        self.tokens.push(Token {
            kind,
            span: Span::new(start, self.pos),
        });
    }

    fn error<T>(&self, start: usize, message: impl Into<String>) -> Result<T, CompileError> {
        Err(CompileError::new(
            Span::new(start, self.pos.max(start + 1)),
            message,
        ))
    }

    fn lex(mut self) -> Result<Vec<Token>, CompileError> {
        while let Some(ch) = self.peek() {
            let start = self.pos;
            match ch {
                '\n' => {
                    self.advance();
                    if self.paren_depth <= 0 {
                        self.push_token(TokenKind::Newline, start);
                    }
                }
                '/' => {
                    if self.peek_next() == Some('/') {
                        self.advance();
                        self.advance();
                        while let Some(c) = self.peek() {
                            if c == '\n' {
                                break;
                            }
                            self.advance();
                        }
                    } else if self.peek_next() == Some('*') {
                        self.advance();
                        self.advance();
                        let mut closed = false;
                        while let Some(c) = self.peek() {
                            if c == '*' && self.peek_next() == Some('/') {
                                self.advance();
                                self.advance();
                                closed = true;
                                break;
                            }
                            self.advance();
                        }
                        if !closed {
                            return self.error(start, "unterminated block comment");
                        }
                    } else {
                        self.advance();
                        if self.peek() == Some('=') {
                            self.advance();
                            self.push_token(TokenKind::SlashEq, start);
                        } else {
                            self.push_token(TokenKind::Slash, start);
                        }
                    }
                }
                _ if ch.is_whitespace() => {
                    self.advance();
                }
                '"' => self.lex_string()?,
                _ if ch.is_ascii_digit() => self.lex_number()?,
                _ if ch.is_ascii_alphabetic() || ch == '_' => self.lex_ident(),
                '(' => {
                    self.advance();
                    self.push_token(TokenKind::LParen, start);
                    self.paren_depth += 1;
                }
                ')' => {
                    self.advance();
                    self.push_token(TokenKind::RParen, start);
                    self.paren_depth -= 1;
                }
                '[' => {
                    self.advance();
                    self.push_token(TokenKind::LBracket, start);
                }
                ']' => {
                    self.advance();
                    self.push_token(TokenKind::RBracket, start);
                }
                '{' => {
                    self.advance();
                    self.push_token(TokenKind::LBrace, start);
                }
                '}' => {
                    self.advance();
                    self.push_token(TokenKind::RBrace, start);
                }
                ',' => {
                    self.advance();
                    self.push_token(TokenKind::Comma, start);
                }
                ':' => {
                    self.advance();
                    self.push_token(TokenKind::Colon, start);
                }
                '.' => {
                    self.advance();
                    self.push_token(TokenKind::Dot, start);
                }
                ';' => {
                    self.advance();
                    self.push_token(TokenKind::Semicolon, start);
                }
                '+' => {
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.push_token(TokenKind::PlusEq, start);
                    } else {
                        self.push_token(TokenKind::Plus, start);
                    }
                }
                '-' => {
                    self.advance();
                    if self.peek() == Some('>') {
                        self.advance();
                        self.push_token(TokenKind::Arrow, start);
                    } else if self.peek() == Some('=') {
                        self.advance();
                        self.push_token(TokenKind::MinusEq, start);
                    } else {
                        self.push_token(TokenKind::Minus, start);
                    }
                }
                '*' => {
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.push_token(TokenKind::StarEq, start);
                    } else {
                        self.push_token(TokenKind::Star, start);
                    }
                }
                '%' => {
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.push_token(TokenKind::PercentEq, start);
                    } else {
                        self.push_token(TokenKind::Percent, start);
                    }
                }
                '=' => {
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.push_token(TokenKind::EqEq, start);
                    } else {
                        self.push_token(TokenKind::Eq, start);
                    }
                }
                '!' => {
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.push_token(TokenKind::NotEq, start);
                    } else {
                        self.push_token(TokenKind::Bang, start);
                    }
                }
                '<' => {
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.push_token(TokenKind::Le, start);
                    } else {
                        self.push_token(TokenKind::Lt, start);
                    }
                }
                '>' => {
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.push_token(TokenKind::Ge, start);
                    } else {
                        self.push_token(TokenKind::Gt, start);
                    }
                }
                '&' => {
                    self.advance();
                    if self.peek() == Some('&') {
                        self.advance();
                        self.push_token(TokenKind::AndAnd, start);
                    } else {
                        return self.error(start, "expected '&&'");
                    }
                }
                '|' => {
                    self.advance();
                    if self.peek() == Some('|') {
                        self.advance();
                        self.push_token(TokenKind::OrOr, start);
                    } else {
                        return self.error(start, "expected '||'");
                    }
                }
                '\u{feff}' => {
                    self.advance();
                }
                other => {
                    return self.error(start, format!("unexpected character `{other}`"));
                }
            }
        }

        let end = self.pos;
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::new(end, end),
        });
        Ok(self.tokens)
    }

    fn lex_ident(&mut self) {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                self.advance();
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        let kind = match text {
            "import" => TokenKind::Import,
            "class" => TokenKind::Class,
            "byte" => TokenKind::Byte,
            "short" => TokenKind::Short,
            "int" => TokenKind::Int,
            "long" => TokenKind::Long,
            "float" => TokenKind::Float,
            "double" => TokenKind::Double,
            "bool" => TokenKind::Bool,
            "str" => TokenKind::Str,
            "void" => TokenKind::Void,
            "var" => TokenKind::Var,
            "for" => TokenKind::For,
            "while" => TokenKind::While,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "return" => TokenKind::Return,
            "main" => TokenKind::Main,
            "pub" => TokenKind::Pub,
            "prt" => TokenKind::Prt,
            "stic" => TokenKind::Stic,
            "inst" => TokenKind::Inst,
            "fd" => TokenKind::Fd,
            "fn" => TokenKind::Fn,
            "me" => TokenKind::Me,
            "cuin" => TokenKind::Cuin,
            "init" => TokenKind::Init,
            "new" => TokenKind::New,
            "abs" => TokenKind::Abs,
            "inherit" => TokenKind::Inherit,
            "impl" | "implement" => TokenKind::Impl,
            "svi" => TokenKind::Svi,
            "interface" => TokenKind::Interface,
            "super" => TokenKind::Super,
            "gen" => TokenKind::Gen,
            "native" => TokenKind::Native,
            "true" => TokenKind::BoolLit(true),
            "false" => TokenKind::BoolLit(false),
            _ => TokenKind::Ident(text.to_string()),
        };
        self.push_token(kind, start);
    }

    fn lex_number(&mut self) -> Result<(), CompileError> {
        let start = self.pos;

        while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
            self.advance();
        }

        let mut is_float = false;
        if self.peek() == Some('.') && matches!(self.peek_next(), Some(ch) if ch.is_ascii_digit()) {
            is_float = true;
            self.advance();
            while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                self.advance();
            }
        }

        if matches!(self.peek(), Some('e') | Some('E')) {
            is_float = true;
            self.advance();
            if matches!(self.peek(), Some('+') | Some('-')) {
                self.advance();
            }
            if !matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                return self.error(start, "expected digits in exponent");
            }
            while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                self.advance();
            }
        }

        let number_end = self.pos;
        let suffix_start = self.pos;
        while matches!(self.peek(), Some(ch) if ch.is_ascii_alphabetic()) {
            self.advance();
        }
        let suffix = &self.src[suffix_start..self.pos];
        let number_text = &self.src[start..number_end];

        let int_suffix = match suffix {
            "B" => Some(IntSuffix::Byte),
            "S" => Some(IntSuffix::Short),
            "I" => Some(IntSuffix::Int),
            "L" => Some(IntSuffix::Long),
            "" | "F" | "D" => None,
            _ => {
                return self.error(start, format!("unknown numeric suffix `{suffix}`"));
            }
        };

        let float_suffix = match suffix {
            "F" => Some(FloatSuffix::Float),
            "D" => Some(FloatSuffix::Double),
            "" if is_float => Some(FloatSuffix::Double),
            "" => None,
            _ => None,
        };

        if is_float && int_suffix.is_some() {
            return self.error(start, "integer suffix is not allowed on a floating literal");
        }

        if let Some(suffix) = float_suffix {
            let value = number_text.parse::<f64>().map_err(|_| {
                CompileError::new(Span::new(start, self.pos), "invalid floating-point literal")
            })?;
            self.push_token(TokenKind::FloatLit(value, suffix), start);
        } else {
            let value = number_text.parse::<i128>().map_err(|_| {
                CompileError::new(Span::new(start, self.pos), "integer literal is too large")
            })?;
            self.push_token(TokenKind::IntLit(value, int_suffix), start);
        }

        Ok(())
    }

    fn lex_string(&mut self) -> Result<(), CompileError> {
        let start = self.pos;
        self.advance(); // opening quote
        let mut value = String::new();
        loop {
            let Some(ch) = self.peek() else {
                return self.error(start, "unterminated string literal");
            };
            match ch {
                '"' => {
                    self.advance();
                    self.push_token(TokenKind::StringLit(value), start);
                    return Ok(());
                }
                '\\' => {
                    let escape_start = self.pos;
                    self.advance();
                    let Some(escape) = self.advance() else {
                        return self.error(start, "unterminated string literal");
                    };
                    match escape {
                        'n' => value.push('\n'),
                        't' => value.push('\t'),
                        'r' => value.push('\r'),
                        '\\' => value.push('\\'),
                        '"' => value.push('"'),
                        other => {
                            return self.error(
                                escape_start,
                                format!("unknown escape sequence `\\{other}`"),
                            );
                        }
                    }
                }
                '\n' => {
                    return self.error(start, "unterminated string literal");
                }
                _ => {
                    self.advance();
                    value.push(ch);
                }
            }
        }
    }
}
