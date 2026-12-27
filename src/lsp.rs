//! `ail lsp` — minimal Language Server (stdio, JSON-RPC 2.0) and `ail doc` markdown generator.
//! No external crates: framing, JSON parsing (shared value::parse_json) and static checking
//! (parser + load_plan + eval::static_check) are reused from the compiler front-end.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use crate::ast::{Expr, Node, Plan, TypeExpr};
use crate::eval::{builtin_arity, static_check, AilError, BUILTINS};
use crate::value::{json_quote, parse_json, Value};

fn read_message<R: BufRead>(r: &mut R) -> Option<String> {
    let mut len: Option<usize> = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 { return None; }
        let t = line.trim_end_matches(['\r', '\n']);
        if t.is_empty() { break; }
        if let Some(rest) = t.strip_prefix("Content-Length:") { len = rest.trim().parse().ok(); }
    }
    let n = len?;
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf).ok()?;
    String::from_utf8(buf).ok()
}

fn write_message(out: &mut impl Write, body: &str) {
    let _ = write!(out, "Content-Length: {}\r\n\r\n{}", body.len(), body);
    let _ = out.flush();
}

struct Diag { line: u32, col: u32, end_col: u32, code: String, msg: String }

fn parse_err_pos(msg: &str) -> (usize, usize) {
    // lexer messages look like "line 3 col 12: ..." or "line 3: ..."
    let mut line = 1usize;
    let mut col = 1usize;
    let toks: Vec<&str> = msg.split_whitespace().collect();
    for i in 0..toks.len() {
        if toks[i] == "line" && i + 1 < toks.len() {
            if let Ok(v) = toks[i + 1].trim_end_matches(':').parse::<usize>() { line = v.max(1); }
        }
        if toks[i] == "col" && i + 1 < toks.len() {
            if let Ok(v) = toks[i + 1].trim_end_matches(':').parse::<usize>() { col = v.max(1); }
        }
    }
    (line, col)
}

fn line_len(src: &str, line0: u32) -> u32 {
    src.lines().nth(line0 as usize).map(|l| l.chars().count() as u32).unwrap_or(0)
}

fn err_to_diag(src: &str, e: &AilError, plan: Option<&Plan>) -> Diag {
    let mut line1 = e.line.unwrap_or(0);
    if line1 == 0 {
        if let (Some(n), Some(p)) = (&e.node, plan) {
            if let Some(node) = p.nodes.iter().find(|x| &x.name == n) { line1 = node.line; }
        }
    }
    let line0 = line1.saturating_sub(1) as u32;
    let msg = match &e.node {
        Some(n) => format!("{}: {}", n, e.msg),
        None => e.msg.clone(),
    };
    Diag { line: line0, col: 0, end_col: line_len(src, line0).max(1), code: e.code.to_string(), msg }
}

/// Full analysis of one buffer: syntax + imports/aliases (via a sibling temp file so relative
/// `use` paths resolve) + static_check. Returns the resolved plan when it parses.
fn analyze(src: &str, path: Option<&str>) -> (Vec<Diag>, Option<Plan>) {
    let plan = match crate::parser::parse(src) {
        Ok(p) => p,
        Err(msg) => {
            let (line, col) = parse_err_pos(&msg);
            let line0 = (line - 1) as u32;
            let col0 = (col - 1) as u32;
            return (vec![Diag { line: line0, col: col0, end_col: col0 + 1, code: "E_PARSE".into(), msg }], None);
        }
    };
    let mut diags: Vec<Diag> = Vec::new();
    let resolved: Option<Plan> = match path {
        Some(p) if !p.is_empty() && Path::new(p).parent().is_some() => {
            let dir = Path::new(p).parent().unwrap().to_path_buf();
            let tmp = dir.join(format!(".ail_lsp_{}.ail", std::process::id()));
            if std::fs::write(&tmp, src).is_ok() {
                let res = crate::load_plan(&tmp, &mut Vec::new(), &mut std::collections::HashSet::new());
                let _ = std::fs::remove_file(&tmp);
                match res {
                    Ok(pl) => Some(pl),
                    Err(e) => { diags.push(err_to_diag(src, &e, Some(&plan))); None }
                }
            } else { None }
        }
        _ => None,
    };
    match &resolved {
        Some(pl) => {
            for e in static_check(pl) { diags.push(err_to_diag(src, &e, Some(pl))); }
        }
        None if diags.is_empty() => {
            for e in static_check(&plan) { diags.push(err_to_diag(src, &e, Some(&plan))); }
        }
        None => {}
    }
    (diags, Some(plan))
}

