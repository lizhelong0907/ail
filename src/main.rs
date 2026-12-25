mod ast;
mod eval;
mod lexer;
mod parser;
mod value;

use std::collections::HashMap;
use std::io::Write;
use std::process::exit;

use eval::{run_plan, static_check, AilError, RunOptions};
use value::{parse_json, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> ! {
    eprintln!("usage: ail2 <command> [args]");
    eprintln!("  ail2 run <file.ail2> [--holes holes.json] [--trace trace.jsonl] [--show]");
    eprintln!("  ail2 check <file.ail2>");
    eprintln!("  ail2 --version");
    exit(2);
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
            let src = match std::fs::read_to_string(&args[2]) {
                Ok(s) => s,
                Err(e) => fail(&AilError::new("E_IO", format!("cannot read {}: {e}", args[2]))),
            };
            let plan = match parser::parse(&src) {
                Ok(p) => p,
                Err(msg) => fail(&AilError::new("E_PARSE", msg)),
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
            let mut show = false;
            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "--holes" => { i += 1; if i >= args.len() { usage(); } holes_path = Some(args[i].clone()); }
                    "--trace" => { i += 1; if i >= args.len() { usage(); } trace_path = Some(args[i].clone()); }
                    "--show" => show = true,
                    other => { eprintln!("unknown option: {other}"); usage(); }
                }
                i += 1;
            }
            let src = match std::fs::read_to_string(file) {
                Ok(s) => s,
                Err(e) => fail(&AilError::new("E_IO", format!("cannot read {file}: {e}"))),
            };
            let plan = match parser::parse(&src) {
                Ok(p) => p,
                Err(msg) => fail(&AilError::new("E_PARSE", msg)),
            };
            let errors = static_check(&plan);
            if let Some(e) = errors.into_iter().next() { fail(&e); }
            let mut holes: HashMap<String, Value> = HashMap::new();
            if let Some(hp) = &holes_path {
                let raw = match std::fs::read_to_string(hp) {
                    Ok(s) => s,
                    Err(e) => fail(&AilError::new("E_IO", format!("cannot read holes {hp}: {e}"))),
                };
                match parse_json(&raw) {
                    Ok(Value::Map(m)) => { for (k, v) in m { holes.insert(k, v); } }
                    Ok(_) => fail(&AilError::new("E_HOLE", "holes file must be a JSON object")),
                    Err(e) => fail(&AilError::new("E_HOLE", format!("holes json: {e}"))),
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
