//! `ail mcp <file.ail>` — stdio Model Context Protocol (JSON-RPC 2.0) server.
//!
//! Every top-level node with a `fn(...) => ...` contract is exposed as an MCP
//! tool; inputSchema is derived from the node contract (`crate::schema`).
//! Calls build a pruned plan containing only the action's dependency closure and
//! run it through the normal interpreter (same contracts/errors as `ail run`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;

use crate::ast::{Expr, Node, Plan, TypeExpr};
use crate::eval::{node_dep_refs, run_plan, RunOptions};
use crate::value::{parse_json, Value};

const PROTOCOL_VERSION: &str = "2024-11-05";

struct ActionInfo {
    name: String,
    description: String,
    input_schema: Value,
    shape: bool,
    params: Vec<String>,
}

fn jmap(pairs: Vec<(&str, Value)>) -> Value {
    let mut m: BTreeMap<String, Value> = BTreeMap::new();
    for (k, v) in pairs { m.insert(k.to_string(), v); }
    Value::map(m)
}

fn action_params(node: &Node) -> Vec<String> {
    match &node.contract {
        Some(TypeExpr::Fn(args, _)) => match &node.expr {
            Expr::Lambda { params, .. } if params.len() == args.len() => params.clone(),
            _ => (0..args.len()).map(|i| format!("arg{i}")).collect(),
        },
        _ => Vec::new(),
    }
}

fn collect_actions(plan: &Plan) -> Vec<ActionInfo> {
    let defs: BTreeMap<String, TypeExpr> = plan.types.iter().map(|t| (t.name.clone(), t.ty.clone())).collect();
    let mut out = Vec::new();
    for n in &plan.nodes {
        let Some(schema) = crate::schema::action_schema(n, &defs) else { continue; };
        let shape = schema.as_map_ref().and_then(|m| m.get("x-ail-bind")).and_then(|v| v.as_str_ref()) == Some("shape");
        let input_schema = schema.as_map_ref().and_then(|m| m.get("inputSchema")).cloned().unwrap_or_else(|| jmap(vec![("type", Value::str("object"))]));
        let contract = n.contract.as_ref().map(|c| c.show()).unwrap_or_default();
        let description = format!("AIL action `{}` — {} (line {})", n.name, contract, n.line);
        out.push(ActionInfo {
            name: n.name.clone(),
            description,
            input_schema,
            shape,
            params: action_params(n),
        });
    }
    out
}

fn value_to_expr(v: &Value) -> Result<Expr, String> {
    if v.is_nil() { return Ok(Expr::Nil); }
    if let Some(b) = v.as_bool() { return Ok(Expr::Bool(b)); }
    if let Some(i) = v.as_int() { return Ok(Expr::Int(i)); }
    if let Some(n) = v.as_num() { return Ok(Expr::Num(n)); }
    if let Some(s) = v.as_str_ref() { return Ok(Expr::Str(s.to_string())); }
    if let Some(xs) = v.as_list_ref() {
        let mut out = Vec::with_capacity(xs.len());
        for x in xs.iter() { out.push(value_to_expr(x)?); }
        return Ok(Expr::List(out));
    }
    if let Some(xs) = v.as_ints_ref() {
        return Ok(Expr::List(xs.iter().map(|i| Expr::Int(*i)).collect()));
    }
    if let Some(xs) = v.as_strs_ref() {
        return Ok(Expr::List(xs.iter().map(|s| Expr::Str(s.to_string())).collect()));
    }
    if let Some(xs) = v.as_floats_ref() {
        return Ok(Expr::List(xs.iter().map(|n| Expr::Num(*n)).collect()));
    }
    if let Some(m) = v.as_map_ref() {
        let mut out = Vec::with_capacity(m.entries().len());
        for (k, val) in m.entries() { out.push((Arc::new(k.to_string()), value_to_expr(val)?)); }
        return Ok(Expr::Map(out));
    }
    Err("MCP arguments contain a non-JSON / non-finite value".into())
}

