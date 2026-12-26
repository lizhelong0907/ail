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
    Lambda { params: Vec<String>, body: Box<Expr> },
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
pub enum TypeExpr {
    Any,
    Number,
    String,
    Bytes,
    Bool,
    Nil,
    List(Option<Box<TypeExpr>>),
    Map(Option<(Box<TypeExpr>, Box<TypeExpr>)>),
    Record(Vec<(String, TypeExpr)>),
    Union(Vec<TypeExpr>),
    Optional(Box<TypeExpr>),
}

impl TypeExpr {
    pub fn show(&self) -> String {
        match self {
            TypeExpr::Any => "any".into(),
            TypeExpr::Number => "number".into(),
            TypeExpr::String => "string".into(),
            TypeExpr::Bytes => "bytes".into(),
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
            TypeExpr::Union(ts) => ts.iter().map(|t| t.show()).collect::<Vec<_>>().join(" | "),
            TypeExpr::Optional(t) => format!("{}?", t.show()),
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
pub struct Plan {
    pub uses: Vec<(String, usize)>,
    pub nodes: Vec<Node>,
}
