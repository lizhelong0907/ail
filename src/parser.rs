use std::sync::Arc;
use crate::ast::{InterfaceMember, Arm, Expr, Node, Pattern, Plan, TypeDecl, TypeExpr};
use crate::lexer::Tok;

pub struct Parser {
    toks: Vec<Tok>,
    lines: Vec<usize>,
    pos: usize,
    anon: usize,
}

fn flatten_lines(toks: Vec<Tok>) -> (Vec<Tok>, Vec<usize>) {
    // Drop newline tokens that occur inside brackets/parens; keep top-level newlines and line numbers.
    let mut out = Vec::new();
    let mut lines = Vec::new();
    let mut depth: i32 = 0;
    let mut line: usize = 1;
    for t in toks {
        match &t {
            Tok::LParen | Tok::LBracket | Tok::LBrace => { depth += 1; out.push(t); lines.push(line); }
            Tok::RParen | Tok::RBracket | Tok::RBrace => { depth -= 1; out.push(t); lines.push(line); }
            Tok::Newline => {
                if depth <= 0 { out.push(Tok::Newline); lines.push(line); }
                line += 1;
            }
            _ => { out.push(t); lines.push(line); }
        }
    }
    (out, lines)
}

impl Parser {
    pub fn new(toks: Vec<Tok>) -> Self {
        let (toks, lines) = flatten_lines(toks);
        Parser { toks, lines, pos: 0, anon: 0 }
    }

    fn line(&self) -> usize {
        self.lines.get(self.pos).copied().unwrap_or(1)
    }

    fn peek(&self) -> &Tok {
        self.toks.get(self.pos).unwrap_or(&Tok::Eof)
    }

    fn peek_at(&self, off: usize) -> &Tok {
        self.toks.get(self.pos + off).unwrap_or(&Tok::Eof)
    }

    fn next(&mut self) -> Tok {
        let t = self.peek().clone();
        if self.pos < self.toks.len() { self.pos += 1; }
        t
    }

    fn expect(&mut self, t: &Tok) -> Result<(), String> {
        if self.peek() == t { self.pos += 1; Ok(()) }
        else { Err(format!("expected {:?}, got {:?}", t, self.peek())) }
    }

    fn ident(&mut self) -> Result<String, String> {
        match self.next() {
            Tok::Ident(s) => Ok(s),
            other => Err(format!("expected identifier, got {:?}", other)),
        }
    }

    pub fn parse_plan(&mut self) -> Result<Plan, String> {
        let mut nodes = Vec::new();
        let mut uses = Vec::new();
        let mut types: Vec<TypeDecl> = Vec::new();
        loop {
            while matches!(self.peek(), Tok::Newline) { self.pos += 1; }
            if matches!(self.peek(), Tok::Eof) { break; }
            let line = self.line();
            if matches!(self.peek(), Tok::Ident(k) if k == "use") && matches!(self.peek_at(1), Tok::Str(_)) {
                self.pos += 1;
                let rel = match self.next() { Tok::Str(s) => s, _ => unreachable!() };
                let mut alias: Option<String> = None;
                if matches!(self.peek(), Tok::Ident(k) if k == "as") {
                    self.pos += 1;
                    alias = Some(self.ident()?);
                }
                uses.push((rel, line, alias));
                match self.peek() {
                    Tok::Newline => { self.pos += 1; }
                    Tok::Eof => break,
                    other => return Err(format!("expected end of line after use, got {:?}", other)),
                }
                continue;
            }
            if matches!(self.peek(), Tok::Ident(k) if k == "type")
                && matches!(self.peek_at(1), Tok::Ident(_))
                && matches!(self.peek_at(2), Tok::Eq)
            {
                self.pos += 1;
                let name = self.ident()?;
                self.expect(&Tok::Eq)?;
                let ty = self.parse_type()?;
                types.push(TypeDecl { name, ty, line });
                match self.peek() {
                    Tok::Newline => { self.pos += 1; }
                    Tok::Eof => break,
                    other => return Err(format!("expected end of line after type declaration, got {:?}", other)),
                }
                continue;
            }
            let node = if matches!(self.peek_at(1), Tok::Eq | Tok::Colon) {
                self.parse_node(line)?
            } else {
                let expr = self.parse_expr()?;
                self.anon += 1;
                Node { name: format!("_{}", self.anon), line, contract: None, expr }
            };
            nodes.push(node);
            match self.peek() {
                Tok::Newline => { self.pos += 1; }
                Tok::Eof => break,
                other => return Err(format!("expected end of line, got {:?}", other)),
            }
        }
        Ok(Plan { uses, nodes, types })
    }