fn prune_plan(plan: &Plan, action: &str, args: &[Value]) -> Result<Plan, String> {
    let by_name: HashMap<&str, &Node> = plan.nodes.iter().map(|n| (n.name.as_str(), n)).collect();
    let Some(action_node) = by_name.get(action).copied() else { return Err(format!("action `{action}` not found in plan")); };
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut stack: Vec<String> = node_dep_refs(action_node).into_iter().collect();
    while let Some(name) = stack.pop() {
        if !seen.insert(name.clone()) { continue; }
        if let Some(n) = by_name.get(name.as_str()) {
            for d in node_dep_refs(n) { if !seen.contains(&d) { stack.push(d); } }
        }
    }
    let mut nodes: Vec<Node> = Vec::new();
    for n in &plan.nodes {
        if n.name == action || seen.contains(&n.name) { nodes.push(n.clone()); }
    }
    let arg_exprs = args.iter().map(value_to_expr).collect::<Result<Vec<_>, _>>()?;
    let call = Expr::Call(Box::new(Expr::Ident(action.to_string())), arg_exprs);
    nodes.push(Node { name: "__mcp_result".into(), line: 1, contract: None, expr: call });
    Ok(Plan { uses: Vec::new(), nodes, types: plan.types.clone() })
}

fn tool_error(text: String) -> Value {
    let content = Value::list(vec![jmap(vec![("type", Value::str("text")), ("text", Value::str(text))])]);
    jmap(vec![("content", content), ("isError", Value::Bool(true))])
}

fn tool_result(v: &Value) -> Value {
    let text = if let Some(s) = v.as_str_ref() {
        s.to_string()
    } else {
        match v.to_json() {
            Ok(t) => t,
            Err(e) => return tool_error(format!("result is not JSON-encodable: {e}")),
        }
    };
    let content = Value::list(vec![jmap(vec![("type", Value::str("text")), ("text", Value::str(text.clone()))])]);
    if v.as_map_ref().is_some() {
        jmap(vec![("content", content), ("structuredContent", v.clone()), ("isError", Value::Bool(false))])
    } else {
        jmap(vec![("content", content), ("isError", Value::Bool(false))])
    }
}

fn call_tool(plan: &Plan, actions: &[ActionInfo], name: &str, arguments: &Value) -> Value {
    let Some(info) = actions.iter().find(|a| a.name == name) else {
        return tool_error(format!("unknown tool `{name}`"));
    };
    let arg_map = if arguments.is_nil() {
        None
    } else {
        match arguments.as_map_ref() {
            Some(m) => Some(m),
            None => return tool_error("tools/call arguments must be a JSON object".into()),
        }
    };
    let mut call_args: Vec<Value> = Vec::new();
    if info.shape {
        call_args.push(arguments.clone());
    } else if info.params.is_empty() {
        // 0-arg action: no positional arguments
    } else {
        let Some(m) = arg_map else {
            return tool_error(format!("tool `{name}` expects arguments object with fields: {}", info.params.join(", ")));
        };
        for p in &info.params {
            match m.get(p) {
                Some(v) => call_args.push(v.clone()),
                None => return tool_error(format!("missing argument `{p}` for tool `{name}`")),
            }
        }
    }
    let pruned = match prune_plan(plan, name, &call_args) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    let opts = RunOptions { holes: HashMap::new(), hole_meta: HashMap::new(), debug: None };
    match run_plan(&pruned, &opts) {
        Ok(res) => match res.values.get("__mcp_result") {
            Some(v) => tool_result(v),
            None => tool_error("plan produced no result".into()),
        },
        Err(e) => tool_error(e.to_json()),
    }
}

fn response_ok(id: &Value, result: Value) -> String {
    let id_s = id.to_json().unwrap_or_else(|_| "null".into());
    let res_s = result.to_json().unwrap_or_else(|_| "{}".into());
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{}}}", id_s, res_s)
}

fn response_err(id: &Value, code: i64, message: &str) -> String {
    let id_s = id.to_json().unwrap_or_else(|_| "null".into());
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":{},\"message\":{}}}}}", id_s, code, crate::value::json_quote(message))
}