const KEYWORDS: &[&str] = &[
    "node", "use", "as", "type", "when", "let", "in", "fn", "true", "false", "nil",
    "seq", "attempt", "verify", "verify_eq", "validate", "stop", "continue", "gather", "transaction",
];

fn word_at(line: &str, col: u32) -> String {
    let chars: Vec<char> = line.chars().collect();
    let c = (col as usize).min(chars.len());
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut start = c;
    while start > 0 && is_word(chars[start - 1]) { start -= 1; }
    let mut end = c;
    while end < chars.len() && is_word(chars[end]) { end += 1; }
    chars[start..end].iter().collect()
}

fn line_text<'a>(src: &'a str, line0: u32) -> &'a str {
    src.lines().nth(line0 as usize).unwrap_or("")
}

struct LspState {
    docs: HashMap<String, (String, Option<PathBuf>, Option<Plan>)>,
}

impl LspState {
    fn diagnostics_json(&mut self, uri: &str, src: &str, path: Option<PathBuf>) -> String {
        let pstr = path.as_ref().and_then(|p| p.to_str()).map(|s| s.to_string());
        let (diags, plan) = analyze(src, pstr.as_deref());
        self.docs.insert(uri.to_string(), (src.to_string(), path, plan));
        let items: Vec<String> = diags.iter().map(|d| {
            format!("{{\"range\":{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}},\"severity\":1,\"code\":{},\"source\":\"ail\",\"message\":{}}}",
                d.line, d.col, d.line, d.end_col, json_quote(&d.code), json_quote(&d.msg))
        }).collect();
        format!("{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":{},\"diagnostics\":[{}]}}}}", json_quote(uri), items.join(","))
    }
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let p = uri.strip_prefix("file://").unwrap_or(uri);
    let decoded = p.replace("%20", " ");
    Some(PathBuf::from(decoded))
}