    fn parse_node(&mut self, line: usize) -> Result<Node, String> {
        let name = self.ident()?;
        let contract = if matches!(self.peek(), Tok::Colon) {
            self.pos += 1;
            Some(self.parse_type()?)
        } else { None };
        self.expect(&Tok::Eq)?;
        let expr = self.parse_expr()?;
        Ok(Node { name, line, contract, expr })
    }

    // ---------- types ----------
    pub fn parse_type(&mut self) -> Result<TypeExpr, String> {
        let first = self.parse_type_atom()?;
        if !matches!(self.peek(), Tok::Pipe) { return Ok(first); }
        let mut parts = vec![first];
        while matches!(self.peek(), Tok::Pipe) {
            self.pos += 1;
            parts.push(self.parse_type_atom()?);
        }
        Ok(TypeExpr::Union(parts))
    }

    fn parse_type_atom(&mut self) -> Result<TypeExpr, String> {
        let name = self.ident()?;
        let mut ty = match name.as_str() {
            "any" => TypeExpr::Any,
            "number" => TypeExpr::Number,
            "string" => TypeExpr::String,
            "bytes" => TypeExpr::Bytes,
            "buffer" => TypeExpr::Buffer,
            "bool" => TypeExpr::Bool,
            "nil" => TypeExpr::Nil,
            "list" => {
                if matches!(self.peek(), Tok::Lt) {
                    self.pos += 1;
                    let inner = self.parse_type()?;
                    self.expect(&Tok::Gt)?;
                    TypeExpr::List(Some(Box::new(inner)))
                } else { TypeExpr::List(None) }
            }
            "map" => {
                if matches!(self.peek(), Tok::Lt) {
                    self.pos += 1;
                    let k = self.parse_type()?;
                    self.expect(&Tok::Comma)?;
                    let v = self.parse_type()?;
                    self.expect(&Tok::Gt)?;
                    TypeExpr::Map(Some((Box::new(k), Box::new(v))))
                } else { TypeExpr::Map(None) }
            }
            "record" | "interface" => {
                let is_iface = name == "interface";
                self.expect(&Tok::LBrace)?;
                if is_iface {
                    let mut members = Vec::new();
                    while !matches!(self.peek(), Tok::RBrace) {
                        if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
                        let f = self.ident()?;
                        if matches!(self.peek(), Tok::Colon) {
                            self.pos += 1;
                            let t = self.parse_type()?;
                            members.push(InterfaceMember::Field(f, t));
                        } else {
                            members.push(InterfaceMember::Embed(f));
                        }
                        if matches!(self.peek(), Tok::Comma) { self.pos += 1; }
                    }
                    self.expect(&Tok::RBrace)?;
                    TypeExpr::Interface(members)
                } else {
                    let mut fields = Vec::new();
                    while !matches!(self.peek(), Tok::RBrace) {
                        if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
                        let f = self.ident()?;
                        self.expect(&Tok::Colon)?;
                        let t = self.parse_type()?;
                        fields.push((f, t));
                        if matches!(self.peek(), Tok::Comma) { self.pos += 1; }
                    }
                    self.expect(&Tok::RBrace)?;
                    TypeExpr::Record(fields)
                }
            }
            "fn" => {
                self.expect(&Tok::LParen)?;
                let mut args = Vec::new();
                while !matches!(self.peek(), Tok::RParen) {
                    if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
                    args.push(self.parse_type()?);
                    if matches!(self.peek(), Tok::Comma) { self.pos += 1; }
                }
                self.expect(&Tok::RParen)?;
                self.expect(&Tok::Arrow)?;
                let ret = self.parse_type()?;
                TypeExpr::Fn(args, Box::new(ret))
            }
            other => TypeExpr::Named(other.to_string()),
        };
        // optional suffix(es): T?
        while matches!(self.peek(), Tok::Question) {
            self.pos += 1;
            ty = TypeExpr::Optional(Box::new(ty));
        }
        Ok(ty)
    }

