use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::lexer::{LexedLine, Token, TokenKind};

pub fn parse_module(lines: &[LexedLine]) -> Result<Module, Diagnostic> {
    let mut p = Parser { lines, pos: 0 };
    p.parse_program()
}

struct Parser<'a> {
    lines: &'a [LexedLine],
    pos: usize,
}

struct LineCursor<'a> {
    line_num: usize,
    raw: &'a str,
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> LineCursor<'a> {
    fn new(ll: &'a LexedLine) -> Self {
        Self {
            line_num: ll.line_num,
            raw: &ll.raw,
            tokens: &ll.tokens,
            pos: 0,
        }
    }

    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn peek_n(&self, offset: usize) -> Option<&'a Token> {
        self.tokens.get(self.pos + offset)
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    fn next(&mut self) -> Option<&'a Token> {
        let t = self.tokens.get(self.pos);
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn err(&self, msg: impl Into<String>) -> Diagnostic {
        let col = self.peek().map(|t| t.span.col);
        Diagnostic::error(self.line_num, col, Some(self.raw.to_string()), msg)
    }

    fn expect_eof(&self) -> Result<(), Diagnostic> {
        if let Some(tok) = self.peek() {
            return Err(Diagnostic::error(
                self.line_num,
                Some(tok.span.col),
                Some(self.raw.to_string()),
                format!("Unexpected trailing token {:?}", tok.kind),
            ));
        }
        Ok(())
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), Diagnostic> {
        match self.next() {
            Some(Token {
                kind: TokenKind::Ident(s),
                span,
            }) => Ok((s.clone(), span.clone())),
            Some(t) => Err(Diagnostic::error(
                self.line_num,
                Some(t.span.col),
                Some(self.raw.to_string()),
                format!("Expected {}, found {:?}", what, t.kind),
            )),
            None => Err(self.err(format!("Expected {}, reached end of line", what))),
        }
    }

    fn expect_kind(&mut self, expected: TokenKind, desc: &str) -> Result<(), Diagnostic> {
        match self.next() {
            Some(t) if t.kind == expected => Ok(()),
            Some(t) => Err(Diagnostic::error(
                self.line_num,
                Some(t.span.col),
                Some(self.raw.to_string()),
                format!("Expected {}, found {:?}", desc, t.kind),
            )),
            None => Err(self.err(format!("Expected {}, reached end of line", desc))),
        }
    }

    fn expect_keyword(&mut self, kw: &str) -> Result<(), Diagnostic> {
        let (ident, span) = self.expect_ident(kw)?;
        if ident.eq_ignore_ascii_case(kw) {
            Ok(())
        } else {
            Err(Diagnostic::error(
                self.line_num,
                Some(span.col),
                Some(self.raw.to_string()),
                format!("Expected '{}', found '{}'", kw, ident),
            ))
        }
    }

    fn parse_fqname(&mut self) -> Result<String, Diagnostic> {
        let (first, _) = self.expect_ident("qualified name")?;
        let mut name = first;
        while matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Dot)) {
            self.next();
            let (seg, _) = self.expect_ident("identifier after '.'")?;
            name.push('.');
            name.push_str(&seg);
        }
        Ok(name)
    }

    fn parse_type(&mut self) -> Result<Type, Diagnostic> {
        let (ident, span) = self.expect_ident("type")?;
        let upper = ident.to_ascii_uppercase();
        match upper.as_str() {
            "I32" => Ok(Type::I32),
            "I64" => Ok(Type::I64),
            "F32" => Ok(Type::F32),
            "F64" => Ok(Type::F64),
            "BOOL" => Ok(Type::Bool),
            "BYTE" => Ok(Type::Byte),
            "CHAR" => Ok(Type::Char),
            "STR" => Ok(Type::Str),
            "OBJ" => Ok(Type::Obj),
            "VOID" => Ok(Type::Void),
            "REF" => {
                self.expect_kind(TokenKind::LAngle, "'<' after REF")?;
                let inner = self.parse_fqname()?;
                self.expect_kind(TokenKind::RAngle, "'>' after REF<...>")?;
                Ok(Type::Ref(inner))
            }
            "ARR" => {
                self.expect_kind(TokenKind::LAngle, "'<' after ARR")?;
                let elem = self.parse_type()?;
                self.expect_kind(TokenKind::RAngle, "'>' after ARR<...>")?;
                Ok(Type::Arr(Box::new(elem)))
            }
            _ => {
                // Allow bare class/DSECT name as a convenience in NEW/IS/etc.,
                // or reject unknown type? Returning Ref(fqname) lets `NEW o, Order` work too.
                let mut fq = ident;
                while matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Dot)) {
                    self.next();
                    let (seg, _) = self.expect_ident("identifier after '.'")?;
                    fq.push('.');
                    fq.push_str(&seg);
                }
                if fq.is_empty() {
                    return Err(Diagnostic::error(
                        self.line_num,
                        Some(span.col),
                        Some(self.raw.to_string()),
                        "Invalid type",
                    ));
                }
                Ok(Type::Ref(fq))
            }
        }
    }

    fn parse_literal(&mut self) -> Result<Literal, Diagnostic> {
        match self.next() {
            Some(Token { kind: TokenKind::IntLit(v), .. }) => Ok(Literal::Int(*v)),
            Some(Token { kind: TokenKind::LongLit(v), .. }) => Ok(Literal::Long(*v)),
            Some(Token { kind: TokenKind::FloatLit(v), .. }) => Ok(Literal::Float(*v)),
            Some(Token { kind: TokenKind::DoubleLit(v), .. }) => Ok(Literal::Double(*v)),
            Some(Token { kind: TokenKind::StrLit(s), .. }) => Ok(Literal::Str(s.clone())),
            Some(Token { kind: TokenKind::CharLit(c), .. }) => Ok(Literal::Char(*c)),
            Some(Token { kind: TokenKind::Ident(s), span }) => {
                if s.eq_ignore_ascii_case("TRUE") {
                    Ok(Literal::Bool(true))
                } else if s.eq_ignore_ascii_case("FALSE") {
                    Ok(Literal::Bool(false))
                } else if s.eq_ignore_ascii_case("NULL") {
                    Ok(Literal::Null)
                } else {
                    Err(Diagnostic::error(
                        self.line_num,
                        Some(span.col),
                        Some(self.raw.to_string()),
                        format!("Expected literal, found '{}'", s),
                    ))
                }
            }
            Some(t) => Err(Diagnostic::error(
                self.line_num,
                Some(t.span.col),
                Some(self.raw.to_string()),
                format!("Expected literal, found {:?}", t.kind),
            )),
            None => Err(self.err("Expected literal, reached end of line")),
        }
    }

    fn parse_immediate(&mut self) -> Result<Immediate, Diagnostic> {
        if let Some(Token { kind: TokenKind::Ident(s), .. }) = self.peek() {
            if s.eq_ignore_ascii_case("TRUE") {
                self.next();
                return Ok(Immediate::Lit(Literal::Bool(true)));
            } else if s.eq_ignore_ascii_case("FALSE") {
                self.next();
                return Ok(Immediate::Lit(Literal::Bool(false)));
            } else if s.eq_ignore_ascii_case("NULL") {
                self.next();
                return Ok(Immediate::Lit(Literal::Null));
            } else {
                let name = s.clone();
                self.next();
                return Ok(Immediate::ConstAlias(name));
            }
        }
        Ok(Immediate::Lit(self.parse_literal()?))
    }

    fn parse_arg_list(&mut self) -> Result<Vec<String>, Diagnostic> {
        self.expect_kind(TokenKind::LParen, "'('")?;
        let mut args = Vec::new();
        if !matches!(self.peek().map(|t| &t.kind), Some(TokenKind::RParen)) {
            loop {
                let (arg, _) = self.expect_ident("argument register")?;
                args.push(arg);
                if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Comma)) {
                    self.next();
                } else {
                    break;
                }
            }
        }
        self.expect_kind(TokenKind::RParen, "')'")?;
        Ok(args)
    }

    fn parse_optional_ret_hint(&mut self) -> Result<Option<Type>, Diagnostic> {
        if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Arrow)) {
            self.next();
            Ok(Some(self.parse_type()?))
        } else {
            Ok(None)
        }
    }
}