fn completion_json(state: &LspState, params: &Value, id_json: &str) -> String {
    let (uri, line, col) = params_info(params);
    let mut items: Vec<String> = Vec::new();
    let mut module_ctx: Option<(String, String)> = None; // (alias, partial)
    let mut partial = String::new();
    if let Some((src, _, _)) = state.docs.get(&uri) {
        let ltxt = line_text(src, line);
        let before: String = ltxt.chars().take(col as usize).collect();
        if let Some(idx) = before.rfind("::") {
            let before_mod = &before[..idx];
            let alias: String = before_mod.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().chars().rev().collect();
            partial = before[idx + 2..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            module_ctx = Some((alias, partial.clone()));
        } else {
            partial = before.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().chars().rev().collect();
        }
    }
    if let Some((alias, part)) = &module_ctx {
        // Complete exported names of `use "std/x" as alias`.
        let mut module_src: Option<(String, String)> = None;
        if let Some((src, _, _)) = state.docs.get(&uri) {
            for l in src.lines() {
                let t = l.trim();
                if let Some(rest) = t.strip_prefix("use ") {
                    if rest.contains(" as ") && rest.contains(alias.as_str()) {
                        if let Some(q1) = rest.find('"') {
                            if let Some(q2) = rest[q1 + 1..].find('"') {
                                let rel = &rest[q1 + 1..q1 + 1 + q2];
                                if let Some(stripped) = rel.strip_prefix("std/") {
                                    if let Some(text) = crate::embedded_std_module(stripped) {
                                        module_src = Some((rel.to_string(), text.to_string()));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some((rel, text)) = module_src {
            if let Ok(p) = crate::parser::parse(&text) {
                let mut seen: BTreeSet<String> = BTreeSet::new();
                for n in p.nodes {
                    let name = n.name.trim_start_matches('_').to_string();
                    if name.starts_with("__") || !seen.insert(name.clone()) { continue; }
                    if name.starts_with(part.as_str()) {
                        items.push(format!("{{\"label\":{},\"kind\":3,\"detail\":{}}}", json_quote(&name), json_quote(&format!("{rel} node"))));
                    }
                }
            }
        }
    } else {
        for kw in KEYWORDS {
            if kw.starts_with(partial.as_str()) {
                items.push(format!("{{\"label\":{},\"kind\":14,\"detail\":\"keyword\"}}", json_quote(kw)));
            }
        }
        for b in BUILTINS {
            if b.starts_with(partial.as_str()) {
                let detail = match builtin_arity(b) {
                    Some((lo, hi)) if lo == hi => format!("builtin, {lo} arg(s)"),
                    Some((lo, hi)) => format!("builtin, {lo}..={hi} args"),
                    None => "builtin".to_string(),
                };
                items.push(format!("{{\"label\":{},\"kind\":3,\"detail\":{},\"documentation\":{}}}", json_quote(b), json_quote(&detail), json_quote(&detail)));
            }
        }
    }
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"isIncomplete\":false,\"items\":[{}]}}}}", id_json, items.join(","))
}

fn params_info(params: &Value) -> (String, u32, u32) {
    let uri = params.as_map_ref().and_then(|m| m.get("textDocument")).and_then(|td| td.as_map_ref()).and_then(|m| m.get("uri")).and_then(|v| v.as_str_ref()).unwrap_or("").to_string();
    let pos = params.as_map_ref().and_then(|m| m.get("position")).and_then(|p| p.as_map_ref());
    let line = pos.and_then(|m| m.get("line")).and_then(|v| v.as_int()).unwrap_or(0).max(0) as u32;
    let col = pos.and_then(|m| m.get("character")).and_then(|v| v.as_int()).unwrap_or(0).max(0) as u32;
    (uri, line, col)
}

fn hover_json(state: &LspState, params: &Value, id_json: &str) -> String {
    let (uri, line, col) = params_info(params);
    let Some((src, _, plan)) = state.docs.get(&uri) else {
        return format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":null}}", id_json);
    };
    let word = word_at(line_text(src, line), col);
    if word.is_empty() {
        return format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":null}}", id_json);
    }
    let mut text: Option<String> = None;
    if let Some((lo, hi)) = builtin_arity(&word) {
        let args = if lo == hi { format!("{lo} arg(s)") } else if hi == usize::MAX { format!("at least {lo} args") } else { format!("{lo}..={hi} args") };
        text = Some(format!("builtin `{word}` — {args}"));
    } else if let Some(pl) = plan {
        if let Some(n) = pl.nodes.iter().find(|n| n.name == word) {
            let contract = match &n.contract { Some(c) => format!(": {}", c.show()), None => String::new() };
            text = Some(format!("node `{word}`{contract} (line {})", n.line));
        }
    }
    if text.is_none() && KEYWORDS.contains(&word.as_str()) {
        text = Some(format!("keyword `{word}`"));
    }
    match text {
        None => format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":null}}", id_json),
        Some(t) => format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"contents\":{{\"kind\":\"markdown\",\"value\":{}}}}}}}", id_json, json_quote(&t)),
    }
}

fn symbols_json(state: &LspState, params: &Value, id_json: &str) -> String {
    let uri = params.as_map_ref().and_then(|m| m.get("textDocument")).and_then(|td| td.as_map_ref()).and_then(|m| m.get("uri")).and_then(|v| v.as_str_ref()).unwrap_or("").to_string();
    let mut out: Vec<String> = Vec::new();
    if let Some((src, _, plan)) = state.docs.get(&uri) {
        if let Some(pl) = plan {
            for n in &pl.nodes {
                let line0 = n.line.saturating_sub(1) as u32;
                let endc = line_len(src, line0).max(1);
                let detail = n.contract.as_ref().map(|c| c.show()).unwrap_or_default();
                out.push(format!("{{\"name\":{},\"kind\":12,\"detail\":{},\"range\":{{\"start\":{{\"line\":{},\"character\":0}},\"end\":{{\"line\":{},\"character\":{}}}}},\"selectionRange\":{{\"start\":{{\"line\":{},\"character\":0}},\"end\":{{\"line\":{},\"character\":{}}}}}}}",
                    json_quote(&n.name), json_quote(&detail), line0, line0, endc, line0, line0, endc));
            }
        }
    }
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":[{}]}}", id_json, out.join(","))
}

pub fn run_lsp() -> i32 {
    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut state = LspState { docs: HashMap::new() };
    loop {
        let Some(msg) = read_message(&mut reader) else { break };
        let Ok(v) = parse_json(&msg) else { continue };
        let Some(m) = v.as_map_ref() else { continue };
        let method = m.get("method").and_then(|x| x.as_str_ref()).unwrap_or("").to_string();
        let id = m.get("id").cloned();
        let id_json = id.as_ref().map(|v| v.display()).unwrap_or_else(|| "null".into());
        let params = m.get("params").cloned().unwrap_or(Value::Nil);
        match method.as_str() {
            "initialize" => {
                let res = format!(
                    "{{\"capabilities\":{{\"textDocumentSync\":1,\"completionProvider\":{{\"triggerCharacters\":[\":\"]}},\"hoverProvider\":true,\"documentSymbolProvider\":true}},\"serverInfo\":{{\"name\":\"ail\",\"version\":{}}}}}",
                    json_quote(crate::VERSION));
                write_message(&mut out, &format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{}}}", id_json, res));
            }
            "initialized" => {}
            "shutdown" => {
                write_message(&mut out, &format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":null}}", id_json));
            }
            "exit" => break,
            "textDocument/didOpen" => {
                let td = params.as_map_ref().and_then(|m| m.get("textDocument")).and_then(|x| x.as_map_ref());
                let uri = td.and_then(|m| m.get("uri")).and_then(|v| v.as_str_ref()).unwrap_or("").to_string();
                let text = td.and_then(|m| m.get("text")).and_then(|v| v.as_str_ref()).unwrap_or("").to_string();
                let path = uri_to_path(&uri);
                let d = state.diagnostics_json(&uri, &text, path);
                write_message(&mut out, &d);
            }
            "textDocument/didChange" => {
                let uri = params.as_map_ref().and_then(|m| m.get("textDocument")).and_then(|x| x.as_map_ref()).and_then(|m| m.get("uri")).and_then(|v| v.as_str_ref()).unwrap_or("").to_string();
                let mut text = String::new();
                if let Some(changes) = params.as_map_ref().and_then(|m| m.get("contentChanges")).and_then(|c| c.as_list_ref()) {
                    if let Some(last) = changes.iter().last() {
                        if let Some(t) = last.as_map_ref().and_then(|m| m.get("text")).and_then(|v| v.as_str_ref()) {
                            text = t.to_string();
                        }
                    }
                }
                let path = state.docs.get(&uri).and_then(|(_, p, _)| p.clone()).or_else(|| uri_to_path(&uri));
                let d = state.diagnostics_json(&uri, &text, path);
                write_message(&mut out, &d);
            }
            "textDocument/didClose" => {
                let uri = params.as_map_ref().and_then(|m| m.get("textDocument")).and_then(|x| x.as_map_ref()).and_then(|m| m.get("uri")).and_then(|v| v.as_str_ref()).unwrap_or("").to_string();
                state.docs.remove(&uri);
                write_message(&mut out, &format!("{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":{},\"diagnostics\":[]}}}}", json_quote(&uri)));
            }
            "textDocument/completion" => write_message(&mut out, &completion_json(&state, &params, &id_json)),
            "textDocument/hover" => write_message(&mut out, &hover_json(&state, &params, &id_json)),
            "textDocument/documentSymbol" => write_message(&mut out, &symbols_json(&state, &params, &id_json)),
            _ => {
                if id.is_some() {
                    write_message(&mut out, &format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":-32601,\"message\":{}}}}}", id_json, json_quote(&format!("ail lsp: unsupported method {method}"))));
                }
            }
        }
    }
    0
}

