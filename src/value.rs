use std::collections::BTreeMap;
use std::sync::Arc;

use crate::ast::{Expr, Pattern, TypeExpr};
use crate::eval::AilError;

#[derive(Debug, Clone)]
pub enum Op {
    Const(u32),
    Param(u32),
    Captured(u32),
    Slot(u32),
    SelfRef,
    Global(u32),
    Builtin(u32),
    List(u32),
    Map(u32),
    Index,
    Unary(&'static str),
    Binary(&'static str),
    JumpIfFalse(u32),
    JumpIfTrue(u32),
    Jump(u32),
    Pop,
    Call(u32),
    CallBuiltin(u32, u32),
    Hole(TypeExpr),
    WhenEnter,
    WhenEnd(u32),
    WhenNoMatch,
    Pattern(u32, u32, u32), // pattern idx, fail target, binding count
    PopSlots(u32),
}

#[derive(Clone)]
pub struct Proto {
    pub ops: Vec<Op>,
    pub consts: Vec<Value>,
    pub names: Vec<String>,
    pub patterns: Vec<Pattern>,
}

#[derive(Clone)]
pub struct Lambda {
    pub params: Vec<String>,
    pub body: Expr,
    pub globals: Arc<BTreeMap<String, Value>>,
    pub locals: Vec<(String, Value)>,
    pub proto: Option<Arc<Proto>>,
    pub self_name: Option<String>,
}

#[derive(Clone)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(Arc<String>),
    List(Arc<Vec<Value>>),
    Ints(Arc<Vec<i64>>),
    Strs(Arc<Vec<Arc<String>>>),
    Map(Arc<BTreeMap<String, Value>>),
    Lambda(Arc<Lambda>),
    Native(Arc<NativeFn>),
    Builtin(Arc<String>),
}

#[derive(Clone)]
pub struct NativeFn(pub Arc<dyn Fn(&[Value]) -> Result<Value, AilError> + Send + Sync>);
impl NativeFn {
    pub fn call(&self, args: &[Value]) -> Result<Value, AilError> { (self.0)(args) }
}

impl Value {
    pub fn str(s: impl Into<String>) -> Value { Value::Str(Arc::new(s.into())) }
    pub fn builtin(name: impl Into<String>) -> Value { Value::Builtin(Arc::new(name.into())) }
    pub fn native<F>(f: F) -> Value where F: Fn(&[Value]) -> Result<Value, AilError> + Send + Sync + 'static {
        Value::Native(Arc::new(NativeFn(Arc::new(f))))
    }
    pub fn list(xs: Vec<Value>) -> Value { Value::List(Arc::new(xs)) }
    pub fn ints(xs: Vec<i64>) -> Value { Value::Ints(Arc::new(xs)) }
    pub fn strs(xs: Vec<Arc<String>>) -> Value { Value::Strs(Arc::new(xs)) }
    pub fn materialize_ints(&self) -> Value {
        match self {
            Value::Ints(xs) => Value::list(xs.iter().map(|i| Value::Int(*i)).collect()),
            Value::Strs(xs) => Value::list(xs.iter().map(|s| Value::Str(s.clone())).collect()),
            other => other.clone(),
        }
    }
    pub fn map(m: BTreeMap<String, Value>) -> Value { Value::Map(Arc::new(m)) }
    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }

    pub fn as_f64_unchecked(&self) -> f64 {
        match self { Value::Int(i) => *i as f64, Value::Num(n) => *n, _ => f64::NAN }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "bool",
            Value::Int(_) | Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::List(_) | Value::Ints(_) | Value::Strs(_) => "list",
            Value::Map(_) => "map",
            Value::Lambda(_) | Value::Native(_) | Value::Builtin(_) => "fn",
        }
    }

    pub fn display(&self) -> String {
        match self {
            Value::Nil => "nil".into(),
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", *n as i64) } else { format!("{n}") }
            }
            Value::Str(s) => (**s).clone(),
            Value::List(xs) => format!("[{}]", xs.iter().map(|v| v.display()).collect::<Vec<_>>().join(", ")),
            Value::Ints(xs) => format!("[{}]", xs.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", ")),
            Value::Strs(xs) => format!("[{}]", xs.iter().map(|s| format!("\"{}\"", s)).collect::<Vec<_>>().join(", ")),
            Value::Map(m) => format!("{{{}}}", m.iter().map(|(k, v)| format!("{k}: {}", v.display())).collect::<Vec<_>>().join(", ")),
            Value::Lambda(_) | Value::Native(_) => "<fn>".into(),
            Value::Builtin(n) => format!("<builtin {n}>"),
        }
    }

    pub fn to_json(&self) -> Result<String, String> {
        match self {
            Value::Nil => Ok("null".into()),
            Value::Bool(b) => Ok(b.to_string()),
            Value::Int(i) => Ok(i.to_string()),
            Value::Num(n) => {
                if !n.is_finite() { return Err("non-finite number in json".into()); }
                if n.fract() == 0.0 && n.abs() < 1e15 { Ok(format!("{}", *n as i64)) } else { Ok(format!("{n}")) }
            }
            Value::Str(s) => Ok(json_quote(s)),
            Value::List(xs) => {
                let mut parts = Vec::new();
                for x in xs.iter() { parts.push(x.to_json()?); }
                Ok(format!("[{}]", parts.join(",")))
            }
            Value::Ints(xs) => {
                let mut parts = Vec::new();
                for x in xs.iter() { parts.push(x.to_string()); }
                Ok(format!("[{}]", parts.join(",")))
            }
            Value::Strs(xs) => {
                let mut parts = Vec::new();
                for x in xs.iter() { parts.push(json_quote(x)); }
                Ok(format!("[{}]", parts.join(",")))
            }
            Value::Map(m) => {
                let mut parts = Vec::new();
                for (k, v) in m.iter() { parts.push(format!("{}:{}", json_quote(k), v.to_json()?)); }
                Ok(format!("{{{}}}", parts.join(",")))
            }
            Value::Lambda(_) | Value::Native(_) | Value::Builtin(_) => Err("cannot json-encode a function".into()),
        }
    }
}

