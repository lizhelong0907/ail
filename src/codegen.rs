//! AOT code generator: compiles an AIL plan into standalone Rust source that
//! embeds the runtime (ast/value/eval) and evaluates nodes as native Rust code.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::ast::{Expr, Pattern, Plan, TypeExpr};
use crate::eval::{collect_refs, is_builtin, node_dep_refs, AilError};
use crate::value::Value;

const RUNTIME_AST: &str = include_str!("ast.rs");
const RUNTIME_VALUE: &str = include_str!("value.rs");
const RUNTIME_EVAL: &str = include_str!("eval.rs");
const RUNTIME_STDLIB: &str = include_str!("stdlib.rs");
const RUNTIME_SANDBOX_OS: &str = include_str!("sandbox_os.rs");
const RUNTIME_AESNI: &str = include_str!("aesni.rs");
const RUNTIME_SHA256NI: &str = include_str!("sha256ni.rs");
const RUNTIME_CHACHA: &str = include_str!("chacha.rs");
const RUNTIME_ERRORS: &str = include_str!("errors.rs");


fn rust_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn float_lit(n: f64) -> String {
    if n.is_nan() { "f64::NAN".into() }
    else if n.is_infinite() { if n > 0.0 { "f64::INFINITY".into() } else { "f64::NEG_INFINITY".into() } }
    else { format!("{n:?}") }
}

fn ptypes_lit_code(ps: &[Option<TypeExpr>]) -> String {
    format!("vec![{}]", ps.iter().map(|p| match p {
        Some(t) => format!("Some({})", type_code(t)),
        None => "None".into(),
    }).collect::<Vec<_>>().join(", "))
}

fn type_code(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Any => "ast::TypeExpr::Any".into(),
        TypeExpr::Number => "ast::TypeExpr::Number".into(),
        TypeExpr::String => "ast::TypeExpr::String".into(),
        TypeExpr::Bytes => "ast::TypeExpr::Bytes".into(),
        TypeExpr::Buffer => "ast::TypeExpr::Buffer".into(),
        TypeExpr::Named(n) => format!("ast::TypeExpr::Named({}.to_string())", rust_str(n)),
        TypeExpr::Bool => "ast::TypeExpr::Bool".into(),
        TypeExpr::Nil => "ast::TypeExpr::Nil".into(),
        TypeExpr::List(None) => "ast::TypeExpr::List(None)".into(),
        TypeExpr::List(Some(x)) => format!("ast::TypeExpr::List(Some(Box::new({})))", type_code(x)),
        TypeExpr::Map(None) => "ast::TypeExpr::Map(None)".into(),
        TypeExpr::Map(Some((k, v))) => format!("ast::TypeExpr::Map(Some((Box::new({}), Box::new({}))))", type_code(k), type_code(v)),
        TypeExpr::Record(fs) => {
            let items: Vec<String> = fs.iter().map(|(k, t)| format!("({}.into(), {})", rust_str(k), type_code(t))).collect();
            format!("ast::TypeExpr::Record(vec![{}])", items.join(", "))
        }
        TypeExpr::Interface(members) => {
            let items: Vec<String> = members.iter().map(|m| match m {
                crate::ast::InterfaceMember::Field(k, t) => format!("ast::InterfaceMember::Field({}.into(), {})", rust_str(k), type_code(t)),
                crate::ast::InterfaceMember::Embed(n) => format!("ast::InterfaceMember::Embed({}.into())", rust_str(n)),
            }).collect();
            format!("ast::TypeExpr::Interface(vec![{}])", items.join(", "))
        }
        TypeExpr::Fn(args, ret) => {
            let items: Vec<String> = args.iter().map(type_code).collect();
            format!("ast::TypeExpr::Fn(vec![{}], Box::new({}))", items.join(", "), type_code(ret))
        }
        TypeExpr::Union(ts) => {
            let items: Vec<String> = ts.iter().map(type_code).collect();
            format!("ast::TypeExpr::Union(vec![{}])", items.join(", "))
        }
        TypeExpr::Optional(t) => format!("ast::TypeExpr::Optional(Box::new({}))", type_code(t)),
    }
}

fn pattern_code(p: &Pattern) -> String {
    match p {
        Pattern::Wild => "ast::Pattern::Wild".into(),
        Pattern::Bind(n, ty) => match ty {
            Some(t) => format!("ast::Pattern::Bind({}.into(), Some({}))", rust_str(n), type_code(t)),
            None => format!("ast::Pattern::Bind({}.into(), None)", rust_str(n)),
        },
        Pattern::Num(n) => format!("ast::Pattern::Num({})", float_lit(*n)),
        Pattern::Str(s) => format!("ast::Pattern::Str({}.into())", rust_str(s)),
        Pattern::Bool(b) => format!("ast::Pattern::Bool({b})"),
        Pattern::Nil => "ast::Pattern::Nil".into(),
        Pattern::List(xs) => {
            let items: Vec<String> = xs.iter().map(pattern_code).collect();
            format!("ast::Pattern::List(vec![{}])", items.join(", "))
        }
        Pattern::Map(fs) => {
            let items: Vec<String> = fs.iter().map(|(k, p)| format!("({}.into(), {})", rust_str(k), pattern_code(p))).collect();
            format!("ast::Pattern::Map(vec![{}])", items.join(", "))
        }
    }
}

fn pattern_binds(p: &Pattern, out: &mut Vec<String>) {
    match p {
        Pattern::Bind(n, _) => out.push(n.clone()),
        Pattern::List(xs) => for x in xs { pattern_binds(x, out); },
        Pattern::Map(fs) => for (_, x) in fs { pattern_binds(x, out); },
        _ => {}
    }
}

fn value_code(v: &Value) -> Result<String, AilError> {
    if v.is_nil() { return Ok("Value::Nil".into()); }
    if let Some(b) = v.as_bool() { return Ok(format!("Value::Bool({b})")); }
    if let Some(i) = v.as_int() { return Ok(format!("Value::Int({i})")); }
    if let Some(n) = v.as_num() { return Ok(format!("Value::Num({})", float_lit(n))); }
    if let Some(s) = v.as_str_ref() { return Ok(format!("Value::str({})", rust_str(s))); }
    if let Some(xs) = v.as_list_ref() {
        let mut parts = Vec::new();
        for x in xs.iter() { parts.push(value_code(x)?); }
        return Ok(format!("Value::list(vec![{}])", parts.join(", ")));
    }
    if let Some(xs) = v.as_ints_ref() {
        let parts: Vec<String> = xs.iter().map(|i| format!("{i}i64")).collect();
        return Ok(format!("Value::ints(vec![{}])", parts.join(", ")));
    }
    if let Some(xs) = v.as_strs_ref() {
        let parts: Vec<String> = xs.iter().map(|s| format!("Value::str({:?})", s)).collect();
        return Ok(format!("Value::list(vec![{}])", parts.join(", ")));
    }
    if let Some(xs) = v.as_floats_ref() {
        let parts: Vec<String> = xs.iter().map(|f| format!("Value::Num({})", float_lit(*f))).collect();
        return Ok(format!("Value::floats(vec![{}])", parts.join(", ")));
    }
    if let Some(bs) = v.as_bytes_ref() {
        let parts: Vec<String> = bs.iter().map(|b| format!("{b}u8")).collect();
        return Ok(format!("Value::bytes(vec![{}])", parts.join(", ")));
    }
    if v.as_recs_ref().is_some() || v.as_matrix_ref().is_some() {
        return value_code(&v.materialize_ints());
    }
    if let Some(m) = v.as_map_ref() {
        let mut parts = Vec::new();
        for (k, x) in m.iter() { parts.push(format!("({}.to_string(), {})", rust_str(k), value_code(x)?)); }
        return Ok(format!("Value::map([{}].into_iter().collect())", parts.join(", ")));
    }
    Err(AilError::new("E_AOT", "cannot embed a function value in generated code"))
}

struct Gen {
    counter: usize,
}

impl Gen {
    fn fresh(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}_{}", self.counter)
    }
}

/// Compile a pure integer arithmetic tree over the two lambda params into a Rust i128 expression.
fn compile_int_expr(expr: &Expr, p0: &str, p1: &str, v0: &str, v1: &str) -> Option<String> {
    match expr {
        Expr::Int(i) => Some(format!("({i}i128)")),
        Expr::Ident(n) if n == p0 => Some(format!("({v0})")),
        Expr::Ident(n) if n == p1 => Some(format!("({v1})")),
        Expr::Binary(op, a, b) if op == "+" || op == "-" || op == "*" => {
            let av = compile_int_expr(a, p0, p1, v0, v1)?;
            let bv = compile_int_expr(b, p0, p1, v0, v1)?;
            Some(format!("(({av}) {op} ({bv}))"))
        }
        Expr::Binary(op, a, b) if op == "%" => {
            if let Expr::Int(n) = &**b {
                if *n == 0 { return None; }
                let av = compile_int_expr(a, p0, p1, v0, v1)?;
                Some(format!("(({av}) % ({n}i128))"))
            } else { None }
        }
        Expr::Unary(op, e) if op == "-" => {
            let ev = compile_int_expr(e, p0, p1, v0, v1)?;
            Some(format!("(-({ev}))"))
        }
        _ => None,
    }
}

fn compile_num2(e: &Expr, params: &[String], vars: &[&str]) -> Option<String> {
    match e {
        Expr::Int(i) => Some(format!("({i}i128)")),
        Expr::Ident(n) => params.iter().position(|p| p == n).map(|i| format!("({})", vars[i])),
        Expr::Unary(op, x) if op == "-" => Some(format!("eval::rt::fast_neg({})?", compile_num2(x, params, vars)?)),
        Expr::Binary(op, a, b) => {
            let fname = match op.as_str() { "+" => "add", "-" => "sub", "*" => "mul", "%" => "rem", _ => return None };
            let av = compile_num2(a, params, vars)?;
            let bv = compile_num2(b, params, vars)?;
            Some(format!("eval::rt::fast_{fname}(({av}), ({bv}))?"))
        }
        _ => None,
    }
}

fn compile_bool2(e: &Expr, params: &[String], vars: &[&str]) -> Option<String> {
    match e {
        Expr::Bool(b) => Some(b.to_string()),
        Expr::Unary(op, x) if op == "!" => Some(format!("(!({}))", compile_bool2(x, params, vars)?)),
        Expr::Binary(op, a, b) if op == "&&" || op == "||" => {
            let av = compile_bool2(a, params, vars)?;
            let bv = compile_bool2(b, params, vars)?;
            Some(format!("(({av}) {op} ({bv}))"))
        }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
            let av = compile_num2(a, params, vars)?;
            let bv = compile_num2(b, params, vars)?;
            Some(format!("(({av}) {op} ({bv}))"))
        }
        _ => None,
    }
}

/// Numeric/bool expression compiler for inlined `loop_while` state: scalar state is a single i128
/// register (`__lwv`), tuple state is fixed list state `[a, b, ...]` unboxed into `__lwv0..` registers
/// (index `st[k]` reads `__lwvK`), so multi-variable loops never allocate a list per iteration.
#[derive(Clone)]
struct StCtx<'a> {
    params: &'a [String],
    tuple_n: Option<usize>,
    map_keys: Vec<String>,
    mlocs: Vec<(String, String)>,
    scope: &'a HashMap<String, String>,
    ext: Vec<(String, String)>,
    /// `when` pattern bindings currently in scope: AIL name -> generated i128 / bool expression.
    ilocs: Vec<(String, String)>,
    blocs: Vec<(String, String)>,
    tmp: usize,
}

impl<'a> StCtx<'a> {
    fn fresh(&mut self, tag: &str) -> String { let n = self.tmp; self.tmp += 1; format!("__{tag}{n}") }
}

fn st_num(e: &Expr, cx: &mut StCtx) -> Option<String> {
    match e {
        Expr::Int(i) => Some(format!("({i}i128)")),
        Expr::Ident(n) => {
            if let Some((_, e)) = cx.mlocs.iter().rev().find(|(k, _)| k == n) { return Some(format!("({e})")); }
            if let Some((_, e)) = cx.ilocs.iter().rev().find(|(k, _)| k == n) { return Some(format!("({e})")); }
            if cx.map_keys.is_empty() && cx.tuple_n.is_none() && cx.params.len() == 1 && &cx.params[0] == n { return Some("(__lwv)".to_string()); }
            if cx.params.iter().any(|p| p == n) { return None; }
            if n.starts_with("__") { return None; }
            let src = cx.scope.get(n)?;
            let reg = match cx.ext.iter().find(|(_, sr)| sr == src) {
                Some((r, _)) => r.clone(),
                None => { let r = cx.fresh("lwe"); cx.ext.push((r.clone(), src.clone())); r }
            };
            Some(format!("({reg})"))
        }
        Expr::Index(base, idx) => {
            if !cx.map_keys.is_empty() {
                if let (Expr::Ident(bn), Expr::Str(k)) = (&**base, &**idx) {
                    if cx.params.len() == 1 && &cx.params[0] == bn {
                        if let Some(pos) = cx.map_keys.iter().position(|x| x == k) {
                            return Some(format!("(__lwv{pos} as i128)"));
                        }
                    }
                }
                return None;
            }
            let n = cx.tuple_n?;
            if let (Expr::Ident(bn), Expr::Int(k)) = (&**base, &**idx) {
                if cx.params.len() == 1 && &cx.params[0] == bn && *k >= 0 && (*k as usize) < n {
                    return Some(format!("(__lwv{k} as i128)"));
                }
            }
            None
        }
        Expr::Unary(op, x) if op == "-" => Some(format!("eval::rt::fast_neg({})?", st_num(x, cx)?)),
        Expr::Binary(op, a, b) => {
            let fname = match op.as_str() { "+" => "add", "-" => "sub", "*" => "mul", "%" => "rem", _ => return None };
            let av = st_num(a, cx)?;
            let bv = st_num(b, cx)?;
            Some(format!("eval::rt::fast_{fname}(({av}), ({bv}))?"))
        }
        Expr::When { .. } => st_when(e, cx, false),
        _ => None,
    }
}

fn st_bool(e: &Expr, cx: &mut StCtx) -> Option<String> {
    match e {
        Expr::Bool(b) => Some(b.to_string()),
        Expr::Unary(op, x) if op == "!" => Some(format!("(!({}))", st_bool(x, cx)?)),
        Expr::Binary(op, a, b) if op == "&&" || op == "||" => {
            let av = st_bool(a, cx)?;
            let bv = st_bool(b, cx)?;
            Some(format!("(({av}) {op} ({bv}))"))
        }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
            let av = st_num(a, cx)?;
            let bv = st_num(b, cx)?;
            Some(format!("(({av}) {op} ({bv}))"))
        }
        Expr::Ident(n) => {
            if let Some((_, e)) = cx.blocs.iter().rev().find(|(k, _)| k == n) { return Some(format!("({e})")); }
            None
        }
        Expr::When { .. } => st_when(e, cx, true),
        _ => None,
    }
}

/// Compile a `when` expression whose subject and arm bodies are register values (i128/bool).
/// Only wildcard / untyped bind / literal arms are handled; anything else returns None so the
/// caller falls back to the generic VM path (identical semantics, slower).
fn st_when(e: &Expr, cx: &mut StCtx, want_bool: bool) -> Option<String> {
    let (subject, arms) = match e { Expr::When { subject, arms } => (subject, arms), _ => return None };
    let (sub_bool, sv) = {
        let mut prow = cx.clone();
        if let Some(b) = st_bool(subject, &mut prow) {
            cx.tmp = prow.tmp;
            cx.ext = prow.ext;
            (true, b)
        } else {
            (false, st_num(subject, cx)?)
        }
    };
    let ts = cx.fresh("wt");
    let tr = cx.fresh("wr");
    let mut code = String::new();
    for arm in arms {
        let mut child = cx.clone();
        let cond = match (&arm.pattern, sub_bool) {
            (Pattern::Wild, _) => "true".to_string(),
            (Pattern::Bool(b), true) => format!("({ts} == {b})"),
            (Pattern::Bool(_), false) => "false".to_string(),
            (Pattern::Num(n), false) => format!("(({ts} as f64) == {}f64)", float_lit(*n)),
            (Pattern::Num(_), true) => "false".to_string(),
            (Pattern::Nil, _) | (Pattern::Str(_), _) => "false".to_string(),
            (Pattern::Bind(name, None), false) => { child.ilocs.push((name.clone(), ts.clone())); "true".to_string() }
            (Pattern::Bind(name, None), true) => { child.blocs.push((name.clone(), ts.clone())); "true".to_string() }
            _ => return None,
        };
        let guard = match &arm.guard { Some(g) => Some(st_bool(g, &mut child)?), None => None };
        let body = if want_bool { st_bool(&arm.body, &mut child)? } else { st_num(&arm.body, &mut child)? };
        cx.ext = child.ext;
        cx.tmp = child.tmp;
        code.push_str(&format!("if {tr}.is_none() && ({cond}) {{ "));
        if let Some(gc) = guard {
            code.push_str(&format!("if ({gc}) {{ {tr} = Some(({body})); }} "));
        } else {
            code.push_str(&format!("{tr} = Some(({body})); "));
        }
        code.push_str("} ");
    }
    let res_ty = if want_bool { "bool" } else { "i128" };
    let sub_ty = if sub_bool { "bool" } else { "i128" };
    Some(format!("{{ let {ts}: {sub_ty} = ({sv}); let mut {tr}: Option<{res_ty}> = None; {code} ({tr})? }}"))
}

enum LwItem {
    Pure(String),
    /// `when <hot builtin>(args) { _ => body }`: `pre` is the pure body expr (i128), `call` is the
    /// direct hot-builtin call (`Result<Value, AilError>`).
    Call { pre: String, call: String },
}

/// Rust String expression for a string-valued call argument piece: string literal, `str(<int|bool>)`,
/// or `a + b` of two string pieces.
fn lw_str_piece(a: &Expr, cx: &mut StCtx, scope: &HashMap<String, String>) -> Option<String> {
    match a {
        Expr::Str(s) => Some(format!("({}).to_string()", rust_str(s))),
        Expr::Call(callee, args) if args.len() == 1 => {
            if let Expr::Ident(n) = &**callee {
                if n == "str" && !scope.contains_key(n) && !cx.params.iter().any(|p| p == n) {
                    if let Some(x) = st_num(&args[0], cx) { return Some(format!("({x}).to_string()")); }
                    if let Some(b) = st_bool(&args[0], cx) { return Some(format!("({b}).to_string()")); }
                }
            }
            None
        }
        Expr::Binary(op, x, y) if op == "+" => {
            let lx = lw_str_piece(x, cx, scope)?;
            let ly = lw_str_piece(y, cx, scope)?;
            Some(format!("format!(\"{{}}{{}}\", {lx}, {ly})"))
        }
        _ => None,
    }
}