fn jmap(pairs: Vec<(&str, Value)>) -> Value {
    let mut m: BTreeMap<String, Value> = BTreeMap::new();
    for (k, v) in pairs { m.insert(k.to_string(), v); }
    Value::map(m)
}

fn node_deps_and_source(plan: &Plan, src: &str, idx: usize, node: &Node) -> (Vec<String>, String) {
    let lines: Vec<&str> = src.lines().collect();
    let node_names: BTreeSet<String> = plan.nodes.iter().map(|n| n.name.clone()).collect();
    let mut ids = Vec::new();
    expr_idents(&node.expr, &mut ids);
    let mut deps: Vec<String> = Vec::new();
    for id in ids {
        if node_names.contains(&id) && id != node.name && !deps.contains(&id) { deps.push(id); }
    }
    let start = node.line.saturating_sub(1);
    let mut end = lines.len();
    for other in plan.nodes.iter().skip(idx + 1) {
        if other.line > node.line { end = end.min(other.line - 1); }
    }
    for t in &plan.types { if t.line > node.line { end = end.min(t.line - 1); } }
    let end = end.min(lines.len());
    let snippet = lines.get(start..end).unwrap_or(&[]).join("\n");
    (deps, snippet.trim_end().to_string())
}

fn types_defs(plan: &Plan) -> BTreeMap<String, TypeExpr> {
    plan.types.iter().map(|t| (t.name.clone(), t.ty.clone())).collect()
}