pub fn json_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------- minimal JSON parser ----------
pub fn parse_json(src: &str) -> Result<Value, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let v = parse_json_value(&chars, &mut i)?;
    skip_ws(&chars, &mut i);
    if i != chars.len() { return Err("trailing characters in json".into()); }
    Ok(v)
}

fn skip_ws(c: &[char], i: &mut usize) {
    while *i < c.len() && c[*i].is_whitespace() { *i += 1; }
}

fn parse_json_value(c: &[char], i: &mut usize) -> Result<Value, String> {
    skip_ws(c, i);
    if *i >= c.len() { return Err("unexpected end of json".into()); }
    match c[*i] {
        '"' => Ok(Value::str(parse_json_str(c, i)?)),
        '[' => {
            *i += 1;
            let mut xs = Vec::new();
            skip_ws(c, i);
            if *i < c.len() && c[*i] == ']' { *i += 1; return Ok(Value::list(xs)); }
            loop {
                xs.push(parse_json_value(c, i)?);
                skip_ws(c, i);
                if *i < c.len() && c[*i] == ',' { *i += 1; continue; }
                if *i < c.len() && c[*i] == ']' { *i += 1; break; }
                return Err("bad json array".into());
            }
            Ok(Value::list(xs))
        }
        '{' => {
            *i += 1;
            let mut m = BTreeMap::new();
            skip_ws(c, i);
            if *i < c.len() && c[*i] == '}' { *i += 1; return Ok(Value::map(m)); }
            loop {
                skip_ws(c, i);
                if *i >= c.len() || c[*i] != '"' { return Err("json object key must be a string".into()); }
                let k = parse_json_str(c, i)?;
                skip_ws(c, i);
                if *i >= c.len() || c[*i] != ':' { return Err("expected ':' in json object".into()); }
                *i += 1;
                let v = parse_json_value(c, i)?;
                m.insert(k, v);
                skip_ws(c, i);
                if *i < c.len() && c[*i] == ',' { *i += 1; continue; }
                if *i < c.len() && c[*i] == '}' { *i += 1; break; }
                return Err("bad json object".into());
            }
            Ok(Value::map(m))
        }
        't' if c[*i..].starts_with(&['t', 'r', 'u', 'e']) => { *i += 4; Ok(Value::Bool(true)) }
        'f' if c[*i..].starts_with(&['f', 'a', 'l', 's', 'e']) => { *i += 5; Ok(Value::Bool(false)) }
        'n' if c[*i..].starts_with(&['n', 'u', 'l', 'l']) => { *i += 4; Ok(Value::Nil) }
        _ => {
            let st = *i;
            if c[*i] == '-' { *i += 1; }
            while *i < c.len() && (c[*i].is_ascii_digit() || c[*i] == '.' || c[*i] == 'e' || c[*i] == 'E' || c[*i] == '+' || c[*i] == '-') { *i += 1; }
            let t: String = c[st..*i].iter().collect();
            if !t.contains('.') && !t.contains('e') && !t.contains('E') {
                if let Ok(v) = t.parse::<i64>() { return Ok(Value::Int(v)); }
            }
            t.parse::<f64>().map(Value::Num).map_err(|_| format!("bad json number: {t}"))
        }
    }
}

