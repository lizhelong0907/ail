mod ast;
mod eval;
mod lexer;
mod parser;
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
    eprintln!("  ail2 run <file.ail2> [--holes holes.json] [--resolve-cmd CMD] [--trace trace.jsonl] [--show]");
    eprintln!("  ail2 check <file.ail2>");
    eprintln!("  ail2 --version");
    exit(2);
}

fn load_plan(path: &Path, stack: &mut Vec<PathBuf>) -> Result<ast::Plan, AilError> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if stack.contains(&canon) {
        return Err(AilError::new("E_IMPORT", format!("use cycle at {}", path.display())));
    }
    let src = std::fs::read_to_string(path)
        .map_err(|e| AilError::new("E_IO", format!("cannot read {}: {e}", path.display())))?;
    let plan = parser::parse(&src)
        .map_err(|msg| AilError::new("E_PARSE", format!("{}: {msg}", path.display())))?;
    stack.push(canon);
    let mut nodes = Vec::new();
    for (rel, line) in &plan.uses {
        let target = path.parent().unwrap_or_else(|| Path::new(".")).join(rel);
        let sub = load_plan(&target, stack).map_err(|e| e.with_line(*line))?;
        nodes.extend(sub.nodes);
    }
    stack.pop();
    nodes.extend(plan.nodes);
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
            let plan = match load_plan(Path::new(&args[2]), &mut Vec::new()) {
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
        "run" => {
            if args.len() < 3 { usage(); }
            let file = &args[2];
            let mut holes_path: Option<String> = None;
            let mut trace_path: Option<String> = None;
            let mut resolve_cmd: Option<String> = None;
            let mut show = false;
            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "--holes" => { i += 1; if i >= args.len() { usage(); } holes_path = Some(args[i].clone()); }
                    "--trace" => { i += 1; if i >= args.len() { usage(); } trace_path = Some(args[i].clone()); }
                    "--resolve-cmd" => { i += 1; if i >= args.len() { usage(); } resolve_cmd = Some(args[i].clone()); }
                    "--show" => show = true,
                    other => { eprintln!("unknown option: {other}"); usage(); }
                }
                i += 1;
            }
            let plan = match load_plan(Path::new(file), &mut Vec::new()) {
                Ok(p) => p,
                Err(e) => fail(&e),
            };
            let errors = static_check(&plan);
            if let Some(e) = errors.into_iter().next() { fail(&e); }
            let mut holes: HashMap<String, Value> = HashMap::new();
            if let Some(hp) = &holes_path {
                let raw = match std::fs::read_to_string(hp) {
                    Ok(s) => s,
                    Err(_) if resolve_cmd.is_some() => String::from("{}"),
                    Err(e) => fail(&AilError::new("E_IO", format!("cannot read holes {hp}: {e}"))),
                };
                match parse_json(&raw) {
                    Ok(Value::Map(m)) => { for (k, v) in m { holes.insert(k, v); } }
                    Ok(_) => fail(&AilError::new("E_HOLE", "holes file must be a JSON object")),
                    Err(e) => fail(&AilError::new("E_HOLE", format!("holes json: {e}"))),
                }
            }
            if let Some(cmd) = &resolve_cmd {
                let mut updated = false;
                for node in &plan.nodes {
                    if holes.contains_key(&node.name) { continue; }
                    if let Some(ct) = eval::first_hole_contract(&node.expr) {
                        let contract_s = ct.show();
                        let payload = format!("{{\"node\":{},\"contract\":{}}}", value::json_quote(&node.name), value::json_quote(&contract_s));
                        let mut child = match Command::new("/bin/sh").arg("-c").arg(cmd)
                            .env("AIL2_NODE", &node.name).env("AIL2_CONTRACT", &contract_s)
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
                        let v = match parse_json(&text) {
                            Ok(v) => v,
                            Err(e) => fail(&AilError::new("E_HOLE", format!("resolver output is not JSON: {e} ({text})"))),
                        };
                        if !ct.matches(&v) {
                            fail(&AilError::new("E_CONTRACT", format!("resolved hole for `{}` violates {} (got {})", node.name, contract_s, v.display())).with_node(&node.name));
                        }
                        holes.insert(node.name.clone(), v);
                        updated = true;
                    }
                }
                if updated {
                    if let Some(hp) = &holes_path {
                        let mut m = std::collections::BTreeMap::new();
                        for (k, v) in &holes { m.insert(k.clone(), v.clone()); }
                        if let Ok(text) = Value::Map(m).to_json() { let _ = std::fs::write(hp, text); }
                    }
                }
            }
            let started = std::time::Instant::now();
            match run_plan(&plan, &RunOptions { holes }) {
                Ok(res) => {
                    if let Some(tp) = &trace_path {
                        if let Ok(mut f) = std::fs::File::create(tp) {
                            for t in &res.trace {
                                let deps: Vec<String> = t.deps.iter().map(|d| value::json_quote(d)).collect();
                                let contract = match t.contract_ok { Some(true) => "true", Some(false) => "false", None => "null" };
                                let _ = writeln!(f, "{{\"node\":{},\"deps\":[{}],\"ms\":{},\"contract\":{}}}",
                                    value::json_quote(&t.node), deps.join(","), t.ms, contract);
                            }
                        }
                    }
                    if show {
                        let mut m = std::collections::BTreeMap::new();
                        for (k, v) in &res.values { m.insert(k.clone(), v.clone()); }
                        println!("{}", Value::Map(m).to_json().unwrap_or_else(|_| "{}".into()));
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
