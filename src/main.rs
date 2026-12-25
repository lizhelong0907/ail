mod ast;
mod codegen;
mod eval;
mod lexer;
mod parser;
mod stdlib;
mod value;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

use eval::{run_plan, static_check, AilError, RunOptions};
use value::{parse_json, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> ! {
    eprintln!("usage: ail2 <command> [args]");
    eprintln!("  ail2 run <file.ail2> [--holes holes.json] [--resolve-cmd CMD] [--trace trace.jsonl] [--show] [-- script-args...]");
    eprintln!("  ail2 check <file.ail2>");
    eprintln!("  ail2 build <file.ail2> -o <out> [--holes holes.json]   (AOT: generate Rust and compile with rustc)");
    eprintln!("  ail2 --version");
    exit(2);
}

fn resolve_import(from: &Path, rel: &str) -> PathBuf {
    let base = from.parent().unwrap_or_else(|| Path::new("."));
    let try_path = |p: PathBuf| -> Option<PathBuf> {
        if p.is_file() { return Some(p); }
        if p.extension().is_none() {
            let q = p.with_extension("ail2");
            if q.is_file() { return Some(q); }
        }
        None
    };
    if let Some(p) = try_path(base.join(rel)) { return p; }
    if let Ok(dirs) = std::env::var("AIL2_PATH") {
        for d in std::env::split_paths(&dirs) {
            if !d.as_os_str().is_empty() {
                if let Some(p) = try_path(d.join(rel)) { return p; }
            }
        }
    }
    base.join(rel)
}

fn load_plan(path: &Path, stack: &mut Vec<PathBuf>, visited: &mut std::collections::HashSet<PathBuf>) -> Result<ast::Plan, AilError> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if stack.contains(&canon) {
        return Err(AilError::new("E_IMPORT", format!("use cycle at {}", path.display())));
    }
    if visited.contains(&canon) {
        return Ok(ast::Plan { uses: Vec::new(), nodes: Vec::new() });
    }
    let src = std::fs::read_to_string(path)
        .map_err(|e| AilError::new("E_IO", format!("cannot read {}: {e}", path.display())))?;
    let plan = parser::parse(&src)
        .map_err(|msg| AilError::new("E_PARSE", format!("{}: {msg}", path.display())))?;
    stack.push(canon.clone());
    let mut nodes = Vec::new();
    for (rel, line) in &plan.uses {
        let target = resolve_import(path, rel);
        let sub = load_plan(&target, stack, visited).map_err(|e| e.with_line(*line))?;
        nodes.extend(sub.nodes);
    }
    stack.pop();
    nodes.extend(plan.nodes);
    visited.insert(canon);
    Ok(ast::Plan { uses: Vec::new(), nodes })
}