fn handle_message(line: &str, plan: &Plan, actions: &[ActionInfo]) -> Option<String> {
    let root = match parse_json(line) {
        Ok(v) => v,
        Err(e) => return Some(format!("{{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{{\"code\":-32700,\"message\":{}}}}}", crate::value::json_quote(&format!("parse error: {e}")))),
    };
    let Some(m) = root.as_map_ref() else {
        return Some("{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32600,\"message\":\"invalid request\"}}".into());
    };
    let Some(method) = m.get("method").and_then(|v| v.as_str_ref()) else {
        let id = m.get("id").cloned().unwrap_or(Value::Nil);
        return Some(response_err(&id, -32600, "missing method"));
    };
    let has_id = m.get("id").is_some();
    let id = m.get("id").cloned().unwrap_or(Value::Nil);
    if !has_id {
        // Notifications (e.g. notifications/initialized) get no response.
        return None;
    }
    let params = m.get("params").cloned().unwrap_or(Value::Nil);
    match method {
        "initialize" => {
            let requested = params.as_map_ref().and_then(|pm| pm.get("protocolVersion")).and_then(|v| v.as_str_ref()).unwrap_or(PROTOCOL_VERSION);
            let result = jmap(vec![
                ("protocolVersion", Value::str(requested.to_string())),
                ("capabilities", jmap(vec![("tools", jmap(vec![("listChanged", Value::Bool(false))]))])),
                ("serverInfo", jmap(vec![("name", Value::str("ail")), ("version", Value::str(env!("CARGO_PKG_VERSION")))])),
            ]);
            Some(response_ok(&id, result))
        }
        "ping" => Some(response_ok(&id, jmap(vec![]))),
        "tools/list" => {
            let tools: Vec<Value> = actions.iter().map(|a| jmap(vec![
                ("name", Value::str(a.name.clone())),
                ("description", Value::str(a.description.clone())),
                ("inputSchema", a.input_schema.clone()),
            ])).collect();
            Some(response_ok(&id, jmap(vec![("tools", Value::list(tools))])))
        }
        "tools/call" => {
            let Some(pm) = params.as_map_ref() else {
                return Some(response_err(&id, -32602, "tools/call params must be an object"));
            };
            let Some(name) = pm.get("name").and_then(|v| v.as_str_ref()) else {
                return Some(response_err(&id, -32602, "tools/call requires params.name"));
            };
            let args = pm.get("arguments").cloned().unwrap_or(Value::Nil);
            let result = call_tool(plan, actions, name, &args);
            Some(response_ok(&id, result))
        }
        "resources/list" => Some(response_ok(&id, jmap(vec![("resources", Value::list(vec![]))]))),
        "prompts/list" => Some(response_ok(&id, jmap(vec![("prompts", Value::list(vec![]))]))),
        other => Some(response_err(&id, -32601, &format!("method not found: {other}"))),
    }
}

fn read_json_message<R: BufRead>(r: &mut R) -> Option<String> {
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 { return None; }
        let t = line.trim();
        if t.is_empty() { continue; }
        // Support both MCP newline-delimited JSON and LSP-style Content-Length framing.
        if let Some(rest) = t.strip_prefix("Content-Length:") {
            let mut len = rest.trim().parse::<usize>().ok();
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).ok()? == 0 { return None; }
                let ht = h.trim();
                if ht.is_empty() { break; }
                if let Some(v) = ht.strip_prefix("Content-Length:") { len = v.trim().parse().ok(); }
            }
            let n = len?;
            let mut buf = vec![0u8; n];
            r.read_exact(&mut buf).ok()?;
            return String::from_utf8(buf).ok();
        }
        return Some(t.to_string());
    }
}

pub fn run_mcp(args: &[String]) -> i32 {
    let mut file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => { eprintln!("usage: ail mcp <file.ail>   (stdio JSON-RPC 2.0 MCP server; exposes fn-contract nodes as tools)"); return 0; }
            a if !a.starts_with('-') => { if file.is_none() { file = Some(a.to_string()); } }
            other => { eprintln!("ail mcp: unknown option {other}"); return 2; }
        }
        i += 1;
    }
    let Some(file) = file else { eprintln!("usage: ail mcp <file.ail>"); return 2; };
    let src = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) => { eprintln!("ail mcp: cannot read {file}: {e}"); return 1; }
    };
    let parsed = match crate::parser::parse(&src) {
        Ok(p) => p,
        Err(msg) => { eprintln!("ail mcp: {file}: {msg}"); return 1; }
    };
    let plan = match crate::load_plan(std::path::Path::new(&file), &mut Vec::new(), &mut std::collections::HashSet::new()) {
        Ok(p) => p,
        Err(e) => { eprintln!("{}", e.to_json()); return e.exit_code(); }
    };
    let actions = collect_actions(&parsed);
    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    while let Some(line) = read_json_message(&mut reader) {
        if let Some(resp) = handle_message(&line, &plan, &actions) {
            if writeln!(out, "{resp}").is_err() { break; }
            let _ = out.flush();
        }
    }
    0
}
