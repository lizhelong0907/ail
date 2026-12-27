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
        Expr::Call(f, args) => format!("{}({})", format_expr(f), args.iter().map(format_expr).collect::<Vec<_>>().join(", ")),
        Expr::Index(a, b) => format!("{}[{}]", format_expr(a), format_expr(b)),
        Expr::Unary(op, e) => format!("({op}{})", format_expr(e)),
        Expr::Binary(op, a, b) => format!("({} {op} {})", format_expr(a), format_expr(b)),
        Expr::Lambda { params, ptypes, body } => {
            let ps: Vec<String> = params.iter().enumerate().map(|(i, p)| {
                match ptypes.get(i).and_then(|t| t.as_ref()) {
                    Some(t) => format!("{p}: {}", t.show()),
                    None => p.clone(),
                }
            }).collect();
            if ps.is_empty() { format!("fn() => ({})", format_expr(body)) }
            else if ps.len() == 1 { format!("{} => ({})", ps[0], format_expr(body)) }
            else { format!("({}) => ({})", ps.join(", "), format_expr(body)) }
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

pub fn format_plan(plan: &Plan) -> String {
    let mut out = String::new();
    for (rel, _, alias) in &plan.uses {
        match alias {
            Some(a) => out.push_str(&format!("use {} as {}\n", fmt_quote(rel), a)),
            None => out.push_str(&format!("use {}\n", fmt_quote(rel))),
        }
    }
    for t in &plan.types {
        out.push_str(&format!("type {} = {}\n", t.name, t.ty.show()));
    }
    for n in &plan.nodes {
        match &n.contract {
            Some(t) => out.push_str(&format!("{}: {} = {}\n", n.name, t.show(), format_expr(&n.expr))),
            None => out.push_str(&format!("{} = {}\n", n.name, format_expr(&n.expr))),
        }
    }
    out
}