fn parse_json_str(c: &[char], i: &mut usize) -> Result<String, String> {
    *i += 1; // opening quote
    let mut s = String::new();
    while *i < c.len() {
        let ch = c[*i];
        *i += 1;
        match ch {
            '"' => return Ok(s),
            '\\' => {
                if *i >= c.len() { return Err("unterminated json escape".into()); }
                let e = c[*i];
                *i += 1;
                match e {
                    'n' => s.push('\n'), 't' => s.push('\t'), 'r' => s.push('\r'),
                    '"' => s.push('"'), '\\' => s.push('\\'), '/' => s.push('/'),
                    'u' => {
                        if *i + 4 > c.len() { return Err("bad \\u escape".into()); }
                        let hex: String = c[*i..*i + 4].iter().collect();
                        *i += 4;
                        let code = u32::from_str_radix(&hex, 16).map_err(|_| "bad \\u escape".to_string())?;
                        s.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    }
                    other => s.push(other),
                }
            }
            other => s.push(other),
        }
    }
    Err("unterminated json string".into())
}

// ---------- contract / type matching ----------
impl TypeExpr {
    pub fn matches(&self, v: &Value) -> bool {
        match self {
            TypeExpr::Any => true,
            TypeExpr::Number => matches!(v, Value::Int(_) | Value::Num(_)),
            TypeExpr::String => matches!(v, Value::Str(_)),
            TypeExpr::Bool => matches!(v, Value::Bool(_)),
            TypeExpr::Nil => matches!(v, Value::Nil),
            TypeExpr::List(None) => matches!(v, Value::List(_) | Value::Ints(_) | Value::Strs(_)),
            TypeExpr::List(Some(t)) => match v {
                Value::List(xs) => xs.iter().all(|x| t.matches(x)),
                Value::Ints(xs) => xs.iter().all(|i| t.matches(&Value::Int(*i))),
                Value::Strs(xs) => xs.iter().all(|s| t.matches(&Value::Str(s.clone()))),
                _ => false,
            },
            TypeExpr::Map(None) => matches!(v, Value::Map(_)),
            TypeExpr::Map(Some((kt, vt))) => match v {
                Value::Map(m) => m.iter().all(|(k, val)| kt.matches(&Value::str(k.clone())) && vt.matches(val)),
                _ => false,
            },
            TypeExpr::Record(fields) => match v {
                Value::Map(m) => fields.iter().all(|(f, t)| m.get(f).map(|x| t.matches(x)).unwrap_or(false)),
                _ => false,
            },
            TypeExpr::Union(parts) => parts.iter().any(|p| p.matches(v)),
            TypeExpr::Optional(t) => matches!(v, Value::Nil) || t.matches(v),
        }
    }
}