fn doc_actions_json(plan: &Plan, defs: &BTreeMap<String, TypeExpr>) -> Vec<Value> {
    plan.nodes.iter().filter_map(|n| crate::schema::action_schema(n, defs)).collect()
}

// ---------------- `ail doc` — markdown reference from a plan ----------------

fn expr_idents(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Ident(n) => out.push(n.clone()),
        Expr::List(xs) => { for x in xs { expr_idents(x, out); } }
        Expr::Map(entries) => { for (_, x) in entries { expr_idents(x, out); } }
        Expr::Call(c, args) => { expr_idents(c, out); for a in args { expr_idents(a, out); } }
        Expr::Index(a, b) => { expr_idents(a, out); expr_idents(b, out); }
        Expr::Unary(_, a) => expr_idents(a, out),
        Expr::Binary(_, a, b) => { expr_idents(a, out); expr_idents(b, out); }
        Expr::Lambda { params, body, .. } => {
            let mut inner = Vec::new();
            expr_idents(body, &mut inner);
            for n in inner { if !params.contains(&n) { out.push(n); } }
        }
        Expr::When { subject, arms } => {
            expr_idents(subject, out);
            for arm in arms {
                let mut inner = Vec::new();
                expr_idents(&arm.body, &mut inner);
                let mut bound: Vec<String> = Vec::new();
                crate::lsp::pattern_binds(&arm.pattern, &mut bound);
                if let Some(g) = &arm.guard { let mut gi = Vec::new(); expr_idents(g, &mut gi); for n in gi { if !bound.contains(&n) { inner.push(n); } } }
                for n in inner { if !bound.contains(&n) { out.push(n); } }
            }
        }
        Expr::Let(name, val, body) => {
            expr_idents(val, out);
            let mut inner = Vec::new();
            expr_idents(body, &mut inner);
            for n in inner { if &n != name { out.push(n); } }
        }
        _ => {}
    }
}