fn lw_call_arg_val(a: &Expr, cx: &mut StCtx, scope: &HashMap<String, String>) -> Option<String> {
    match a {
        Expr::Int(i) => Some(format!("Value::Int({i})")),
        Expr::Bool(b) => Some(format!("Value::Bool({b})")),
        Expr::Str(s) => Some(format!("Value::str(({}).to_string())", rust_str(s))),
        Expr::Index(base, idx) => {
            let n = cx.tuple_n?;
            if let (Expr::Ident(bn), Expr::Int(k)) = (&**base, &**idx) {
                if cx.params.len() == 1 && &cx.params[0] == bn && *k >= 0 && (*k as usize) < n {
                    return Some(format!("Value::Int(__lwv{k} as i64)"));
                }
            }
            None
        }
        Expr::Ident(n) => {
            if cx.tuple_n.is_none() && cx.params.len() == 1 && &cx.params[0] == n {
                return Some("Value::Int(__lwv as i64)".to_string());
            }
            if cx.params.iter().any(|p| p == n) { return None; }
            let src = scope.get(n)?;
            Some(format!("({src}).clone()"))
        }
        _ => {
            // string expression ("k" + str(i), str(i), "lit" + "x")
            if let Some(sp) = lw_str_piece(a, cx, scope) {
                return Some(format!("Value::str({sp})"));
            }
            // pure int / bool expression (i + 1, s[1] * 2, ...)
            if let Some(x) = st_num(a, cx) { return Some(format!("Value::Int(({x}) as i64)")); }
            if let Some(b) = st_bool(a, cx) { return Some(format!("Value::Bool({b})")); }
            None
        }
    }
}

/// Compile one item of a register-loop body: a pure int/bool expr, or a `when <hotcall> { _ => expr }`
/// whose builtin call is the loop's single side effect.
fn lw_body_item(e: &Expr, cx: &mut StCtx, scope: &HashMap<String, String>, node: &str, want_bool: bool) -> Option<LwItem> {
    if let Expr::When { subject, arms } = e {
        if arms.len() == 1 && matches!(arms[0].pattern, Pattern::Wild) && arms[0].guard.is_none() {
            if let Expr::Call(callee, args) = &**subject {
                if let Expr::Ident(fname) = &**callee {
                    if !scope.contains_key(fname) && is_builtin(fname) {
                        if let Some((lo, hi)) = hot_builtin_arity(fname) {
                            if args.len() >= lo && args.len() <= hi && (1..=3).contains(&args.len()) {
                                let mut avals = Vec::new();
                                for a in args { avals.push(lw_call_arg_val(a, cx, scope)?); }
                                let pre = if want_bool { st_bool(&arms[0].body, cx)? } else { st_num(&arms[0].body, cx)? };
                                let call = format!("eval::rt::hot{}({}, {}, {})", args.len(), rust_str(fname), avals.join(", "), rust_str(node));
                                return Some(LwItem::Call { pre, call });
                            }
                        }
                    }
                }
            }
        }
    }
    let p = if want_bool { st_bool(e, cx)? } else { st_num(e, cx)? };
    Some(LwItem::Pure(p))
}

fn st_ext_decls(ext: &[(String, String)]) -> String {
    ext.iter().map(|(reg, src)| format!("let {reg}: i128 = match ({src}).as_int() {{ Some(__x) => __x as i128, None => return None }};")).collect()
}

/// Float counterpart of `StCtx`: pure-numeric loop state held in f64 registers (`__lwv` scalar,
/// `__lwv0..` for float-list state). All arithmetic runs in the f64 domain, which matches the
/// generic semantics whenever the state starts as floats; integer literals/outer ints are folded
/// to f64 only when exactly representable (|x| <= 2^53) and `/` or `%` by zero bails out.
#[derive(Clone)]
struct FcCtx<'a> {
    params: &'a [String],
    tuple_n: Option<usize>,
    scope: &'a HashMap<String, String>,
    ext: Vec<(String, String)>,
    tmp: usize,
}

impl<'a> FcCtx<'a> {
    fn fresh(&mut self, tag: &str) -> String { let n = self.tmp; self.tmp += 1; format!("__{tag}{n}") }
}

fn fc_num(e: &Expr, cx: &mut FcCtx) -> Option<String> {
    match e {
        Expr::Num(n) => Some(format!("({:?}f64)", n)),
        Expr::Int(i) => {
            if *i > 9007199254740992i64 || *i < -9007199254740992i64 { return None; }
            Some(format!("({:?}f64)", *i as f64))
        }
        Expr::Ident(n) => {
            if cx.tuple_n.is_none() && cx.params.len() == 1 && &cx.params[0] == n { return Some("(__lwv)".to_string()); }
            if cx.params.iter().any(|p| p == n) { return None; }
            if n.starts_with("__") || is_builtin(n) { return None; }
            let src = cx.scope.get(n)?.clone();
            let reg = match cx.ext.iter().find(|(_, sr)| sr == &src) {
                Some((r, _)) => r.clone(),
                None => { let r = cx.fresh("lwf"); cx.ext.push((r.clone(), src)); r }
            };
            Some(format!("({reg})"))
        }
        Expr::Index(base, idx) => {
            let n = cx.tuple_n?;
            if let (Expr::Ident(bn), Expr::Int(k)) = (&**base, &**idx) {
                if cx.params.len() == 1 && &cx.params[0] == bn && *k >= 0 && (*k as usize) < n {
                    return Some(format!("(__lwv{k})"));
                }
            }
            None
        }
        Expr::Unary(op, x) if op == "-" => Some(format!("(-({}))", fc_num(x, cx)?)),
        Expr::Binary(op, a, b) => match op.as_str() {
            "+" => Some(format!("(({}) + ({}))", fc_num(a, cx)?, fc_num(b, cx)?)),
            "-" => Some(format!("(({}) - ({}))", fc_num(a, cx)?, fc_num(b, cx)?)),
            "*" => Some(format!("(({}) * ({}))", fc_num(a, cx)?, fc_num(b, cx)?)),
            "/" => Some(format!("eval::rt::fast_fdiv(({}), ({}))?", fc_num(a, cx)?, fc_num(b, cx)?)),
            "%" => Some(format!("eval::rt::fast_frem(({}), ({}))?", fc_num(a, cx)?, fc_num(b, cx)?)),
            _ => None,
        },
        _ => None,
    }
}

fn fc_bool(e: &Expr, cx: &mut FcCtx) -> Option<String> {
    match e {
        Expr::Bool(b) => Some(b.to_string()),
        Expr::Unary(op, x) if op == "!" => Some(format!("(!({}))", fc_bool(x, cx)?)),
        Expr::Binary(op, a, b) if op == "&&" || op == "||" => {
            let av = fc_bool(a, cx)?;
            let bv = fc_bool(b, cx)?;
            Some(format!("(({av}) {op} ({bv}))"))
        }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
            let av = fc_num(a, cx)?;
            let bv = fc_num(b, cx)?;
            Some(format!("(({av}) {op} ({bv}))"))
        }
        _ => {
            // AIL truthiness: numbers (even 0) are always truthy; only false/nil are falsy.
            let v = fc_num(e, cx)?;
            Some(format!("({{ let _ = ({v}); true }})"))
        }
    }
}

fn fc_ext_decls(ext: &[(String, String)]) -> String {
    ext.iter().map(|(reg, src)| format!(
        "let {reg}: f64 = match ({src}).as_num() {{ Some(__x) => __x, None => match ({src}).as_int() {{ Some(__i) => {{ if __i > 9007199254740992i64 || __i < -9007199254740992i64 {{ return None; }} __i as f64 }}, None => return None }} }};"
    )).collect()
}

#[derive(Clone, Copy, PartialEq)]
enum NK { Int, Float, Bool }

/// Statically classify a literal list state `[a, b, ...]` (int / float / bool literals, with
/// optional unary minus) into per-slot kinds. Returns None for non-literal initial state.
fn literal_slot_kinds(e: &Expr) -> Option<Vec<NK>> {
    let items = match e { Expr::List(items) => items, _ => return None };
    let mut ks = Vec::new();
    for it in items {
        let k = match it {
            Expr::Int(_) => NK::Int,
            Expr::Num(_) => NK::Float,
            Expr::Bool(_) => NK::Bool,
            Expr::Unary(op, x) if op == "-" => match &**x {
                Expr::Int(_) => NK::Int,
                Expr::Num(_) => NK::Float,
                _ => return None,
            },
            _ => return None,
        };
        ks.push(k);
    }
    Some(ks)
}

struct NcCtx<'a> {
    param: &'a str,
    kinds: &'a [NK],
    nested: Option<(usize, usize)>,
}

fn nested_slot_kinds(e: &Expr) -> Option<(Vec<NK>, usize, usize)> {
    let rows_e = match e { Expr::List(rs) => rs, _ => return None };
    let rows = rows_e.len();
    if rows == 0 || rows > 4 { return None; }
    let mut ks: Vec<NK> = Vec::new();
    let mut cols: Option<usize> = None;
    for r in rows_e {
        let ck = literal_slot_kinds(r)?;
        if ck.is_empty() || ck.len() > 4 { return None; }
        match cols { None => cols = Some(ck.len()), Some(c) if c == ck.len() => {}, _ => return None }
        ks.extend_from_slice(&ck);
    }
    let cols = cols?;
    if rows * cols > 12 { return None; }
    Some((ks, rows, cols))
}