impl<'a> Parser<'a> {
    fn peek_line(&self) -> Option<&'a LexedLine> {
        self.lines.get(self.pos)
    }

    fn next_line(&mut self) -> Option<&'a LexedLine> {
        let l = self.lines.get(self.pos);
        if l.is_some() {
            self.pos += 1;
        }
        l
    }

    fn first_ident_upper(&self) -> Option<String> {
        let ll = self.peek_line()?;
        match ll.tokens.first().map(|t| &t.kind) {
            Some(TokenKind::Ident(s)) => Some(s.to_ascii_uppercase()),
            _ => None,
        }
    }

    fn parse_program(&mut self) -> Result<Module, Diagnostic> {
        // MODULE fqname
        let mod_line = self.next_line().ok_or_else(|| {
            Diagnostic::error(1, None, None, "Empty source file; expected MODULE declaration")
        })?;
        let mut c = LineCursor::new(mod_line);
        let mod_span = mod_line.tokens[0].span.clone();
        c.expect_keyword("MODULE")?;
        let mod_name = c.parse_fqname()?;
        c.expect_eof()?;

        let mut imports = Vec::new();
        let mut constants = Vec::new();
        let mut dsects = Vec::new();
        let mut procs = Vec::new();

        // Parse top-level sections: IMPORT, DSECT, module-level DC, CSECT, END
        while let Some(ll) = self.peek_line() {
            let first = self.first_ident_upper().unwrap_or_default();
            match first.as_str() {
                "IMPORT" => {
                    let ll = self.next_line().unwrap();
                    let mut c = LineCursor::new(ll);
                    let span = ll.tokens[0].span.clone();
                    c.expect_keyword("IMPORT")?;
                    let (alias, _) = c.expect_ident("import alias")?;
                    c.expect_kind(TokenKind::Eq, "'='")?;
                    let fqname = c.parse_fqname()?;
                    c.expect_eof()?;
                    imports.push(Import { alias, fqname, span });
                }
                "DSECT" => {
                    dsects.push(self.parse_dsect()?);
                }
                "CSECT" => {
                    self.next_line();
                    while let Some(kw) = self.first_ident_upper() {
                        if kw == "PROC" {
                            procs.push(self.parse_proc()?);
                        } else if kw == "END" || kw == "DSECT" || kw == "CSECT" {
                            break;
                        } else {
                            let bad = self.peek_line().unwrap();
                            return Err(Diagnostic::error(
                                bad.line_num,
                                Some(bad.tokens[0].span.col),
                                Some(bad.raw.clone()),
                                format!("Expected PROC or END inside CSECT, found '{}'", kw),
                            ));
                        }
                    }
                }
                "END" => {
                    let ll = self.next_line().unwrap();
                    let mut c = LineCursor::new(ll);
                    c.expect_keyword("END")?;
                    c.expect_eof()?;
                    break;
                }
                _ => {
                    // Check for module-level `NAME DC TYPE LITERAL`
                    if ll.tokens.len() >= 2 {
                        if let TokenKind::Ident(kw) = &ll.tokens[1].kind {
                            if kw.eq_ignore_ascii_case("DC") {
                                let ll = self.next_line().unwrap();
                                constants.push(self.parse_const_decl(ll)?);
                                continue;
                            }
                        }
                    }
                    return Err(Diagnostic::error(
                        ll.line_num,
                        Some(ll.tokens[0].span.col),
                        Some(ll.raw.clone()),
                        format!("Unexpected top-level directive '{}'", first),
                    ));
                }
            }
        }

        Ok(Module {
            name: mod_name,
            imports,
            constants,
            dsects,
            procs,
            span: mod_span,
        })
    }

    fn parse_const_decl(&self, ll: &LexedLine) -> Result<ConstDecl, Diagnostic> {
        let mut c = LineCursor::new(ll);
        let (name, span) = c.expect_ident("constant name")?;
        c.expect_keyword("DC")?;
        let ty = c.parse_type()?;
        let value = c.parse_literal()?;
        c.expect_eof()?;
        Ok(ConstDecl {
            name,
            ty,
            value,
            span,
            raw_line: ll.raw.clone(),
        })
    }

    fn parse_dsect(&mut self) -> Result<DSect, Diagnostic> {
        let hdr = self.next_line().unwrap();
        let mut c = LineCursor::new(hdr);
        let span = hdr.tokens[0].span.clone();
        c.expect_keyword("DSECT")?;
        let (name, _) = c.expect_ident("DSECT name")?;
        c.expect_eof()?;

        let mut fields = Vec::new();
        let mut constants = Vec::new();
        let mut closed = false;

        while let Some(ll) = self.next_line() {
            let mut c = LineCursor::new(ll);
            if let Some(Token {
                kind: TokenKind::Ident(s),
                ..
            }) = c.peek()
            {
                if s.eq_ignore_ascii_case("ENDSECT") {
                    c.next();
                    c.expect_eof()?;
                    closed = true;
                    break;
                }
            }
            let (fname, fspan) = c.expect_ident("field name")?;
            let (dir, dspan) = c.expect_ident("DS or DC")?;
            if dir.eq_ignore_ascii_case("DS") {
                let ty = c.parse_type()?;
                c.expect_eof()?;
                fields.push(FieldDecl {
                    name: fname,
                    ty,
                    span: fspan,
                    raw_line: ll.raw.clone(),
                });
            } else if dir.eq_ignore_ascii_case("DC") {
                let ty = c.parse_type()?;
                let value = c.parse_literal()?;
                c.expect_eof()?;
                constants.push(ConstDecl {
                    name: fname,
                    ty,
                    value,
                    span: fspan,
                    raw_line: ll.raw.clone(),
                });
            } else {
                return Err(Diagnostic::error(
                    ll.line_num,
                    Some(dspan.col),
                    Some(ll.raw.clone()),
                    format!("Expected DS or DC inside DSECT '{}', found '{}'", name, dir),
                ));
            }
        }

        if !closed {
            return Err(Diagnostic::error(
                span.line,
                Some(span.col),
                Some(hdr.raw.clone()),
                format!("Unterminated DSECT '{}' (missing ENDSECT)", name),
            ));
        }

        Ok(DSect {
            name,
            fields,
            constants,
            span,
        })
    }

    fn parse_proc(&mut self) -> Result<Proc, Diagnostic> {
        let hdr = self.next_line().unwrap();
        let mut c = LineCursor::new(hdr);
        let span = hdr.tokens[0].span.clone();
        c.expect_keyword("PROC")?;
        let (name, _) = c.expect_ident("procedure name")?;
        c.expect_kind(TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        if !matches!(c.peek().map(|t| &t.kind), Some(TokenKind::RParen)) {
            loop {
                let (pname, pspan) = c.expect_ident("parameter name")?;
                c.expect_kind(TokenKind::Colon, "':' after parameter name")?;
                let pty = c.parse_type()?;
                params.push(Param {
                    name: pname,
                    ty: pty,
                    span: pspan,
                });
                if matches!(c.peek().map(|t| &t.kind), Some(TokenKind::Comma)) {
                    c.next();
                } else {
                    break;
                }
            }
        }
        c.expect_kind(TokenKind::RParen, "')'")?;
        c.expect_kind(TokenKind::Arrow, "'->'")?;
        let ret_type = c.parse_type()?;
        c.expect_eof()?;

        let mut regs = Vec::new();
        let mut equs = Vec::new();
        let mut stmts = Vec::new();
        let mut closed = false;

        while let Some(ll) = self.next_line() {
            let mut c = LineCursor::new(ll);

            // Check ENDPROC
            if let Some(Token {
                kind: TokenKind::Ident(s),
                ..
            }) = c.peek()
            {
                if s.eq_ignore_ascii_case("ENDPROC") {
                    c.next();
                    c.expect_eof()?;
                    closed = true;
                    break;
                }
                if s.eq_ignore_ascii_case("REG") {
                    c.next();
                    loop {
                        let (rname, rspan) = c.expect_ident("register name")?;
                        c.expect_kind(TokenKind::Colon, "':' after register name")?;
                        let rty = c.parse_type()?;
                        regs.push(RegDecl {
                            name: rname,
                            ty: rty,
                            span: rspan,
                            raw_line: ll.raw.clone(),
                        });
                        if matches!(c.peek().map(|t| &t.kind), Some(TokenKind::Comma)) {
                            c.next();
                        } else {
                            break;
                        }
                    }
                    c.expect_eof()?;
                    continue;
                }
            }

            // Check `ALIAS EQU TARGET`
            if let (
                Some(Token { kind: TokenKind::Ident(_), .. }),
                Some(Token { kind: TokenKind::Ident(kw), .. }),
            ) = (c.peek(), c.peek_n(1))
            {
                if kw.eq_ignore_ascii_case("EQU") {
                    let (alias, aspan) = c.expect_ident("EQU alias")?;
                    c.next(); // EQU
                    let target = match c.peek() {
                        Some(Token { kind: TokenKind::Ident(s), .. })
                            if !s.eq_ignore_ascii_case("TRUE")
                                && !s.eq_ignore_ascii_case("FALSE")
                                && !s.eq_ignore_ascii_case("NULL") =>
                        {
                            let r = s.clone();
                            c.next();
                            EquTarget::Reg(r)
                        }
                        _ => EquTarget::Lit(c.parse_literal()?),
                    };
                    c.expect_eof()?;
                    equs.push(EquDecl {
                        alias,
                        target,
                        span: aspan,
                        raw_line: ll.raw.clone(),
                    });
                    continue;
                }
            }

            // Optional label: `IDENT :`
            let label = if let (
                Some(Token { kind: TokenKind::Ident(_), .. }),
                Some(Token { kind: TokenKind::Colon, .. }),
            ) = (c.peek(), c.peek_n(1))
            {
                let (lbl, _) = c.expect_ident("label")?;
                c.next(); // ':'
                Some(lbl)
            } else {
                None
            };

            let instr = if !c.is_eof() {
                Some(parse_instr(&mut c)?)
            } else {
                None
            };
            c.expect_eof()?;

            stmts.push(Stmt {
                label,
                instr,
                line: ll.line_num,
                raw_line: ll.raw.clone(),
            });
        }

        if !closed {
            return Err(Diagnostic::error(
                span.line,
                Some(span.col),
                Some(hdr.raw.clone()),
                format!("Unterminated PROC '{}' (missing ENDPROC)", name),
            ));
        }

        Ok(Proc {
            name,
            params,
            ret_type,
            regs,
            equs,
            stmts,
            span,
        })
    }
}