fn pattern_binds(p: &crate::ast::Pattern, out: &mut Vec<String>) {
    use crate::ast::Pattern as P;
    match p {
        P::Bind(n, _) => out.push(n.clone()),
        P::List(xs) => { for x in xs { pattern_binds(x, out); } }
        P::Map(entries) => { for (_, x) in entries { pattern_binds(x, out); } }
        _ => {}
    }
}

pub fn run_doc(args: &[String]) -> i32 {
    let mut file: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut json_mode = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json_mode = true,
            "-o" | "--output" => { i += 1; if i >= args.len() { eprintln!("ail doc: -o needs a path"); return 2; } out_path = Some(args[i].clone()); }
            a if !a.starts_with('-') => { if file.is_none() { file = Some(a.to_string()); } }
            other => { eprintln!("ail doc: unknown option {other}"); return 2; }
        }
        i += 1;
    }
    let Some(file) = file else { eprintln!("usage: ail doc <file.ail> [--json] [-o out]"); return 2; };
    let src = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) => { eprintln!("ail doc: cannot read {file}: {e}"); return 1; }
    };
    let plan = match crate::parser::parse(&src) {
        Ok(p) => p,
        Err(msg) => { eprintln!("ail doc: {file}: {msg}"); return 1; }
    };
    if json_mode {
        let defs = types_defs(&plan);
        let mut types_json = Vec::new();
        for t in &plan.types {
            types_json.push(jmap(vec![
                ("name", Value::str(t.name.clone())),
                ("line", Value::Int(t.line as i64)),
                ("ail", Value::str(format!("type {} = {}", t.name, t.ty.show()))),
                ("schema", crate::schema::json_schema(&t.ty, &defs)),
            ]));
        }
        let mut nodes_json = Vec::new();
        for (idx, n) in plan.nodes.iter().enumerate() {
            let (deps, source) = node_deps_and_source(&plan, &src, idx, n);
            let contract = match &n.contract { Some(c) => Value::str(c.show()), None => Value::Nil };
            let contract_schema = match &n.contract {
                Some(c) => crate::schema::json_schema(c, &defs),
                None => Value::Nil,
            };
            let deps_val = Value::list(deps.iter().map(|d| Value::str(d.clone())).collect());
            nodes_json.push(jmap(vec![
                ("name", Value::str(n.name.clone())),
                ("line", Value::Int(n.line as i64)),
                ("contract", contract),
                ("schema", contract_schema),
                ("deps", deps_val),
                ("source", Value::str(source)),
                ("action", Value::Bool(matches!(n.contract, Some(TypeExpr::Fn(..))))),
            ]));
        }
        let root = jmap(vec![
            ("format", Value::str("ail.doc.v1")),
            ("file", Value::str(file.clone())),
            ("types", Value::list(types_json)),
            ("nodes", Value::list(nodes_json)),
            ("actions", Value::list(doc_actions_json(&plan, &defs))),
            ("$defs", crate::schema::defs_schema(&plan)),
        ]);
        let text = match root.to_json() {
            Ok(t) => t,
            Err(e) => { eprintln!("ail doc: json encode failed: {e}"); return 1; }
        };
        return match out_path {
            Some(p) => match std::fs::write(&p, &text) {
                Ok(()) => { println!("wrote {p} ({} bytes)", text.len()); 0 }
                Err(e) => { eprintln!("ail doc: cannot write {p}: {e}"); 1 }
            },
            None => { println!("{text}"); 0 }
        };
    }
    let lines: Vec<&str> = src.lines().collect();
    let node_names: BTreeSet<String> = plan.nodes.iter().map(|n| n.name.clone()).collect();
    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", Path::new(&file).file_name().and_then(|s| s.to_str()).unwrap_or(&file)));
    if !plan.uses.is_empty() {
        md.push_str("## Imports\n\n");
        for (rel, _, alias) in &plan.uses {
            match alias {
                Some(a) => md.push_str(&format!("- `use \"{rel}\" as {a}`\n")),
                None => md.push_str(&format!("- `use \"{rel}\"`\n")),
            }
        }
        md.push('\n');
    }
    if !plan.types.is_empty() {
        md.push_str("## Types\n\n");
        for t in &plan.types {
            md.push_str(&format!("### `{}` (line {})\n\n```ail\ntype {} = {}\n```\n\n", t.name, t.line, t.name, t.ty.show()));
        }
    }
    md.push_str("## Nodes\n\n");
    for (idx, n) in plan.nodes.iter().enumerate() {
        let contract = match &n.contract { Some(c) => format!(": {}", c.show()), None => String::new() };
        md.push_str(&format!("### `{}`{}\n\n", n.name, contract));
        md.push_str(&format!("- line: {}\n", n.line));
        let mut ids = Vec::new();
        expr_idents(&n.expr, &mut ids);
        let mut deps: Vec<String> = Vec::new();
        for id in ids {
            if node_names.contains(&id) && id != n.name && !deps.contains(&id) { deps.push(id); }
        }
        if deps.is_empty() { md.push_str("- deps: none\n"); }
        else { md.push_str(&format!("- deps: {}\n", deps.iter().map(|d| format!("`{d}`")).collect::<Vec<_>>().join(", "))); }
        let (_, snippet) = node_deps_and_source(&plan, &src, idx, n);
        if !snippet.trim().is_empty() {
            md.push_str(&format!("\n```ail\n{}\n```\n", snippet.trim_end()));
        }
        md.push('\n');
    }
    match out_path {
        Some(p) => {
            if let Err(e) = std::fs::write(&p, &md) { eprintln!("ail doc: cannot write {p}: {e}"); return 1; }
            println!("wrote {p} ({} bytes)", md.len());
        }
        None => print!("{md}"),
    }
    0
}

