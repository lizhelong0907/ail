//! Contract -> JSON Schema conversion and static action/manifest descriptors.
//!
//! Kept independent of runtime values so both `ail doc --json`, `ail manifest`
//! and future tooling (LSP, MCP, build-time embedding) can share one definition.

use std::collections::BTreeMap;

use crate::ast::{Expr, InterfaceMember, Node, Plan, TypeExpr};
use crate::value::Value;

fn obj(pairs: Vec<(&str, Value)>) -> Value {
    let mut m: BTreeMap<String, Value> = BTreeMap::new();
    for (k, v) in pairs { m.insert(k.to_string(), v); }
    Value::map(m)
}

fn s(v: &str) -> Value { Value::str(v) }

/// Resolve named type aliases with a cycle guard. Unknown names stay `Named`.
pub fn resolve_type(ty: &TypeExpr, defs: &BTreeMap<String, TypeExpr>) -> TypeExpr {
    fn go(ty: &TypeExpr, defs: &BTreeMap<String, TypeExpr>, active: &mut Vec<String>) -> TypeExpr {
        match ty {
            TypeExpr::Named(n) => {
                if active.iter().any(|a| a == n) { return TypeExpr::Named(n.clone()); }
                match defs.get(n) {
                    Some(t) => {
                        active.push(n.clone());
                        let r = go(t, defs, active);
                        active.pop();
                        r
                    }
                    None => TypeExpr::Named(n.clone()),
                }
            }
            TypeExpr::List(inner) => TypeExpr::List(inner.as_ref().map(|t| Box::new(go(t, defs, active)))),
            TypeExpr::Map(kv) => TypeExpr::Map(kv.as_ref().map(|(k, v)| (Box::new(go(k, defs, active)), Box::new(go(v, defs, active))))),
            TypeExpr::Record(fs) => TypeExpr::Record(fs.iter().map(|(k, t)| (k.clone(), go(t, defs, active))).collect()),
            TypeExpr::Interface(ms) => TypeExpr::Interface(ms.iter().map(|m| match m {
                InterfaceMember::Field(k, t) => InterfaceMember::Field(k.clone(), go(t, defs, active)),
                InterfaceMember::Embed(n) => InterfaceMember::Embed(n.clone()),
            }).collect()),
            TypeExpr::Fn(args, ret) => TypeExpr::Fn(
                args.iter().map(|a| go(a, defs, active)).collect(),
                Box::new(go(ret, defs, active)),
            ),
            TypeExpr::Union(ts) => TypeExpr::Union(ts.iter().map(|t| go(t, defs, active)).collect()),
            TypeExpr::Optional(inner) => TypeExpr::Optional(Box::new(go(inner, defs, active))),
            other => other.clone(),
        }
    }
    go(ty, defs, &mut Vec::new())
}

fn fn_schema(sig: &str, args: &[TypeExpr], ret: &TypeExpr, defs: &BTreeMap<String, TypeExpr>) -> Value {
    let params: Vec<Value> = args.iter().map(|t| json_schema(t, defs)).collect();
    obj(vec![
        ("x-ail-type", s("fn")),
        ("x-ail-signature", s(sig)),
        ("x-ail-params", Value::list(params)),
        ("x-ail-returns", json_schema(ret, defs)),
    ])
}

