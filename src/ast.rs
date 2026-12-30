use std::sync::Arc;
#[derive(Debug, Clone)]
pub enum Expr {
    Nil,
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(String),
    Ident(String),
    List(Vec<Expr>),
    Map(Vec<(Arc<String>, Expr)>),
    Call(Box<Expr>, Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Unary(String, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    /// Lambda parameters with optional type annotations: `(x: number, y) => ...`.
    Lambda { params: Vec<String>, ptypes: Vec<Option<TypeExpr>>, body: Box<Expr> },
    Hole { contract: TypeExpr, hint: Option<String>, must: Option<Box<Expr>> },
    When { subject: Box<Expr>, arms: Vec<Arm> },
    Let(String, Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Wild,
    Bind(String, Option<TypeExpr>),
    Num(f64),
    Str(String),
    Bool(bool),
    Nil,
    List(Vec<Pattern>),
    Map(Vec<(String, Pattern)>),
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InterfaceMember {
    /// A function-typed field: `name: fn(...) => ...`.
    Field(String, TypeExpr),
    /// An embedded interface reference: bare type name, flattened during resolution.
    Embed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeExpr {
    Any,
    Number,
    String,
    Bytes,
    Buffer,
    Bool,
    Nil,
    List(Option<Box<TypeExpr>>),
    Map(Option<(Box<TypeExpr>, Box<TypeExpr>)>),
    Record(Vec<(String, TypeExpr)>),
    Interface(Vec<InterfaceMember>),
    Fn(Vec<TypeExpr>, Box<TypeExpr>),
    Union(Vec<TypeExpr>),
    Optional(Box<TypeExpr>),
    Named(String),
}

impl TypeExpr {
    pub fn show(&self) -> String {
        match self {
            TypeExpr::Any => "any".into(),
            TypeExpr::Number => "number".into(),
            TypeExpr::String => "string".into(),
            TypeExpr::Bytes => "bytes".into(),
            TypeExpr::Buffer => "buffer".into(),
            TypeExpr::Bool => "bool".into(),
            TypeExpr::Nil => "nil".into(),
            TypeExpr::List(None) => "list".into(),
            TypeExpr::List(Some(t)) => format!("list<{}>", t.show()),
            TypeExpr::Map(None) => "map".into(),
            TypeExpr::Map(Some((k, v))) => format!("map<{}, {}>", k.show(), v.show()),
            TypeExpr::Record(fs) => {
                let inner: Vec<String> = fs.iter().map(|(k, t)| format!("{}: {}", k, t.show())).collect();
                format!("record{{{}}}", inner.join(", "))
            }
            TypeExpr::Interface(members) => {
                let inner: Vec<String> = members.iter().map(|m| match m {
                    InterfaceMember::Field(k, t) => format!("{}: {}", k, t.show()),
                    InterfaceMember::Embed(n) => n.clone(),
                }).collect();
                format!("interface{{{}}}", inner.join(", "))
            }
            TypeExpr::Fn(args, ret) => {
                let args: Vec<String> = args.iter().map(|t| t.show()).collect();
                format!("fn({}) => {}", args.join(", "), ret.show())
            }
            TypeExpr::Union(ts) => ts.iter().map(|t| t.show()).collect::<Vec<_>>().join(" | "),
            TypeExpr::Optional(t) => format!("{}?", t.show()),
            TypeExpr::Named(n) => n.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub line: usize,
    pub contract: Option<TypeExpr>,
    pub expr: Expr,
}

#[derive(Debug, Clone)]
pub struct TypeDecl {
    pub name: String,
    pub ty: TypeExpr,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub uses: Vec<(String, usize, Option<String>)>,
    pub nodes: Vec<Node>,
    pub types: Vec<TypeDecl>,
}

fn fmt_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn fmt_key(k: &str) -> String {
    let simple = !k.is_empty()
        && k.chars().next().map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false)
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !matches!(k, "when" | "let" | "in" | "true" | "false" | "nil" | "number" | "string" | "bool" | "bytes" | "list" | "map" | "record" | "any" | "fn");
    if simple { k.to_string() } else { fmt_quote(k) }
}

fn fmt_pattern(p: &Pattern) -> String {
    match p {
        Pattern::Wild => "_".into(),
        Pattern::Bind(n, None) => n.clone(),
        Pattern::Bind(n, Some(t)) => format!("{n}: {}", t.show()),
        Pattern::Num(n) => {
            if n.fract() == 0.0 { format!("{}", *n as i64) } else { format!("{n}") }
        }
        Pattern::Str(s) => fmt_quote(s),
        Pattern::Bool(b) => b.to_string(),
        Pattern::Nil => "nil".into(),
        Pattern::List(xs) => format!("[{}]", xs.iter().map(fmt_pattern).collect::<Vec<_>>().join(", ")),
        Pattern::Map(fs) => format!("{{{}}}", fs.iter().map(|(k, p)| format!("{}: {}", fmt_key(k), fmt_pattern(p))).collect::<Vec<_>>().join(", ")),
    }
}

fn op_prec(op: &str) -> u8 {
    match op {
        "||" => 1,
        "&&" => 2,
        "==" | "!=" | "<" | "<=" | ">" | ">=" => 3,
        "+" | "-" => 4,
        "*" | "/" | "%" => 5,
        _ => 0,
    }
}

const PREC_UNARY: u8 = 6;
const PREC_POSTFIX: u8 = 7;
const PREC_ATOM: u8 = 8;

fn expr_prec(e: &Expr) -> u8 {
    match e {
        Expr::Binary(op, _, _) => op_prec(op),
        Expr::Unary(_, _) => PREC_UNARY,
        Expr::Call(_, _) | Expr::Index(_, _) => PREC_POSTFIX,
        Expr::Lambda { .. } | Expr::Let(_, _, _) | Expr::When { .. } | Expr::Hole { .. } => 0,
        _ => PREC_ATOM,
    }
}

/// Print `e`, parenthesising only where a lower-precedence child would be misparsed.
fn fmt_expr_at(e: &Expr, need_prec: u8, right_of: Option<u8>) -> String {
    let p = expr_prec(e);
    let parens = if let Some(parent) = right_of {
        p < parent || (p == parent && parent > 0)
    } else {
        p < need_prec
    };
    let s = format_expr(e);
    if parens { format!("({s})") } else { s }
}

pub fn format_expr(e: &Expr) -> String {
    match e {
        Expr::Nil => "nil".into(),
        Expr::Bool(b) => b.to_string(),
        Expr::Int(i) => i.to_string(),
        Expr::Num(n) => {
            let s = format!("{n}");
            if n.is_finite() && !s.contains('.') && !s.contains('e') && !s.contains('E') { format!("{s}.0") } else { s }
        }
        Expr::Str(s) => fmt_quote(s),
        Expr::Ident(s) => s.clone(),
        Expr::List(xs) => format!("[{}]", xs.iter().map(format_expr).collect::<Vec<_>>().join(", ")),
        Expr::Map(ps) => format!("{{{}}}", ps.iter().map(|(k, v)| format!("{}: {}", fmt_key(k), format_expr(v))).collect::<Vec<_>>().join(", ")),
        Expr::Call(f, args) => format!("{}({})", fmt_expr_at(f, PREC_POSTFIX, None), args.iter().map(format_expr).collect::<Vec<_>>().join(", ")),
        Expr::Index(a, b) => format!("{}[{}]", fmt_expr_at(a, PREC_POSTFIX, None), format_expr(b)),
        Expr::Unary(op, e) => format!("{op}{}", fmt_expr_at(e, PREC_UNARY, None)),
        Expr::Binary(op, a, b) => {
            let p = op_prec(op);
            // left-associative: a same-precedence left child needs no parens, a same-precedence
            // right child does (`a - (b - c)`); both sides parenthesise lower-precedence children.
            format!("{} {op} {}", fmt_expr_at(a, p, None), fmt_expr_at(b, 0, Some(p)))
        }
        Expr::Lambda { params, ptypes, body } => {
            let ps: Vec<String> = params.iter().enumerate().map(|(i, p)| {
                match ptypes.get(i).and_then(|t| t.as_ref()) {
                    Some(t) => format!("{p}: {}", t.show()),
                    None => p.clone(),
                }
            }).collect();
            let b = wrap_lambda_body(body);
            if ps.is_empty() { format!("fn() => {b}") }
            else if ps.len() == 1 { format!("{} => {b}", ps[0]) }
            else { format!("({}) => {b}", ps.join(", ")) }
        }
        Expr::Hole { contract, hint, must } => {
            let mut parts = vec![contract.show()];
            if let Some(h) = hint { parts.push(format!("hint: {}", fmt_quote(h))); }
            if let Some(m) = must { parts.push(format!("must: {}", format_expr(m))); }
            format!("?{{{}}}", parts.join(", "))
        }
        Expr::When { subject, arms } => {
            let arms_s: Vec<String> = arms.iter().map(|a| {
                let g = match &a.guard { Some(g) => format!(" if {}", format_expr(g)), None => String::new() };
                format!("{}{} => {}", fmt_pattern(&a.pattern), g, format_expr(&a.body))
            }).collect();
            format!("when {} {{ {} }}", format_expr(subject), arms_s.join(", "))
        }
        Expr::Let(name, val, body) => format!("(let {name} = {} in {})", format_expr(val), format_expr(body)),
    }
}

/// A lambda body keeps parentheses when it is not a single atom or closed form, matching the
/// historical formatter output (`x => (x + 1)`, `fn() => (nil)`), while `let`/`when` already
/// delimit themselves and `x => (let ... in ...)` is noise.
fn wrap_lambda_body(body: &Expr) -> String {
    match body {
        Expr::Let(_, _, _) | Expr::When { .. } => format_expr(body),
        _ => format!("({})", format_expr(body)),
    }
}

#[derive(Debug, Clone)]
pub struct Comment {
    /// 1-based source line of the comment.
    pub line: usize,
    /// Comment text from `#` to end of line (trailing whitespace trimmed).
    pub text: String,
    /// True when code precedes the comment on its line.
    pub trailing: bool,
}

/// Scan `src` the way the lexer does and collect every `#` comment with its source line.
pub fn extract_comments(src: &str) -> Vec<Comment> {
    let mut out = Vec::new();
    let mut chars = src.char_indices().peekable();
    let mut line = 1usize;
    let mut in_str = false;
    let mut esc = false;
    let mut has_code = false;
    while let Some((idx, c)) = chars.next() {
        if in_str {
            if esc { esc = false; }
            else if c == '\\' { esc = true; }
            else if c == '"' { in_str = false; }
            else if c == '\n' { line += 1; }
            has_code = true;
            continue;
        }
        match c {
            '"' => { in_str = true; has_code = true; }
            '\n' => { line += 1; has_code = false; }
            '#' => {
                let start = idx;
                let mut end = idx + c.len_utf8();
                while let Some(&(j, c2)) = chars.peek() {
                    if c2 == '\n' { break; }
                    chars.next();
                    end = j + c2.len_utf8();
                }
                let text = src[start..end].trim_end().to_string();
                out.push(Comment { line, text, trailing: has_code });
            }
            ' ' | '\t' | '\r' => {}
            _ => has_code = true,
        }
    }
    out
}

fn blank_lines_between(src: &str, after: usize, before: usize) -> bool {
    // True when some line in (after, before) is empty or whitespace-only.
    let mut n = 0usize;
    for l in src.lines() {
        n += 1;
        if n <= after { continue; }
        if n >= before { break; }
        if l.trim().is_empty() { return true; }
    }
    false
}

/// Canonical plan format that keeps the source's comments: full-line comments stay attached to
/// the statement they precede, a trailing comment on a statement's line stays inline, and blank
/// lines between statements collapse to at most one. Comments after the last statement are
/// emitted at the end. `format_plan(plan)` is this with no comments and no source.
pub fn format_plan_with_comments(plan: &Plan, src: &str) -> String {
    let comments = extract_comments(src);
    let mut stmts: Vec<(usize, String)> = Vec::new();
    for (rel, line, alias) in &plan.uses {
        let t = match alias {
            Some(a) => format!("use {} as {}", fmt_quote(rel), a),
            None => format!("use {}", fmt_quote(rel)),
        };
        stmts.push((*line, t));
    }
    for t in &plan.types {
        stmts.push((t.line, format!("type {} = {}", t.name, t.ty.show())));
    }
    for n in &plan.nodes {
        let t = match &n.contract {
            Some(t) => format!("{}: {} = {}", n.name, t.show(), format_expr(&n.expr)),
            None => format!("{} = {}", n.name, format_expr(&n.expr)),
        };
        stmts.push((n.line, t));
    }
    // assign each comment to the first statement that starts on/after its line
    let mut leading: Vec<Vec<Comment>> = vec![Vec::new(); stmts.len()];
    let mut inline_at: Vec<Option<Comment>> = vec![None; stmts.len()];
    let mut tail: Vec<Comment> = Vec::new();
    for c in comments {
        let mut placed = false;
        for (i, (line, _)) in stmts.iter().enumerate() {
            if *line == c.line && c.trailing {
                inline_at[i] = Some(c.clone());
                placed = true;
                break;
            }
            if *line > c.line {
                leading[i].push(c.clone());
                placed = true;
                break;
            }
        }
        if !placed { tail.push(c); }
    }
    let mut out = String::new();
    let mut prev_line = 0usize;
    let sep = |out: &mut String, prev: &mut usize, line: usize| {
        if *prev > 0 && blank_lines_between(src, *prev, line) { out.push('\n'); }
        *prev = line;
    };
    for (i, (line, text)) in stmts.iter().enumerate() {
        if let Some(c) = &leading[i].first() {
            sep(&mut out, &mut prev_line, c.line);
            for (j, c) in leading[i].iter().enumerate() {
                if j > 0 && blank_lines_between(src, leading[i][j - 1].line, c.line) { out.push('\n'); }
                out.push_str(&c.text);
                out.push('\n');
                prev_line = c.line;
            }
            sep(&mut out, &mut prev_line, *line);
        } else {
            sep(&mut out, &mut prev_line, *line);
        }
        out.push_str(text);
        if let Some(c) = &inline_at[i] {
            out.push_str("  ");
            out.push_str(&c.text);
        }
        out.push('\n');
        prev_line = *line;
    }
    for (j, c) in tail.iter().enumerate() {
        if j > 0 && blank_lines_between(src, tail[j - 1].line, c.line) { out.push('\n'); }
        else if j == 0 && !stmts.is_empty() && blank_lines_between(src, prev_line, c.line) { out.push('\n'); }
        out.push_str(&c.text);
        out.push('\n');
    }
    out
}