fn fail(err: &AilError) -> ! {
    eprintln!("{}", err.to_json());
    exit(err.exit_code());
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 { usage(); }
    match args[1].as_str() {
        "--version" | "-V" => { println!("ail2 {VERSION}"); exit(0); }
        "check" => {
            if args.len() != 3 { usage(); }
            let plan = match load_plan(Path::new(&args[2]), &mut Vec::new(), &mut std::collections::HashSet::new()) {
                Ok(p) => p,
                Err(e) => fail(&e),
            };
            let errors = static_check(&plan);
            if errors.is_empty() {
                println!("{{\"ok\":true,\"diagnostics\":[]}}");
                exit(0);
            } else {
                let items: Vec<String> = errors.iter().map(|e| e.to_json()).collect();
                println!("{{\"ok\":false,\"diagnostics\":[{}]}}", items.join(","));
                exit(15);
            }
        }
        "build" => {
            if args.len() < 4 { usage(); }
            let file = args[2].clone();
            let mut out_path: Option<String> = None;
            let mut holes_path: Option<String> = None;
            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "-o" => { i += 1; if i >= args.len() { usage(); } out_path = Some(args[i].clone()); }
                    "--holes" => { i += 1; if i >= args.len() { usage(); } holes_path = Some(args[i].clone()); }
                    other => { eprintln!("unknown option: {other}"); usage(); }
                }
                i += 1;
            }
            let out_path = match out_path { Some(p) => p, None => usage() };
            let plan = match load_plan(Path::new(&file), &mut Vec::new(), &mut std::collections::HashSet::new()) {
                Ok(p) => p,
                Err(e) => fail(&e),
            };
            let errors = static_check(&plan);
            if let Some(e) = errors.into_iter().next() { fail(&e); }
            let mut holes: HashMap<String, Value> = HashMap::new();
            if let Some(hp) = &holes_path {
                let raw = match std::fs::read_to_string(hp) {
                    Ok(s) => s, Err(e) => fail(&AilError::new("E_IO", format!("cannot read holes {hp}: {e}"))),
                };
                match parse_json(&raw) {
                    Ok(v) => {
                        if let Some(m) = v.as_map_ref() { for (k, v) in m.iter() { holes.insert(k.as_str().to_string(), v.clone()); } }
                        else { fail(&AilError::new("E_HOLE", "holes file must be a JSON object")); }
                    }
                    Err(e) => fail(&AilError::new("E_HOLE", format!("holes json: {e}"))),
                }
            }
            let src = match codegen::generate(&plan, &holes) {
                Ok(s) => s,
                Err(e) => fail(&e),
            };
            let mut tmp = std::env::temp_dir();
            tmp.push(format!("ail2_aot_{}_{}.rs", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
            if let Err(e) = std::fs::write(&tmp, &src) { fail(&AilError::new("E_AOT", format!("cannot write temp source: {e}"))); }
            let rustc = std::env::var("AIL2_RUSTC").unwrap_or_else(|_| "rustc".to_string());
            let output = match Command::new(&rustc)
                .arg("-O").arg("--edition").arg("2021").arg(&tmp).arg("-o").arg(&out_path)
                .output()
            {
                Ok(o) => o,
                Err(e) => fail(&AilError::new("E_AOT", format!("cannot run {rustc}: {e}"))),
            };
            let _ = std::fs::remove_file(&tmp);
            if !output.status.success() {
                fail(&AilError::new("E_AOT", format!("rustc failed: {}", String::from_utf8_lossy(&output.stderr).chars().take(2000).collect::<String>())));
            }
            exit(0);
        }
        "run" => {
            if args.len() < 3 { usage(); }
            let file = &args[2];
            let mut holes_path: Option<String> = None;
            let mut trace_path: Option<String> = None;
            let mut resolve_cmd: Option<String> = None;
            let mut show = false;
            let mut i = 3;
            let mut script_args: Vec<String> = Vec::new();
            while i < args.len() {
                match args[i].as_str() {
                    "--holes" => { i += 1; if i >= args.len() { usage(); } holes_path = Some(args[i].clone()); }
                    "--trace" => { i += 1; if i >= args.len() { usage(); } trace_path = Some(args[i].clone()); }
                    "--resolve-cmd" => { i += 1; if i >= args.len() { usage(); } resolve_cmd = Some(args[i].clone()); }
                    "--show" => show = true,
                    "--" => { script_args = args[i + 1..].to_vec(); break; }
                    other if other.starts_with('-') => { eprintln!("unknown option: {other}"); usage(); }
                    _ => { script_args = args[i..].to_vec(); break; }
                }
                i += 1;
            }
            stdlib::set_script_args(script_args);
            let plan = match load_plan(Path::new(file), &mut Vec::new(), &mut std::collections::HashSet::new()) {
                Ok(p) => p,
                Err(e) => fail(&e),
            };
            let errors = static_check(&plan);
            if let Some(e) = errors.into_iter().next() { fail(&e); }
            let mut holes: HashMap<String, Value> = HashMap::new();
            let mut hole_meta: HashMap<String, (f64, String)> = HashMap::new();
            if let Some(hp) = &holes_path {
                let raw = match std::fs::read_to_string(hp) {
                    Ok(s) => s,
                    Err(_) if resolve_cmd.is_some() => String::from("{}"),
                    Err(e) => fail(&AilError::new("E_IO", format!("cannot read holes {hp}: {e}"))),
                };
                match parse_json(&raw) {
                    Ok(v) => {
                        if let Some(m) = v.as_map_ref() { for (k, v) in m.iter() { holes.insert(k.as_str().to_string(), v.clone()); } }
                        else { fail(&AilError::new("E_HOLE", "holes file must be a JSON object")); }
                    }
                    Err(e) => fail(&AilError::new("E_HOLE", format!("holes json: {e}"))),
                }
            }
            if let Some(cmd) = &resolve_cmd {
                let mut updated = false;
                for node in &plan.nodes {
                    if holes.contains_key(&node.name) { continue; }
                    if let Some((ct, hint, must)) = eval::first_hole_info(&node.expr) {
                        let contract_s = ct.show();
                        let hint_s = hint.unwrap_or("");
                        let payload = format!("{{\"node\":{},\"contract\":{},\"hint\":{}}}", value::json_quote(&node.name), value::json_quote(&contract_s), value::json_quote(hint_s));
                        let mut child = match eval::shell_command(cmd)
                            .env("AIL2_NODE", &node.name).env("AIL2_CONTRACT", &contract_s).env("AIL2_HINT", hint_s)
                            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
                        {
                            Ok(c) => c,
                            Err(e) => fail(&AilError::new("E_HOLE", format!("cannot start resolver `{cmd}`: {e}"))),
                        };
                        if let Some(mut stdin) = child.stdin.take() { let _ = stdin.write_all(payload.as_bytes()); }
                        let out = match child.wait_with_output() {
                            Ok(o) => o,
                            Err(e) => fail(&AilError::new("E_HOLE", format!("resolver failed: {e}"))),
                        };
                        if !out.status.success() {
                            fail(&AilError::new("E_HOLE", format!("resolver exited {}: {}", out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).trim())));
                        }
                        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        let parsed = match parse_json(&text) {
                            Ok(v) => v,
                            Err(e) => fail(&AilError::new("E_HOLE", format!("resolver output is not JSON: {e} ({text})"))),
                        };
                        // Resolver may answer {"value": ..., "confidence": 0..1, "source": "..."}
                        let (v, conf, src) = if let Some(m) = parsed.as_map_ref() {
                            if m.contains_key("value") {
                                let v = m.get("value").cloned().unwrap_or(Value::Nil);
                                let conf = match m.get("confidence") {
                                    Some(x) => if let Some(c) = x.as_num() { Some(c) } else if let Some(i) = x.as_int() { Some(i as f64) } else { fail(&AilError::new("E_HOLE", "resolver confidence must be a number 0..1")) },
                                    None => None,
                                };
                                if let Some(c) = conf { if !(0.0..=1.0).contains(&c) { fail(&AilError::new("E_HOLE", format!("resolver confidence {c} out of range 0..1"))); } }
                                let src = m.get("source").and_then(|x| x.as_str_ref()).unwrap_or("").to_string();
                                (v, conf, src)
                            } else { (parsed.clone(), None, String::new()) }
                        } else { (parsed.clone(), None, String::new()) };
                        if !ct.matches(&v) {
                            fail(&AilError::new("E_CONTRACT", format!("resolved hole for `{}` violates {} (got {})", node.name, contract_s, v.display())).with_node(&node.name).with_line(node.line));
                        }
                        if let Some(m) = must {
                            let g = std::sync::Arc::new(std::collections::BTreeMap::new());
                            let locals = [(node.name.as_str(), v.clone())];
                            match eval::eval_expr(m, &g, &locals, &node.name, &std::collections::HashMap::new()) {
                                Ok(x) if x.truthy() => {}
                                Ok(_) => fail(&eval::hole_must_error(&node.name, Some(hint_s)).with_line(node.line)),
                                Err(e) => fail(&e.with_line(node.line)),
                            }
                        }
                        if let Some(c) = conf { hole_meta.insert(node.name.clone(), (c, src)); }
                        holes.insert(node.name.clone(), v);
                        updated = true;
                    }
                }
                if updated {
                    if let Some(hp) = &holes_path {
                        let mut m = std::collections::BTreeMap::new();
                        for (k, v) in &holes { m.insert(k.clone(), v.clone()); }
                        if let Ok(text) = Value::map(m).to_json() { let _ = std::fs::write(hp, text); }
                    }
                }
            }
            let started = std::time::Instant::now();
            match run_plan(&plan, &RunOptions { holes, hole_meta }) {
                Ok(res) => {
                    if let Some(tp) = &trace_path {
                        if let Ok(mut f) = std::fs::File::create(tp) {
                            for t in &res.trace {
                                let deps: Vec<String> = t.deps.iter().map(|d| value::json_quote(d)).collect();
                                let contract = match t.contract_ok { Some(true) => "true", Some(false) => "false", None => "null" };
                                let extra = match (&t.confidence, &t.source) {
                                    (Some(c), src) => {
                                        let s = src.clone().unwrap_or_default();
                                        format!(",\"confidence\":{c},\"source\":{}", value::json_quote(&s))
                                    }
                                    _ => String::new(),
                                };
                                let _ = writeln!(f, "{{\"node\":{},\"deps\":[{}],\"ms\":{},\"contract\":{}{}}}",
                                    value::json_quote(&t.node), deps.join(","), t.ms, contract, extra);
                            }
                        }
                    }
                    if show {
                        let mut m = std::collections::BTreeMap::new();
                        for (k, v) in &res.values { m.insert(k.clone(), v.clone()); }
                        println!("{}", Value::map(m).to_json().unwrap_or_else(|_| "{}".into()));
                    }
                    let _ = started.elapsed();
                    exit(0);
                }
                Err(e) => fail(&e),
            }
        }
        _ => usage(),
    }
}