/// `ail manifest <file.ail> [-o out.json]` — machine-readable action manifest.
pub fn run_manifest(args: &[String]) -> i32 {
    let mut file: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => { i += 1; if i >= args.len() { eprintln!("ail manifest: -o needs a path"); return 2; } out_path = Some(args[i].clone()); }
            a if !a.starts_with('-') => { if file.is_none() { file = Some(a.to_string()); } }
            other => { eprintln!("ail manifest: unknown option {other}"); return 2; }
        }
        i += 1;
    }
    let Some(file) = file else { eprintln!("usage: ail manifest <file.ail> [-o out.json]"); return 2; };
    let src = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) => { eprintln!("ail manifest: cannot read {file}: {e}"); return 1; }
    };
    let plan = match crate::parser::parse(&src) {
        Ok(p) => p,
        Err(msg) => { eprintln!("ail manifest: {file}: {msg}"); return 1; }
    };
    let defs = types_defs(&plan);
    let stem = Path::new(&file).file_stem().and_then(|s| s.to_str()).unwrap_or("app").to_string();
    let root = jmap(vec![
        ("format", Value::str("ail.manifest.v1")),
        ("name", Value::str(stem)),
        ("file", Value::str(file.clone())),
        ("actions", Value::list(doc_actions_json(&plan, &defs))),
        ("$defs", crate::schema::defs_schema(&plan)),
    ]);
    let text = match root.to_json() {
        Ok(t) => t,
        Err(e) => { eprintln!("ail manifest: json encode failed: {e}"); return 1; }
    };
    match out_path {
        Some(p) => match std::fs::write(&p, &text) {
            Ok(()) => { println!("wrote {p} ({} bytes)", text.len()); 0 }
            Err(e) => { eprintln!("ail manifest: cannot write {p}: {e}"); 1 }
        },
        None => { println!("{text}"); 0 }
    }
}
