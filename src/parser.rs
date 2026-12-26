use crate::ast::*;
use crate::lexer::{Token, TokenKind};
use crate::source::{CompileError, Span};

type ParseFn = fn(&mut Parser) -> Result<Expr, CompileError>;

pub fn parse(tokens: Vec<Token>) -> Result<MainFile, CompileError> {
    Parser { tokens, pos: 0 }.parse_main_file()
}

pub fn parse_type_file(tokens: Vec<Token>) -> Result<TypeFile, CompileError> {
    Parser { tokens, pos: 0 }.parse_type_file()
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.pos]
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    fn bump(&mut self) -> Token {
        let token = self.peek().clone();
        if !matches!(token.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        token
    }

    fn error<T>(&self, span: Span, message: impl Into<String>) -> Result<T, CompileError> {
        Err(CompileError::new(span, message))
    }

    fn error_here<T>(&self, message: impl Into<String>) -> Result<T, CompileError> {
        self.error(self.peek().span, message)
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek_kind(), TokenKind::Newline) {
            self.bump();
        }
    }

    fn skip_separators(&mut self) {
        while matches!(self.peek_kind(), TokenKind::Newline | TokenKind::Semicolon) {
            self.bump();
        }
    }

    fn expect_simple(
        &mut self,
        expected: TokenKind,
        description: &str,
    ) -> Result<Token, CompileError> {
        if self.peek_kind() == &expected {
            Ok(self.bump())
        } else {
            self.error_here(format!("expected {description}"))
        }
    }

    fn expect_ident(&mut self) -> Result<(String, Span), CompileError> {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::Ident(name) => {
                self.bump();
                Ok((name, token.span))
            }
            _ => self.error(token.span, "expected an identifier"),
        }
    }

    fn expect_member_name(&mut self) -> Result<(String, Span), CompileError> {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::New => {
                self.bump();
                Ok(("new".to_string(), token.span))
            }
            TokenKind::Ident(name) => {
                self.bump();
                Ok((name, token.span))
            }
            _ => self.error(token.span, "expected a member name after `.`"),
        }
    }

    fn next_non_newline_is_dot(&self) -> bool {
        let mut index = self.pos;
        while matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Newline)
        ) {
            index += 1;
        }
        matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Dot)
        )
    }

    fn parse_imports(&mut self) -> Result<Vec<Import>, CompileError> {
        let mut imports = Vec::new();
        self.skip_separators();
        while matches!(self.peek_kind(), TokenKind::Import) {
            imports.push(self.parse_import()?);
            self.skip_separators();
        }
        Ok(imports)
    }

    fn parse_main_file(mut self) -> Result<MainFile, CompileError> {
        let imports = self.parse_imports()?;

        if matches!(self.peek_kind(), TokenKind::Class) {
            return self
                .error_here("the Main file must contain a byte main block, not a class block");
        }
        if matches!(self.peek_kind(), TokenKind::Interface) {
            return self.error_here(
                "the Main file must contain a byte main block, not an interface block",
            );
        }

        let main_start = self.peek().span;
        if !matches!(self.peek_kind(), TokenKind::Byte) {
            return self.error_here("expected the entry block `byte main { ... }`");
        }
        self.bump();
        if !matches!(self.peek_kind(), TokenKind::Main) {
            return self.error_here("expected `main` after `byte`");
        }
        self.bump();
        self.skip_newlines();
        let main = self.parse_block()?;
        let main_span = main_start.merge(main.span);

        self.skip_separators();
        if !matches!(self.peek_kind(), TokenKind::Eof) {
            if matches!(self.peek_kind(), TokenKind::Byte) {
                return self.error_here("only one `byte main` block is allowed");
            }
            if matches!(self.peek_kind(), TokenKind::Class) {
                return self.error_here("the Main file must not contain a class block");
            }
            return self.error_here("unexpected token after the main block");
        }

        Ok(MainFile {
            imports,
            main,
            main_span,
        })
    }

    fn parse_type_file(mut self) -> Result<TypeFile, CompileError> {
        let imports = self.parse_imports()?;

        if matches!(self.peek_kind(), TokenKind::Byte) {
            return self.error_here(
                "only the Main file may contain a byte main block; a class file must contain a class block",
            );
        }
        let decl = match self.peek_kind() {
            TokenKind::Class | TokenKind::Abs => TypeDecl::Class(self.parse_class_decl()?),
            TokenKind::Interface => TypeDecl::Interface(self.parse_interface_block()?),
            _ => return self.error_here("expected a class or interface block"),
        };
        self.skip_separators();
        if !matches!(self.peek_kind(), TokenKind::Eof) {
            return self.error_here("unexpected token after the class block");
        }

        Ok(TypeFile { imports, decl })
    }

    fn parse_class_decl(&mut self) -> Result<ClassDecl, CompileError> {
        let start = self.peek().span;
        let is_abstract = if matches!(self.peek_kind(), TokenKind::Abs) {
            self.bump();
            true
        } else {
            false
        };
        self.expect_simple(TokenKind::Class, "`class`")?;
        let generic_params = if matches!(self.peek_kind(), TokenKind::Gen) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };

        let parent = if matches!(self.peek_kind(), TokenKind::Inherit) {
            self.bump();
            Some(self.parse_type()?)
        } else {
            None
        };

        let mut interfaces = Vec::new();
        if matches!(self.peek_kind(), TokenKind::Impl) {
            self.bump();
            loop {
                interfaces.push(self.parse_type()?);
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    self.bump();
                } else {
                    break;
                }
            }
        }

        self.skip_newlines();
        let left = self.expect_simple(TokenKind::LBrace, "`{`")?;
        let mut members = Vec::new();

        loop {
            self.skip_separators();
            if matches!(self.peek_kind(), TokenKind::RBrace) {
                let right = self.bump();
                return Ok(ClassDecl {
                    is_abstract,
                    generic_params,
                    parent,
                    interfaces,
                    members,
                    span: start.merge(right.span),
                });
            }
            if matches!(self.peek_kind(), TokenKind::Eof) {
                return self.error(left.span, "unclosed class block");
            }
            members.push(self.parse_member()?);
        }
    }

    fn parse_interface_block(&mut self) -> Result<InterfaceDecl, CompileError> {
        let interface_token = self.expect_simple(TokenKind::Interface, "`interface`")?;
        let generic_params = if matches!(self.peek_kind(), TokenKind::Gen) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };
        self.skip_newlines();
        let left = self.expect_simple(TokenKind::LBrace, "`{`")?;
        let mut methods = Vec::new();

        loop {
            self.skip_separators();
            if matches!(self.peek_kind(), TokenKind::RBrace) {
                let right = self.bump();
                return Ok(InterfaceDecl {
                    generic_params,
                    methods,
                    span: interface_token.span.merge(right.span),
                });
            }
            if matches!(self.peek_kind(), TokenKind::Eof) {
                return self.error(left.span, "unclosed interface block");
            }

            let start = self.peek().span;
            let generic_params = if matches!(self.peek_kind(), TokenKind::Gen) {
                self.parse_generic_params()?
            } else {
                Vec::new()
            };
            let return_ty = self.parse_type()?;
            self.expect_simple(TokenKind::Fn, "`fn`")?;
            let (name, name_span) = self.expect_ident()?;
            let params = self.parse_params()?;
            self.skip_newlines();
            if matches!(self.peek_kind(), TokenKind::LBrace) {
                return self.error_here("an interface method cannot have a body");
            }
            if matches!(self.peek_kind(), TokenKind::Init) {
                return self.error_here("only a constructor may have an `init` clause");
            }
            let span = start.merge(name_span);
            methods.push(MethodDecl {
                visibility: Visibility::Public,
                scope: Scope::Instance,
                generic_params,
                is_constructor: false,
                is_native: false,
                name,
                name_span,
                return_ty,
                resolved_return_ty: None,
                params,
                init_params: Vec::new(),
                body: None,
                span,
            });
        }
    }

    fn parse_member(&mut self) -> Result<Member, CompileError> {
        let start = self.peek().span;
        let visibility = self.parse_visibility()?;

        match self.peek_kind() {
            TokenKind::Fd => {
                self.bump();
                let scope = self.parse_scope()?;
                let ty = self.parse_type()?;
                let (name, name_span) = self.expect_ident()?;
                let span = start.merge(name_span);
                Ok(Member::Field(FieldDecl {
                    visibility,
                    scope,
                    ty,
                    name,
                    name_span,
                    resolved_ty: None,
                    span,
                }))
            }
            TokenKind::Inst | TokenKind::Stic => {
                let scope = self.parse_scope()?;
                let is_native = if matches!(self.peek_kind(), TokenKind::Native) {
                    self.bump();
                    true
                } else {
                    false
                };
                let generic_params = if matches!(self.peek_kind(), TokenKind::Gen) {
                    self.parse_generic_params()?
                } else {
                    Vec::new()
                };
                let return_ty = self.parse_type()?;
                self.expect_simple(TokenKind::Fn, "`fn`")?;

                let name_token = self.peek().clone();
                let (name, name_span, is_constructor) = match name_token.kind {
                    TokenKind::New => {
                        self.bump();
                        ("new".to_string(), name_token.span, true)
                    }
                    TokenKind::Ident(name) => {
                        self.bump();
                        (name, name_token.span, false)
                    }
                    _ => {
                        return self.error(name_token.span, "expected a method name after `fn`");
                    }
                };

                let params = self.parse_params()?;
                if is_constructor && is_native {
                    return self.error(
                        start.merge(name_span),
                        "a native method cannot be a constructor",
                    );
                }
                let mut init_params = Vec::new();
                let body = if is_constructor {
                    self.skip_newlines();
                    self.expect_simple(
                        TokenKind::Init,
                        "`init (me result)` after the constructor parameters",
                    )?;
                    self.skip_newlines();
                    init_params = self.parse_params()?;
                    self.skip_newlines();
                    Some(self.parse_block()?)
                } else {
                    self.skip_newlines();
                    if matches!(self.peek_kind(), TokenKind::Init) {
                        return self
                            .error_here("only the constructor `new` may have an `init` clause");
                    }
                    if is_native {
                        if matches!(self.peek_kind(), TokenKind::LBrace) {
                            return self.error_here("a native method must not have a body");
                        }
                        None
                    } else if matches!(self.peek_kind(), TokenKind::LBrace) {
                        Some(self.parse_block()?)
                    } else {
                        None
                    }
                };
                let span = match &body {
                    Some(body) => start.merge(body.span),
                    None => start.merge(name_span),
                };
                Ok(Member::Method(MethodDecl {
                    visibility,
                    scope,
                    generic_params,
                    is_constructor,
                    is_native,
                    name,
                    name_span,
                    return_ty,
                    resolved_return_ty: None,
                    params,
                    init_params,
                    body,
                    span,
                }))
            }
            _ => self.error_here(
                "expected `fd` (field) or a member scope (`inst`/`stic`) after visibility",
            ),
        }
    }

    fn parse_generic_params(&mut self) -> Result<Vec<String>, CompileError> {
        self.expect_simple(TokenKind::Gen, "`gen`")?;
        self.expect_simple(TokenKind::Lt, "`<`")?;
        let mut params = Vec::new();
        loop {
            let (name, _) = self.expect_ident()?;
            params.push(name);
            if matches!(self.peek_kind(), TokenKind::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        self.expect_simple(TokenKind::Gt, "`>`")?;
        Ok(params)
    }

    fn parse_visibility(&mut self) -> Result<Visibility, CompileError> {
        match self.peek_kind() {
            TokenKind::Pub => {
                self.bump();
                Ok(Visibility::Public)
            }
            TokenKind::Svi => {
                self.bump();
                Ok(Visibility::Protected)
            }
            TokenKind::Prt => {
                self.bump();
                Ok(Visibility::Private)
            }
            _ => self.error_here("expected `pub`, `svi`, or `prt` before a class member"),
        }
    }

    fn parse_scope(&mut self) -> Result<Scope, CompileError> {
        match self.peek_kind() {
            TokenKind::Inst => {
                self.bump();
                Ok(Scope::Instance)
            }
            TokenKind::Stic => {
                self.bump();
                Ok(Scope::Static)
            }
            _ => self.error_here("expected `inst` or `stic`"),
        }
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, CompileError> {
        self.expect_simple(TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();

        if !matches!(self.peek_kind(), TokenKind::RParen) {
            loop {
                let ty = self.parse_type()?;
                let (name, name_span) = self.expect_ident()?;
                let span = ty.span.merge(name_span);
                params.push(Param {
                    ty,
                    name,
                    name_span,
                    resolved_ty: None,
                    span,
                });
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    self.bump();
                    if matches!(self.peek_kind(), TokenKind::RParen) {
                        break;
                    }
                } else {
                    break;
                }
            }
        }

        self.expect_simple(TokenKind::RParen, "`)`")?;
        Ok(params)
    }

    fn parse_import(&mut self) -> Result<Import, CompileError> {
        let import_token = self.expect_simple(TokenKind::Import, "`import`")?;
        let (first, _) = self.expect_ident()?;
        let mut segments = vec![first];
        let mut end_span = self.tokens[self.pos - 1].span;

        while matches!(self.peek_kind(), TokenKind::Dot) {
            self.bump();
            let (segment, span) = self.expect_ident()?;
            segments.push(segment);
            end_span = span;
        }

        match self.peek_kind() {
            TokenKind::Newline | TokenKind::Semicolon => {
                self.bump();
            }
            TokenKind::Eof => {}
            _ => {
                return self.error_here("expected a newline or `;` after the import");
            }
        }

        Ok(Import {
            segments,
            span: import_token.span.merge(end_span),
        })
    }

    fn parse_block(&mut self) -> Result<Block, CompileError> {
        let left = self.expect_simple(TokenKind::LBrace, "`{`")?;
        let mut stmts = Vec::new();

        loop {
            self.skip_separators();
            if matches!(self.peek_kind(), TokenKind::RBrace) {
                let right = self.bump();
                return Ok(Block {
                    stmts,
                    span: left.span.merge(right.span),
                });
            }
            if matches!(self.peek_kind(), TokenKind::Eof) {
                return self.error(left.span, "unclosed block");
            }

            let stmt = self.parse_stmt()?;
            if stmt_needs_separator(&stmt.kind) {
                match self.peek_kind() {
                    TokenKind::Newline | TokenKind::Semicolon => {
                        self.bump();
                    }
                    TokenKind::RBrace | TokenKind::Eof => {}
                    _ => {
                        return self.error_here("expected a newline or `;` after the statement");
                    }
                }
            }
            stmts.push(stmt);
        }
    }

    fn starts_typed_declaration(&self) -> bool {
        if matches!(
            self.peek_kind(),
            TokenKind::Byte
                | TokenKind::Short
                | TokenKind::Int
                | TokenKind::Long
                | TokenKind::Float
                | TokenKind::Double
                | TokenKind::Bool
                | TokenKind::Str
                | TokenKind::Void
                | TokenKind::Me
        ) {
            return true;
        }
        if matches!(self.peek_kind(), TokenKind::LBracket) {
            let mut depth = 0usize;
            let mut index = self.pos;
            while let Some(token) = self.tokens.get(index) {
                match token.kind {
                    TokenKind::LBracket => depth += 1,
                    TokenKind::RBracket => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return matches!(
                                self.tokens.get(index + 1).map(|token| &token.kind),
                                Some(TokenKind::Ident(_))
                            );
                        }
                    }
                    TokenKind::Eof => return false,
                    _ => {}
                }
                index += 1;
            }
            return false;
        }
        if matches!(self.peek_kind(), TokenKind::Ident(_)) {
            if matches!(
                self.tokens.get(self.pos + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(_))
            ) {
                return true;
            }
            if matches!(
                self.tokens.get(self.pos + 1).map(|token| &token.kind),
                Some(TokenKind::Lt)
            ) {
                let mut depth = 0usize;
                let mut index = self.pos + 1;
                while let Some(token) = self.tokens.get(index) {
                    match token.kind {
                        TokenKind::Lt => depth += 1,
                        TokenKind::Gt => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                return matches!(
                                    self.tokens.get(index + 1).map(|token| &token.kind),
                                    Some(TokenKind::Ident(_))
                                );
                            }
                        }
                        TokenKind::Eof => return false,
                        _ => {}
                    }
                    index += 1;
                }
            }
            return false;
        }
        false
    }

    fn parse_stmt(&mut self) -> Result<Stmt, CompileError> {
        match self.peek_kind() {
            TokenKind::Var => self.parse_var_declaration(),
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::Return => self.parse_return(),
            TokenKind::LBrace => {
                let block = self.parse_block()?;
                let span = block.span;
                Ok(Stmt {
                    kind: StmtKind::Block(block),
                    span,
                })
            }
            TokenKind::Class => {
                self.error_here("class blocks are only allowed as the top-level declaration")
            }
            _ if self.starts_typed_declaration() => self.parse_typed_var_declaration(),
            _ => self.parse_simple_stmt(),
        }
    }

    fn parse_var_declaration(&mut self) -> Result<Stmt, CompileError> {
        let var_token = self.expect_simple(TokenKind::Var, "`var`")?;
        let (name, name_span) = self.expect_ident()?;
        self.expect_simple(TokenKind::Eq, "`=`")?;
        let init = self.parse_expression()?;
        let span = var_token.span.merge(init.span);
        Ok(Stmt {
            kind: StmtKind::Var(VarDecl {
                name,
                name_span,
                ty: None,
                init,
                resolved_ty: None,
            }),
            span,
        })
    }

    fn parse_typed_var_declaration(&mut self) -> Result<Stmt, CompileError> {
        let ty = self.parse_type()?;
        let start = ty.span;
        let (name, name_span) = self.expect_ident()?;
        self.expect_simple(TokenKind::Eq, "`=`")?;
        let init = self.parse_expression()?;
        let span = start.merge(init.span);
        Ok(Stmt {
            kind: StmtKind::Var(VarDecl {
                name,
                name_span,
                ty: Some(ty),
                init,
                resolved_ty: None,
            }),
            span,
        })
    }

    fn parse_type(&mut self) -> Result<TypeName, CompileError> {
        let token = self.peek().clone();
        let mut span = token.span;
        let kind = match &token.kind {
            TokenKind::Byte => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Byte)
            }
            TokenKind::Short => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Short)
            }
            TokenKind::Int => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Int)
            }
            TokenKind::Long => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Long)
            }
            TokenKind::Float => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Float)
            }
            TokenKind::Double => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Double)
            }
            TokenKind::Bool => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Bool)
            }
            TokenKind::Str => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Str)
            }
            TokenKind::Void => {
                self.bump();
                TypeNameKind::Primitive(PrimTy::Void)
            }
            TokenKind::Me => {
                self.bump();
                TypeNameKind::Me
            }
            TokenKind::LBracket => {
                self.bump();
                let element = self.parse_type()?;
                let right = self.expect_simple(TokenKind::RBracket, "`]`")?;
                span = span.merge(right.span);
                TypeNameKind::Array(Box::new(element))
            }
            TokenKind::Ident(name) => {
                let name = name.clone();
                self.bump();
                if matches!(self.peek_kind(), TokenKind::Lt) {
                    self.bump();
                    let mut args = Vec::new();
                    loop {
                        args.push(self.parse_type()?);
                        if matches!(self.peek_kind(), TokenKind::Comma) {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                    let right = self.expect_simple(TokenKind::Gt, "`>`")?;
                    span = span.merge(right.span);
                    TypeNameKind::Generic { name, args }
                } else {
                    TypeNameKind::Named(name)
                }
            }
            _ => return self.error(token.span, "expected a type"),
        };
        Ok(TypeName { kind, span })
    }

    fn parse_return(&mut self) -> Result<Stmt, CompileError> {
        let return_token = self.expect_simple(TokenKind::Return, "`return`")?;
        if matches!(
            self.peek_kind(),
            TokenKind::Newline | TokenKind::Semicolon | TokenKind::RBrace | TokenKind::Eof
        ) {
            return Ok(Stmt {
                kind: StmtKind::Return(None),
                span: return_token.span,
            });
        }
        let value = self.parse_expression()?;
        let span = return_token.span.merge(value.span);
        Ok(Stmt {
            kind: StmtKind::Return(Some(value)),
            span,
        })
    }

    fn parse_if(&mut self) -> Result<Stmt, CompileError> {
        let if_token = self.expect_simple(TokenKind::If, "`if`")?;
        self.expect_simple(TokenKind::LParen, "`(`")?;
        let cond = self.parse_expression()?;
        self.expect_simple(TokenKind::RParen, "`)`")?;
        self.skip_newlines();
        let then_block = self.parse_block()?;

        let saved = self.pos;
        self.skip_newlines();
        let else_block = if matches!(self.peek_kind(), TokenKind::Else) {
            self.bump();
            self.skip_newlines();
            Some(self.parse_block()?)
        } else {
            self.pos = saved;
            None
        };

        let span = if let Some(block) = &else_block {
            if_token.span.merge(block.span)
        } else {
            if_token.span.merge(then_block.span)
        };

        Ok(Stmt {
            kind: StmtKind::If {
                cond,
                then_block,
                else_block,
            },
            span,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, CompileError> {
        let while_token = self.expect_simple(TokenKind::While, "`while`")?;
        self.expect_simple(TokenKind::LParen, "`(`")?;
        let cond = self.parse_expression()?;
        self.expect_simple(TokenKind::RParen, "`)`")?;
        self.skip_newlines();
        let body = self.parse_block()?;
        Ok(Stmt {
            span: while_token.span.merge(body.span),
            kind: StmtKind::While { cond, body },
        })
    }

    fn parse_for(&mut self) -> Result<Stmt, CompileError> {
        let for_token = self.expect_simple(TokenKind::For, "`for`")?;
        self.expect_simple(TokenKind::LParen, "`(`")?;
        let cond = self.parse_expression()?;
        self.expect_simple(TokenKind::Comma, "`,`")?;
        let step = self.parse_simple_stmt()?;
        self.expect_simple(TokenKind::RParen, "`)`")?;
        self.skip_newlines();
        let body = self.parse_block()?;
        Ok(Stmt {
            span: for_token.span.merge(body.span),
            kind: StmtKind::For {
                cond,
                step: Box::new(step),
                body,
            },
        })
    }

    fn parse_simple_stmt(&mut self) -> Result<Stmt, CompileError> {
        let expr = self.parse_expression()?;
        let op = match self.peek_kind() {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::Add),
            TokenKind::MinusEq => Some(AssignOp::Sub),
            TokenKind::StarEq => Some(AssignOp::Mul),
            TokenKind::SlashEq => Some(AssignOp::Div),
            TokenKind::PercentEq => Some(AssignOp::Mod),
            _ => None,
        };

        if let Some(op) = op {
            self.bump();
            self.skip_newlines();
            let value = self.parse_expression()?;
            let span = expr.span.merge(value.span);
            Ok(Stmt {
                kind: StmtKind::Assign {
                    target: expr,
                    op,
                    value,
                },
                span,
            })
        } else {
            let span = expr.span;
            Ok(Stmt {
                kind: StmtKind::Expr(expr),
                span,
            })
        }
    }

    fn parse_expression(&mut self) -> Result<Expr, CompileError> {
        self.parse_or()
    }

    fn parse_binary_level(
        &mut self,
        next: ParseFn,
        to_op: fn(&TokenKind) -> Option<BinOp>,
    ) -> Result<Expr, CompileError> {
        let mut lhs = next(self)?;
        while let Some(op) = to_op(self.peek_kind()) {
            let op_span = self.peek().span;
            self.bump();
            self.skip_newlines();
            let rhs = next(self)?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                    op_span,
                },
                span,
                ty: None,
            };
        }
        Ok(lhs)
    }

    fn parse_or(&mut self) -> Result<Expr, CompileError> {
        self.parse_binary_level(Self::parse_and, |kind| match kind {
            TokenKind::OrOr => Some(BinOp::Or),
            _ => None,
        })
    }

    fn parse_and(&mut self) -> Result<Expr, CompileError> {
        self.parse_binary_level(Self::parse_equality, |kind| match kind {
            TokenKind::AndAnd => Some(BinOp::And),
            _ => None,
        })
    }

    fn parse_equality(&mut self) -> Result<Expr, CompileError> {
        self.parse_binary_level(Self::parse_comparison, |kind| match kind {
            TokenKind::EqEq => Some(BinOp::Eq),
            TokenKind::NotEq => Some(BinOp::Ne),
            _ => None,
        })
    }

    fn parse_comparison(&mut self) -> Result<Expr, CompileError> {
        self.parse_binary_level(Self::parse_additive, |kind| match kind {
            TokenKind::Lt => Some(BinOp::Lt),
            TokenKind::Le => Some(BinOp::Le),
            TokenKind::Gt => Some(BinOp::Gt),
            TokenKind::Ge => Some(BinOp::Ge),
            _ => None,
        })
    }

    fn parse_additive(&mut self) -> Result<Expr, CompileError> {
        self.parse_binary_level(Self::parse_multiplicative, |kind| match kind {
            TokenKind::Plus => Some(BinOp::Add),
            TokenKind::Minus => Some(BinOp::Sub),
            _ => None,
        })
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, CompileError> {
        self.parse_binary_level(Self::parse_unary, |kind| match kind {
            TokenKind::Star => Some(BinOp::Mul),
            TokenKind::Slash => Some(BinOp::Div),
            TokenKind::Percent => Some(BinOp::Mod),
            _ => None,
        })
    }

    fn parse_unary(&mut self) -> Result<Expr, CompileError> {
        let token = self.peek().clone();
        let op = match token.kind {
            TokenKind::Minus => Some(UnaryOp::Neg),
            TokenKind::Bang => Some(UnaryOp::Not),
            _ => None,
        };

        let Some(op) = op else {
            return self.parse_postfix();
        };

        self.bump();
        self.skip_newlines();
        let mut operand = self.parse_unary()?;
        let span = token.span.merge(operand.span);

        if op == UnaryOp::Neg {
            match &mut operand.kind {
                ExprKind::IntLit { value, .. } => {
                    *value = -*value;
                    operand.span = span;
                    return Ok(operand);
                }
                ExprKind::FloatLit { value, .. } => {
                    *value = -*value;
                    operand.span = span;
                    return Ok(operand);
                }
                _ => {}
            }
        }

        Ok(Expr {
            kind: ExprKind::Unary {
                op,
                expr: Box::new(operand),
            },
            span,
            ty: None,
        })
    }

    fn parse_postfix(&mut self) -> Result<Expr, CompileError> {
        let mut expr = self.parse_primary()?;
        loop {
            if matches!(self.peek_kind(), TokenKind::LParen) {
                self.bump();
                let mut args = Vec::new();
                if !matches!(self.peek_kind(), TokenKind::RParen) {
                    loop {
                        args.push(self.parse_expression()?);
                        if matches!(self.peek_kind(), TokenKind::Comma) {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                }
                let right = self.expect_simple(TokenKind::RParen, "`)`")?;
                let span = expr.span.merge(right.span);
                expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(expr),
                        args,
                        type_args: Vec::new(),
                        resolved: None,
                    },
                    span,
                    ty: None,
                };
            } else if matches!(self.peek_kind(), TokenKind::LBracket) {
                self.bump();
                let index = self.parse_expression()?;
                let right = self.expect_simple(TokenKind::RBracket, "`]`")?;
                let span = expr.span.merge(right.span);
                expr = Expr {
                    kind: ExprKind::Index {
                        object: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                    ty: None,
                };
            } else if matches!(self.peek_kind(), TokenKind::Dot) || self.next_non_newline_is_dot() {
                self.skip_newlines();
                self.expect_simple(TokenKind::Dot, "`.`")?;
                self.skip_newlines();
                let (name, name_span) = self.expect_member_name()?;
                let span = expr.span.merge(name_span);
                expr = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(expr),
                        name,
                        name_span,
                    },
                    span,
                    ty: None,
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, CompileError> {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::LBracket => {
                self.bump();
                self.parse_array_new(token.span)
            }
            TokenKind::IntLit(value, suffix) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::IntLit { value, suffix },
                    span: token.span,
                    ty: None,
                })
            }
            TokenKind::FloatLit(value, suffix) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::FloatLit { value, suffix },
                    span: token.span,
                    ty: None,
                })
            }
            TokenKind::StringLit(value) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::StrLit(value),
                    span: token.span,
                    ty: None,
                })
            }
            TokenKind::BoolLit(value) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::BoolLit(value),
                    span: token.span,
                    ty: None,
                })
            }
            TokenKind::Ident(name) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Ident(name),
                    span: token.span,
                    ty: None,
                })
            }
            TokenKind::Cuin => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Cuin,
                    span: token.span,
                    ty: None,
                })
            }
            TokenKind::Super => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Super,
                    span: token.span,
                    ty: None,
                })
            }
            TokenKind::LParen => {
                self.bump();
                let mut expr = self.parse_expression()?;
                let right = self.expect_simple(TokenKind::RParen, "`)`")?;
                expr.span = token.span.merge(right.span);
                Ok(expr)
            }
            _ => self.error(token.span, "expected an expression"),
        }
    }

    fn parse_array_new(&mut self, start: Span) -> Result<Expr, CompileError> {
        let element = self.parse_type()?;
        self.expect_simple(TokenKind::Comma, "`,`")?;
        let length = self.parse_expression()?;
        self.expect_simple(TokenKind::RBracket, "`]`")?;
        self.expect_simple(TokenKind::Colon, "`:`")?;

        let (init, end) = if matches!(self.peek_kind(), TokenKind::LBracket) {
            self.bump();
            let mut elements = Vec::new();
            if !matches!(self.peek_kind(), TokenKind::RBracket) {
                loop {
                    elements.push(self.parse_expression()?);
                    if matches!(self.peek_kind(), TokenKind::Comma) {
                        self.bump();
                    } else {
                        break;
                    }
                }
            }
            let right = self.expect_simple(TokenKind::RBracket, "`]`")?;
            (ArrayInit::List(elements), right.span)
        } else if matches!(self.peek_kind(), TokenKind::LParen) {
            self.bump();
            let (param, param_span) = self.expect_ident()?;
            self.expect_simple(TokenKind::Arrow, "`->`")?;
            let body = self.parse_block()?;
            let right = self.expect_simple(TokenKind::RParen, "`)`")?;
            (
                ArrayInit::Fill {
                    param,
                    param_span,
                    body,
                },
                right.span,
            )
        } else {
            return self.error_here("expected `[` or `(` after `:` in an array literal");
        };

        Ok(Expr {
            kind: ExprKind::ArrayNew {
                element,
                length: Box::new(length),
                init,
            },
            span: start.merge(end),
            ty: None,
        })
    }
}

fn stmt_needs_separator(kind: &StmtKind) -> bool {
    matches!(
        kind,
        StmtKind::Var(_) | StmtKind::Assign { .. } | StmtKind::Expr(_) | StmtKind::Return(_)
    )
}