/// JSON Schema (2020-12 subset) for an AIL contract.
pub fn json_schema(ty: &TypeExpr, defs: &BTreeMap<String, TypeExpr>) -> Value {
    let r = resolve_type(ty, defs);
    let r_show = r.show();
    match r {
        TypeExpr::Any => obj(vec![]),
        TypeExpr::Number => obj(vec![("type", s("number"))]),
        TypeExpr::String => obj(vec![("type", s("string"))]),
        TypeExpr::Bytes | TypeExpr::Buffer => obj(vec![
            ("type", s("string")),
            ("contentEncoding", s("base64")),
            ("x-ail-type", s(if matches!(r, TypeExpr::Buffer) { "buffer" } else { "bytes" })),
        ]),
        TypeExpr::Bool => obj(vec![("type", s("boolean"))]),
        TypeExpr::Nil => obj(vec![("type", s("null"))]),
        TypeExpr::List(inner) => match inner {
            Some(t) => obj(vec![("type", s("array")), ("items", json_schema(&t, defs))]),
            None => obj(vec![("type", s("array"))]),
        },
        TypeExpr::Map(kv) => match kv {
            Some((k, v)) => {
                let mut pairs = vec![
                    ("type", s("object")),
                    ("additionalProperties", json_schema(&v, defs)),
                ];
                if !matches!(*k, TypeExpr::String) {
                    pairs.push(("x-ail-key", json_schema(&k, defs)));
                }
                obj(pairs)
            }
            None => obj(vec![("type", s("object")), ("additionalProperties", Value::Bool(true))]),
        },
        TypeExpr::Record(fields) => {
            let mut props: BTreeMap<String, Value> = BTreeMap::new();
            let mut req: Vec<Value> = Vec::new();
            for (k, t) in &fields {
                props.insert(k.clone(), json_schema(t, defs));
                req.push(s(k));
            }
            obj(vec![
                ("type", s("object")),
                ("properties", Value::map(props)),
                ("required", Value::list(req)),
                ("additionalProperties", Value::Bool(true)),
            ])
        }
        TypeExpr::Interface(members) => {
            let mut props: BTreeMap<String, Value> = BTreeMap::new();
            let mut req: Vec<Value> = Vec::new();
            for m in &members {
                if let InterfaceMember::Field(k, t) = m {
                    props.insert(k.clone(), match resolve_type(t, defs) {
                        TypeExpr::Fn(args, ret) => fn_schema(&t.show(), &args, &ret, defs),
                        _ => json_schema(t, defs),
                    });
                    req.push(s(k));
                }
            }
            obj(vec![
                ("type", s("object")),
                ("properties", Value::map(props)),
                ("required", Value::list(req)),
                ("additionalProperties", Value::Bool(true)),
            ])
        }
        TypeExpr::Fn(args, ret) => fn_schema(&r_show, &args, &ret, defs),
        TypeExpr::Union(ts) => obj(vec![("anyOf", Value::list(ts.iter().map(|t| json_schema(t, defs)).collect()))]),
        TypeExpr::Optional(inner) => obj(vec![(
            "anyOf",
            Value::list(vec![json_schema(&inner, defs), obj(vec![("type", s("null"))])]),
        )]),
        TypeExpr::Named(n) => obj(vec![("x-ail-type", s(&n))]),
    }
}

pub fn defs_schema(plan: &Plan) -> Value {
    let defs: BTreeMap<String, TypeExpr> = plan.types.iter().map(|t| (t.name.clone(), t.ty.clone())).collect();
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    for d in &plan.types { out.insert(d.name.clone(), json_schema(&d.ty, &defs)); }
    Value::map(out)
}

fn is_object_contract(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Record(_) | TypeExpr::Interface(_) | TypeExpr::Map(_))
}

/// Build the machine-readable action descriptor for a top-level node whose
/// contract is `fn(...) => ...`. Non-function nodes return None.
///
/// `inputSchema` is always a JSON Schema object suitable for MCP/tool callers:
/// a single object-shaped parameter is flattened; otherwise parameters are
/// wrapped into an object keyed by lambda parameter names (or `arg0`, `arg1`...).
pub fn action_schema(node: &Node, defs: &BTreeMap<String, TypeExpr>) -> Option<Value> {
    let TypeExpr::Fn(args, ret) = node.contract.as_ref()? else { return None; };
    let resolved_args: Vec<TypeExpr> = args.iter().map(|t| resolve_type(t, defs)).collect();
    let resolved_ret = resolve_type(ret, defs);
    let param_names: Vec<String> = match &node.expr {
        Expr::Lambda { params, .. } if params.len() == args.len() => params.clone(),
        _ => (0..args.len()).map(|i| format!("arg{i}")).collect(),
    };
    let arg_schemas: Vec<Value> = resolved_args.iter().map(|t| json_schema(t, defs)).collect();
    let flattened = resolved_args.len() == 1 && is_object_contract(&resolved_args[0]);
    let input_schema = if flattened {
        arg_schemas[0].clone()
    } else {
        let mut props: BTreeMap<String, Value> = BTreeMap::new();
        let mut req: Vec<Value> = Vec::new();
        for (i, sch) in arg_schemas.iter().enumerate() {
            let name = param_names.get(i).cloned().unwrap_or_else(|| format!("arg{i}"));
            props.insert(name.clone(), sch.clone());
            req.push(s(&name));
        }
        obj(vec![
            ("type", s("object")),
            ("properties", Value::map(props)),
            ("required", Value::list(req)),
            ("additionalProperties", Value::Bool(false)),
            ("x-ail-bind", s("positional")),
        ])
    };
    let mut out = vec![
        ("name", s(&node.name)),
        ("kind", s("action")),
        ("line", Value::Int(node.line as i64)),
        ("contract", s(&node.contract.as_ref().unwrap().show())),
        ("arity", Value::Int(args.len() as i64)),
        ("inputSchema", input_schema),
        ("outputSchema", json_schema(&resolved_ret, defs)),
    ];
    if flattened {
        out.push(("x-ail-bind", s("shape")));
    }
    Some(obj(out))
}
