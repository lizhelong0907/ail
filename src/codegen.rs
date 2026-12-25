//! AOT code generator: compiles an AIL-2 plan into standalone Rust source that
//! embeds the runtime (ast/value/eval) and evaluates nodes as native Rust code.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::ast::{Expr, Pattern, Plan, TypeExpr};
use crate::eval::{collect_refs, is_builtin, AilError};
use crate::value::Value;

const RUNTIME_AST: &str = include_str!("ast.rs");
const RUNTIME_VALUE: &str = include_str!("value.rs");
const RUNTIME_EVAL: &str = include_str!("eval.rs");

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

fn type_code(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Any => "ast::TypeExpr::Any".into(),
        TypeExpr::Number => "ast::TypeExpr::Number".into(),
        TypeExpr::String => "ast::TypeExpr::String".into(),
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
    Ok(match v {
        Value::Nil => "Value::Nil".into(),
        Value::Bool(b) => format!("Value::Bool({b})"),
        Value::Int(i) => format!("Value::Int({i})"),
        Value::Num(n) => format!("Value::Num({})", float_lit(*n)),
        Value::Str(s) => format!("Value::Str({}.into())", rust_str(s)),
        Value::List(xs) => {
            let mut parts = Vec::new();
            for x in xs { parts.push(value_code(x)?); }
            format!("Value::List(vec![{}])", parts.join(", "))
        }
        Value::Map(m) => {
            let mut parts = Vec::new();
            for (k, x) in m { parts.push(format!("({}.to_string(), {})", rust_str(k), value_code(x)?)); }
            format!("Value::Map([{}].into_iter().collect())", parts.join(", "))
        }
        _ => return Err(AilError::new("E_AOT", "cannot embed a function value in generated code")),
    })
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

fn expr_code(g: &mut Gen, expr: &Expr, scope: &HashMap<String, String>, node: &str) -> Result<String, AilError> {
    Ok(match expr {
        Expr::Nil => "Ok(Value::Nil)".into(),
        Expr::Bool(b) => format!("Ok(Value::Bool({b}))"),
        Expr::Int(i) => format!("Ok(Value::Int({i}))"),
        Expr::Num(n) => format!("Ok(Value::Num({}))", float_lit(*n)),
        Expr::Str(s) => format!("Ok(Value::Str({}.into()))", rust_str(s)),
        Expr::Ident(name) => {
            if let Some(var) = scope.get(name) {
                format!("Ok(({}).clone())", var)
            } else if is_builtin(name) {
                format!("Ok(Value::Builtin({}.into()))", rust_str(name))
            } else {
                return Err(AilError::new("E_UNBOUND", format!("unbound name: {name}")).with_node(node));
            }
        }
        Expr::List(xs) => {
            let mut parts = Vec::new();
            for x in xs { parts.push(format!("({})?", expr_code(g, x, scope, node)?)); }
            format!("Ok(Value::List(vec![{}]))", parts.join(", "))
        }
        Expr::Map(ps) => {
            let mut parts = Vec::new();
            for (k, v) in ps {
                parts.push(format!("({}.to_string(), ({})?)", rust_str(k), expr_code(g, v, scope, node)?));
            }
            format!("Ok(Value::Map([{}].into_iter().collect()))", parts.join(", "))
        }
        Expr::Index(a, b) => {
            let av = expr_code(g, a, scope, node)?;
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
            let mut arg_parts = Vec::new();
            for a in args { arg_parts.push(format!("({})?", expr_code(g, a, scope, node)?)); }
            let args_vec = format!("vec![{}]", arg_parts.join(", "));
            if let Expr::Ident(name) = &**callee {
                if !scope.contains_key(name) && is_builtin(name) {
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
        Expr::Hole { contract } => {
            let holes_var = scope.get("__holes").cloned().unwrap_or_else(|| "holes".to_string());
            format!("eval::rt::hole({}, &{}, &{})", rust_str(node), type_code(contract), holes_var)
        }
        Expr::Lambda { params, body } => {
            let mut free = BTreeSet::new();
            let mut bound: Vec<String> = params.clone();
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
            format!(
                "{{ {} Ok(Value::Native(std::sync::Arc::new(move |args: &[Value]| -> Result<Value, eval::AilError> {{ if args.len() != {n} {{ return Err(eval::AilError::new(\"E_ARITY\", format!(\"lambda expects {n} args, got {{}}\", args.len()))); }} {} {body_code} }}))) }}",
                cap_lets.join(" "), bindings.join(" ")
            )
        }
        Expr::When { subject, arms } => {
            let subj = expr_code(g, subject, scope, node)?;
            let mut code = String::new();
            code.push_str(&format!(
                "{{ let __when_subject = ({subj})?; let mut __when_result: Option<Value> = None;"
            ));
            for arm in arms {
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

fn topo_layers(plan: &Plan) -> Result<Vec<Vec<usize>>, AilError> {
    let names: HashMap<&str, usize> = plan.nodes.iter().enumerate().map(|(i, n)| (n.name.as_str(), i)).collect();
    let mut deps: Vec<BTreeSet<usize>> = Vec::new();
    for n in &plan.nodes {
        let mut refs = BTreeSet::new();
        collect_refs(&n.expr, &mut Vec::new(), &mut refs);
        deps.push(refs.iter().filter_map(|r| names.get(r.as_str()).copied()).collect());
    }
    let mut done = vec![false; plan.nodes.len()];
    let mut layers: Vec<Vec<usize>> = Vec::new();
    let mut total = 0;
    while total < plan.nodes.len() {
        let layer: Vec<usize> = (0..plan.nodes.len())
            .filter(|i| !done[*i] && deps[*i].iter().all(|d| done[*d]))
            .collect();
        if layer.is_empty() { return Err(AilError::new("E_CYCLE", "dependency cycle detected in plan")); }
        for i in &layer { done[*i] = true; }
        total += layer.len();
        layers.push(layer);
    }
    Ok(layers)
}

pub fn generate(plan: &Plan, holes: &HashMap<String, Value>) -> Result<String, AilError> {
    let layers = topo_layers(plan)?;
    let mut g = Gen { counter: 0 };
    let mut top_scope: HashMap<String, String> = HashMap::new();
    top_scope.insert("__holes".into(), "holes".into());
    let mut node_vars: HashMap<String, String> = HashMap::new();

    let mut body_code = String::new();
    for (layer_idx, layer) in layers.iter().enumerate() {
        if layer.len() == 1 {
            let idx = layer[0];
            let node = &plan.nodes[idx];
            let mut scope = top_scope.clone();
            for (k, v) in &node_vars { scope.insert(k.clone(), v.clone()); }
            let ec = expr_code(&mut g, &node.expr, &scope, &node.name)?;
            let var = format!("v_{idx}");
            body_code.push_str(&format!("    let {var}: Value = ({ec})?;\n"));
            if let Some(ct) = &node.contract {
                body_code.push_str(&format!(
                    "    eval::rt::check_contract(&{var}, &{}, {})?;\n",
                    type_code(ct), rust_str(&node.name)
                ));
            }
            node_vars.insert(node.name.clone(), var);
        } else {
            let vars: Vec<String> = layer.iter().map(|i| format!("v_{i}")).collect();
            let tuple_ty = format!("({})", vec!["Value"; vars.len()].join(", "));
            body_code.push_str(&format!(
                "    let ({}) = std::thread::scope(|__scope_{layer_idx}| -> Result<{tuple_ty}, eval::AilError> {{\n",
                vars.join(", ")
            ));
            let mut spawned = Vec::new();
            for idx in layer {
                let node = &plan.nodes[*idx];
                let mut scope = top_scope.clone();
                for (k, v) in &node_vars { scope.insert(k.clone(), v.clone()); }
                let ec = expr_code(&mut g, &node.expr, &scope, &node.name)?;
                let handle = format!("__h_{idx}");
                let checks = match &node.contract {
                    Some(ct) => format!(
                        "eval::rt::check_contract(&__v, &{}, {})?; ",
                        type_code(ct), rust_str(&node.name)
                    ),
                    None => String::new(),
                };
                body_code.push_str(&format!(
                    "        let {handle} = __scope_{layer_idx}.spawn(|| -> Result<Value, eval::AilError> {{ let __v: Value = ({ec})?; {checks}Ok(__v) }});\n"
                ));
                spawned.push(handle);
            }
            let joined = spawned.iter().map(|h| format!("{h}.join().unwrap()?")).collect::<Vec<_>>().join(", ");
            body_code.push_str(&format!("        Ok(({joined}))\n    }})?;\n"));
            for idx in layer {
                node_vars.insert(plan.nodes[*idx].name.clone(), format!("v_{idx}"));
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
    out.push_str(&format!("mod ast {{\n{RUNTIME_AST}\n}}\n"));
    out.push_str(&format!("mod value {{\n{RUNTIME_VALUE}\n}}\n"));
    out.push_str(&format!("mod eval {{\n{RUNTIME_EVAL}\n}}\n"));
    out.push_str("use value::Value;\n\n");
    out.push_str(&format!(
        "fn run() -> Result<(), eval::AilError> {{\n    let holes = {holes_init};\n{body_code}    Ok(())\n}}\n\n"
    ));
    out.push_str("fn main() {\n    match run() {\n        Ok(()) => std::process::exit(0),\n        Err(e) => { eprintln!(\"{}\", e.to_json()); std::process::exit(e.exit_code()); }\n    }\n}\n");
    Ok(out)
}