fn parse_instr(c: &mut LineCursor<'_>) -> Result<Instr, Diagnostic> {
    let (op_raw, op_span) = c.expect_ident("opcode")?;
    let op = op_raw.to_ascii_uppercase();

    match op.as_str() {
        "LDI" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let val = c.parse_immediate()?;
            Ok(Instr::Ldi { dst, val })
        }
        "MOV" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (src, _) = c.expect_ident("source register")?;
            Ok(Instr::Mov { dst, src })
        }
        "NEW" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let ty = c.parse_type()?;
            Ok(Instr::New { dst, ty })
        }
        "NEWARR" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let elem_ty = c.parse_type()?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (len, _) = c.expect_ident("length register")?;
            Ok(Instr::NewArr { dst, elem_ty, len })
        }
        "GETF" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (obj, _) = c.expect_ident("object register")?;
            c.expect_kind(TokenKind::Dot, "'.'")?;
            let (field, _) = c.expect_ident("field name")?;
            Ok(Instr::GetF { dst, obj, field })
        }
        "SETF" => {
            let (obj, _) = c.expect_ident("object register")?;
            c.expect_kind(TokenKind::Dot, "'.'")?;
            let (field, _) = c.expect_ident("field name")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (src, _) = c.expect_ident("source register")?;
            Ok(Instr::SetF { obj, field, src })
        }
        "GETS" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let fq = c.parse_fqname()?;
            let (class, field) = split_class_member(&fq, c)?;
            Ok(Instr::GetS { dst, class, field })
        }
        "SETS" => {
            let fq = c.parse_fqname()?;
            let (class, field) = split_class_member(&fq, c)?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (src, _) = c.expect_ident("source register")?;
            Ok(Instr::SetS { class, field, src })
        }
        "GETA" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (arr, _) = c.expect_ident("array register")?;
            c.expect_kind(TokenKind::LBracket, "'['")?;
            let (idx, _) = c.expect_ident("index register")?;
            c.expect_kind(TokenKind::RBracket, "']'")?;
            Ok(Instr::GetA { dst, arr, idx })
        }
        "SETA" => {
            let (arr, _) = c.expect_ident("array register")?;
            c.expect_kind(TokenKind::LBracket, "'['")?;
            let (idx, _) = c.expect_ident("index register")?;
            c.expect_kind(TokenKind::RBracket, "']'")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (src, _) = c.expect_ident("source register")?;
            Ok(Instr::SetA { arr, idx, src })
        }
        "LEN" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (arr, _) = c.expect_ident("array register")?;
            Ok(Instr::Len { dst, arr })
        }
        "ADD" | "SUB" | "MUL" | "DIV" | "REM" | "AND" | "OR" | "XOR" | "SHL" | "SHR" | "USHR" => {
            let binop = match op.as_str() {
                "ADD" => BinOp::Add,
                "SUB" => BinOp::Sub,
                "MUL" => BinOp::Mul,
                "DIV" => BinOp::Div,
                "REM" => BinOp::Rem,
                "AND" => BinOp::And,
                "OR" => BinOp::Or,
                "XOR" => BinOp::Xor,
                "SHL" => BinOp::Shl,
                "SHR" => BinOp::Shr,
                "USHR" => BinOp::Ushr,
                _ => unreachable!(),
            };
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (a, _) = c.expect_ident("first operand register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (b, _) = c.expect_ident("second operand register")?;
            Ok(Instr::BinOp { op: binop, dst, a, b })
        }
        "NEG" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (src, _) = c.expect_ident("source register")?;
            Ok(Instr::Neg { dst, src })
        }
        "CAST" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (src, _) = c.expect_ident("source register")?;
            Ok(Instr::Cast { dst, src })
        }
        "IS" => {
            let (dst, _) = c.expect_ident("destination register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (src, _) = c.expect_ident("source register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let ty = c.parse_type()?;
            Ok(Instr::Is { dst, src, ty })
        }
        "B" => {
            let (target, _) = c.expect_ident("branch target label")?;
            Ok(Instr::Branch { target })
        }
        "BEQ" | "BNE" | "BLT" | "BLE" | "BGT" | "BGE" => {
            let cond = match op.as_str() {
                "BEQ" => Cond::Eq,
                "BNE" => Cond::Ne,
                "BLT" => Cond::Lt,
                "BLE" => Cond::Le,
                "BGT" => Cond::Gt,
                "BGE" => Cond::Ge,
                _ => unreachable!(),
            };
            let (a, _) = c.expect_ident("first operand register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (b, _) = c.expect_ident("second operand register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (target, _) = c.expect_ident("branch target label")?;
            Ok(Instr::CondBranch { cond, a, b, target })
        }
        "BNULL" | "BNNULL" => {
            let (reg, _) = c.expect_ident("register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (target, _) = c.expect_ident("branch target label")?;
            Ok(Instr::NullBranch {
                is_null: op == "BNULL",
                reg,
                target,
            })
        }
        "CALLS" => {
            let dst = if matches!(c.peek_n(1).map(|t| &t.kind), Some(TokenKind::Eq)) {
                let (d, _) = c.expect_ident("destination register")?;
                c.next(); // '='
                Some(d)
            } else {
                None
            };
            let fq = c.parse_fqname()?;
            let (class, method) = split_class_member(&fq, c)?;
            let args = c.parse_arg_list()?;
            let ret_hint = c.parse_optional_ret_hint()?;
            Ok(Instr::CallS {
                dst,
                class,
                method,
                args,
                ret_hint,
            })
        }
        "CALLV" | "CALLI" => {
            let dst = if matches!(c.peek_n(1).map(|t| &t.kind), Some(TokenKind::Eq)) {
                let (d, _) = c.expect_ident("destination register")?;
                c.next(); // '='
                Some(d)
            } else {
                None
            };
            let (obj, _) = c.expect_ident("receiver object register")?;
            c.expect_kind(TokenKind::Dot, "'.'")?;
            let (method, _) = c.expect_ident("method name")?;
            let args = c.parse_arg_list()?;
            let ret_hint = c.parse_optional_ret_hint()?;
            if op == "CALLV" {
                Ok(Instr::CallV {
                    dst,
                    obj,
                    method,
                    args,
                    ret_hint,
                })
            } else {
                Ok(Instr::CallI {
                    dst,
                    obj,
                    method,
                    args,
                    ret_hint,
                })
            }
        }
        "INIT" => {
            let (obj, _) = c.expect_ident("object register")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let args = c.parse_arg_list()?;
            Ok(Instr::Init { obj, args })
        }
        "RET" => {
            let val = if !c.is_eof() {
                let (r, _) = c.expect_ident("return value register")?;
                Some(r)
            } else {
                None
            };
            Ok(Instr::Ret { val })
        }
        "TRY" => {
            let (start_label, _) = c.expect_ident("start label")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let (end_label, _) = c.expect_ident("end label")?;
            c.expect_kind(TokenKind::Comma, "','")?;
            let ex_type = c.parse_fqname()?;
            c.expect_kind(TokenKind::Arrow, "'->'")?;
            let (handler_label, _) = c.expect_ident("handler label")?;
            Ok(Instr::Try {
                start_label,
                end_label,
                ex_type,
                handler_label,
            })
        }
        "CATCH" => {
            let (dst, _) = c.expect_ident("exception destination register")?;
            Ok(Instr::Catch { dst })
        }
        "THROW" => {
            let (src, _) = c.expect_ident("exception register")?;
            Ok(Instr::Throw { src })
        }
        _ => Err(Diagnostic::error(
            c.line_num,
            Some(op_span.col),
            Some(c.raw.to_string()),
            format!("Unknown opcode '{}'", op_raw),
        )),
    }
}

fn split_class_member(fq: &str, c: &LineCursor<'_>) -> Result<(String, String), Diagnostic> {
    if let Some(dot) = fq.rfind('.') {
        Ok((fq[..dot].to_string(), fq[dot + 1..].to_string()))
    } else {
        Err(c.err(format!(
            "Expected 'Class.member', found '{}' without '.'",
            fq
        )))
    }
}