/// Typed expression compiler for mixed int/float/bool tuple loop state. Mirrors `eval_binary`:
/// mixed arithmetic converts ints to f64, int/int equality is exact, relational compares go
/// through f64, and kinds that could change a slot's type (int/int `/`, overflow, bool arithmetic)
/// return None so the generic loop handles that case.
fn nc_num(e: &Expr, cx: &NcCtx) -> Option<(String, NK)> {
    let to_f = |v: String, k: NK| -> String { if k == NK::Int { format!("(({v}) as f64)") } else { v } };
    match e {
        Expr::Int(i) => Some((format!("({i}i128)"), NK::Int)),
        Expr::Num(n) => Some((format!("({:?}f64)", n), NK::Float)),
        Expr::Bool(b) => Some((b.to_string(), NK::Bool)),
        Expr::Index(base, idx) => {
            if let Some((rows, cols)) = cx.nested {
                if let Expr::Index(inner, cidx) = &**base {
                    if let (Expr::Ident(n), Expr::Int(r), Expr::Int(c)) = (&**inner, &**cidx, &**idx) {
                        if n == cx.param && *r >= 0 && *c >= 0 && (*r as usize) < rows && (*c as usize) < cols {
                            let kk = (*r as usize) * cols + (*c as usize);
                            return Some((format!("(__lwv{kk})"), cx.kinds[kk]));
                        }
                    }
                }
            }
            if let (Expr::Ident(n), Expr::Int(k)) = (&**base, &**idx) {
                if n == cx.param && *k >= 0 && (*k as usize) < cx.kinds.len() {
                    let kk = *k as usize;
                    return Some((format!("(__lwv{kk})"), cx.kinds[kk]));
                }
            }
            None
        }
        Expr::Unary(op, a) if op == "-" => {
            let (av, ka) = nc_num(a, cx)?;
            match ka {
                NK::Int => Some((format!("eval::rt::fast_neg(({av}))?"), NK::Int)),
                NK::Float => Some((format!("(-({av}))"), NK::Float)),
                NK::Bool => None,
            }
        }
        Expr::Binary(op, a, b) => {
            let (av, ka) = nc_num(a, cx)?;
            let (bv, kb) = nc_num(b, cx)?;
            match op.as_str() {
                "+" | "-" | "*" | "%" | "/" => {
                    if ka == NK::Bool || kb == NK::Bool { return None; }
                    if ka == NK::Int && kb == NK::Int {
                        return match op.as_str() {
                            "+" => Some((format!("eval::rt::fast_add(({av}), ({bv}))?"), NK::Int)),
                            "-" => Some((format!("eval::rt::fast_sub(({av}), ({bv}))?"), NK::Int)),
                            "*" => Some((format!("eval::rt::fast_mul(({av}), ({bv}))?"), NK::Int)),
                            "%" => Some((format!("eval::rt::fast_rem(({av}), ({bv}))?"), NK::Int)),
                            _ => None,
                        };
                    }
                    let af = to_f(av, ka);
                    let bf = to_f(bv, kb);
                    Some((match op.as_str() {
                        "+" => format!("(({af}) + ({bf}))"),
                        "-" => format!("(({af}) - ({bf}))"),
                        "*" => format!("(({af}) * ({bf}))"),
                        "/" => format!("eval::rt::fast_fdiv(({af}), ({bf}))?"),
                        _ => format!("eval::rt::fast_frem(({af}), ({bf}))?"),
                    }, NK::Float))
                }
                "==" | "!=" => {
                    let opstr = if op == "==" { "==" } else { "!=" };
                    if ka == NK::Bool || kb == NK::Bool {
                        if ka == NK::Bool && kb == NK::Bool {
                            return Some((format!("(({av}) {opstr} ({bv}))"), NK::Bool));
                        }
                        return None;
                    }
                    if ka == NK::Int && kb == NK::Int {
                        return Some((format!("(({av}) {opstr} ({bv}))"), NK::Bool));
                    }
                    let af = to_f(av, ka);
                    let bf = to_f(bv, kb);
                    Some((format!("(({af}) {opstr} ({bf}))"), NK::Bool))
                }
                "<" | "<=" | ">" | ">=" => {
                    if ka == NK::Bool || kb == NK::Bool { return None; }
                    let af = to_f(av, ka);
                    let bf = to_f(bv, kb);
                    Some((format!("(({af}) {op} ({bf}))"), NK::Bool))
                }
                "&&" | "||" => {
                    let ab = if ka == NK::Bool { av } else { format!("({{ let _ = ({av}); true }})") };
                    let bb = if kb == NK::Bool { bv } else { format!("({{ let _ = ({bv}); true }})") };
                    Some((format!("(({ab}) {op} ({bb}))"), NK::Bool))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn nc_bool(e: &Expr, cx: &NcCtx) -> Option<String> {
    match e {
        Expr::Unary(op, a) if op == "!" => {
            let (av, ka) = nc_num(a, cx)?;
            let ab = if ka == NK::Bool { av } else { format!("({{ let _ = ({av}); true }})") };
            Some(format!("(!({ab}))"))
        }
        Expr::Binary(op, a, b) if op == "&&" || op == "||" => {
            let ab = nc_bool(a, cx)?;
            let bb = nc_bool(b, cx)?;
            Some(format!("(({ab}) {op} ({bb}))"))
        }
        _ => {
            let (v, k) = nc_num(e, cx)?;
            if k == NK::Bool { Some(v) } else { Some(format!("({{ let _ = ({v}); true }})")) }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum FType { Int, Float }

fn ft_has_float(e: &Expr, params: &[String], types: &[FType]) -> bool {
    match e {
        Expr::Num(_) => true,
        Expr::Ident(n) => params.iter().position(|p| p == n).map(|i| types[i] == FType::Float).unwrap_or(false),
        Expr::Unary(_, x) => ft_has_float(x, params, types),
        Expr::Binary(_, a, b) => ft_has_float(a, params, types) || ft_has_float(b, params, types),
        _ => false,
    }
}

fn ft_is_int_expr(e: &Expr, params: &[String], types: &[FType]) -> bool {
    match e {
        Expr::Int(_) => true,
        Expr::Ident(n) => params.iter().position(|p| p == n).map(|i| types[i] == FType::Int).unwrap_or(false),
        Expr::Unary(op, x) if op == "-" => ft_is_int_expr(x, params, types),
        Expr::Binary(op, a, b) if matches!(op.as_str(), "+" | "-" | "*" | "%") =>
            ft_is_int_expr(a, params, types) && ft_is_int_expr(b, params, types),
        _ => false,
    }
}

fn ft_is_int_leaf(e: &Expr, params: &[String], types: &[FType]) -> bool {
    match e {
        Expr::Int(_) => true,
        Expr::Ident(n) => params.iter().position(|p| p == n).map(|i| types[i] == FType::Int).unwrap_or(false),
        Expr::Unary(op, x) if op == "-" => ft_is_int_leaf(x, params, types),
        _ => false,
    }
}

fn compile_f64_inner(e: &Expr, params: &[String], vars: &[&str], types: &[FType], nl: &str) -> Option<String> {
    match e {
        Expr::Int(i) => Some(format!("({i} as f64)")),
        Expr::Num(n) => Some(format!("({})", float_lit(*n))),
        Expr::Ident(n) => {
            let idx = params.iter().position(|p| p == n)?;
            if types[idx] == FType::Float { Some(format!("({})", vars[idx])) } else { Some(format!("(({}) as f64)", vars[idx])) }
        }
        Expr::Unary(op, x) if op == "-" => Some(format!("(-({}))", compile_f64_inner(x, params, vars, types, nl)?)),
        Expr::Binary(op, a, b) => {
            if ft_is_int_expr(a, params, types) && !ft_is_int_leaf(a, params, types) { return None; }
            if ft_is_int_expr(b, params, types) && !ft_is_int_leaf(b, params, types) { return None; }
            let av = compile_f64_inner(a, params, vars, types, nl)?;
            let bv = compile_f64_inner(b, params, vars, types, nl)?;
            match op.as_str() {
                "+" | "-" | "*" => Some(format!("(({av}) {op} ({bv}))")),
                "/" => Some(format!("eval::rt::fdiv(({av}), ({bv}), {nl})?")),
                "%" => Some(format!("eval::rt::frem(({av}), ({bv}), {nl})?")),
                _ => None,
            }
        }
        _ => None,
    }
}

fn compile_f64_expr(e: &Expr, params: &[String], vars: &[&str], types: &[FType], nl: &str) -> Option<String> {
    if !ft_has_float(e, params, types) { return None; }
    if ft_is_int_expr(e, params, types) { return None; }
    compile_f64_inner(e, params, vars, types, nl)
}

fn expr_pure_field(e: &Expr) -> bool {
    match e {
        Expr::Nil | Expr::Bool(_) | Expr::Int(_) | Expr::Num(_) | Expr::Str(_) | Expr::Ident(_) => true,
        Expr::List(xs) => xs.iter().all(expr_pure_field),
        Expr::Map(ps) => ps.iter().all(|(_, v)| expr_pure_field(v)),
        Expr::Unary(_, x) => expr_pure_field(x),
        Expr::Binary(op, a, b) => {
            if !expr_pure_field(a) { return false; }
            match op.as_str() {
                "+" | "-" | "*" => expr_pure_field(b),
                "%" => matches!(&**b, Expr::Int(n) if *n != 0) && matches!(&**a, Expr::Ident(_) | Expr::Int(_)),
                _ => false,
            }
        }
        _ => false,
    }
}

fn recs_map_template(
    g: &mut Gen, fields: &[(Arc<String>, Expr)], params: &[String],
    scope: &HashMap<String, String>, node: &str, a: &str, b: &str,
    one_arg: bool, lambda_code: &str, nl: &str,
) -> Result<String, AilError> {
    let mut inner = scope.clone();
    let ritem = g.fresh("ritem");
    inner.insert(params[0].clone(), ritem.clone());
    let mut field_codes = Vec::new();
    let mut key_strs = Vec::new();
    for (k, e) in fields {
        field_codes.push(expr_code_try(g, e, &inner, node)?);
        key_strs.push(rust_str(k));
    }
    let ks = format!("__KREC_{}", g.counter);
    g.counter += 1;
    let ncols = fields.len();
    let mut pushes = String::new();
    for fc in &field_codes { pushes.push_str(&format!("__flat.push({fc});")); }
    let key_list = key_strs.join(", ");
    if one_arg {
        Ok(format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ static {ks}: std::sync::OnceLock<std::sync::Arc<Vec<std::sync::Arc<String>>>> = std::sync::OnceLock::new(); let __keys = eval::rt::keys_get(&{ks}, &[{key_list}]); let __cap = if __re > 0 {{ (__re as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __flat: Vec<Value> = Vec::with_capacity(__cap * {ncols}); if 0 < __re {{ for __k in 0i64..__re {{ let {ritem} = Value::Int(__k); {pushes} }} }} Ok(Value::recs_shared(__keys, __flat)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}"))
    } else {
        Ok(format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ static {ks}: std::sync::OnceLock<std::sync::Arc<Vec<std::sync::Arc<String>>>> = std::sync::OnceLock::new(); let __keys = eval::rt::keys_get(&{ks}, &[{key_list}]); let __cap = if __re > __rs {{ (__re as i128 - __rs as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __flat: Vec<Value> = Vec::with_capacity(__cap * {ncols}); if __rs < __re {{ for __k in __rs..__re {{ let {ritem} = Value::Int(__k); {pushes} }} }} Ok(Value::recs_shared(__keys, __flat)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}"))
    }
}

enum StrPartCode { Lit(String), Num(Option<String>) }

fn parse_str_template_code(e: &Expr, params: &[String]) -> Option<Vec<StrPartCode>> {
    match e {
        Expr::Str(s) => Some(vec![StrPartCode::Lit(s.clone())]),
        Expr::Call(callee, args) if args.len() == 1 => {
            if !matches!(&**callee, Expr::Ident(n) if n == "str") { return None; }
            if matches!(&args[0], Expr::Ident(p) if p == &params[0]) { return Some(vec![StrPartCode::Num(None)]); }
            if let Expr::Str(s) = &args[0] { return Some(vec![StrPartCode::Lit(s.clone())]); }
            compile_num2(&args[0], params, &["__ki"]).map(|ne| vec![StrPartCode::Num(Some(ne))])
        }
        Expr::Binary(op, a, b) if op == "+" => {
            let mut v = parse_str_template_code(a, params)?;
            v.extend(parse_str_template_code(b, params)?);
            Some(v)
        }
        _ => None,
    }
}

fn strs_map_template(
    a: &str, b: &str, one_arg: bool, parts: &[StrPartCode], lambda_code: &str, nl: &str,
) -> String {
    let mut est: usize = 1;
    let mut body = String::new();
    for p in parts {
        match p {
            StrPartCode::Lit(s) => { est += s.len(); body.push_str(&format!("__data.push_str({});", rust_str(s))); }
            StrPartCode::Num(None) => {
                est += 6;
                body.push_str("let _ = std::fmt::Write::write_fmt(&mut __data, format_args!(\"{}\", __k));");
            }
            StrPartCode::Num(Some(expr)) => {
                est += 6;
                body.push_str(&format!("let __calc = (|| -> Option<i128> {{ Some({expr}) }})(); match __calc {{ Some(__v) => {{ if __v < i64::MIN as i128 || __v > i64::MAX as i128 {{ __ok = false; break; }} let _ = std::fmt::Write::write_fmt(&mut __data, format_args!(\"{{}}\", __v as i64)); }} None => {{ __ok = false; break; }} }}"));
            }
        }
    }
    if one_arg {
        format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ let __cap = if __re > 0 {{ (__re as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __data = String::with_capacity(__cap.saturating_mul({est}).saturating_add(1)); let mut __offs: Vec<usize> = Vec::with_capacity(__cap.saturating_add(1)); __offs.push(0); let mut __ok = true; if 0 < __re {{ for __k in 0i64..__re {{ let __ki = __k as i128; {body} __offs.push(__data.len()); }} }} if __ok {{ Ok(Value::strs_from_raw(__data, __offs)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__re)], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}")
    } else {
        format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ let __cap = if __re > __rs {{ (__re as i128 - __rs as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __data = String::with_capacity(__cap.saturating_mul({est}).saturating_add(1)); let mut __offs: Vec<usize> = Vec::with_capacity(__cap.saturating_add(1)); __offs.push(0); let mut __ok = true; if __rs < __re {{ for __k in __rs..__re {{ let __ki = __k as i128; {body} __offs.push(__data.len()); }} }} if __ok {{ Ok(Value::strs_from_raw(__data, __offs)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__rs), Value::Int(__re)], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}")
    }
}

fn matrix_map_template(
    g: &mut Gen, items: &[Expr], params: &[String],
    scope: &HashMap<String, String>, node: &str, a: &str, b: &str,
    one_arg: bool, lambda_code: &str, nl: &str,
) -> Result<String, AilError> {
    let mut inner = scope.clone();
    let mitem = g.fresh("mitem");
    inner.insert(params[0].clone(), mitem.clone());
    let mut pushes = String::new();
    for e in items {
        let fc = expr_code(g, e, &inner, node)?;
        pushes.push_str(&format!("__flat.push(({fc})?);"));
    }
    let width = items.len();
    if one_arg {
        Ok(format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ let __cap = if __re > 0 {{ (__re as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __flat: Vec<Value> = Vec::with_capacity(__cap * {width}); if 0 < __re {{ for __k in 0i64..__re {{ let {mitem} = Value::Int(__k); {pushes} }} }} Ok(Value::matrix({width}, __flat)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}"))
    } else {
        Ok(format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ let __cap = if __re > __rs {{ (__re as i128 - __rs as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __flat: Vec<Value> = Vec::with_capacity(__cap * {width}); if __rs < __re {{ for __k in __rs..__re {{ let {mitem} = Value::Int(__k); {pushes} }} }} Ok(Value::matrix({width}, __flat)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}"))
    }
}

fn range_call_args<'a>(e: &'a Expr) -> Option<&'a [Expr]> {
    if let Expr::Call(callee, args) = e {
        if let Expr::Ident(name) = &**callee {
            if name == "range" && (args.len() == 1 || args.len() == 2) {
                return Some(args.as_slice());
            }
        }
    }
    None
}

/// Fixed-arity hot stdlib builtins that get a stack-slice direct call in AOT codegen
/// (avoids per-call `Vec<Value>` allocation and the generic call_builtin dispatch).
fn hot_builtin_arity(name: &str) -> Option<(usize, usize)> {
    Some(match name {
        "vec_len" | "vec_pop" | "vec_to_list" | "vec_clear" | "vec_from" | "dict_len" | "dict_keys"
        | "dict_to_map" | "dict_clear" | "dict_from" | "buf_to_bytes" | "buf_len" | "net_close"
        | "net_peer" | "net_local" => (1, 1),
        "vec_push" | "vec_get" | "dict_get" | "dict_has" | "dict_del" | "buf_push" => (2, 2),
        "vec_set" | "dict_set" | "vec_slice" => (3, 3),
        "net_read" | "net_read_exact" | "net_write" => (2, 3),
        "net_read_all" | "net_accept" => (1, 2),
        _ => return None,
    })
}

fn expr_code_lambda(g: &mut Gen, params: &[String], ptypes: &[Option<crate::ast::TypeExpr>], body: &Expr, scope: &HashMap<String, String>, node: &str, self_name: Option<&str>) -> Result<String, AilError> {
let mut free = BTreeSet::new();
            let mut bound: Vec<String> = params.to_vec();
            collect_refs(body, &mut bound, &mut free);
            let mut capture_src: Vec<(String, String)> = Vec::new();
            // always capture holes for nested hole expressions
            if let Some(h) = scope.get("__holes") {
                capture_src.push(("__holes".into(), h.clone()));
            }
            for name in &free {
                if params.contains(name) { continue; }
                if let Some(outer) = scope.get(name) {
                    capture_src.push((name.clone(), outer.clone()));
                }
            }
            let mut cap_lets = Vec::new();
            let mut inner_scope: HashMap<String, String> = scope.clone();
            for (name, outer) in &capture_src {
                let cap = g.fresh("cap");
                cap_lets.push(format!("let {cap} = ({outer}).clone();"));
                inner_scope.insert(name.clone(), cap);
            }
            let mut param_vars = Vec::new();
            for (i, p) in params.iter().enumerate() {
                let pv = format!("p{i}");
                inner_scope.insert(p.clone(), pv.clone());
                param_vars.push((pv, format!("args[{i}].clone()")));
            }
            let body_code = expr_code(g, body, &inner_scope, node)?;
            let n = params.len();
            let bindings: Vec<String> = param_vars.iter().map(|(pv, src)| format!("let {pv}: Value = {src};")).collect();
            let mut checks = String::new();
            for (i, p) in params.iter().enumerate() {
                if let Some(pt) = ptypes.get(i).and_then(|t| t.as_ref()) {
                    let tc = type_code(pt);
                    checks.push_str(&format!(" if !({tc}).matches(&args[{i}]) {{ return Err(eval::AilError::new(\"E_TYPE\", format!(\"lambda parameter `{p}` expects {{}} (got {{}})\", ({tc}).show(), args[{i}].display()))); }}"));
                }
            }
            let frame_name = self_name.unwrap_or("<lambda>");
            Ok(format!(
                "{{ {} Ok(Value::native_lambda(move |args: &[Value]| -> Result<Value, eval::AilError> {{ if args.len() != {n} {{ return Err(eval::AilError::new(\"E_ARITY\", format!(\"lambda expects {n} args, got {{}}\", args.len()))); }}{checks} {} {body_code} }}, {fn_name}, {n})) }}",
                cap_lets.join(" "), bindings.join(" "), fn_name = rust_str(frame_name)
            ))
}

fn simplify_ok_value(code: String) -> String {
    if let Some(rest) = code.strip_prefix("Ok(") {
        if rest.ends_with(')') {
            return format!("({})", &rest[..rest.len() - 1]);
        }
    }
    format!("({code})?")
}

fn expr_code_try(g: &mut Gen, expr: &Expr, scope: &HashMap<String, String>, node: &str) -> Result<String, AilError> {
    Ok(simplify_ok_value(expr_code(g, expr, scope, node)?))
}

fn expr_code(g: &mut Gen, expr: &Expr, scope: &HashMap<String, String>, node: &str) -> Result<String, AilError> {
    Ok(match expr {
        Expr::Nil => "Ok(Value::Nil)".into(),
        Expr::Bool(b) => format!("Ok(Value::Bool({b}))"),
        Expr::Int(i) => format!("Ok(Value::Int({i}))"),
        Expr::Num(n) => format!("Ok(Value::Num({}))", float_lit(*n)),
        Expr::Str(s) => {
            let kn = format!("__AILS_{}", g.counter);
            g.counter += 1;
            format!("{{ static {kn}: std::sync::OnceLock<std::sync::Arc<String>> = std::sync::OnceLock::new(); Ok(Value::str(eval::rt::key_get(&{kn}, {}))) }}", rust_str(s))
        }
        Expr::Ident(name) => {
            if let Some(var) = scope.get(name) {
                format!("Ok(({}).clone())", var)
            } else if is_builtin(name) {
                format!("Ok(Value::builtin({}))", rust_str(name))
            } else {
                return Err(AilError::new("E_UNBOUND", format!("unbound name: {name}")).with_node(node));
            }
        }
        Expr::List(xs) => {
            if xs.len() > 8 {
                let v = g.fresh("xs");
                let mut stmts = format!("let mut {v}: Vec<Value> = Vec::with_capacity({}); ", xs.len());
                for x in xs {
                    let item = expr_code_try(g, x, scope, node)?;
                    stmts.push_str(&format!("{v}.push({item}); "));
                }
                format!("{{ {stmts}Ok(Value::list({v})) }}")
            } else {
                let mut parts = Vec::new();
                for x in xs { parts.push(expr_code_try(g, x, scope, node)?); }
                if (1..=4).contains(&parts.len()) {
                    format!("Ok(Value::list{}({}))", parts.len(), parts.join(", "))
                } else {
                    format!("Ok(Value::list(vec![{}]))", parts.join(", "))
                }
            }
        }
        Expr::Map(ps) => {
            let mut stats = Vec::new();
            let mut parts = Vec::new();
            for (idx, (k, v)) in ps.iter().enumerate() {
                let kn = format!("__AILK_{}_{}", g.counter, idx);
                stats.push(format!("static {kn}: std::sync::OnceLock<std::sync::Arc<String>> = std::sync::OnceLock::new();"));
                parts.push(format!("(eval::rt::key_get(&{kn}, {}), {})", rust_str(k), expr_code_try(g, v, scope, node)?));
            }
            g.counter += 1;
            if ps.len() > 8 {
                let vm = g.fresh("mp");
                let mut stmts = format!("let mut {vm} = Vec::with_capacity({}); ", ps.len());
                for part in &parts { stmts.push_str(&format!("{vm}.push({part}); ")); }
                format!("{{ {} {stmts} Ok(Value::record({vm})) }}", stats.join(" "))
            } else {
                let call = match ps.len() {
                    1 | 2 | 3 | 4 => format!("Value::record{}({})", ps.len(), parts.join(", ")),
                    _ => format!("Value::record(vec![{}])", parts.join(", ")),
                };
                format!("{{ {} Ok({call}) }}", stats.join(" "))
            }
        }
        Expr::Index(a, b) => {
            let av = expr_code(g, a, scope, node)?;
            if let Expr::Str(k) = &**b {
                return Ok(format!("eval::rt::index_str(({av})?, {}, {})", rust_str(k), rust_str(node)));
            }
            if let Expr::Int(i) = &**b {
                return Ok(format!("eval::rt::index_int(({av})?, {i}, {})", rust_str(node)));
            }
            let bv = expr_code(g, b, scope, node)?;
            format!("eval::rt::index(({av})?, ({bv})?, {})", rust_str(node))
        }
        Expr::Unary(op, e) => {
            let ev = expr_code(g, e, scope, node)?;
            format!("eval::rt::unary({}, ({ev})?, {})", rust_str(op), rust_str(node))
        }
        Expr::Binary(op, a, b) => {
            if op == "&&" || op == "||" {
                let av = expr_code(g, a, scope, node)?;
                let bv = expr_code(g, b, scope, node)?;
                let l = g.fresh("bool_l");
                if op == "&&" {
                    format!("{{ let {l} = ({av})?; if !{l}.truthy() {{ Ok(Value::Bool(false)) }} else {{ Ok(Value::Bool(({bv})?.truthy())) }} }}")
                } else {
                    format!("{{ let {l} = ({av})?; if {l}.truthy() {{ Ok(Value::Bool(true)) }} else {{ Ok(Value::Bool(({bv})?.truthy())) }} }}")
                }
            } else {
                let av = expr_code(g, a, scope, node)?;
                let bv = expr_code(g, b, scope, node)?;
                match op.as_str() {
                    "+" => format!("eval::rt::add(({av})?, ({bv})?, {})", rust_str(node)),
                    "-" => format!("eval::rt::sub(({av})?, ({bv})?, {})", rust_str(node)),
                    "*" => format!("eval::rt::mul(({av})?, ({bv})?, {})", rust_str(node)),
                    "/" => format!("eval::rt::div(({av})?, ({bv})?, {})", rust_str(node)),
                    "%" => format!("eval::rt::rem(({av})?, ({bv})?, {})", rust_str(node)),
                    "==" => format!("eval::rt::eq(({av})?, ({bv})?, {})", rust_str(node)),
                    "!=" => format!("eval::rt::ne(({av})?, ({bv})?, {})", rust_str(node)),
                    "<" => format!("eval::rt::lt(({av})?, ({bv})?, {})", rust_str(node)),
                    "<=" => format!("eval::rt::le(({av})?, ({bv})?, {})", rust_str(node)),
                    ">" => format!("eval::rt::gt(({av})?, ({bv})?, {})", rust_str(node)),
                    ">=" => format!("eval::rt::ge(({av})?, ({bv})?, {})", rust_str(node)),
                    _ => format!("eval::rt::binary({}, ({av})?, ({bv})?, {})", rust_str(op), rust_str(node)),
                }
            }
        }
        Expr::Call(callee, args) => {
            // Inline loop specialization: map/filter/fold with a literal lambda callback.
            if let Expr::Ident(name) = &**callee {
                if !scope.contains_key(name) && is_builtin(name) {
                    // loop_while(init, fn(s) => cond, fn(s) => body) with literal lambdas: emit a real
                    // Rust loop (no per-iteration closure/Value dispatch). Semantics identical to the
                    // builtin: stop(v)/continue(v) markers and nil-as-stop are handled inline.
                    if name == "loop_while" && args.len() == 3 {
                        if let (Expr::Lambda { params: cparams, ptypes: cpt, body: cbody }, Expr::Lambda { params: bparams, ptypes: bpt, body: bbody }) = (&args[1], &args[2]) {
                            if cparams.len() == 1 && bparams.len() == 1
                                && cpt.iter().all(|t| t.is_none()) && bpt.iter().all(|t| t.is_none()) {
                                let initc = expr_code(g, &args[0], scope, node)?;
                                let sp1 = g.fresh("lw_s");
                                let mut cscope = scope.clone();
                                cscope.insert(cparams[0].clone(), sp1.clone());
                                let condc = expr_code(g, cbody, &cscope, node)?;
                                let sp2 = g.fresh("lw_s");
                                let mut bscope = scope.clone();
                                bscope.insert(bparams[0].clone(), sp2.clone());
                                let bodyc = expr_code(g, bbody, &bscope, node)?;
                                let nlv = g.fresh("lw_out");
                                let st = g.fresh("lw_state");
                                let node_lit = rust_str(node);
                                let generic = format!(
                                    "{{ let mut {st} = __lw_init; let {nlv} = loop {{ if eval::rt::task_cancelled() {{ return Err(eval::rt::cancel_error({node_lit})); }} let {sp1} = {st}.clone(); let __lwc = ({condc})?; if !__lwc.truthy() {{ break {st}; }} let {sp2} = {st}.clone(); let __lwb = ({bodyc})?; if let Some(__lwm) = __lwb.as_map_ref() {{ if __lwm.len() == 1 {{ if let Some(__lws) = __lwm.get(\"__ail_stop__\") {{ break __lws.clone(); }} if let Some(__lwc2) = __lwm.get(\"__ail_continue__\") {{ {st} = __lwc2.clone(); continue; }} }} }} if __lwb.is_nil() {{ break {st}; }} {st} = __lwb; }}; Ok({nlv}) }}"
                                );
                                // String-accumulator fast path: `s => s + <outer-only str>` grows a single
                                // String buffer (O(n) instead of one copy per iteration); the iteration
                                // count follows from the length bound. Any runtime mismatch falls back.
                                if let Some((is_lt, bound_expr, chunk_expr)) = string_loop_shape(cparams, cbody, bparams, bbody, scope) {
                                    let boundc = expr_code(g, bound_expr, scope, node)?;
                                    let chunkc = expr_code(g, chunk_expr, scope, node)?;
                                    let tmpl = r#"{ let __lw_init = (__LINIT__)?; let __lw_fast: Option<Value> = (|| -> Option<Value> {
    let __lw_s0 = __lw_init.as_str_ref()?.to_string();
    let __lw_bound = match (|| -> Result<Value, eval::AilError> { (__LBOUND__) })().ok().and_then(|v| v.as_int()) { Some(__b) => __b as i128, None => return None };
    let __lw_chunk_v = match (|| -> Result<Value, eval::AilError> { (__LCHUNK__) })().ok() { Some(__v) => __v, None => return None };
    let __lw_chunk = __lw_chunk_v.as_str_ref()?.to_string();
    let __lw_len = __lw_s0.len() as i128;
    let __lw_clen = __lw_chunk.len() as i128;
    let __lw_lt: bool = __ISLT__;
    let __lw_cond = |l: i128| if __lw_lt { l < __lw_bound } else { l <= __lw_bound };
    if __lw_clen == 0 {
        if !__lw_cond(__lw_len) { return Some(__lw_init.clone()); }
        let mut __lw_t: u32 = 0;
        loop {
            __lw_t = __lw_t.wrapping_add(1);
            if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() { return None; }
        }
    }
    let __lw_k: i128 = if __lw_lt {
        if __lw_len >= __lw_bound { 0 } else { (__lw_bound - __lw_len + __lw_clen - 1) / __lw_clen }
    } else if __lw_len > __lw_bound { 0 } else { (__lw_bound - __lw_len) / __lw_clen + 1 };
    let __lw_k = if __lw_k < 0 { 0usize } else { __lw_k as usize };
    let __lw_total = (__lw_s0.len() as u128).checked_add((__lw_k as u128).checked_mul(__lw_clen as u128)?)?;
    if __lw_total > (1u128 << 30) { return None; }
    let mut __lw_out = String::with_capacity(__lw_total as usize);
    __lw_out.push_str(&__lw_s0);
    for __lw_j in 0..__lw_k {
        if __lw_j > 0 && (__lw_j & 0xff) == 0 && eval::rt::task_cancelled() { return None; }
        __lw_out.push_str(&__lw_chunk);
    }
    Some(Value::str(__lw_out))
})();
match __lw_fast { Some(__lw_fv) => Ok(__lw_fv), None => __LGENERIC__ } }"#;
                                    let code = tmpl
                                        .replace("__LINIT__", &initc)
                                        .replace("__LBOUND__", &boundc)
                                        .replace("__LCHUNK__", &chunkc)
                                        .replace("__ISLT__", if is_lt { "true" } else { "false" })
                                        .replace("__LGENERIC__", &generic);
                                    return Ok(code);
                                }
                                // Numeric fast path: pure-int cond/body lambdas run as an i128 register loop.
                                let mut scx = StCtx { params: cparams, tuple_n: None, map_keys: Vec::new(), mlocs: Vec::new(), scope, ext: Vec::new(), ilocs: Vec::new(), blocs: Vec::new(), tmp: 0 };
                                if let Some(cb) = st_bool(cbody, &mut scx) {
                                    scx.params = bparams;
                                    if let Some(nb) = st_num(bbody, &mut scx) {
                                        let ext_decls = st_ext_decls(&scx.ext);
                                        return Ok(format!(
                                            "{{ let __lw_init = ({initc})?; let __lw_fast: Option<Value> = (|| -> Option<Value> {{ let __lw_i0 = __lw_init.as_int()?; let mut __lw_i: i128 = __lw_i0 as i128; {ext_decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ return None; }} let __lwv: i128 = __lw_i; let __lw_c = (|| -> Option<bool> {{ Some({cb}) }})(); match __lw_c {{ Some(true) => {{}}, Some(false) => break, None => return None }} let __lw_n = (|| -> Option<i128> {{ Some({nb}) }})(); match __lw_n {{ Some(__nv) => {{ if __nv < i64::MIN as i128 || __nv > i64::MAX as i128 {{ return None; }} __lw_i = __nv; }}, None => return None }} }} Some(eval::rt::int_or_num_pub(__lw_i)) }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {generic} }} }}"
                                        ));
                                    }
                                    if let Some(LwItem::Call { pre, call }) = lw_body_item(bbody, &mut scx, scope, node, false) {
                                        let ext_decls = st_ext_decls(&scx.ext);
                                        return Ok(format!(
                                            "{{ let __lw_init = ({initc})?; let mut __lw_next: Value = __lw_init.clone(); let __lw_fast: Option<Value> = (|| -> Option<Value> {{ let __lw_i0 = __lw_init.as_int()?; let mut __lwv: i128 = __lw_i0 as i128; {ext_decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ __lw_next = eval::rt::int_or_num_pub(__lwv); return None; }} let __lw_c = (|| -> Option<bool> {{ Some({cb}) }})(); match __lw_c {{ Some(true) => {{}}, Some(false) => {{ __lw_next = eval::rt::int_or_num_pub(__lwv); return Some(eval::rt::int_or_num_pub(__lwv)); }}, None => {{ __lw_next = eval::rt::int_or_num_pub(__lwv); return None; }} }} let __lw_pre = (|| -> Option<i128> {{ Some({pre}) }})(); let __lw_pre = match __lw_pre {{ Some(__v) => __v, None => {{ __lw_next = eval::rt::int_or_num_pub(__lwv); return None; }} }}; let __lw_cok = (|| -> Option<bool> {{ Some(({call}).is_ok()) }})(); if !matches!(__lw_cok, Some(true)) {{ __lw_next = eval::rt::int_or_num_pub(__lwv); return None; }} if __lw_pre < i64::MIN as i128 || __lw_pre > i64::MAX as i128 {{ __lw_next = eval::rt::int_or_num_pub(__lwv); return None; }} __lwv = __lw_pre; }} }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {{ let __lw_init = __lw_next; {generic} }} }} }}"
                                        ));
                                    }
                                }
                                // Scalar float fast path: `loop_while(1.5, x => x < 10, x => x + 0.5)`
                                // keeps the state in one f64 register; int init falls back to the int path/generic.
                                {
                                    let mut fcx = FcCtx { params: cparams, tuple_n: None, scope, ext: Vec::new(), tmp: 0 };
                                    if let Some(cb) = fc_bool(cbody, &mut fcx) {
                                        fcx.params = bparams;
                                        if let Some(nb) = fc_num(bbody, &mut fcx) {
                                            let ext_decls = fc_ext_decls(&fcx.ext);
                                            return Ok(format!(
                                                "{{ let __lw_init = ({initc})?; let __lw_fast: Option<Value> = (|| -> Option<Value> {{ let mut __lwv: f64 = __lw_init.as_num()?; {ext_decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ return None; }} if !({cb}) {{ break; }} let __lw_n: f64 = {nb}; __lwv = __lw_n; }} Some(Value::Num(__lwv)) }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {generic} }} }}"
                                            ));
                                        }
                                    }
                                }
                                // Map fast path: fixed-shape scalar-int map state `{i: 0, acc: 0}` unboxed into
                                // `__lwv0..` i128 registers; top-level `let` chains in the body become per-iteration
                                // `__lwlN` registers (no per-iteration map/value allocation).
                                {
                                    let mut cur_body: &Expr = &**bbody;
                                    let mut lets: Vec<(String, &Expr)> = Vec::new();
                                    let mut shape_ok = true;
                                    while let Expr::Let(name, val, rest) = cur_body {
                                        if lets.len() >= 16 || lets.iter().any(|(n, _)| n == name) { shape_ok = false; break; }
                                        lets.push((name.clone(), &**val));
                                        cur_body = &**rest;
                                    }
                                    if shape_ok {
                                        if let Expr::Map(bfields) = cur_body {
                                            let mut keys: Vec<String> = bfields.iter().map(|(k, _)| k.to_string()).collect();
                                            keys.sort();
                                            keys.dedup();
                                            let n = keys.len();
                                            if n > 0 && n <= 12 && n == bfields.len() && n + lets.len() <= 24 {
                                                let mut mcx = StCtx { params: cparams, tuple_n: None, map_keys: keys.clone(), mlocs: Vec::new(), scope, ext: Vec::new(), ilocs: Vec::new(), blocs: Vec::new(), tmp: 0 };
                                                if let Some(cb) = st_bool(cbody, &mut mcx) {
                                                    mcx.params = bparams;
                                                    let mut ok = true;
                                                    let mut let_lines = String::new();
                                                    for (i, (lname, lval)) in lets.iter().enumerate() {
                                                        let Some(vc) = st_num(lval, &mut mcx) else { ok = false; break; };
                                                        let reg = format!("__lwl{i}");
                                                        let_lines.push_str(&format!("let {reg}: i128 = {vc}; "));
                                                        mcx.mlocs.push((lname.clone(), reg));
                                                    }
                                                    let mut bexprs: Vec<Option<String>> = vec![None; n];
                                                    if ok {
                                                        for (k, v) in bfields {
                                                            let Some(pos) = keys.iter().position(|x| x == k.as_str()) else { ok = false; break; };
                                                            if bexprs[pos].is_some() { ok = false; break; }
                                                            match st_num(v, &mut mcx) {
                                                                Some(x) => bexprs[pos] = Some(x),
                                                                None => { ok = false; break; }
                                                            }
                                                        }
                                                    }
                                                    if ok && bexprs.iter().all(|x| x.is_some()) {
                                                        let arr = bexprs.into_iter().map(|x| x.unwrap()).collect::<Vec<_>>().join(", ");
                                                        let decls: String = keys.iter().enumerate().map(|(k, key)| format!("let mut __lwv{k}: i128 = match __lw_m.get({}) {{ Some(__x) => match __x.as_int() {{ Some(__y) => __y as i128, None => return None }}, None => return None }};", rust_str(key))).collect();
                                                        let ext_decls = st_ext_decls(&mcx.ext);
                                                        let assign: String = (0..n).map(|k| format!("if __lw_arr[{k}] < i64::MIN as i128 || __lw_arr[{k}] > i64::MAX as i128 {{ return None; }} __lwv{k} = __lw_arr[{k}];")).collect();
                                                        let inserts: String = keys.iter().enumerate().map(|(k, key)| format!("__lw_out.insert({}.to_string(), Value::Int(__lwv{k} as i64));", rust_str(key))).collect();
                                                        return Ok(format!(
                                                            "{{ let __lw_init = ({initc})?; let __lw_fast: Option<Value> = (|| -> Option<Value> {{ let __lw_m = __lw_init.as_map_ref()?; if __lw_m.len() != {n} {{ return None; }} {decls} {ext_decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ return None; }} let __lw_c = (|| -> Option<bool> {{ Some({cb}) }})(); match __lw_c {{ Some(true) => {{}}, Some(false) => break, None => return None }} {let_lines} let __lw_arr = (|| -> Option<[i128; {n}]> {{ Some([{arr}]) }})(); match __lw_arr {{ Some(__lw_arr) => {{ {assign} }}, None => return None }} }} let mut __lw_out: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new(); {inserts} Some(Value::map(__lw_out)) }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {generic} }} }}"
                                                        ));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                // Tuple fast path: fixed-length int list state `[a, b, ...]` unboxed into
                                // `__lwv0..` i128 registers (no list allocation per iteration).
                                if let Expr::List(items) = &**bbody {
                                    let n = items.len();
                                    if (1..=8).contains(&n) {
                                        let mut tcx = StCtx { params: cparams, tuple_n: Some(n), map_keys: Vec::new(), mlocs: Vec::new(), scope, ext: Vec::new(), ilocs: Vec::new(), blocs: Vec::new(), tmp: 0 };
                                        if let Some(cb) = st_bool(cbody, &mut tcx) {
                                            tcx.params = bparams;
                                            let mut bexprs = Vec::new();
                                            let mut ok = true;
                                            for it in items {
                                                match st_num(it, &mut tcx) { Some(x) => bexprs.push(x), None => { ok = false; break; } }
                                            }
                                            if ok {
                                                let decls: String = (0..n).map(|k| format!("let mut __lwv{k}: i128 = match __lw_xs[{k}].as_int() {{ Some(__x) => __x as i128, None => return None }};")).collect();
                                                let ext_decls = st_ext_decls(&tcx.ext);
                                                let assign: String = (0..n).map(|k| format!("if __lw_arr[{k}] < i64::MIN as i128 || __lw_arr[{k}] > i64::MAX as i128 {{ return None; }} __lwv{k} = __lw_arr[{k}];")).collect();
                                                let ret: String = (0..n).map(|k| format!("__lwv{k} as i64")).collect::<Vec<_>>().join(", ");
                                                let arr: String = bexprs.join(", ");
                                                return Ok(format!(
                                                    "{{ let __lw_init = ({initc})?; let __lw_fast: Option<Value> = (|| -> Option<Value> {{ let __lw_xs = __lw_init.as_list_ref()?; if __lw_xs.len() != {n} {{ return None; }} {decls} {ext_decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ return None; }} let __lw_c = (|| -> Option<bool> {{ Some({cb}) }})(); match __lw_c {{ Some(true) => {{}}, Some(false) => break, None => return None }} let __lw_arr = (|| -> Option<[i128; {n}]> {{ Some([{arr}]) }})(); match __lw_arr {{ Some(__lw_arr) => {{ {assign} }}, None => return None }} }} Some(Value::ints(vec![{ret}])) }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {generic} }} }}"
                                                ));
                                            }
                                        }
                                        // Side-effect fast path: exactly one `when <hot builtin>(args) { _ => pure_int }`
                                        // in the loop body. Pure parts are evaluated before the call; on any bailout
                                        // the generic loop resumes from `__lw_next` (state at iteration start) so
                                        // completed iterations' side effects are never replayed.
                                        let mut tcx = StCtx { params: cparams, tuple_n: Some(n), map_keys: Vec::new(), mlocs: Vec::new(), scope, ext: Vec::new(), ilocs: Vec::new(), blocs: Vec::new(), tmp: 0 };
                                        if let Some(cb) = st_bool(cbody, &mut tcx) {
                                            tcx.params = bparams;
                                            let mut pre_exprs: Vec<String> = Vec::new();
                                            let mut call_expr: Option<String> = None;
                                            let mut ok = true;
                                            for it in items {
                                                match lw_body_item(it, &mut tcx, scope, node, false) {
                                                    Some(LwItem::Pure(x)) => pre_exprs.push(x),
                                                    Some(LwItem::Call { pre, call }) => {
                                                        if call_expr.is_some() { ok = false; break; }
                                                        call_expr = Some(call);
                                                        pre_exprs.push(pre);
                                                    }
                                                    None => { ok = false; break; }
                                                }
                                            }
                                            if ok {
                                                if let Some(call) = call_expr {
                                                    let decls: String = (0..n).map(|k| format!("let mut __lwv{k}: i128 = match __lw_xs[{k}].as_int() {{ Some(__x) => __x as i128, None => return None }};")).collect();
                                                    let ext_decls = st_ext_decls(&tcx.ext);
                                                    let ret: String = (0..n).map(|k| format!("__lwv{k} as i64")).collect::<Vec<_>>().join(", ");
                                                    let pre_arr: String = pre_exprs.join(", ");
                                                    let assigns: String = (0..n).map(|k| format!("__lwv{k} = __lw_pre[{k}];")).collect();
                                                    return Ok(format!(
                                                        "{{ let __lw_init = ({initc})?; let mut __lw_next: Value = __lw_init.clone(); let __lw_fast: Option<Value> = (|| -> Option<Value> {{ let __lw_xs = __lw_init.as_list_ref()?; if __lw_xs.len() != {n} {{ return None; }} {decls} {ext_decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ __lw_next = Value::ints(vec![{ret}]); return None; }} let __lw_c = (|| -> Option<bool> {{ Some({cb}) }})(); match __lw_c {{ Some(true) => {{}}, Some(false) => {{ __lw_next = Value::ints(vec![{ret}]); return Some(Value::ints(vec![{ret}])); }}, None => {{ __lw_next = Value::ints(vec![{ret}]); return None; }} }} let __lw_pre = (|| -> Option<[i128; {n}]> {{ Some([{pre_arr}]) }})(); let __lw_pre = match __lw_pre {{ Some(__v) => __v, None => {{ __lw_next = Value::ints(vec![{ret}]); return None; }} }}; let __lw_cok = (|| -> Option<bool> {{ Some(({call}).is_ok()) }})(); if !matches!(__lw_cok, Some(true)) {{ __lw_next = Value::ints(vec![{ret}]); return None; }} if __lw_pre.iter().any(|__x| *__x < i64::MIN as i128 || *__x > i64::MAX as i128) {{ __lw_next = Value::ints(vec![{ret}]); return None; }} {assigns} }} }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {{ let __lw_init = __lw_next; {generic} }} }} }}"
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                                // Nested fixed-shape int list state `[[a, b], [c, d]]` unboxed into
                                // `__lwv0..` i128 registers (no nested list allocation per iteration).
                                if let Some((ks, rows, cols)) = nested_slot_kinds(&args[0]) {
                                    if let Expr::List(rows_e) = &**bbody {
                                        if rows_e.len() == rows {
                                            let ccx = NcCtx { param: cparams[0].as_str(), kinds: &ks, nested: Some((rows, cols)) };
                                            let bcx = NcCtx { param: bparams[0].as_str(), kinds: &ks, nested: Some((rows, cols)) };
                                            if let Some(cb) = nc_bool(cbody, &ccx) {
                                                let mut cells: Vec<String> = Vec::new();
                                                let mut bok = true;
                                                for (ri, r) in rows_e.iter().enumerate() {
                                                    // Row alias `s[k]` copies that row's slots.
                                                    if let Expr::Index(a, b) = r {
                                                        if let (Expr::Ident(p), Expr::Int(k)) = (&**a, &**b) {
                                                            let kk = *k;
                                                            if p.as_str() == bparams[0].as_str() && kk >= 0 && (kk as usize) < rows {
                                                                let base = (kk as usize) * cols;
                                                                let mut alias_ok = true;
                                                                for c in 0..cols {
                                                                    if ks[base + c] != ks[ri * cols + c] { alias_ok = false; break; }
                                                                }
                                                                if alias_ok {
                                                                    for c in 0..cols { cells.push(format!("__lwv{}", base + c)); }
                                                                    continue;
                                                                }
                                                                bok = false; break;
                                                            }
                                                        }
                                                    }
                                                    match r {
                                                        Expr::List(cs) if cs.len() == cols => {
                                                            for (c, ce) in cs.iter().enumerate() {
                                                                match nc_num(ce, &bcx) {
                                                                    Some((code, k)) if k == ks[ri * cols + c] => cells.push(code),
                                                                    _ => { bok = false; break; }
                                                                }
                                                            }
                                                        }
                                                        _ => { bok = false; }
                                                    }
                                                    if !bok { break; }
                                                }
                                                if bok && cells.len() == rows * cols {
                                                    let n = rows * cols;
                                                    let mut decls = String::new();
                                                    for r in 0..rows {
                                                        decls.push_str(&format!("if eval::rt::lw_len(&eval::rt::lw_slot(&__lw_init, {r})?)? != {cols} {{ return None; }} "));
                                                    }
                                                    let mut tys: Vec<&str> = Vec::new();
                                                    let mut rets: Vec<String> = Vec::new();
                                                    for (k, kind) in ks.iter().enumerate() {
                                                        let r = k / cols;
                                                        let c = k % cols;
                                                        match kind {
                                                            NK::Int => {
                                                                decls.push_str(&format!("let mut __lwv{k}: i128 = match eval::rt::lw_slot(&eval::rt::lw_slot(&__lw_init, {r})?, {c}).and_then(|__v| __v.as_int()) {{ Some(__x) => __x as i128, None => return None }}; "));
                                                                tys.push("i128");
                                                                rets.push(format!("Value::Int(__lwv{k} as i64)"));
                                                            }
                                                            NK::Float => {
                                                                decls.push_str(&format!("let mut __lwv{k}: f64 = match eval::rt::lw_slot(&eval::rt::lw_slot(&__lw_init, {r})?, {c}).and_then(|__v| __v.as_num()) {{ Some(__x) => __x, None => return None }}; "));
                                                                tys.push("f64");
                                                                rets.push(format!("Value::Num(__lwv{k})"));
                                                            }
                                                            NK::Bool => {
                                                                decls.push_str(&format!("let mut __lwv{k}: bool = match eval::rt::lw_slot(&eval::rt::lw_slot(&__lw_init, {r})?, {c}).and_then(|__v| __v.as_bool()) {{ Some(__x) => __x, None => return None }}; "));
                                                                tys.push("bool");
                                                                rets.push(format!("Value::Bool(__lwv{k})"));
                                                            }
                                                        }
                                                    }
                                                    let ty = format!("({})", tys.join(", "));
                                                    let lhs: String = (0..n).map(|k| format!("__lwv{k}")).collect::<Vec<_>>().join(", ");
                                                    let arr: String = cells.join(", ");
                                                    let mut row_outs: Vec<String> = Vec::new();
                                                    for r in 0..rows {
                                                        let cs: Vec<String> = (0..cols).map(|c| rets[r * cols + c].clone()).collect();
                                                        row_outs.push(format!("Value::list(vec![{}])", cs.join(", ")));
                                                    }
                                                    let ret = format!("Value::list(vec![{}])", row_outs.join(", "));
                                                    return Ok(format!(
                                                        "{{ let __lw_init = ({initc})?; let __lw_fast: Option<Value> = (|| -> Option<Value> {{ if eval::rt::lw_len(&__lw_init)? != {rows} {{ return None; }} {decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ return None; }} let __lw_c = (|| -> Option<bool> {{ Some({cb}) }})(); match __lw_c {{ Some(true) => {{}}, Some(false) => break, None => return None }} let __lw_next: {ty} = (|| -> Option<{ty}> {{ Some(({arr})) }})()?; ({lhs}) = __lw_next; }} Some({ret}) }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {generic} }} }}"
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                                // Mixed numeric/bool tuple fast path: literal list state `[1.5, 0]`
                                // unboxed into per-slot i128 / f64 / bool registers. Only literal
                                // initial lists (kinds known statically) with at least one int or bool
                                // slot; outer captures / other shapes fall through to the float/generic path.
                                if let Expr::List(items) = &**bbody {
                                    let n = items.len();
                                    if (2..=8).contains(&n) {
                                        if let Some(ks) = literal_slot_kinds(&args[0]) {
                                            if ks.len() == n && !ks.iter().all(|k| *k == NK::Float) {
                                                let ccx = NcCtx { param: cparams[0].as_str(), kinds: &ks, nested: None };
                                                let bcx = NcCtx { param: bparams[0].as_str(), kinds: &ks, nested: None };
                                                let cb = nc_bool(cbody, &ccx);
                                                let mut barr: Vec<String> = Vec::new();
                                                let mut bok = cb.is_some();
                                                if bok {
                                                    for (i, it) in items.iter().enumerate() {
                                                        match nc_num(it, &bcx) {
                                                            Some((code, k)) if k == ks[i] => barr.push(code),
                                                            _ => { bok = false; break; }
                                                        }
                                                    }
                                                }
                                                if let (true, Some(cb)) = (bok, cb) {
                                                    let mut decls = String::new();
                                                    let mut tys: Vec<&str> = Vec::new();
                                                    let mut rets: Vec<String> = Vec::new();
                                                    for (k, kind) in ks.iter().enumerate() {
                                                        match kind {
                                                            NK::Int => {
                                                                decls.push_str(&format!("let mut __lwv{k}: i128 = match eval::rt::lw_slot(&__lw_init, {k}).and_then(|__v| __v.as_int()) {{ Some(__x) => __x as i128, None => return None }}; "));
                                                                tys.push("i128");
                                                                rets.push(format!("Value::Int(__lwv{k} as i64)"));
                                                            }
                                                            NK::Float => {
                                                                decls.push_str(&format!("let mut __lwv{k}: f64 = match eval::rt::lw_slot(&__lw_init, {k}).and_then(|__v| __v.as_num()) {{ Some(__x) => __x, None => return None }}; "));
                                                                tys.push("f64");
                                                                rets.push(format!("Value::Num(__lwv{k})"));
                                                            }
                                                            NK::Bool => {
                                                                decls.push_str(&format!("let mut __lwv{k}: bool = match eval::rt::lw_slot(&__lw_init, {k}).and_then(|__v| __v.as_bool()) {{ Some(__x) => __x, None => return None }}; "));
                                                                tys.push("bool");
                                                                rets.push(format!("Value::Bool(__lwv{k})"));
                                                            }
                                                        }
                                                    }
                                                    let ty = format!("({})", tys.join(", "));
                                                    let lhs: String = (0..n).map(|k| format!("__lwv{k}")).collect::<Vec<_>>().join(", ");
                                                    let arr: String = barr.join(", ");
                                                    let ret: String = rets.join(", ");
                                                    return Ok(format!(
                                                        "{{ let __lw_init = ({initc})?; let __lw_fast: Option<Value> = (|| -> Option<Value> {{ if eval::rt::lw_len(&__lw_init)? != {n} {{ return None; }} {decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ return None; }} let __lw_c = (|| -> Option<bool> {{ Some({cb}) }})(); match __lw_c {{ Some(true) => {{}}, Some(false) => break, None => return None }} let __lw_next: {ty} = (|| -> Option<{ty}> {{ Some(({arr})) }})()?; ({lhs}) = __lw_next; }} Some(Value::list(vec![{ret}])) }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {generic} }} }}"
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                                // Float tuple fast path: list state whose slots all start as floats,
                                // unboxed into f64 registers (no list allocation per iteration).
                                if let Expr::List(items) = &**bbody {
                                    let n = items.len();
                                    if (1..=8).contains(&n) {
                                        let mut fcx = FcCtx { params: cparams, tuple_n: Some(n), scope, ext: Vec::new(), tmp: 0 };
                                        if let Some(cb) = fc_bool(cbody, &mut fcx) {
                                            fcx.params = bparams;
                                            let mut bexprs = Vec::new();
                                            let mut ok = true;
                                            for it in items {
                                                match fc_num(it, &mut fcx) { Some(x) => bexprs.push(x), None => { ok = false; break; } }
                                            }
                                            if ok {
                                                let decls: String = (0..n).map(|k| format!("let mut __lwv{k}: f64 = __lw_xs[{k}];")).collect();
                                                let ext_decls = fc_ext_decls(&fcx.ext);
                                                let arr: String = bexprs.join(", ");
                                                let assign: String = (0..n).map(|k| format!("__lwv{k} = __lw_arr[{k}];")).collect();
                                                let ret: String = (0..n).map(|k| format!("__lwv{k}")).collect::<Vec<_>>().join(", ");
                                                return Ok(format!(
                                                    "{{ let __lw_init = ({initc})?; let __lw_fast: Option<Value> = (|| -> Option<Value> {{ let __lw_xs: Vec<f64> = if let Some(__fs) = __lw_init.as_floats_ref() {{ __fs.clone() }} else if let Some(__xs) = __lw_init.as_list_ref() {{ let mut __v: Vec<f64> = Vec::with_capacity(__xs.len()); for __x in __xs.iter() {{ __v.push(__x.as_num()?); }} __v }} else {{ return None; }}; if __lw_xs.len() != {n} {{ return None; }} {decls} {ext_decls} let mut __lw_t: u32 = 0; loop {{ __lw_t = __lw_t.wrapping_add(1); if (__lw_t & 0xff) == 0 && eval::rt::task_cancelled() {{ return None; }} if !({cb}) {{ break; }} let __lw_arr: [f64; {n}] = (|| -> Option<[f64; {n}]> {{ Some([{arr}]) }})()?; {assign} }} Some(Value::floats(vec![{ret}])) }})(); match __lw_fast {{ Some(__lw_fv) => Ok(__lw_fv), None => {generic} }} }}"
                                                ));
                                            }
                                        }
                                    }
                                }
                                return Ok(format!("{{ let __lw_init = ({initc})?; {generic} }}"));
                            }
                        }
                    }
                    if name == "map" && args.len() == 2 {
                        if let Expr::Lambda { params, ptypes, body } = &args[1] {
                            if params.len() == 1 && ptypes.iter().all(|t| t.is_none()) {
                                // Fusion: map(filter(src, pred), f) over ints in one loop, no intermediate list.
                                if let Expr::Call(ic, iargs) = &args[0] {
                                    if let Expr::Ident(iname) = &**ic {
                                        if iname == "filter" && iargs.len() == 2 && !scope.contains_key("filter") {
                                            if let Expr::Lambda { params: fparams, ptypes: fpt, body: fbody } = &iargs[1] {
                                                if fparams.len() == 1 && fpt.iter().all(|t| t.is_none()) {
                                                    if let (Some(be), Some(ne)) = (
                                                        compile_bool2(fbody, fparams, &["__p"]),
                                                        compile_num2(body, params, &["__p"]),
                                                    ) {
                                                        let nl = rust_str(node);
                                                        let flam = expr_code(g, &iargs[1].clone(), scope, node)?;
                                                        let mlam = expr_code(g, &args[1].clone(), scope, node)?;
                                                        let fallback = |src_expr: String| format!(
                                                            "let __flt = eval::rt::builtin(\"filter\", vec![{src_expr}, ({flam})?], {nl})?; eval::rt::builtin(\"map\", vec![__flt, ({mlam})?], {nl})"
                                                        );
                                                        if let Some(rargs) = range_call_args(&iargs[0]) {
                                                            let rcode = if rargs.len() == 2 {
                                                                let a = expr_code(g, &rargs[0], scope, node)?;
                                                                let b = expr_code(g, &rargs[1], scope, node)?;
                                                                format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ let __cap = if __re > __rs {{ (__re as i128 - __rs as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __out: Vec<i64> = Vec::with_capacity(__cap); let mut __ok = true; if __rs < __re {{ for __k in __rs..__re {{ let __p = __k as i128; let __pred = (|| -> Option<bool> {{ Some({be}) }})(); match __pred {{ Some(true) => {{ let __calc = (|| -> Option<i128> {{ Some({ne}) }})(); match __calc {{ Some(__v) => __out.push(__v as i64), None => {{ __ok = false; break; }} }} }} Some(false) => {{}}, None => {{ __ok = false; break; }} }} }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__rs), Value::Int(__re)], {nl})?; {} }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; {} }} }}", fallback("__list".into()), fallback("__list".into()))
                                                            } else {
                                                                let b = expr_code(g, &rargs[0], scope, node)?;
                                                                format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ let __cap = if __re > 0 {{ (__re as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __out: Vec<i64> = Vec::with_capacity(__cap); let mut __ok = true; if 0 < __re {{ for __k in 0i64..__re {{ let __p = __k as i128; let __pred = (|| -> Option<bool> {{ Some({be}) }})(); match __pred {{ Some(true) => {{ let __calc = (|| -> Option<i128> {{ Some({ne}) }})(); match __calc {{ Some(__v) => __out.push(__v as i64), None => {{ __ok = false; break; }} }} }} Some(false) => {{}}, None => {{ __ok = false; break; }} }} }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__re)], {nl})?; {} }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; {} }} }}", fallback("__list".into()), fallback("__list".into()))
                                                            };
                                                            return Ok(format!("{{ {rcode} }}"));
                                                        }
                                                        let xs = expr_code(g, &iargs[0], scope, node)?;
                                                        return Ok(format!(
                                                            "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __out: Vec<i64> = Vec::with_capacity(__items.len()); let mut __ok = true; for __it in __items.iter() {{ if let Some(__iv) = __it.as_int() {{ let __p = __iv as i128; let __pred = (|| -> Option<bool> {{ Some({be}) }})(); match __pred {{ Some(true) => {{ let __calc = (|| -> Option<i128> {{ Some({ne}) }})(); match __calc {{ Some(__v) => __out.push(__v as i64), None => {{ __ok = false; break; }} }} }} Some(false) => {{}}, None => {{ __ok = false; break; }} }} }} else {{ __ok = false; break; }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ {} }} }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"filter: expects filter(xs, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}",
                                                            fallback("__xs.clone()".into())
                                                        ));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                let mut inner = scope.clone();
                                let item = g.fresh("item");
                                inner.insert(params[0].clone(), item.clone());
                                let bodyc = expr_code(g, body, &inner, node)?;
                                let nl = rust_str(node);
                                if let Some(rargs) = range_call_args(&args[0]) {
                                    let lambda_code = expr_code(g, &args[1].clone(), scope, node)?;
                                    let ne = compile_num2(body, &params, &["__p"]);
                                    let fexpr = compile_f64_expr(body, &params, &["__k"], &[FType::Int], &nl);
                                    let rec_fields: Option<Vec<(Arc<String>, Expr)>> = if let Expr::Map(fields) = &**body {
                                        if !fields.is_empty() && fields.iter().all(|(_, e)| expr_pure_field(e)) {
                                            let mut v: Vec<(Arc<String>, Expr)> = fields.iter().map(|(k, e)| (k.clone(), e.clone())).collect();
                                            v.sort_by(|x, y| x.0.as_str().cmp(y.0.as_str()));
                                            Some(v)
                                        } else { None }
                                    } else { None };
                                    let mat_items: Option<Vec<Expr>> = if let Expr::List(items) = &**body {
                                        if (1..=4).contains(&items.len()) && items.iter().all(expr_pure_field) { Some(items.clone()) } else { None }
                                    } else { None };
                                    let str_builder: Option<Vec<StrPartCode>> = parse_str_template_code(&**body, &params);
                                    let rcode = if rargs.len() == 2 {
                                        let a = expr_code(g, &rargs[0], scope, node)?;
                                        let b = expr_code(g, &rargs[1], scope, node)?;
                                        if let Some(items) = &mat_items {
                                            matrix_map_template(g, items, &params, scope, node, &a, &b, false, &lambda_code, &nl)?
                                        } else if let Some(sb) = &str_builder {
                                            strs_map_template(&a, &b, false, sb, &lambda_code, &nl)
                                        } else if let Some(fields) = &rec_fields {
                                            recs_map_template(g, fields, &params, scope, node, &a, &b, false, &lambda_code, &nl)?
                                        } else if let Some(fe) = &fexpr {
                                            format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ let __cap = if __re > __rs {{ (__re as i128 - __rs as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __out: Vec<f64> = Vec::with_capacity(__cap); if __rs < __re {{ for __k in __rs..__re {{ __out.push({fe}); }} }} Ok(Value::floats(__out)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        } else if let Some(ne) = &ne {
                                            format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ let __cap = if __re > __rs {{ (__re as i128 - __rs as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __out: Vec<i64> = Vec::with_capacity(__cap); let mut __ok = true; if __rs < __re {{ for __k in __rs..__re {{ let __p = __k as i128; let __calc = (|| -> Option<i128> {{ Some({ne}) }})(); match __calc {{ Some(__v) => __out.push(__v as i64), None => {{ __ok = false; break; }} }} }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__rs), Value::Int(__re)], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        } else {
                                            format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ let __cap = if __re > __rs {{ (__re as i128 - __rs as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __out = Vec::with_capacity(__cap); if __rs < __re {{ for __k in __rs..__re {{ let {item} = Value::Int(__k); __out.push(({bodyc})?); }} }} Ok(Value::list(__out)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        }
                                    } else {
                                        let b = expr_code(g, &rargs[0], scope, node)?;
                                        if let Some(items) = &mat_items {
                                            matrix_map_template(g, items, &params, scope, node, "", &b, true, &lambda_code, &nl)?
                                        } else if let Some(sb) = &str_builder {
                                            strs_map_template("", &b, true, sb, &lambda_code, &nl)
                                        } else if let Some(fields) = &rec_fields {
                                            recs_map_template(g, fields, &params, scope, node, "", &b, true, &lambda_code, &nl)?
                                        } else if let Some(fe) = &fexpr {
                                            format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ let __cap = if __re > 0 {{ (__re as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __out: Vec<f64> = Vec::with_capacity(__cap); if 0 < __re {{ for __k in 0i64..__re {{ __out.push({fe}); }} }} Ok(Value::floats(__out)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        } else if let Some(ne) = &ne {
                                            format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ let __cap = if __re > 0 {{ (__re as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __out: Vec<i64> = Vec::with_capacity(__cap); let mut __ok = true; if 0 < __re {{ for __k in 0i64..__re {{ let __p = __k as i128; let __calc = (|| -> Option<i128> {{ Some({ne}) }})(); match __calc {{ Some(__v) => __out.push(__v as i64), None => {{ __ok = false; break; }} }} }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__re)], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        } else {
                                            format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ let __cap = if __re > 0 {{ (__re as i128).min(50_000_000) as usize }} else {{ 0 }}; let mut __out = Vec::with_capacity(__cap); if 0 < __re {{ for __k in 0i64..__re {{ let {item} = Value::Int(__k); __out.push(({bodyc})?); }} }} Ok(Value::list(__out)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"map\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        }
                                    };
                                    return Ok(format!("{{ {rcode} }}"));
                                }
                                let xs = expr_code(g, &args[0], scope, node)?;
                                if let Some(ne) = compile_num2(body, &params, &["__p"]) {
                                    let lambda_code = expr_code(g, &args[1].clone(), scope, node)?;
                                    return Ok(format!(
                                        "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __out: Vec<i64> = Vec::with_capacity(__items.len()); let mut __ok = true; for __it in __items.iter() {{ if let Some(__iv) = __it.as_int() {{ let __p = __iv as i128; let __calc = (|| -> Option<i128> {{ Some({ne}) }})(); match __calc {{ Some(__v) => __out.push(__v as i64), None => {{ __ok = false; break; }} }} }} else {{ __ok = false; break; }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ eval::rt::builtin(\"map\", vec![Value::List(__items.clone()), ({lambda_code})?], {nl}) }} }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"map: expects map(xs, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}"
                                    ));
                                }
                                return Ok(format!(
                                    "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __out = Vec::with_capacity(__items.len()); for {item} in __items.iter().cloned() {{ __out.push(({bodyc})?); }} Ok(Value::list(__out)) }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"map: expects map(xs, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}"
                                ));
                            }
                        }
                    }
                    if name == "filter" && args.len() == 2 {
                        if let Expr::Lambda { params, ptypes, body } = &args[1] {
                            if params.len() == 1 && ptypes.iter().all(|t| t.is_none()) {
                                let mut inner = scope.clone();
                                let _item = g.fresh("item");
                                let param = g.fresh("p");
                                inner.insert(params[0].clone(), param.clone());
                                let bodyc = expr_code(g, body, &inner, node)?;
                                let nl = rust_str(node);
                                if let Some(rargs) = range_call_args(&args[0]) {
                                    let lambda_code = expr_code(g, &args[1].clone(), scope, node)?;
                                    let be = compile_bool2(body, &params, &["__p"]);
                                    let rcode = if rargs.len() == 2 {
                                        let a = expr_code(g, &rargs[0], scope, node)?;
                                        let b = expr_code(g, &rargs[1], scope, node)?;
                                        if let Some(be) = &be {
                                            format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ let mut __out: Vec<i64> = Vec::new(); let mut __ok = true; if __rs < __re {{ for __k in __rs..__re {{ let __p = __k as i128; let __calc = (|| -> Option<bool> {{ Some({be}) }})(); match __calc {{ Some(true) => __out.push(__k), Some(false) => {{}}, None => {{ __ok = false; break; }} }} }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__rs), Value::Int(__re)], {nl})?; eval::rt::builtin(\"filter\", vec![__list, ({lambda_code})?], {nl}) }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"filter\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        } else {
                                            format!("let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__rs), Some(__re)) => {{ let mut __out = Vec::new(); if __rs < __re {{ for __k in __rs..__re {{ let {param} = Value::Int(__k); if (({bodyc})?).truthy() {{ __out.push({param}); }} }} }} Ok(Value::list(__out)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"filter\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        }
                                    } else {
                                        let b = expr_code(g, &rargs[0], scope, node)?;
                                        if let Some(be) = &be {
                                            format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ let mut __out: Vec<i64> = Vec::new(); let mut __ok = true; if 0 < __re {{ for __k in 0i64..__re {{ let __p = __k as i128; let __calc = (|| -> Option<bool> {{ Some({be}) }})(); match __calc {{ Some(true) => __out.push(__k), Some(false) => {{}}, None => {{ __ok = false; break; }} }} }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__re)], {nl})?; eval::rt::builtin(\"filter\", vec![__list, ({lambda_code})?], {nl}) }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"filter\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        } else {
                                            format!("let __re = ({b})?; match __re.as_int() {{ Some(__re) => {{ let mut __out = Vec::new(); if 0 < __re {{ for __k in 0i64..__re {{ let {param} = Value::Int(__k); if (({bodyc})?).truthy() {{ __out.push({param}); }} }} }} Ok(Value::list(__out)) }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"filter\", vec![__list, ({lambda_code})?], {nl}) }} }}")
                                        }
                                    };
                                    return Ok(format!("{{ {rcode} }}"));
                                }
                                let xs = expr_code(g, &args[0], scope, node)?;
                                if let Some(be) = compile_bool2(body, &params, &["__p"]) {
                                    let lambda_code = expr_code(g, &args[1].clone(), scope, node)?;
                                    return Ok(format!(
                                        "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __out: Vec<i64> = Vec::new(); let mut __ok = true; for __it in __items.iter() {{ if let Some(__iv) = __it.as_int() {{ let __p = __iv as i128; let __calc = (|| -> Option<bool> {{ Some({be}) }})(); match __calc {{ Some(true) => __out.push(__iv), Some(false) => {{}}, None => {{ __ok = false; break; }} }} }} else {{ __ok = false; break; }} }} if __ok {{ Ok(Value::ints(__out)) }} else {{ eval::rt::builtin(\"filter\", vec![Value::List(__items.clone()), ({lambda_code})?], {nl}) }} }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"filter: expects filter(xs, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}"
                                    ));
                                }
                                return Ok(format!(
                                    "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __out = Vec::new(); for __it in __items.iter().cloned() {{ let {param} = __it.clone(); if (({bodyc})?).truthy() {{ __out.push(__it); }} }} Ok(Value::list(__out)) }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"filter: expects filter(xs, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}"
                                ));
                            }
                        }
                    }
                    let ho_inline: &[(&str, &str, &str)] = &[
                        ("all", "all: expects all(xs, fn)", "for {param} in __items {{ if !(({bodyc})?).truthy() {{ __res = Value::Bool(false); break; }} }}"),
                        ("any", "any: expects any(xs, fn)", "for {param} in __items {{ if (({bodyc})?).truthy() {{ __res = Value::Bool(true); break; }} }}"),
                    ];
                    for (fname, sig, _tmpl) in ho_inline {
                        if name == *fname && args.len() == 2 {
                            if let Expr::Lambda { params, ptypes, body } = &args[1] {
                                if params.len() == 1 && ptypes.iter().all(|t| t.is_none()) {
                                    let xs = expr_code(g, &args[0], scope, node)?;
                                    let mut inner = scope.clone();
                                    let param = g.fresh("p");
                                    inner.insert(params[0].clone(), param.clone());
                                    let bodyc = expr_code(g, body, &inner, node)?;
                                    let nl = rust_str(node);
                                    let init = if *fname == "all" { "true" } else { "false" };
                                    let hit = if *fname == "all" { "false" } else { "true" };
                                    let cond = if *fname == "all" { "!" } else { "" };
                                    return Ok(format!(
                                        "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __res = Value::Bool({init}); for {param} in __items.iter().cloned() {{ if {cond}(({bodyc})?).truthy() {{ __res = Value::Bool({hit}); break; }} }} Ok(__res) }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"{sig} \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}"
                                    ));
                                }
                            }
                        }
                    }
                    if (name == "find" || name == "find_index") && args.len() == 2 {
                        if let Expr::Lambda { params, ptypes, body } = &args[1] {
                            if params.len() == 1 && ptypes.iter().all(|t| t.is_none()) {
                                let xs = expr_code(g, &args[0], scope, node)?;
                                let mut inner = scope.clone();
                                let param = g.fresh("p");
                                inner.insert(params[0].clone(), param.clone());
                                let bodyc = expr_code(g, body, &inner, node)?;
                                let nl = rust_str(node);
                                if name == "find" {
                                    return Ok(format!(
                                        "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __found = Value::Nil; for {param} in __items.iter().cloned() {{ if (({bodyc})?).truthy() {{ __found = {param}; break; }} }} Ok(__found) }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"find: expects find(xs, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}"
                                    ));
                                } else {
                                    return Ok(format!(
                                        "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __idx: i64 = -1; for (__i, {param}) in __items.iter().cloned().enumerate() {{ if (({bodyc})?).truthy() {{ __idx = __i as i64; break; }} }} Ok(Value::Int(__idx)) }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"find_index: expects find_index(xs, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}"
                                    ));
                                }
                            }
                        }
                    }
                    if name == "flat_map" && args.len() == 2 {
                        if let Expr::Lambda { params, ptypes, body } = &args[1] {
                            if params.len() == 1 && ptypes.iter().all(|t| t.is_none()) {
                                let xs = expr_code(g, &args[0], scope, node)?;
                                let mut inner = scope.clone();
                                let param = g.fresh("p");
                                inner.insert(params[0].clone(), param.clone());
                                let bodyc = expr_code(g, body, &inner, node)?;
                                let nl = rust_str(node);
                                return Ok(format!(
                                    "{{ let __xs = eval::rt::ensure_list(({xs})?); match __xs.as_list() {{ Some(__items) => {{ let mut __out = Vec::new(); for {param} in __items.iter().cloned() {{ match ({bodyc})? {{ __v => {{ let __flat = __v.materialize_ints(); if let Some(__ys) = __flat.as_list() {{ __out.extend(__ys.iter().cloned()); }} else {{ __out.push(__v); }} }} }} }} Ok(Value::list(__out)) }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"flat_map: expects flat_map(xs, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }} }}"
                                ));
                            }
                        }
                    }
                    if name == "fold" && args.len() == 3 {
                        if let Expr::Lambda { params, ptypes, body } = &args[2] {
                            if params.len() == 2 && ptypes.iter().all(|t| t.is_none()) {
                                let init = expr_code(g, &args[1], scope, node)?;
                                let nl = rust_str(node);
                                let int_body = compile_int_expr(body, &params[0], &params[1], "__acc_in", "__x_i");
                                let fexpr = compile_f64_expr(body, &params, &["__acc_in", "__x_i"], &[FType::Float, FType::Float], &nl);
                                // Fusion: fold(range(...), init, numeric_lambda) runs without building a list.
                                if let (Some(bodyc), Some(rargs)) = (&int_body, range_call_args(&args[0])) {
                                    let mut inner = scope.clone();
                                    let acc = g.fresh("acc");
                                    let item = g.fresh("item");
                                    inner.insert(params[0].clone(), acc.clone());
                                    inner.insert(params[1].clone(), item.clone());
                                    let _generic_body = expr_code(g, body, &inner, node)?;
                                    let lambda_expr = args[2].clone();
                                    let lambda_code = expr_code(g, &lambda_expr, scope, node)?;
                                    let (rcode, rfallback) = if rargs.len() == 2 {
                                        let a = expr_code(g, &rargs[0], scope, node)?;
                                        let b = expr_code(g, &rargs[1], scope, node)?;
                                        (format!("let __ra = ({a})?; let __rb = ({b})?; match (__init.as_int(), __ra.as_int(), __rb.as_int()) {{ (Some(__i0), Some(__rs), Some(__re)) => {{ let mut __ok = true; let mut __acc_i: i128 = __i0 as i128; if __rs < __re {{ for __k in __rs..__re {{ let __acc_in = __acc_i; let __x_i = __k as i128; let __nv = ({bodyc}); if __nv < i64::MIN as i128 || __nv > i64::MAX as i128 {{ __ok = false; break; }} __acc_i = __nv; }} }} if __ok {{ Ok(eval::rt::int_or_num_pub(__acc_i)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"fold\", vec![__list, Value::Int(__i0), ({lambda_code})?], {nl}) }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"fold\", vec![__list, __init, ({lambda_code})?], {nl}) }} }}"), String::new())
                                    } else {
                                        let b = expr_code(g, &rargs[0], scope, node)?;
                                        (format!("let __re = ({b})?; match (__init.as_int(), __re.as_int()) {{ (Some(__i0), Some(__re)) => {{ let mut __ok = true; let mut __acc_i: i128 = __i0 as i128; if 0 < __re {{ for __k in 0i64..__re {{ let __acc_in = __acc_i; let __x_i = __k as i128; let __nv = ({bodyc}); if __nv < i64::MIN as i128 || __nv > i64::MAX as i128 {{ __ok = false; break; }} __acc_i = __nv; }} }} if __ok {{ Ok(eval::rt::int_or_num_pub(__acc_i)) }} else {{ let __list = eval::rt::builtin(\"range\", vec![Value::Int(__re)], {nl})?; eval::rt::builtin(\"fold\", vec![__list, Value::Int(__i0), ({lambda_code})?], {nl}) }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"fold\", vec![__list, __init, ({lambda_code})?], {nl}) }} }}"), String::new())
                                    };
                                    let _ = rfallback;
                                    return Ok(format!("{{ let __init = ({init})?; {rcode} }}"));
                                }
                                let xs = expr_code(g, &args[0], scope, node)?;
                                let mut inner = scope.clone();
                                let acc = g.fresh("acc");
                                let item = g.fresh("item");
                                inner.insert(params[0].clone(), acc.clone());
                                inner.insert(params[1].clone(), item.clone());
                                let bodyc = expr_code(g, body, &inner, node)?;
                                if let Some(int_body) = &int_body {
                                    let lambda_code = expr_code(g, &args[2].clone(), scope, node)?;
                                    let core = format!(
                                        "let __xs = eval::rt::ensure_list(__xs0); match __xs.as_list() {{ Some(__items) => {{ let __fast = match __init.as_int() {{ Some(__i0) => {{ let mut __ok = true; let mut __acc_i: i128 = __i0 as i128; for __it in __items.iter() {{ match __it.as_int() {{ Some(__x) => {{ let __acc_in = __acc_i; let __x_i = __x as i128; let __nv = ({int_body}); if __nv < i64::MIN as i128 || __nv > i64::MAX as i128 {{ __ok = false; break; }} __acc_i = __nv; }} _ => {{ __ok = false; break; }} }} }} if __ok {{ Some(eval::rt::int_or_num_pub(__acc_i)) }} else {{ None }} }} _ => None }}; match __fast {{ Some(__v) => Ok(__v), None => {{ let mut __acc = __init; for {item} in __items.iter().cloned() {{ let {acc} = __acc; __acc = ({bodyc})?; }} Ok(__acc) }} }} }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"fold: expects fold(xs, init, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }}"
                                    );
                                    let _ = lambda_code;
                                    let fast = if let Some(fe) = &fexpr {
                                        format!("{{ let __xs0 = ({xs})?; let __init = ({init})?; if let Some(__fv) = eval::rt::fold_floats(&__xs0, &__init, |__acc_in: f64, __x_i: f64| -> Result<f64, eval::AilError> {{ Ok({fe}) }})? {{ Ok(__fv) }} else {{ {core} }} }}")
                                    } else {
                                        format!("{{ let __xs0 = ({xs})?; let __init = ({init})?; {core} }}")
                                    };
                                    return Ok(fast);
                                }
                                let core = format!(
                                    "let __xs = eval::rt::ensure_list(__xs0); match __xs.as_list() {{ Some(__items) => {{ let mut __acc = __init.clone(); for {item} in __items.iter().cloned() {{ let {acc} = __acc; __acc = ({bodyc})?; }} Ok(__acc) }} _ => Err(eval::AilError::new(\"E_TYPE\", format!(\"fold: expects fold(xs, init, fn) \u{2014} list expected as first argument, got {{}}\", __xs.type_name())).with_node({nl})) }}"
                                );
                                let fast = if let Some(fe) = &fexpr {
                                    format!("{{ let __xs0 = ({xs})?; let __init = ({init})?; if let Some(__fv) = eval::rt::fold_floats(&__xs0, &__init, |__acc_in: f64, __x_i: f64| -> Result<f64, eval::AilError> {{ Ok({fe}) }})? {{ Ok(__fv) }} else {{ {core} }} }}")
                                } else {
                                    format!("{{ let __xs0 = ({xs})?; let __init = ({init})?; {core} }}")
                                };
                                return Ok(fast);
                            }
                        }
                    }
                }
            }
            if let Expr::Ident(name) = &**callee {
                if name == "sum" && args.len() == 1 && !scope.contains_key(name) && is_builtin(name) {
                    if let Some(rargs) = range_call_args(&args[0]) {
                        let nl = rust_str(node);
                        if rargs.len() == 2 {
                            let a = expr_code(g, &rargs[0], scope, node)?;
                            let b = expr_code(g, &rargs[1], scope, node)?;
                            return Ok(format!(
                                "{{ let __ra = ({a})?; let __rb = ({b})?; match (__ra.as_int(), __rb.as_int()) {{ (Some(__s), Some(__e)) => {{ let __calc: Option<i128> = (|| {{ let __n = if __e > __s {{ (__e as i128).checked_sub(__s as i128)? }} else {{ 0 }}; if __n == 0 {{ return Some(0); }} let __a = (__s as i128).checked_mul(2)?.checked_add(__n)?.checked_sub(1)?; __a.checked_mul(__n)?.checked_div(2) }})(); match __calc {{ Some(__sum) => Ok(eval::rt::int_or_num_pub(__sum)), None => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"sum\", vec![__list], {nl}) }} }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__ra, __rb], {nl})?; eval::rt::builtin(\"sum\", vec![__list], {nl}) }} }} }}"
                            ));
                        } else {
                            let b = expr_code(g, &rargs[0], scope, node)?;
                            return Ok(format!(
                                "{{ let __re = ({b})?; match __re.as_int() {{ Some(__e) => {{ let __calc: Option<i128> = (|| {{ let __n = if __e > 0 {{ __e as i128 }} else {{ 0 }}; if __n == 0 {{ return Some(0); }} (__n - 1).checked_mul(__n)?.checked_div(2) }})(); match __calc {{ Some(__sum) => Ok(eval::rt::int_or_num_pub(__sum)), None => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"sum\", vec![__list], {nl}) }} }} }} _ => {{ let __list = eval::rt::builtin(\"range\", vec![__re], {nl})?; eval::rt::builtin(\"sum\", vec![__list], {nl}) }} }} }}"
                            ));
                        }
                    }
                }
            }
            let mut arg_parts = Vec::new();
            for a in args { arg_parts.push(expr_code_try(g, a, scope, node)?); }
            let args_vec = format!("vec![{}]", arg_parts.join(", "));
            if let Expr::Ident(name) = &**callee {
                if !scope.contains_key(name) && is_builtin(name) {
                    if let Some((lo, hi)) = hot_builtin_arity(name) {
                        if args.len() >= lo && args.len() <= hi && (1..=3).contains(&args.len()) {
                            return Ok(format!(
                                "eval::rt::hot{}({}, {}, {})",
                                args.len(), rust_str(name), arg_parts.join(", "), rust_str(node)
                            ));
                        }
                    }
                    format!("eval::rt::builtin({}, {}, {})", rust_str(name), args_vec, rust_str(node))
                } else {
                    let fv = expr_code(g, callee, scope, node)?;
                    format!("eval::rt::call(({fv})?, {}, {})", args_vec, rust_str(node))
                }
            } else {
                let fv = expr_code(g, callee, scope, node)?;
                format!("eval::rt::call(({fv})?, {}, {})", args_vec, rust_str(node))
            }
        }
        Expr::Hole { contract, hint, must } => {
            let holes_var = scope.get("__holes").cloned().unwrap_or_else(|| "holes".to_string());
            if hint.is_none() && must.is_none() {
                format!("eval::rt::hole({}, &{}, &{})", rust_str(node), type_code(contract), holes_var)
            } else {
                let hv = g.fresh("hole_val");
                let hint_code = match hint { Some(h) => format!("Some({})", rust_str(h)), None => "None".into() };
                let call = format!("eval::rt::hole_annot({}, &{}, {}, &{})", rust_str(node), type_code(contract), hint_code, holes_var);
                match must {
                    None => format!("{{ let {hv} = ({call})?; Ok({hv}) }}"),
                    Some(m) => {
                        let bind = g.fresh("hole_bind");
                        let mut inner = scope.clone();
                        inner.insert(node.to_string(), bind.clone());
                        let mc = expr_code(g, m, &inner, node)?;
                        let hint_disp = match hint { Some(h) => format!("Some({})", rust_str(h)), None => "None".into() };
                        format!("{{ let {hv} = ({call})?; let {bind} = {hv}.clone(); if (({mc})?).truthy() {{ Ok({hv}) }} else {{ Err(eval::hole_must_error({}, {hint_disp})) }} }}", rust_str(node))
                    }
                }
            }
        }
        Expr::Lambda { params, ptypes, body } => expr_code_lambda(g, params, ptypes, body, scope, node, None)?,
        Expr::Let(name, val, body) => {
            let v = expr_code(g, val, scope, node)?;
            let fresh = g.fresh("letv");
            let mut inner = scope.clone();
            inner.insert(name.clone(), fresh.clone());
            let b = expr_code(g, body, &inner, node)?;
            format!("{{ let {fresh} = ({v})?; {b} }}")
        }
        Expr::When { subject, arms } => {
            let subj = expr_code(g, subject, scope, node)?;
            let mut code = String::new();
            code.push_str(&format!(
                "{{ let __when_subject = ({subj})?; let mut __when_result: Option<Value> = None;"
            ));
            for arm in arms {
                // Fast path: wildcard / untyped bind / literal patterns test the subject
                // inline without allocating a BTreeMap per arm (hot in `loop_while` bodies).
                let fast: Option<(Option<String>, Vec<(String, String)>)> = match &arm.pattern {
                    Pattern::Wild => Some((None, Vec::new())),
                    Pattern::Bind(n, None) => Some((None, vec![(n.clone(), "__when_subject.clone()".to_string())])),
                    Pattern::Nil => Some((Some("eval::rt::pat_nil(&__when_subject)".to_string()), Vec::new())),
                    Pattern::Bool(b) => Some((Some(format!("eval::rt::pat_bool(&__when_subject, {b})")), Vec::new())),
                    Pattern::Num(n) => Some((Some(format!("eval::rt::pat_num(&__when_subject, {})", float_lit(*n))), Vec::new())),
                    Pattern::Str(st) => Some((Some(format!("eval::rt::pat_str(&__when_subject, {})", rust_str(st))), Vec::new())),
                    _ => None,
                };
                if let Some((cond, binds_fast)) = fast {
                    let mut arm_scope = scope.clone();
                    let mut lets = Vec::new();
                    for (b, src) in &binds_fast {
                        let var = g.fresh("b");
                        lets.push(format!("let {var}: Value = {src};"));
                        arm_scope.insert(b.clone(), var);
                    }
                    let body = expr_code(g, &arm.body, &arm_scope, node)?;
                    let cond_s = cond.unwrap_or_else(|| "true".to_string());
                    if let Some(guard) = &arm.guard {
                        let gc = expr_code(g, guard, &arm_scope, node)?;
                        code.push_str(&format!(
                            " if __when_result.is_none() {{ if {cond_s} {{ {} if (({gc})?).truthy() {{ __when_result = Some(({body})?); }} }} }}",
                            lets.join(" ")
                        ));
                    } else {
                        code.push_str(&format!(
                            " if __when_result.is_none() {{ if {cond_s} {{ {} __when_result = Some(({body})?); }} }}",
                            lets.join(" ")
                        ));
                    }
                    continue;
                }
                let pat = pattern_code(&arm.pattern);
                let mut binds: Vec<String> = Vec::new();
                pattern_binds(&arm.pattern, &mut binds);
                binds.sort();
                binds.dedup();
                let mut arm_scope = scope.clone();
                let mut bind_lets = Vec::new();
                for b in &binds {
                    let var = g.fresh("b");
                    bind_lets.push(format!("let {var}: Value = __binds.get({}).cloned().unwrap_or(Value::Nil);", rust_str(b)));
                    arm_scope.insert(b.clone(), var);
                }
                let body = expr_code(g, &arm.body, &arm_scope, node)?;
                if let Some(guard) = &arm.guard {
                    let gc = expr_code(g, guard, &arm_scope, node)?;
                    code.push_str(&format!(
                        " if __when_result.is_none() {{ if let Some(__binds) = eval::rt::match_pattern(&{pat}, &__when_subject) {{ {} if (({gc})?).truthy() {{ __when_result = Some(({body})?); }} }} }}",
                        bind_lets.join(" ")
                    ));
                } else {
                    code.push_str(&format!(
                        " if __when_result.is_none() {{ if let Some(__binds) = eval::rt::match_pattern(&{pat}, &__when_subject) {{ {} __when_result = Some(({body})?); }} }}",
                        bind_lets.join(" ")
                    ));
                }
            }
            code.push_str(" match __when_result { Some(v) => Ok(v), None => Err(eval::rt::no_match(&__when_subject)) } }");
            code
        }
    })
}


fn expr_mentions(e: &Expr, name: &str) -> bool {
    match e {
        Expr::Ident(n) => n == name,
        Expr::List(xs) => xs.iter().any(|x| expr_mentions(x, name)),
        Expr::Map(entries) => entries.iter().any(|(_, x)| expr_mentions(x, name)),
        Expr::Call(c, args) => expr_mentions(c, name) || args.iter().any(|a| expr_mentions(a, name)),
        Expr::Index(a, b) => expr_mentions(a, name) || expr_mentions(b, name),
        Expr::Unary(_, a) => expr_mentions(a, name),
        Expr::Binary(_, a, b) => expr_mentions(a, name) || expr_mentions(b, name),
        Expr::Lambda { params, body, .. } => !params.iter().any(|p| p == name) && expr_mentions(body, name),
        Expr::When { subject, arms } => expr_mentions(subject, name) || arms.iter().any(|arm| {
            let mut bound = Vec::new();
            fn binds(p: &Pattern, out: &mut Vec<String>) {
                match p {
                    Pattern::Bind(n, _) => out.push(n.clone()),
                    Pattern::List(xs) => xs.iter().for_each(|x| binds(x, out)),
                    Pattern::Map(es) => es.iter().for_each(|(_, x)| binds(x, out)),
                    _ => {}
                }
            }
            binds(&arm.pattern, &mut bound);
            if bound.iter().any(|b| b == name) { return false; }
            arm.guard.as_ref().map(|g| expr_mentions(g, name)).unwrap_or(false) || expr_mentions(&arm.body, name)
        }),
        Expr::Let(n, val, body) => expr_mentions(val, name) || (n != name && expr_mentions(body, name)),
        _ => false,
    }
}

fn aot_pure_int(e: &Expr, scope: &HashMap<String, String>) -> bool {
    match e {
        Expr::Int(_) => true,
        Expr::Ident(n) => scope.contains_key(n),
        Expr::Unary(op, x) if op == "-" => aot_pure_int(x, scope),
        Expr::Binary(op, a, b) if matches!(op.as_str(), "+" | "-" | "*" | "%") => aot_pure_int(a, scope) && aot_pure_int(b, scope),
        _ => false,
    }
}

fn aot_pure_str(e: &Expr, scope: &HashMap<String, String>) -> bool {
    match e {
        Expr::Str(_) => true,
        Expr::Ident(n) => scope.contains_key(n),
        Expr::Binary(op, a, b) if op == "+" => aot_pure_str(a, scope) && aot_pure_str(b, scope),
        Expr::Call(callee, args) if args.len() == 1 => {
            matches!(&**callee, Expr::Ident(n) if n == "str") && aot_pure_int(&args[0], scope)
        }
        _ => false,
    }
}

/// Matches `loop_while(<str>, s => len(s) <|<= <pure int>, s => s + <pure str>)` where the
/// bound and the appended chunk only depend on loop-invariant outer values.
fn string_loop_shape<'a>(
    cparams: &[String], cbody: &'a Expr, bparams: &[String], bbody: &'a Expr,
    scope: &HashMap<String, String>,
) -> Option<(bool, &'a Expr, &'a Expr)> {
    let cname = &cparams[0];
    let (is_lt, bound) = match cbody {
        Expr::Binary(op, a, b) if op == "<" || op == "<=" => {
            let ok = matches!(&**a, Expr::Call(callee, cargs)
                if matches!(&**callee, Expr::Ident(n) if n == "len")
                && cargs.len() == 1
                && matches!(&cargs[0], Expr::Ident(p) if p == cname));
            if !ok { return None; }
            (op == "<", &**b)
        }
        _ => return None,
    };
    if expr_mentions(bound, cname) || !aot_pure_int(bound, scope) { return None; }
    let bname = &bparams[0];
    let chunk = match bbody {
        Expr::Binary(op, a, b) if op == "+" && matches!(&**a, Expr::Ident(p) if p == bname) => &**b,
        _ => return None,
    };
    if expr_mentions(chunk, bname) || expr_mentions(chunk, cname) || !aot_pure_str(chunk, scope) { return None; }
    Some((is_lt, bound, chunk))
}

fn is_recursive_lambda(node: &crate::ast::Node) -> bool {
    if let Expr::Lambda { params, body, .. } = &node.expr {
        let mut refs = BTreeSet::new();
        collect_refs(body, &mut params.to_vec(), &mut refs);
        return refs.contains(&node.name);
    }
    false
}

fn pattern_lit_code(p: &Pattern) -> String {
    match p {
        Pattern::Wild => "ast::Pattern::Wild".into(),
        Pattern::Bind(n, t) => format!("ast::Pattern::Bind({}.to_string(), {})", rust_str(n), match t { Some(t) => format!("Some({})", type_code(t)), None => "None".into() }),
        Pattern::Num(n) => format!("ast::Pattern::Num({n:?})"),
        Pattern::Str(s) => format!("ast::Pattern::Str({}.to_string())", rust_str(s)),
        Pattern::Bool(b) => format!("ast::Pattern::Bool({b})"),
        Pattern::Nil => "ast::Pattern::Nil".into(),
        Pattern::List(xs) => format!("ast::Pattern::List(vec![{}])", xs.iter().map(pattern_lit_code).collect::<Vec<_>>().join(", ")),
        Pattern::Map(fs) => format!("ast::Pattern::Map(vec![{}])", fs.iter().map(|(k, p)| format!("({}.to_string(), {})", rust_str(k), pattern_lit_code(p))).collect::<Vec<_>>().join(", ")),
    }
}

fn expr_lit_code(e: &Expr) -> String {
    match e {
        Expr::Nil => "ast::Expr::Nil".into(),
        Expr::Bool(b) => format!("ast::Expr::Bool({b})"),
        Expr::Int(i) => format!("ast::Expr::Int({i})"),
        Expr::Num(n) => format!("ast::Expr::Num({n:?})"),
        Expr::Str(s) => format!("ast::Expr::Str({}.to_string())", rust_str(s)),
        Expr::Ident(n) => format!("ast::Expr::Ident({}.to_string())", rust_str(n)),
        Expr::List(xs) => format!("ast::Expr::List(vec![{}])", xs.iter().map(expr_lit_code).collect::<Vec<_>>().join(", ")),
        Expr::Map(ps) => format!("ast::Expr::Map(vec![{}])", ps.iter().map(|(k, v)| format!("(std::sync::Arc::new({}.to_string()), {})", rust_str(k), expr_lit_code(v))).collect::<Vec<_>>().join(", ")),
        Expr::Call(f, args) => format!("ast::Expr::Call(Box::new({}), vec![{}])", expr_lit_code(f), args.iter().map(expr_lit_code).collect::<Vec<_>>().join(", ")),
        Expr::Index(a, b) => format!("ast::Expr::Index(Box::new({}), Box::new({}))", expr_lit_code(a), expr_lit_code(b)),
        Expr::Unary(op, x) => format!("ast::Expr::Unary({}.to_string(), Box::new({}))", rust_str(op), expr_lit_code(x)),
        Expr::Binary(op, a, b) => format!("ast::Expr::Binary({}.to_string(), Box::new({}), Box::new({}))", rust_str(op), expr_lit_code(a), expr_lit_code(b)),
        Expr::Lambda { params, ptypes, body } => format!("ast::Expr::Lambda {{ params: vec![{}], ptypes: {}, body: Box::new({}) }}", params.iter().map(|p| format!("{}.to_string()", rust_str(p))).collect::<Vec<_>>().join(", "), ptypes_lit_code(ptypes), expr_lit_code(body)),
        Expr::Hole { contract, hint, must } => format!("ast::Expr::Hole {{ contract: {}, hint: {}, must: {} }}", type_code(contract), match hint { Some(h) => format!("Some({}.to_string())", rust_str(h)), None => "None".into() }, match must { Some(m) => format!("Some(Box::new({}))", expr_lit_code(m)), None => "None".into() }),
        Expr::When { subject, arms } => format!("ast::Expr::When {{ subject: Box::new({}), arms: vec![{}] }}", expr_lit_code(subject), arms.iter().map(|a| format!("ast::Arm {{ pattern: {}, guard: {}, body: {} }}", pattern_lit_code(&a.pattern), match &a.guard { Some(g) => format!("Some({})", expr_lit_code(g)), None => "None".into() }, expr_lit_code(&a.body))).collect::<Vec<_>>().join(", ")),
        Expr::Let(n, v, b) => format!("ast::Expr::Let({}.to_string(), Box::new({}), Box::new({}))", rust_str(n), expr_lit_code(v), expr_lit_code(b)),
    }
}

fn scope_globals_code(scope: &HashMap<String, String>) -> String {
    let mut parts: Vec<String> = scope.iter()
        .filter(|(k, _)| k.as_str() != "__holes")
        .map(|(k, v)| format!("({}.to_string(), ({v}).clone())", rust_str(k)))
        .collect();
    parts.sort();
    format!("vec![{}]", parts.join(", "))
}

fn node_expr_code(g: &mut Gen, node: &crate::ast::Node, scope: &HashMap<String, String>) -> Result<String, AilError> {
    if is_recursive_lambda(node) {
        if let Expr::Lambda { params, ptypes, body } = &node.expr {
            // recursive lambda node -> VM lambda (same Proto/TCO/depth guard as the interpreter)
            return Ok(format!("Ok::<Value, eval::AilError>(eval::rt::make_rec_lambda(vec![{}], {}, {}, {}, Some({}.to_string())))",
                params.iter().map(|p| format!("{}.to_string()", rust_str(p))).collect::<Vec<_>>().join(", "),
                ptypes_lit_code(ptypes),
                expr_lit_code(body),
                scope_globals_code(scope),
                rust_str(&node.name)));
        }
    }
    if let Expr::Lambda { params, ptypes, body } = &node.expr {
        return expr_code_lambda(g, params, ptypes, body, scope, &node.name, Some(&node.name));
    }
    expr_code(g, &node.expr, scope, &node.name)
}

fn topo_layers(plan: &Plan, groups: &HashMap<String, Vec<String>>) -> Result<Vec<Vec<usize>>, AilError> {
    let names: HashMap<&str, usize> = plan.nodes.iter().enumerate().map(|(i, n)| (n.name.as_str(), i)).collect();
    let mut deps: Vec<BTreeSet<usize>> = Vec::new();
    let mut ffi_defs: Vec<usize> = Vec::new();
    for (i, n) in plan.nodes.iter().enumerate() {
        let refs = node_dep_refs(n);
        let mut d: BTreeSet<usize> = refs.iter().filter_map(|r| names.get(r.as_str()).copied()).collect();
        // ffi_define_structs populates process-global struct layouts; later FFI struct users
        // must observe it even though the dependency is not expressed in AIL dataflow.
        let is_ffi_def = refs.contains("ffi_define_structs");
        let uses_ffi_structs = ["ffi_alloc", "ffi_call", "ffi_set", "ffi_get", "ffi_free", "ffi_struct"]
            .iter().any(|b| refs.contains(*b));
        if uses_ffi_structs {
            for &df in &ffi_defs { if df != i { d.insert(df); } }
        }
        if is_ffi_def { ffi_defs.push(i); }
        deps.push(d);
    }
    // Units: a single node, or one mutually recursive lambda group (emitted together in a layer).
    let mut units: Vec<Vec<usize>> = Vec::new();
    let mut unit_of: Vec<usize> = vec![usize::MAX; plan.nodes.len()];
    {
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        for (i, n) in plan.nodes.iter().enumerate() {
            if seen.contains(&i) { continue; }
            let members: Vec<usize> = match groups.get(&n.name) {
                Some(ms) => {
                    let mut v: Vec<usize> = ms.iter().filter_map(|m| names.get(m.as_str()).copied()).collect();
                    v.sort();
                    v
                }
                None => vec![i],
            };
            let u = units.len();
            for m in &members { seen.insert(*m); unit_of[*m] = u; }
            units.push(members);
        }
    }
    let mut udeps: Vec<BTreeSet<usize>> = Vec::new();
    for members in &units {
        let mut d = BTreeSet::new();
        for m in members {
            for dep in &deps[*m] {
                let du = unit_of[*dep];
                if du != unit_of[*m] || *dep == *m { d.insert(du); }
            }
        }
        udeps.push(d);
    }
    let mut done = vec![false; units.len()];
    let mut layers: Vec<Vec<usize>> = Vec::new();
    let mut total = 0;
    while total < units.len() {
        let ready: Vec<usize> = (0..units.len()).filter(|u| !done[*u] && udeps[*u].iter().all(|d| done[*d])).collect();
        if ready.is_empty() {
            return Err(AilError::new("E_CYCLE", "dependency cycle detected in plan (a mutually recursive cycle may only contain lambda nodes)"));
        }
        // a group unit must run in its own layer (shared cells); singles batch in parallel
        if let Some(gu) = ready.iter().find(|u| units[**u].len() > 1) {
            let gu = *gu;
            done[gu] = true;
            total += 1;
            layers.push(units[gu].clone());
        } else {
            for u in &ready { done[*u] = true; total += 1; }
            layers.push(ready.iter().flat_map(|u| units[*u].clone()).collect());
        }
    }
    Ok(layers)
}

/// The embedded runtime (ast/value/eval/stdlib) as a standalone rlib crate source.
/// Compiled once per runtime hash and cached by `ail build`; generated programs link
/// against it instead of recompiling ~24k lines of runtime on every build.
pub fn runtime_source() -> String {
    let mut out = String::new();
    out.push_str("#![allow(dead_code, unused_variables, unused_mut, unused_imports, unused_parens, non_snake_case)]\n");
    out.push_str(&format!("pub mod ast {{\n{RUNTIME_AST}\n}}\n"));
    out.push_str(&format!("pub mod value {{\n{RUNTIME_VALUE}\n}}\n"));
    out.push_str(&format!("pub mod eval {{\n{RUNTIME_EVAL}\n}}\n"));
    out.push_str(&format!("pub mod sandbox_os {{\n{RUNTIME_SANDBOX_OS}\n}}\n"));
    out.push_str(&format!("pub mod stdlib {{\n{RUNTIME_STDLIB}\n}}\n"));
    out.push_str(&format!("pub mod aesni {{\n{RUNTIME_AESNI}\n}}\n"));
    out.push_str(&format!("pub mod sha256ni {{\n{RUNTIME_SHA256NI}\n}}\n"));
    out.push_str(&format!("pub mod chacha {{\n{RUNTIME_CHACHA}\n}}\n"));
    out.push_str(&format!("pub mod errors {{\n{RUNTIME_ERRORS}\n}}\n"));
    out
}

pub fn generate(plan: &Plan, holes: &HashMap<String, Value>, sandbox_policy: Option<&str>) -> Result<String, AilError> {
    let effective_plan = crate::eval::optimize_plan(plan);
    let plan = &effective_plan;
    let groups = crate::eval::lambda_groups(plan);
    let layers = topo_layers(plan, &groups)?;
    let all_names: std::collections::HashSet<String> = plan.nodes.iter().map(|n| n.name.clone()).collect();
    let deps_for = |node: &crate::ast::Node| -> Vec<String> {
        node_dep_refs(node).into_iter().filter(|r| all_names.contains(r)).filter(|r| r != &node.name).collect()
    };
    let dep_map: HashMap<String, Vec<String>> = plan.nodes.iter().map(|n| (n.name.clone(), deps_for(n))).collect();
    let dep_closure = |name: &str| -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<String> = dep_map.get(name).cloned().unwrap_or_default();
        while let Some(d) = stack.pop() {
            if seen.insert(d.clone()) {
                if let Some(ds) = dep_map.get(&d) { for x in ds { stack.push(x.clone()); } }
            }
        }
        seen.into_iter().collect()
    };
    let deps_vec_code = |ds: &[String]| -> String {
        format!("vec![{}]", ds.iter().map(|d| format!("{}.to_string()", rust_str(d))).collect::<Vec<_>>().join(", "))
    };
    let trace_deps_lit = |ds: &[String]| -> String {
        rust_str(&ds.iter().map(|d| rust_str(d)).collect::<Vec<_>>().join(","))
    };
    let free_refs = |node: &crate::ast::Node| -> BTreeSet<String> {
        let mut free = BTreeSet::new();
        let mut bound: Vec<String> = Vec::new();
        collect_refs(&node.expr, &mut bound, &mut free);
        free
    };
    let mut g = Gen { counter: 0 };
    let mut top_scope: HashMap<String, String> = HashMap::new();
    top_scope.insert("__holes".into(), "holes".into());
    let mut node_vars: HashMap<String, String> = HashMap::new();
    let mut fn_defs = String::new();
    let mut body_code = String::new();

    let dep_params = |refs: &BTreeSet<String>, node_vars: &HashMap<String, String>| -> Vec<(String, String)> {
        refs.iter().filter_map(|n| node_vars.get(n).map(|v| (n.clone(), v.clone()))).collect()
    };
    let param_list = |deps: &[(String, String)]| -> String {
        deps.iter().map(|(_, v)| format!("{v}: Value")).collect::<Vec<_>>().join(", ")
    };
    let call_args = |deps: &[(String, String)]| -> String {
        deps.iter().map(|(_, v)| format!(", {v}.clone()")).collect::<String>()
    };
    let trace_line = |indent: &str, name: &str, dlit: &str, ms: &str| -> String {
        format!("{indent}__trace.push(format!(\"{{{{\\\"node\\\":\\\"{{}}\\\",\\\"deps\\\":[{{}}],\\\"ms\\\":{{}}}}}}\", {}, {}, {ms}));\n", rust_str(name), dlit)
    };

    for (layer_idx, layer) in layers.iter().enumerate() {
        let node_deps: Vec<Vec<(String, String)>> = layer.iter()
            .map(|&idx| dep_params(&free_refs(&plan.nodes[idx]), &node_vars))
            .collect();
        let mut union = BTreeSet::new();
        for ds in &node_deps {
            for (n, _) in ds { union.insert(n.clone()); }
        }
        let layer_deps: Vec<(String, String)> = union.iter()
            .filter_map(|n| node_vars.get(n).map(|v| (n.clone(), v.clone())))
            .collect();
        let layer_params = param_list(&layer_deps);
        let layer_par = if layer_params.is_empty() { String::new() } else { format!(", {layer_params}") };
        let layer_args = call_args(&layer_deps);

        if layer.len() == 1 {
            let idx = layer[0];
            let node = &plan.nodes[idx];
            let deps = &node_deps[0];
            let mut scope = top_scope.clone();
            for (k, v) in deps { scope.insert(k.clone(), v.clone()); }
            let ec = node_expr_code(&mut g, node, &scope)?;
            let params = param_list(deps);
            let par_param = if params.is_empty() { String::new() } else { format!(", {params}") };
            fn_defs.push_str(&format!(
                "#[inline(never)]\nfn node_{idx}(holes: &Holes{par_param}) -> Result<Value, eval::AilError> {{\n    {ec}\n}}\n\n"
            ));
            let args = call_args(deps);
            let line = node.line;
            let nd = deps_for(node);
            let dcode = deps_vec_code(&dep_closure(&node.name));
            let dlit = trace_deps_lit(&nd);
            let mut lb = String::new();
            lb.push_str("    let __t = std::time::Instant::now();\n");
            lb.push_str(&format!("    let __v: Value = node_{idx}(holes{args}).map_err(|e: eval::AilError| e.with_line({line}).with_deps({dcode}.clone()))?;\n"));
            if let Some(ct) = &node.contract {
                lb.push_str(&format!(
                    "    eval::rt::check_contract(&__v, &{}, {}).map_err(|e: eval::AilError| e.with_line({line}).with_deps({dcode}.clone()))?;\n",
                    type_code(ct), rust_str(&node.name)
                ));
            }
            lb.push_str(&trace_line("    ", &node.name, &dlit, "__t.elapsed().as_millis()"));
            lb.push_str("    Ok(__v)\n");
            fn_defs.push_str(&format!(
                "#[inline(never)]\nfn layer_{layer_idx}(holes: &Holes{layer_par}, __trace: &mut Vec<String>) -> Result<Value, eval::AilError> {{\n{lb}}}\n\n"
            ));
            body_code.push_str(&format!(
                "    let v_{idx}: Value = layer_{layer_idx}(&holes{layer_args}, &mut __trace)?;\n"
            ));
            node_vars.insert(node.name.clone(), format!("v_{idx}"));
        } else if groups.contains_key(&plan.nodes[layer[0]].name) {
            let mut globals_scope: HashMap<String, String> = HashMap::new();
            for (k, v) in &layer_deps { globals_scope.insert(k.clone(), v.clone()); }
            let members_code: Vec<String> = layer.iter().map(|&idx| {
                let node = &plan.nodes[idx];
                let (params, ptypes, body) = match &node.expr {
                    Expr::Lambda { params, ptypes, body } => (params, ptypes, body),
                    _ => unreachable!(),
                };
                format!("({}.to_string(), vec![{}], {}, {})", rust_str(&node.name), params.iter().map(|p| format!("{}.to_string()", rust_str(p))).collect::<Vec<_>>().join(", "), ptypes_lit_code(ptypes), expr_lit_code(body))
            }).collect();
            let params = param_list(&layer_deps);
            let par_param = if params.is_empty() { String::new() } else { format!(", {params}") };
            fn_defs.push_str(&format!(
                "#[inline(never)]\nfn group_{layer_idx}(holes: &Holes{par_param}) -> Result<Vec<(String, Value)>, eval::AilError> {{\n    eval::rt::make_lambda_group(vec![{}], {})\n}}\n\n",
                members_code.join(", "), scope_globals_code(&globals_scope)
            ));
            let mut lb = String::new();
            lb.push_str(&format!("    let __grp = group_{layer_idx}(holes{layer_args})?;\n"));
            let mut rets: Vec<String> = Vec::new();
            for &idx in layer {
                let node = &plan.nodes[idx];
                let var = format!("v_{idx}");
                let line = node.line;
                let nd = deps_for(node);
                let dcode = deps_vec_code(&dep_closure(&node.name));
                let dlit = trace_deps_lit(&nd);
                lb.push_str(&format!("    let __t_{idx} = std::time::Instant::now();\n"));
                lb.push_str(&format!("    let {var}: Value = __grp.iter().find(|(n, _)| n == {}).map(|(_, v)| v.clone()).unwrap_or(Value::Nil);\n", rust_str(&node.name)));
                if let Some(ct) = &node.contract {
                    lb.push_str(&format!(
                        "    eval::rt::check_contract(&{var}, &{}, {}).map_err(|e: eval::AilError| e.with_line({line}).with_deps({dcode}.clone()))?;\n",
                        type_code(ct), rust_str(&node.name)
                    ));
                }
                lb.push_str(&trace_line("    ", &node.name, &dlit, &format!("__t_{idx}.elapsed().as_millis()")));
                rets.push(var);
            }
            lb.push_str(&format!("    Ok(({}))\n", rets.join(", ")));
            let tuple_ty = format!("({})", vec!["Value"; rets.len()].join(", "));
            fn_defs.push_str(&format!(
                "#[inline(never)]\nfn layer_{layer_idx}(holes: &Holes{layer_par}, __trace: &mut Vec<String>) -> Result<{tuple_ty}, eval::AilError> {{\n{lb}}}\n\n"
            ));
            body_code.push_str(&format!(
                "    let ({}) = layer_{layer_idx}(&holes{layer_args}, &mut __trace)?;\n",
                rets.join(", ")
            ));
            for &idx in layer {
                node_vars.insert(plan.nodes[idx].name.clone(), format!("v_{idx}"));
            }
        } else {
            let vars: Vec<String> = layer.iter().map(|i| format!("__r_{i}")).collect();
            let out_ty = format!("({})", vec!["Value"; layer.len()].join(", "));
            let mut lb = String::new();
            lb.push_str(&format!(
                "    let ({}) = {{ let __jobs: Vec<Box<dyn FnOnce() -> Result<(Value, u128), eval::AilError> + Send + 'static>> = vec![\n",
                vars.join(", ")
            ));
            let mut spawned = Vec::new();
            for (pos, &idx) in layer.iter().enumerate() {
                let node = &plan.nodes[idx];
                let deps = &node_deps[pos];
                let mut scope = top_scope.clone();
                for (k, v) in deps { scope.insert(k.clone(), v.clone()); }
                let ec = node_expr_code(&mut g, node, &scope)?;
                let params = param_list(deps);
                let par_param = if params.is_empty() { String::new() } else { format!(", {params}") };
                fn_defs.push_str(&format!(
                    "#[inline(never)]\nfn node_{idx}(holes: &Holes{par_param}) -> Result<Value, eval::AilError> {{\n    {ec}\n}}\n\n"
                ));
                let args = call_args(deps);
                let handle = format!("__h_{idx}");
                let line = node.line;
                let _nd = deps_for(node);
                let dcode = deps_vec_code(&dep_closure(&node.name));
                let checks = match &node.contract {
                    Some(ct) => format!(
                        "eval::rt::check_contract(&__v, &{}, {}).map_err(|e: eval::AilError| e.with_line({line}).with_deps({dcode}.clone()))?; ",
                        type_code(ct), rust_str(&node.name)
                    ),
                    None => String::new(),
                };
                let dep_clones: String = deps.iter().map(|(_, v)| format!("let {v} = {v}.clone(); ")).collect();
                lb.push_str(&format!(
                    "        Box::new({{ let __holes = holes.clone(); {dep_clones} move || -> Result<(Value, u128), eval::AilError> {{ let __t = std::time::Instant::now(); let __v: Value = node_{idx}(&__holes{args}).map_err(|e: eval::AilError| e.with_line({line}).with_deps({dcode}.clone()))?; {checks}Ok((__v, __t.elapsed().as_millis())) }} }}),\n"
                ));
                spawned.push(handle);
            }
            lb.push_str("    ];\n    let mut __res = eval::par::run(__jobs).into_iter();\n");
            for var in &vars {
                lb.push_str(&format!(
                    "    let {var} = __res.next().unwrap_or(None).ok_or_else(|| eval::AilError::new(\"E_RUNTIME\", \"parallel layer worker panicked\"))??;\n"
                ));
            }
            lb.push_str(&format!("    ({})\n}};\n", vars.join(", ")));
            let mut outs: Vec<String> = Vec::new();
            for &idx in layer {
                let node = &plan.nodes[idx];
                let nd = deps_for(node);
                let dlit = trace_deps_lit(&nd);
                lb.push_str(&format!("    let v_{idx} = __r_{idx}.0;\n"));
                lb.push_str(&trace_line("    ", &node.name, &dlit, &format!("__r_{idx}.1")));
                outs.push(format!("v_{idx}"));
            }
            lb.push_str(&format!("    Ok(({}))\n", outs.join(", ")));
            fn_defs.push_str(&format!(
                "#[inline(never)]\nfn layer_{layer_idx}(holes: &Holes{layer_par}, __trace: &mut Vec<String>) -> Result<{out_ty}, eval::AilError> {{\n{lb}}}\n\n"
            ));
            body_code.push_str(&format!(
                "    let ({}) = layer_{layer_idx}(&holes{layer_args}, &mut __trace)?;\n",
                outs.join(", ")
            ));
            for &idx in layer {
                node_vars.insert(plan.nodes[idx].name.clone(), format!("v_{idx}"));
            }
        }
    }

    let mut hole_parts = Vec::new();
    for (k, v) in holes {
        hole_parts.push(format!("({}.to_string(), {})", rust_str(k), value_code(v)?));
    }
    let holes_init = format!("std::sync::Arc::new([{}].into_iter().collect::<std::collections::HashMap<String, Value>>())", hole_parts.join(", "));

    let mut out = String::new();
    out.push_str("#![allow(dead_code, unused_variables, unused_mut, unused_imports, unused_parens, non_snake_case)]\n");
    out.push_str("extern crate ailrt;\nuse ailrt::{ast, eval, stdlib, value};\nuse ailrt::value::Value;\n\n");
    out.push_str("type Holes = std::sync::Arc<std::collections::HashMap<String, Value>>;\n\n");
    out.push_str(&fn_defs);
    out.push_str(&format!(
        "fn run() -> Result<(), eval::AilError> {{\n    let holes: Holes = {holes_init};\n    let mut __trace: Vec<String> = Vec::new();\n{body_code}    if let Ok(tp) = std::env::var(\"AIL_TRACE\") {{\n        if let Ok(mut f) = std::fs::File::create(tp) {{\n            use std::io::Write;\n            for line in &__trace {{ let _ = writeln!(f, \"{{}}\", line); }}\n        }}\n    }}\n    Ok(())\n}}\n\n"
    ));
    let sandbox_line = match sandbox_policy {
        Some(pol) => format!("    if let Err(e) = stdlib::sandbox_install_json({}, \"sandbox\") {{ eprintln!(\"{{}}\", e.to_json()); std::process::exit(e.exit_code()); }}\n", rust_str(pol)),
        None => String::new(),
    };
    out.push_str(&format!("fn main() {{\n    stdlib::set_script_args(std::env::args().skip(1).collect());\n{sandbox_line}    if let Err(e) = stdlib::sandbox_init_env() {{ eprintln!(\"{{}}\", e.to_json()); std::process::exit(e.exit_code()); }}\n    match run() {{\n        Ok(()) => std::process::exit(0),\n        Err(e) => {{ eprintln!(\"{{}}\", e.to_json()); std::process::exit(e.exit_code()); }}\n    }}\n}}\n"));
    Ok(out)
}