    /// Parse one lambda parameter: `name` or `name: Type`.
    fn parse_lambda_param(&mut self) -> Result<(String, Option<TypeExpr>), String> {
        let name = self.ident()?;
        if matches!(self.peek(), Tok::Colon) {
            self.pos += 1;
            let ty = self.parse_type()?;
            return Ok((name, Some(ty)));
        }
        Ok((name, None))
    }

    fn split_params(ps: Vec<(String, Option<TypeExpr>)>) -> (Vec<String>, Vec<Option<TypeExpr>>) {
        let mut names = Vec::with_capacity(ps.len());
        let mut tys = Vec::with_capacity(ps.len());
        for (n, t) in ps { names.push(n); tys.push(t); }
        (names, tys)
    }

    // ---------- expressions ----------
    pub fn parse_expr(&mut self) -> Result<Expr, String> {
        // Lambda sugar has the lowest precedence so `when` arms/guards can still use `=>`.
        if let Tok::Ident(name) = self.peek().clone() {
            let not_kw = !matches!(name.as_str(), "fn" | "when" | "if" | "true" | "false" | "nil");
            if not_kw && matches!(self.peek_at(1), Tok::Arrow) {
                self.pos += 2;
                let body = self.parse_expr()?;
                return Ok(Expr::Lambda { params: vec![name], ptypes: vec![None], body: Box::new(body) });
            }
            if not_kw && matches!(self.peek_at(1), Tok::Colon) {
                // `x: Type => body`: try the typed single-parameter lambda form.
                let save = self.pos;
                self.pos += 2;
                if let Ok(ty) = self.parse_type() {
                    if matches!(self.peek(), Tok::Arrow) {
                        self.pos += 1;
                        let body = self.parse_expr()?;
                        return Ok(Expr::Lambda { params: vec![name], ptypes: vec![Some(ty)], body: Box::new(body) });
                    }
                }
                self.pos = save;
            }
        }
        if matches!(self.peek(), Tok::LParen) {
            let save = self.pos;
            self.pos += 1; // consume '('
            let mut params: Vec<(String, Option<TypeExpr>)> = Vec::new();
            let mut ok = true;
            loop {
                match self.peek() {
                    Tok::Ident(n) => {
                        let n = n.clone();
                        if matches!(self.peek_at(1), Tok::Colon) {
                            self.pos += 2;
                            match self.parse_type() {
                                Ok(ty) => { params.push((n, Some(ty))); }
                                Err(_) => { ok = false; break; }
                            }
                        } else {
                            params.push((n, None));
                            self.pos += 1;
                        }
                    }
                    _ => { ok = false; break; }
                }
                match self.peek() {
                    Tok::Comma => { self.pos += 1; }
                    Tok::RParen => { self.pos += 1; break; }
                    _ => { ok = false; break; }
                }
            }
            if ok
                && matches!(self.peek(), Tok::Arrow)
                && params.iter().all(|(p, _)| !matches!(p.as_str(), "fn" | "when" | "if" | "true" | "false" | "nil"))
            {
                self.pos += 1;
                let body = self.parse_expr()?;
                let (names, ptypes) = Self::split_params(params);
                return Ok(Expr::Lambda { params: names, ptypes, body: Box::new(body) });
            }
            self.pos = save;
        }
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Tok::OrOr) {
            self.pos += 1;
            let right = self.parse_and()?;
            left = Expr::Binary("||".into(), Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_cmp()?;
        while matches!(self.peek(), Tok::AndAnd) {
            self.pos += 1;
            let right = self.parse_cmp()?;
            left = Expr::Binary("&&".into(), Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_cmp(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_add()?;
        loop {
            let op = match self.peek() {
                Tok::EqEq => "==", Tok::NotEq => "!=", Tok::Lt => "<", Tok::Le => "<=",
                Tok::Gt => ">", Tok::Ge => ">=",
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_add()?;
            left = Expr::Binary(op.into(), Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_add(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_mul()?;
        loop {
            let op = match self.peek() { Tok::Plus => "+", Tok::Minus => "-", _ => break };
            self.pos += 1;
            let right = self.parse_mul()?;
            left = Expr::Binary(op.into(), Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek() { Tok::Star => "*", Tok::Slash => "/", Tok::Percent => "%", _ => break };
            self.pos += 1;
            let right = self.parse_unary()?;
            left = Expr::Binary(op.into(), Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Tok::Bang => { self.pos += 1; let e = self.parse_unary()?; Ok(Expr::Unary("!".into(), Box::new(e))) }
            Tok::Minus => { self.pos += 1; let e = self.parse_unary()?; Ok(Expr::Unary("-".into(), Box::new(e))) }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.peek() {
                Tok::LParen => {
                    self.pos += 1;
                    let args = self.parse_args(&Tok::RParen)?;
                    expr = Expr::Call(Box::new(expr), args);
                }
                Tok::LBracket => {
                    self.pos += 1;
                    let idx = self.parse_expr()?;
                    self.expect(&Tok::RBracket)?;
                    expr = Expr::Index(Box::new(expr), Box::new(idx));
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_pattern(&mut self) -> Result<Pattern, String> {
        let mut pat = match self.next() {
            Tok::Ident(name) if name == "_" => Pattern::Wild,
            Tok::Ident(name) if name == "true" => Pattern::Bool(true),
            Tok::Ident(name) if name == "false" => Pattern::Bool(false),
            Tok::Ident(name) if name == "nil" => Pattern::Nil,
            Tok::Ident(name) => Pattern::Bind(name, None),
            Tok::Int(i) => Pattern::Num(i as f64),
            Tok::Num(n) => Pattern::Num(n),
            Tok::Str(s) => Pattern::Str(s),
            Tok::LBracket => {
                let mut items = Vec::new();
                while !matches!(self.peek(), Tok::RBracket) {
                    if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
                    items.push(self.parse_pattern()?);
                }
                self.pos += 1;
                Pattern::List(items)
            }
            Tok::LBrace => {
                let mut fields = Vec::new();
                while !matches!(self.peek(), Tok::RBrace) {
                    if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
                    let key = match self.next() {
                        Tok::Ident(k) => k,
                        Tok::Str(k) => k,
                        other => return Err(format!("expected pattern key, got {:?}", other)),
                    };
                    self.expect(&Tok::Colon)?;
                    let p = self.parse_pattern()?;
                    fields.push((key, p));
                }
                self.pos += 1;
                Pattern::Map(fields)
            }
            other => return Err(format!("unexpected token in pattern: {:?}", other)),
        };
        if matches!(self.peek(), Tok::Colon) {
            self.pos += 1;
            let t = self.parse_type()?;
            pat = match pat {
                Pattern::Bind(n, _) => Pattern::Bind(n, Some(t)),
                Pattern::Wild => Pattern::Wild,
                _ => return Err("type annotation only allowed on binding patterns".into()),
            };
        }
        Ok(pat)
    }

    fn parse_args(&mut self, end: &Tok) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        while self.peek() != end {
            if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
            args.push(self.parse_expr()?);
        }
        self.pos += 1; // consume end
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Tok::Int(i) => Ok(Expr::Int(i)),
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Ident(name) => match name.as_str() {
                "let" => {
                    let var = self.ident()?;
                    self.expect(&Tok::Eq)?;
                    let val = self.parse_expr()?;
                    match self.next() {
                        Tok::Ident(k) if k == "in" => {}
                        other => return Err(format!("expected `in` after let binding, got {:?}", other)),
                    }
                    let body = self.parse_expr()?;
                    Ok(Expr::Let(var, Box::new(val), Box::new(body)))
                }
                "nil" => Ok(Expr::Nil),
                "true" => Ok(Expr::Bool(true)),
                "false" => Ok(Expr::Bool(false)),
                "when" => {
                    let subject = self.parse_expr()?;
                    self.expect(&Tok::LBrace)?;
                    let mut arms: Vec<Arm> = Vec::new();
                    loop {
                        while matches!(self.peek(), Tok::Comma) { self.pos += 1; }
                        if matches!(self.peek(), Tok::RBrace) { self.pos += 1; break; }
                        let pattern = self.parse_pattern()?;
                        let guard = if matches!(self.peek(), Tok::Ident(k) if k == "if") {
                            self.pos += 1;
                            Some(self.parse_expr()?)
                        } else { None };
                        self.expect(&Tok::Arrow)?;
                        let body = self.parse_expr()?;
                        arms.push(Arm { pattern, guard, body });
                    }
                    Ok(Expr::When { subject: Box::new(subject), arms })
                }
                "fn" => {
                    self.expect(&Tok::LParen)?;
                    let mut params: Vec<(String, Option<TypeExpr>)> = Vec::new();
                    while !matches!(self.peek(), Tok::RParen) {
                        if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
                        params.push(self.parse_lambda_param()?);
                    }
                    self.expect(&Tok::RParen)?;
                    self.expect(&Tok::Arrow)?;
                    let body = self.parse_expr()?;
                    let (names, ptypes) = Self::split_params(params);
                    Ok(Expr::Lambda { params: names, ptypes, body: Box::new(body) })
                }
                _ => {
                    let mut full = name;
                    while matches!(self.peek(), Tok::ColonColon) {
                        self.pos += 1;
                        let seg = self.ident()?;
                        full.push_str("::");
                        full.push_str(&seg);
                    }
                    Ok(Expr::Ident(full))
                }
            },
            Tok::LParen => {
                let e = self.parse_expr()?;
                self.expect(&Tok::RParen)?;
                Ok(e)
            }
            Tok::LBracket => {
                let items = self.parse_args(&Tok::RBracket)?;
                Ok(Expr::List(items))
            }
            Tok::LBrace => {
                let mut pairs = Vec::new();
                while !matches!(self.peek(), Tok::RBrace) {
                    if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
                    let key = match self.next() {
                        Tok::Ident(k) => k,
                        Tok::Str(k) => k,
                        other => return Err(format!("expected map key, got {:?}", other)),
                    };
                    if matches!(self.peek(), Tok::Eq) {
                        self.pos += 1;
                    } else {
                        self.expect(&Tok::Colon)?;
                    }
                    let val = self.parse_expr()?;
                    pairs.push((Arc::new(key), val));
                }
                self.pos += 1;
                Ok(Expr::Map(pairs))
            }
            Tok::Question => {
                // hole: ?{contract} or ?{contract, hint: "...", must: expr}
                self.expect(&Tok::LBrace)?;
                let starts_field = matches!(self.peek(), Tok::Ident(k) if k == "hint" || k == "must")
                    && matches!(self.peek_at(1), Tok::Colon);
                let contract = if starts_field { crate::ast::TypeExpr::Any } else { self.parse_type()? };
                let mut hint: Option<String> = None;
                let mut must: Option<Box<Expr>> = None;
                while !matches!(self.peek(), Tok::RBrace) {
                    if matches!(self.peek(), Tok::Comma) { self.pos += 1; continue; }
                    match self.next() {
                        Tok::Ident(k) if k == "hint" => {
                            self.expect(&Tok::Colon)?;
                            match self.next() {
                                Tok::Str(s) => hint = Some(s),
                                other => return Err(format!("hole hint must be a string, got {other:?}")),
                            }
                        }
                        Tok::Ident(k) if k == "must" => {
                            self.expect(&Tok::Colon)?;
                            must = Some(Box::new(self.parse_expr()?));
                        }
                        other => return Err(format!("unexpected hole annotation: {other:?}")),
                    }
                }
                self.expect(&Tok::RBrace)?;
                Ok(Expr::Hole { contract, hint, must })
            }
            other => Err(format!("unexpected token: {:?}", other)),
        }
    }
}

pub fn parse(src: &str) -> Result<Plan, String> {
    let toks = crate::lexer::tokenize(src)?;
    let mut p = Parser::new(toks);
    p.parse_plan().map_err(|msg| {
        if msg.starts_with("line ") { msg } else { format!("line {}: {msg}", p.line()) }
    })
}

#[allow(dead_code)]
pub fn parse_type_str(src: &str) -> Result<TypeExpr, String> {
    let toks = crate::lexer::tokenize(src)?;
    let mut p = Parser::new(toks);
    let t = p.parse_type()?;
    if !matches!(p.peek(), Tok::Eof) {
        return Err(format!("trailing tokens in type: {:?}", p.peek()));
    }
    Ok(t)
}

#[allow(dead_code)]
pub fn peek_is_eof(p: &Parser) -> bool { matches!(p.peek_at(0), Tok::Eof) }
