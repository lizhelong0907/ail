mod aesni;
mod sha256ni;
mod chacha;
mod ast;
mod codegen;
mod errors;
mod eval;
mod sandbox_os;
mod lexer;
mod lsp;
mod mcp;
mod parser;
mod schema;
mod stdlib;
mod value;

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

use eval::{run_plan, static_check, AilError, DebugOpts, RunOptions};
use value::{parse_json, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const COMMAND_USAGE: &[(&str, &str)] = &[
    ("run", "ail run <file.ail> [--holes holes.json] [--resolve-cmd CMD] [--sandbox POLICY] [--trace trace.jsonl] [--show] [--debug [--step] [--break a,b] [--no-break-on-error]] [-- script-args...]"),
    ("check", "ail check <file-or-dir>..."),
    ("build", "ail build <file.ail> -o <out> [--holes holes.json] [--sandbox POLICY] [--opt-level 0..3|--fast] [--target TRIPLE] [--windows-subsystem|--gui] [--icon FILE.ico] [--emit-rs FILE]   (AOT: generate Rust and compile with rustc)"),
    ("test", "ail test <file-or-dir>... [--sandbox POLICY]   run plans, print JSON summary"),
    ("fmt", "ail fmt [--write|-w] [--check] <file-or-dir>..."),
    ("repl", "ail repl                             interactive/pipe expression + assignment REPL"),
    ("profile", "ail profile <trace.jsonl> [-n N] [--json]   summarize node timings from --trace / AIL_TRACE"),
    ("add", "ail add <alias> <file-or-dir|url|name[@version]> [--sha256 HEX] [--registry URL]"),
    ("service", "ail service <plan.ail|binary> [--name N] [--user|--system] [--dir DIR] [--workdir DIR] [--env K=V]... [--restart MODE] [--print] [--reload] [--now]\n                                        vendor a local/remote module under ./vendor and record in ail.json"),
    ("pack", "ail pack [out.zip] [dir]             package ail.json + *.ail files as a zip (for a registry)"),
    ("lsp", "ail lsp                              Language Server (stdio JSON-RPC: diagnostics/completion/hover/symbols)"),
    ("doc", "ail doc <file.ail> [--json] [-o out] generate a reference (markdown, or JSON with schemas/actions)"),
    ("manifest", "ail manifest <file.ail> [-o out.json] emit machine-readable action manifest (JSON Schema per fn contract)"),
    ("mcp", "ail mcp <file.ail>                  run a stdio MCP (JSON-RPC 2.0) server exposing fn-contract nodes as tools"),
    ("errors", "ail errors [--json] [CODE...]        print the error-code registry (code, exit code, category, summary)"),
];

fn print_usage() {
    eprintln!("usage: ail <command> [args]");
    for (_, line) in COMMAND_USAGE {
        eprintln!("  {line}");
    }
    eprintln!("  sandbox POLICY: JSON inline (e.g. '{{\"read\":[\"/tmp/app\"],\"net\":[\"api.example.com:443\"]}}'), @file, file path, or `strict` (deny all); AIL_SANDBOX env is also honored");
    eprintln!("  ail --version");
}

fn usage() -> ! {
    print_usage();
    exit(2);
}

/// True when `--help`/`-h` appears as a standalone option before `--`.
/// Value-taking options are skipped so e.g. `-o --help` is not treated as help.
fn subcommand_help_requested(args: &[String]) -> bool {
    const VALUE_OPTS: &[&str] = &[
        "-o", "--output", "--holes", "--resolve-cmd", "--sandbox", "--trace",
        "-n", "--top", "--opt-level", "--target", "--icon", "--emit-rs",
        "--sha256", "--registry", "--name", "--dir", "--workdir", "--env", "--restart",
    ];
    let mut i = 2;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" { break; }
        if a == "--help" || a == "-h" { return true; }
        if VALUE_OPTS.contains(&a) { i += 2; } else { i += 1; }
    }
    false
}


fn try_module_path(p: PathBuf) -> Option<PathBuf> {
    if p.is_file() { return Some(p); }
    if p.is_dir() {
        for f in ["main.ail", "mod.ail", "lib.ail"] {
            let q = p.join(f);
            if q.is_file() { return Some(q); }
        }
    }
    if p.extension().is_none() {
        let q = p.with_extension("ail");
        if q.is_file() { return Some(q); }
    }
    None
}

fn manifest_dep(from: &Path, rel: &str) -> Option<PathBuf> {
    let mut dir = from.parent()?.to_path_buf();
    loop {
        let mf = dir.join("ail.json");
        if mf.is_file() {
            let text = std::fs::read_to_string(&mf).ok()?;
            let v = parse_json(&text).ok()?;
            let deps = v.as_map_ref()?.get("deps")?.as_map_ref()?;
            let key = rel.strip_suffix(".ail").unwrap_or(rel);
            for k in [rel, key] {
                if let Some(p) = deps.get(k).and_then(|x| x.as_str_ref()) {
                    return Some(dir.join(p));
                }
            }
            return None;
        }
        if !dir.pop() { return None; }
    }
}

fn resolve_import(from: &Path, rel: &str) -> PathBuf {
    let base = from.parent().unwrap_or_else(|| Path::new("."));
    if let Some(p) = try_module_path(base.join(rel)) { return p; }
    if let Some(p) = manifest_dep(from, rel).and_then(try_module_path) { return p; }
    if let Ok(dirs) = std::env::var("AIL_PATH") {
        for d in std::env::split_paths(&dirs) {
            if !d.as_os_str().is_empty() {
                if let Some(p) = try_module_path(d.join(rel)) { return p; }
            }
        }
    }
    if let Some(name) = std_module_name(rel) {
        return PathBuf::from(format!("<std:{name}>"));
    }
    base.join(rel)
}

/// Self-hosted stdlib modules (`use "std/json"`) are embedded into the binary (AI CORE M6).
const STD_JSON: &str = include_str!("../std/json.ail");
const STD_CSV: &str = include_str!("../std/csv.ail");
const STD_INI: &str = include_str!("../std/ini.ail");
const STD_DATE: &str = include_str!("../std/date.ail");
const STD_REGEX: &str = include_str!("../std/regex.ail");
const STD_REDIS: &str = include_str!("../std/redis.ail");
const STD_SMTP: &str = include_str!("../std/smtp.ail");
const STD_MQTT: &str = include_str!("../std/mqtt.ail");
const STD_POSTGRES: &str = include_str!("../std/postgres.ail");
const STD_MYSQL: &str = include_str!("../std/mysql.ail");
const STD_MONGO: &str = include_str!("../std/mongo.ail");
const STD_ASYNC: &str = include_str!("../std/async.ail");
const STD_POP3: &str = include_str!("../std/pop3.ail");
const STD_FTP: &str = include_str!("../std/ftp.ail");
const STD_IMAP: &str = include_str!("../std/imap.ail");
const STD_PROTOBUF: &str = include_str!("../std/protobuf.ail");
const STD_GRPC: &str = include_str!("../std/grpc.ail");
const STD_SSH: &str = include_str!("../std/ssh.ail");
const STD_TCP_SERVER: &str = include_str!("../std/tcp_server.ail");
const STD_AMQP: &str = include_str!("../std/amqp.ail");
const STD_KAFKA: &str = include_str!("../std/kafka.ail");
const STD_IMAGE: &str = include_str!("../std/image.ail");
const STD_LINALG: &str = include_str!("../std/linalg.ail");
const STD_STATS: &str = include_str!("../std/stats.ail");
const STD_ML: &str = include_str!("../std/ml.ail");
const STD_TENSOR: &str = include_str!("../std/tensor.ail");
const STD_GUI: &str = include_str!("../std/gui.ail");
const STD_AUDIO: &str = include_str!("../std/audio.ail");
const STD_VIDEO: &str = include_str!("../std/video.ail");
const STD_BROWSER: &str = include_str!("../std/browser.ail");
const STD_DATAFRAME: &str = include_str!("../std/dataframe.ail");
const STD_AUTODIFF: &str = include_str!("../std/autodiff.ail");
const STD_APP: &str = include_str!("../std/app.ail");

fn embedded_std_module(name: &str) -> Option<&'static str> {
    match name {
        "json" => Some(STD_JSON),
        "csv" => Some(STD_CSV),
        "ini" => Some(STD_INI),
        "date" => Some(STD_DATE),
        "regex" => Some(STD_REGEX),
        "redis" => Some(STD_REDIS),
        "smtp" => Some(STD_SMTP),
        "mqtt" => Some(STD_MQTT),
        "postgres" => Some(STD_POSTGRES),
        "mysql" => Some(STD_MYSQL),
        "mongo" => Some(STD_MONGO),
        "async" => Some(STD_ASYNC),
        "pop3" => Some(STD_POP3),
        "ftp" => Some(STD_FTP),
        "imap" => Some(STD_IMAP),
        "protobuf" => Some(STD_PROTOBUF),
        "grpc" => Some(STD_GRPC),
        "ssh" => Some(STD_SSH),
        "tcp_server" => Some(STD_TCP_SERVER),
        "amqp" => Some(STD_AMQP),
        "kafka" => Some(STD_KAFKA),
        "image" => Some(STD_IMAGE),
        "linalg" => Some(STD_LINALG),
        "stats" => Some(STD_STATS),
        "ml" => Some(STD_ML),
        "tensor" => Some(STD_TENSOR),
        "gui" => Some(STD_GUI),
        "audio" => Some(STD_AUDIO),
        "video" => Some(STD_VIDEO),
        "browser" => Some(STD_BROWSER),
        "dataframe" => Some(STD_DATAFRAME),
        "autodiff" => Some(STD_AUTODIFF),
        "app" => Some(STD_APP),
        _ => None,
    }
}

fn std_module_name(rel: &str) -> Option<&str> {
    let r = rel.strip_prefix("std/").or_else(|| rel.strip_prefix("std:"))?;
    Some(r.strip_suffix(".ail").unwrap_or(r))
}

fn rename_pattern_binds(p: &ast::Pattern, out: &mut Vec<String>) {
    match p {
        ast::Pattern::Bind(n, _) => out.push(n.clone()),
        ast::Pattern::List(xs) => for x in xs { rename_pattern_binds(x, out); },
        ast::Pattern::Map(fs) => for (_, x) in fs { rename_pattern_binds(x, out); },
        _ => {}
    }
}

fn rename_expr(e: &ast::Expr, map: &HashMap<String, String>, bound: &mut Vec<String>) -> ast::Expr {
    use ast::Expr;
    match e {
        Expr::Ident(n) => {
            if !bound.iter().any(|b| b == n) {
                if let Some(nn) = map.get(n) { return Expr::Ident(nn.clone()); }
            }
            Expr::Ident(n.clone())
        }
        Expr::List(xs) => Expr::List(xs.iter().map(|x| rename_expr(x, map, bound)).collect()),
        Expr::Map(ps) => Expr::Map(ps.iter().map(|(k, v)| (k.clone(), rename_expr(v, map, bound))).collect()),
        Expr::Call(f, args) => Expr::Call(Box::new(rename_expr(f, map, bound)), args.iter().map(|x| rename_expr(x, map, bound)).collect()),
        Expr::Index(a, b) => Expr::Index(Box::new(rename_expr(a, map, bound)), Box::new(rename_expr(b, map, bound))),
        Expr::Unary(op, x) => Expr::Unary(op.clone(), Box::new(rename_expr(x, map, bound))),
        Expr::Binary(op, a, b) => Expr::Binary(op.clone(), Box::new(rename_expr(a, map, bound)), Box::new(rename_expr(b, map, bound))),
        Expr::Lambda { params, ptypes, body } => {
            let n = bound.len();
            bound.extend(params.iter().cloned());
            let b = rename_expr(body, map, bound);
            bound.truncate(n);
            Expr::Lambda { params: params.clone(), ptypes: ptypes.clone(), body: Box::new(b) }
        }
        Expr::Hole { contract, hint, must } => Expr::Hole {
            contract: contract.clone(),
            hint: hint.clone(),
            must: must.as_ref().map(|m| Box::new(rename_expr(m, map, bound))),
        },
        Expr::When { subject, arms } => {
            let subject = rename_expr(subject, map, bound);
            let arms = arms.iter().map(|a| {
                let n = bound.len();
                rename_pattern_binds(&a.pattern, bound);
                let guard = a.guard.as_ref().map(|g| rename_expr(g, map, bound));
                let body = rename_expr(&a.body, map, bound);
                bound.truncate(n);
                ast::Arm { pattern: a.pattern.clone(), guard, body }
            }).collect();
            Expr::When { subject: Box::new(subject), arms }
        }
        Expr::Let(name, val, body) => {
            let val = rename_expr(val, map, bound);
            let n = bound.len();
            bound.push(name.clone());
            let body = rename_expr(body, map, bound);
            bound.truncate(n);
            Expr::Let(name.clone(), Box::new(val), Box::new(body))
        }
        _ => e.clone(),
    }
}

pub(crate) fn load_plan(path: &Path, stack: &mut Vec<PathBuf>, visited: &mut std::collections::HashSet<PathBuf>) -> Result<ast::Plan, AilError> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if stack.contains(&canon) {
        return Err(AilError::new("E_IMPORT", format!("use cycle at {}", path.display())));
    }
    if visited.contains(&canon) && stack.is_empty() {
        return Ok(ast::Plan { uses: Vec::new(), nodes: Vec::new(), types: Vec::new() });
    }
    if visited.contains(&canon) {
        return Ok(ast::Plan { uses: Vec::new(), nodes: Vec::new(), types: Vec::new() });
    }
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => match path.to_str().and_then(|p| p.strip_prefix("<std:")).and_then(|x| x.strip_suffix(">")) {
            Some(name) => embedded_std_module(name)
                .map(|s| s.to_string())
                .ok_or_else(|| AilError::new("E_IMPORT", format!("unknown stdlib module: std/{name}")))?,
            None => return Err(AilError::new("E_IO", format!("cannot read {}: {e}", path.display()))),
        },
    };
    let plan = parser::parse(&src)
        .map_err(|msg| AilError::new("E_PARSE", format!("{}: {msg}", path.display())))?;
    stack.push(canon.clone());
    let mut nodes = Vec::new();
    let mut types: Vec<ast::TypeDecl> = Vec::new();
    for (rel, line, alias) in &plan.uses {
        let target = resolve_import(path, rel);
        if let Some(al) = alias {
            let mut sub_visited = std::collections::HashSet::new();
            let sub = load_plan(&target, stack, &mut sub_visited).map_err(|e| e.with_line(*line))?;
            let names: std::collections::BTreeSet<String> = sub.nodes.iter().map(|n| n.name.clone()).collect();
            let map: HashMap<String, String> = names.iter().map(|n| (n.clone(), format!("{al}::{n}"))).collect();
            types.extend(sub.types);
            for mut n in sub.nodes {
                let orig = n.name.clone();
                n.expr = rename_expr(&n.expr, &map, &mut Vec::new());
                n.name = map.get(&orig).cloned().unwrap_or(orig);
                nodes.push(n);
            }
        } else {
            let sub = load_plan(&target, stack, visited).map_err(|e| e.with_line(*line))?;
            types.extend(sub.types);
            nodes.extend(sub.nodes);
        }
    }
    stack.pop();
    nodes.extend(plan.nodes);
    types.extend(plan.types);
    visited.insert(canon);
    let mut out = ast::Plan { uses: Vec::new(), nodes, types };
    if stack.is_empty() {
        resolve_plan_types(&mut out)?;
    }
    Ok(out)
}

fn push_interface_field(out: &mut Vec<ast::InterfaceMember>, name: String, ty: ast::TypeExpr) -> Result<(), String> {
    use ast::TypeExpr as T;
    if !matches!(ty, T::Fn(..)) {
        return Err(format!("interface field `{name}` must be a function type fn(...) => ..."));
    }
    for m in out.iter() {
        if let ast::InterfaceMember::Field(prev_name, prev_ty) = m {
            if prev_name == &name {
                if prev_ty == &ty {
                    return Ok(());
                }
                return Err(format!("interface field `{name}` conflicts: {} vs {}", prev_ty.show(), ty.show()));
            }
        }
    }
    out.push(ast::InterfaceMember::Field(name, ty));
    Ok(())
}

/// Expand named type aliases (`type Point = record{...}`) everywhere in the plan.
fn resolve_type_expr(ty: &ast::TypeExpr, defs: &std::collections::BTreeMap<String, ast::TypeExpr>, active: &mut Vec<String>) -> Result<ast::TypeExpr, String> {
    use ast::TypeExpr as T;
    Ok(match ty {
        T::Named(n) => {
            if active.iter().any(|a| a == n) {
                return Err(format!("cyclic type alias: {} -> {}", active.join(" -> "), n));
            }
            let def = defs.get(n).ok_or_else(|| format!("unknown type name: {n}"))?;
            active.push(n.clone());
            let out = resolve_type_expr(def, defs, active)?;
            active.pop();
            out
        }
        T::List(x) => T::List(match x { Some(t) => Some(Box::new(resolve_type_expr(t, defs, active)?)), None => None }),
        T::Map(x) => T::Map(match x {
            Some((k, v)) => Some((Box::new(resolve_type_expr(k, defs, active)?), Box::new(resolve_type_expr(v, defs, active)?))),
            None => None,
        }),
        T::Record(fs) => T::Record(fs.iter().map(|(k, t)| Ok((k.clone(), resolve_type_expr(t, defs, active)?))).collect::<Result<Vec<_>, String>>()?),
        T::Interface(members) => {
            let mut out: Vec<ast::InterfaceMember> = Vec::new();
            for m in members {
                match m {
                    ast::InterfaceMember::Field(k, t) => {
                        let rt = resolve_type_expr(t, defs, active)?;
                        push_interface_field(&mut out, k.clone(), rt)?;
                    }
                    ast::InterfaceMember::Embed(name) => {
                        let target = resolve_type_expr(&T::Named(name.clone()), defs, active)?;
                        match target {
                            T::Interface(inner) => {
                                for im in inner {
                                    match im {
                                        ast::InterfaceMember::Field(k, t) => push_interface_field(&mut out, k, t)?,
                                        ast::InterfaceMember::Embed(_) => return Err(format!("unresolved interface embed `{name}`")),
                                    }
                                }
                            }
                            other => return Err(format!("interface embed `{name}` must be an interface type (got {})", other.show())),
                        }
                    }
                }
            }
            T::Interface(out)
        }
        T::Fn(args, ret) => T::Fn(
            args.iter().map(|a| resolve_type_expr(a, defs, active)).collect::<Result<Vec<_>, String>>()?,
            Box::new(resolve_type_expr(ret, defs, active)?),
        ),
        T::Union(ts) => T::Union(ts.iter().map(|t| resolve_type_expr(t, defs, active)).collect::<Result<Vec<_>, String>>()?),
        T::Optional(t) => T::Optional(Box::new(resolve_type_expr(t, defs, active)?)),
        other => other.clone(),
    })
}

fn resolve_pattern_types(p: &mut ast::Pattern, defs: &std::collections::BTreeMap<String, ast::TypeExpr>, active: &mut Vec<String>) -> Result<(), String> {
    match p {
        ast::Pattern::Bind(_, ty) => { if let Some(t) = ty { *t = resolve_type_expr(t, defs, active)?; } }
        ast::Pattern::List(ps) => { for q in ps { resolve_pattern_types(q, defs, active)?; } }
        ast::Pattern::Map(fs) => { for (_, q) in fs { resolve_pattern_types(q, defs, active)?; } }
        _ => {}
    }
    Ok(())
}

fn resolve_expr_types(e: &mut ast::Expr, defs: &std::collections::BTreeMap<String, ast::TypeExpr>, active: &mut Vec<String>) -> Result<(), String> {
    match e {
        ast::Expr::Hole { contract, must, .. } => {
            *contract = resolve_type_expr(contract, defs, active)?;
            if let Some(m) = must { resolve_expr_types(m, defs, active)?; }
        }
        ast::Expr::List(xs) => { for x in xs { resolve_expr_types(x, defs, active)?; } }
        ast::Expr::Map(kvs) => { for (_, v) in kvs { resolve_expr_types(v, defs, active)?; } }
        ast::Expr::Call(c, args) => { resolve_expr_types(c, defs, active)?; for a in args { resolve_expr_types(a, defs, active)?; } }
        ast::Expr::Index(a, b) => { resolve_expr_types(a, defs, active)?; resolve_expr_types(b, defs, active)?; }
        ast::Expr::Unary(_, x) => resolve_expr_types(x, defs, active)?,
        ast::Expr::Binary(_, a, b) => { resolve_expr_types(a, defs, active)?; resolve_expr_types(b, defs, active)?; }
        ast::Expr::Lambda { ptypes, body, .. } => {
            for pt in ptypes.iter_mut() {
                if let Some(t) = pt { *t = resolve_type_expr(t, defs, active)?; }
            }
            resolve_expr_types(body, defs, active)?;
        }
        ast::Expr::When { subject, arms } => {
            resolve_expr_types(subject, defs, active)?;
            for arm in arms.iter_mut() {
                resolve_pattern_types(&mut arm.pattern, defs, active)?;
                if let Some(g) = &mut arm.guard { resolve_expr_types(g, defs, active)?; }
                resolve_expr_types(&mut arm.body, defs, active)?;
            }
        }
        ast::Expr::Let(_, v, body) => { resolve_expr_types(v, defs, active)?; resolve_expr_types(body, defs, active)?; }
        _ => {}
    }
    Ok(())
}

fn resolve_plan_types(plan: &mut ast::Plan) -> Result<(), AilError> {
    let mut defs: std::collections::BTreeMap<String, ast::TypeExpr> = std::collections::BTreeMap::new();
    for t in &plan.types {
        if let Some(prev) = defs.get(&t.name) {
            if prev != &t.ty {
                return Err(AilError::new("E_STATIC", format!("type {} is declared twice with different definitions", t.name)).with_line(t.line));
            }
        } else {
            defs.insert(t.name.clone(), t.ty.clone());
        }
    }
    for t in &plan.types {
        if let Err(m) = resolve_type_expr(&t.ty, &defs, &mut Vec::new()) {
            return Err(AilError::new("E_STATIC", format!("type {}: {m}", t.name)).with_line(t.line));
        }
    }
    for n in plan.nodes.iter_mut() {
        let line = n.line;
        let name = n.name.clone();
        let wrap = |m: String| AilError::new("E_STATIC", format!("node {name}: {m}")).with_node(&name).with_line(line);
        if let Some(c) = &mut n.contract {
            *c = resolve_type_expr(c, &defs, &mut Vec::new()).map_err(wrap)?;
        }
        resolve_expr_types(&mut n.expr, &defs, &mut Vec::new()).map_err(wrap)?;
    }
    Ok(())
}

fn apply_sandbox_spec(spec: Option<&str>) {
    if let Some(sp) = spec {
        let text = match stdlib::sandbox_policy_text(sp) {
            Ok(t) => t,
            Err(e) => fail(&AilError::new("E_SANDBOX", e)),
        };
        if let Err(e) = stdlib::sandbox_install_json(&text, "cli") { fail(&e); }
    }
    if let Err(e) = stdlib::sandbox_init_env() { fail(&e); }
}

fn fail(err: &AilError) -> ! {
    eprintln!("{}", err.to_json());
    exit(err.exit_code());
}

/// A Rust toolchain shipped with the release: `<exe_dir>/toolchain/bin/rustc(.exe)` (archive
/// layout) or `<exe_dir>/../lib/ail/toolchain/bin/rustc(.exe)` (installed layout). When found,
/// `ail build` uses it instead of a `rustc` on PATH so end users do not install Rust.
fn bundled_rustc() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let bin = if cfg!(windows) { "rustc.exe" } else { "rustc" };
    let candidates = [
        dir.join("toolchain").join("bin").join(bin),
        dir.join("..").join("lib").join("ail").join("toolchain").join("bin").join(bin),
        dir.join("..").join("toolchain").join("bin").join(bin),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

// Rust ignores SIGPIPE, so `ail errors | head` makes the next println! panic with a message.
// Leave SIGPIPE alone (child processes inherit "ignored", which `--resolve-cmd` and exec_stream rely on)
// and instead exit quietly when printing to a closed stdout/stderr fails.
fn quiet_broken_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info.payload().downcast_ref::<String>().map(|s| s.as_str())
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        if msg.starts_with("failed printing to stdout") || msg.starts_with("failed printing to stderr") {
            exit(0);
        }
        default(info);
    }));
}

fn main() {
    quiet_broken_pipe();
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 { usage(); }
    if args[1] == "--help" || args[1] == "-h" { print_usage(); exit(0); }
    if subcommand_help_requested(&args) {
        if let Some((_, line)) = COMMAND_USAGE.iter().find(|(c, _)| *c == args[1].as_str()) {
            eprintln!("usage: {line}");
            exit(0);
        }
    }
    match args[1].as_str() {
        "--version" | "-V" => { println!("ail {VERSION}"); exit(0); }
        "check" => {
            let mut files: Vec<String> = Vec::new();
            for a in &args[2..] {
                if a == "-h" || a == "--help" { usage(); }
                if a.starts_with('-') { fail(&AilError::new("E_ARGS", format!("unknown option for check: {a}"))); }
                files.push(a.clone());
            }
            if files.is_empty() { usage(); }
            let mut paths: Vec<PathBuf> = Vec::new();
            for f in &files {
                let p = PathBuf::from(f);
                if p.is_dir() { collect_ail_files(&p, &mut paths); }
                else { paths.push(p); }
            }
            paths.sort();
            paths.dedup();
            if paths.is_empty() { fail(&AilError::new("E_IO", "no .ail files found")); }
            let single = paths.len() == 1;
            let mut entries: Vec<String> = Vec::new();
            let mut any_err = false;
            let mut first_code = 0i32;
            for p in &paths {
                let fname = p.to_string_lossy().to_string();
                let outcome: Result<(Vec<AilError>, Vec<eval::LintWarning>), AilError> = (|| {
                    let plan = load_plan(p, &mut Vec::new(), &mut std::collections::HashSet::new())?;
                    Ok((static_check(&plan), eval::lint_plan(&plan)))
                })();
                match outcome {
                    Ok((errs, warns)) => {
                        let ok = errs.is_empty();
                        if !ok {
                            any_err = true;
                            if first_code == 0 { first_code = errs[0].exit_code(); }
                        }
                        let diags: Vec<String> = errs.iter().map(|e| e.to_json()).collect();
                        let ws: Vec<String> = warns.iter().map(|w| w.to_json()).collect();
                        if single {
                            println!("{{\"ok\":{},\"diagnostics\":[{}],\"warnings\":[{}]}}", ok, diags.join(","), ws.join(","));
                        } else {
                            entries.push(format!("{{\"file\":{},\"ok\":{},\"diagnostics\":[{}],\"warnings\":[{}]}}",
                                value::json_quote(&fname), ok, diags.join(","), ws.join(",")));
                        }
                    }
                    Err(e) => {
                        if single { fail(&e); }
                        any_err = true;
                        if first_code == 0 { first_code = e.exit_code(); }
                        entries.push(format!("{{\"file\":{},\"ok\":false,\"error\":{}}}", value::json_quote(&fname), e.to_json()));
                    }
                }
            }
            if !single {
                println!("{{\"ok\":{},\"files\":[{}]}}", !any_err, entries.join(","));
            }
            exit(if any_err { first_code.max(15) } else { 0 });
        }
        "lsp" => { exit(lsp::run_lsp()); }
        "doc" => { exit(lsp::run_doc(&args[2..])); }
        "manifest" => { exit(lsp::run_manifest(&args[2..])); }
        "mcp" => { exit(mcp::run_mcp(&args[2..])); }
        "profile" => {
            if args.len() < 3 { usage(); }
            let path = args[2].clone();
            let mut top_n: usize = 20;
            let mut as_json = false;
            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "-n" | "--top" => { i += 1; if i >= args.len() { usage(); } top_n = args[i].parse().unwrap_or(20); }
                    "--json" => as_json = true,
                    other => { eprintln!("unknown option: {other}"); usage(); }
                }
                i += 1;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) => fail(&AilError::new("E_IO", format!("cannot read profile {path}: {e}"))),
            };
            // node -> (total_ms, max_ms, calls, contract_failures)
            let mut stats: BTreeMap<String, (u128, u128, u64, u64)> = BTreeMap::new();
            for (ln, line) in text.lines().enumerate() {
                let t = line.trim();
                if t.is_empty() { continue; }
                let v = match parse_json(t) { Ok(v) => v, Err(e) => fail(&AilError::new("E_PARSE", format!("{path}:{}: bad JSON: {e}", ln + 1))) };
                let m = match v.as_map_ref() { Some(m) => m, None => fail(&AilError::new("E_PARSE", format!("{path}:{}: trace line must be an object", ln + 1))) };
                let node = match m.get("node").and_then(|x| x.as_str_ref()) { Some(s) => s.to_string(), None => fail(&AilError::new("E_PARSE", format!("{path}:{}: trace line missing \"node\"", ln + 1))) };
                let ms: u128 = match m.get("ms") {
                    Some(x) => if let Some(i) = x.as_int() { i.max(0) as u128 } else if let Some(f) = x.as_num() { f.max(0.0) as u128 } else { 0 },
                    None => 0,
                };
                let cfail = m.get("contract").and_then(|x| x.as_bool()) == Some(false);
                let e = stats.entry(node).or_insert((0, 0, 0, 0));
                e.0 += ms;
                if ms > e.1 { e.1 = ms; }
                e.2 += 1;
                if cfail { e.3 += 1; }
            }
            if stats.is_empty() { fail(&AilError::new("E_PARSE", format!("no trace entries in {path}"))); }
            let mut rows: Vec<(String, u128, u128, u64, u64)> = stats.into_iter().map(|(n, (tot, mx, c, f))| (n, tot, mx, c, f)).collect();
            rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let calls_total: i64 = rows.iter().map(|r| r.3 as i64).sum();
            let grand: u128 = rows.iter().map(|r| r.1).sum();
            if as_json {
                let items: Vec<Value> = rows.iter().take(top_n).map(|(n, tot, mx, c, f)| {
                    let mut m = BTreeMap::new();
                    m.insert("node".to_string(), Value::str(n.clone()));
                    m.insert("total_ms".to_string(), Value::Int(*tot as i64));
                    m.insert("max_ms".to_string(), Value::Int(*mx as i64));
                    m.insert("calls".to_string(), Value::Int(*c as i64));
                    m.insert("avg_ms".to_string(), Value::Num(if *c > 0 { *tot as f64 / *c as f64 } else { 0.0 }));
                    m.insert("contract_failures".to_string(), Value::Int(*f as i64));
                    Value::map(m)
                }).collect();
                let mut out = BTreeMap::new();
                out.insert("trace".to_string(), Value::str(path.clone()));
                out.insert("entries".to_string(), Value::Int(calls_total));
                out.insert("nodes".to_string(), Value::Int(rows.len() as i64));
                out.insert("total_node_ms".to_string(), Value::Int(grand as i64));
                out.insert("top".to_string(), Value::list(items));
                println!("{}", Value::map(out).to_json().unwrap_or_else(|_| "{}".into()));
            } else {
                println!("profile {path}: {calls_total} entries, {} nodes, {grand} ms total node time", rows.len());
                println!("{:>10} {:>8} {:>9} {:>9} {:>6}  {}", "total_ms", "share", "avg_ms", "max_ms", "calls", "node");
                for (n, tot, mx, c, f) in rows.iter().take(top_n) {
                    let share = if grand > 0 { *tot as f64 * 100.0 / grand as f64 } else { 0.0 };
                    let avg = if *c > 0 { *tot as f64 / *c as f64 } else { 0.0 };
                    let fail_note = if *f > 0 { format!("  [contract fail x{f}]") } else { String::new() };
                    println!("{tot:>10} {share:>7.1}% {avg:>9.1} {mx:>9} {c:>6}  {n}{fail_note}");
                }
                if rows.len() > top_n { println!("... {} more nodes (use -n {} or --json)", rows.len() - top_n, rows.len()); }
            }
            exit(0);
        }
        "build" => {
            if args.len() < 4 { usage(); }
            let file = args[2].clone();
            let mut out_path: Option<String> = None;
            let mut holes_path: Option<String> = None;
            let mut sandbox_spec: Option<String> = None;
            let mut opt_level: u32 = 3;
            let mut target: Option<String> = None;
            let mut windows_subsystem = false;
            let mut icon_path: Option<String> = None;
            let mut emit_rs: Option<String> = None;
            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "-o" => { i += 1; if i >= args.len() { usage(); } out_path = Some(args[i].clone()); }
                    "--holes" => { i += 1; if i >= args.len() { usage(); } holes_path = Some(args[i].clone()); }
                    "--sandbox" => { i += 1; if i >= args.len() { usage(); } sandbox_spec = Some(args[i].clone()); }
                    "--opt-level" => {
                        i += 1;
                        if i >= args.len() { fail(&AilError::new("E_ARGS", "--opt-level requires a value 0..3")); }
                        match args[i].parse::<u32>() {
                            Ok(n) if n <= 3 => opt_level = n,
                            _ => fail(&AilError::new("E_ARGS", format!("--opt-level must be 0, 1, 2 or 3 (got {:?})", args[i]))),
                        }
                    }
                    "--fast" => { opt_level = 1; }
                    "--target" => {
                        i += 1;
                        if i >= args.len() || args[i].starts_with('-') { fail(&AilError::new("E_ARGS", "--target requires a target triple")); }
                        target = Some(args[i].clone());
                    }
                    "--windows-subsystem" | "--gui" => { windows_subsystem = true; }
                    "--icon" => {
                        i += 1;
                        if i >= args.len() || args[i].starts_with('-') { fail(&AilError::new("E_ARGS", "--icon requires an .ico file path")); }
                        icon_path = Some(args[i].clone());
                    }
                    "--emit-rs" => {
                        i += 1;
                        if i >= args.len() || args[i].starts_with('-') { fail(&AilError::new("E_ARGS", "--emit-rs requires an output file path")); }
                        emit_rs = Some(args[i].clone());
                    }
                    other => { eprintln!("unknown option: {other}"); usage(); }
                }
                i += 1;
            }
            let out_path = match out_path { Some(p) => p, None => usage() };
            let target_is_windows = match target.as_deref() {
                Some(t) => t.contains("windows"),
                None => cfg!(windows),
            };
            if windows_subsystem && !target_is_windows {
                fail(&AilError::new("E_ARGS", "--windows-subsystem/--gui requires a Windows target (pass --target x86_64-pc-windows-gnu on Linux)"));
            }
            if let Some(ic) = &icon_path {
                if !target_is_windows {
                    fail(&AilError::new("E_ARGS", "--icon requires a Windows target (pass --target x86_64-pc-windows-gnu on Linux)"));
                }
                let bytes = match std::fs::read(ic) {
                    Ok(b) => b,
                    Err(e) => fail(&AilError::new("E_ARGS", format!("cannot read --icon {ic}: {e}"))),
                };
                let ok_ico = bytes.len() >= 6 && bytes[0] == 0 && bytes[1] == 0 && bytes[2] == 1 && bytes[3] == 0
                    && { let n = u16::from_le_bytes([bytes[4], bytes[5]]) as usize; n > 0 && bytes.len() >= 6 + 16 * n };
                if !ok_ico {
                    fail(&AilError::new("E_ARGS", format!("--icon {ic} is not a valid .ico file (bad header or truncated directory)")));
                }
            }
            let target_arg = target.clone();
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
            let sandbox_policy: Option<String> = match &sandbox_spec {
                Some(sp) => {
                    let text = match stdlib::sandbox_policy_text(sp) {
                        Ok(t) => t,
                        Err(e) => fail(&AilError::new("E_SANDBOX", e)),
                    };
                    if let Err(e) = stdlib::sandbox_install_json(&text, "sandbox") { fail(&e); }
                    Some(text)
                }
                None => None,
            };
            let src = match codegen::generate(&plan, &holes, sandbox_policy.as_deref()) {
                Ok(s) => s,
                Err(e) => fail(&e),
            };
            if let Some(ep) = &emit_rs {
                if let Err(e) = std::fs::write(ep, &src) {
                    fail(&AilError::new("E_IO", format!("cannot write --emit-rs {ep}: {e}")));
                }
            }
            let rustc = match std::env::var("AIL_RUSTC") {
                Ok(v) if !v.is_empty() => v,
                _ => match bundled_rustc() {
                    Some(p) => p.to_string_lossy().to_string(),
                    None => "rustc".to_string(),
                },
            };
            match Command::new(&rustc).arg("--version").output() {
                Ok(o) if o.status.success() => {}
                probe => {
                    let why = match probe {
                        Err(e) => format!("cannot run `{rustc} --version`: {e}"),
                        Ok(o) => format!("`{rustc} --version` exited with {}", o.status),
                    };
                    fail(&AilError::new("E_AOT", format!(
                        "AOT build needs a Rust compiler: no bundled toolchain found next to {} and `{rustc}` failed ({why}). Install Rust from https://rustup.rs (or set AIL_RUSTC to an existing rustc), then retry. To only inspect the generated Rust without compiling: ail build <file> --emit-rs out.rs -o out",
                        std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "ail".to_string())
                    )));
                }
            }
            // Runtime rlib: compiled once per runtime hash into a cache dir, then linked.
            let cache_dir = std::env::var("AIL_CACHE_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| {
                std::env::var("XDG_CACHE_HOME").map(|d| std::path::PathBuf::from(d).join("ail"))
                    .or_else(|_| std::env::var("HOME").map(|h| std::path::PathBuf::from(h).join(".cache").join("ail")))
                    .unwrap_or_else(|_| std::env::temp_dir().join("ail-cache"))
            });
            if let Err(e) = std::fs::create_dir_all(&cache_dir) { fail(&AilError::new("E_AOT", format!("cannot create cache dir {}: {e}", cache_dir.display()))); }
            let rt_src = codegen::runtime_source();
            let mut hash: u64 = 0xcbf29ce484222325;
            for b in rt_src.as_bytes() { hash ^= *b as u64; hash = hash.wrapping_mul(0x100000001b3); }
            let target_key = target_arg.as_deref().map(|t| t.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect::<String>());
            let rlib = cache_dir.join(match &target_key {
                Some(tk) => format!("librt_{hash:016x}_{tk}.rlib"),
                None => format!("librt_{hash:016x}.rlib"),
            });
            if !rlib.exists() {
                let pid = std::process::id();
                let key_suffix = target_key.as_deref().map(|t| format!("_{t}")).unwrap_or_default();
                let rsrc = cache_dir.join(format!("rt_{hash:016x}{key_suffix}_{pid}.rs"));
                let rlib_tmp = cache_dir.join(format!("librt_{hash:016x}{key_suffix}_{pid}.rlib.tmp"));
                if let Err(e) = std::fs::write(&rsrc, &rt_src) { fail(&AilError::new("E_AOT", format!("cannot write runtime source: {e}"))); }
                let mut rt_cmd = Command::new(&rustc);
                rt_cmd.arg("-O").arg("--edition").arg("2021").arg("--crate-type").arg("rlib").arg("--crate-name").arg("ailrt");
                if let Some(t) = &target_arg { rt_cmd.arg("--target").arg(t); }
                rt_cmd.arg(&rsrc).arg("-o").arg(&rlib_tmp);
                let ro = match rt_cmd.output()
                {
                    Ok(o) => o,
                    Err(e) => { let _ = std::fs::remove_file(&rsrc); fail(&AilError::new("E_AOT", format!("cannot run {rustc}: {e}"))); }
                };
                let _ = std::fs::remove_file(&rsrc);
                if !ro.status.success() {
                    let _ = std::fs::remove_file(&rlib_tmp);
                    fail(&AilError::new("E_AOT", format!("runtime compile failed: {}", String::from_utf8_lossy(&ro.stderr).chars().take(2000).collect::<String>())));
                }
                if let Err(e) = std::fs::rename(&rlib_tmp, &rlib) {
                    let _ = std::fs::remove_file(&rlib_tmp);
                    if !rlib.exists() { fail(&AilError::new("E_AOT", format!("cannot install runtime rlib: {e}"))); }
                }
            }
            let mut tmp = std::env::temp_dir();
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            tmp.push(format!("ail_aot_{}_{}.rs", std::process::id(), nonce));
            if let Err(e) = std::fs::write(&tmp, &src) { fail(&AilError::new("E_AOT", format!("cannot write temp source: {e}"))); }
            // Optional .ico -> .rc -> COFF resource object for Windows targets.
            let mut res_files: Vec<PathBuf> = Vec::new();
            let res_obj: Option<PathBuf> = if let Some(ic) = &icon_path {
                let rc_path = std::env::temp_dir().join(format!("ail_icon_{}_{}.rc", std::process::id(), nonce));
                let obj_path = std::env::temp_dir().join(format!("ail_icon_{}_{}.o", std::process::id(), nonce));
                let ic_clean = ic.replace('\\', "/").replace('"', "");
                let rc_src = format!("1 ICON \"{}\"\n", ic_clean);
                if let Err(e) = std::fs::write(&rc_path, rc_src) {
                    let _ = std::fs::remove_file(&tmp);
                    fail(&AilError::new("E_AOT", format!("cannot write icon resource script: {e}")));
                }
                let target_str = target_arg.as_deref().unwrap_or("");
                let is_msvc = target_str.contains("msvc");
                let mut candidates: Vec<String> = Vec::new();
                if let Ok(t) = std::env::var("AIL_WINDRES") { if !t.is_empty() { candidates.push(t); } }
                let defaults: &[&str] = if is_msvc { &["llvm-rc", "rc.exe", "rc", "x86_64-w64-mingw32-windres", "windres"] }
                    else { &["x86_64-w64-mingw32-windres", "windres", "llvm-rc"] };
                for c in defaults { if !candidates.iter().any(|x| x.eq_ignore_ascii_case(c)) { candidates.push((*c).to_string()); } }
                let mut last_err: Option<String> = None;
                let mut built = false;
                for tool in &candidates {
                    let low = tool.to_ascii_lowercase();
                    let is_rc_tool = low.ends_with("llvm-rc") || low == "rc" || low.ends_with("rc.exe") || low.contains("llvm-rc");
                    let out = if is_rc_tool {
                        Command::new(tool).arg("/fo").arg(&obj_path).arg(&rc_path).output()
                    } else {
                        Command::new(tool).arg(&rc_path).arg("-O").arg("coff").arg("-o").arg(&obj_path).output()
                    };
                    match out {
                        Ok(o) if o.status.success() && obj_path.is_file() => { built = true; break; }
                        Ok(o) => { last_err = Some(format!("{tool}: {}", String::from_utf8_lossy(&o.stderr).chars().take(500).collect::<String>())); }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => { continue; }
                        Err(e) => { last_err = Some(format!("{tool}: {e}")); }
                    }
                }
                if !built {
                    let _ = std::fs::remove_file(&tmp);
                    let _ = std::fs::remove_file(&rc_path);
                    let _ = std::fs::remove_file(&obj_path);
                    fail(&AilError::new("E_AOT", format!("cannot build icon resource (need windres/llvm-rc; set AIL_WINDRES): {}", last_err.unwrap_or_else(|| "no resource compiler found".to_string()))));
                }
                res_files.push(rc_path);
                res_files.push(obj_path.clone());
                Some(obj_path)
            } else { None };
            let mut pcmd = Command::new(&rustc);
            pcmd.arg("-C").arg(format!("opt-level={opt_level}")).arg("--edition").arg("2021");
            if let Some(t) = &target_arg { pcmd.arg("--target").arg(t); }
            if windows_subsystem {
                let is_msvc = target_arg.as_deref().map(|t| t.contains("msvc")).unwrap_or(false);
                let flag = if is_msvc { "/SUBSYSTEM:WINDOWS" } else { "-mwindows" };
                pcmd.arg("-C").arg(format!("link-arg={flag}"));
            }
            if let Some(obj) = &res_obj { pcmd.arg("-C").arg(format!("link-arg={}", obj.display())); }
            pcmd.arg(&tmp)
                .arg("--extern").arg(format!("ailrt={}", rlib.display()))
                .arg("-L").arg(format!("dependency={}", cache_dir.display()))
                .arg("-o").arg(&out_path);
            let output = match pcmd.output() {
                Ok(o) => o,
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    for f in &res_files { let _ = std::fs::remove_file(f); }
                    fail(&AilError::new("E_AOT", format!("cannot run {rustc}: {e}")));
                }
            };
            let _ = std::fs::remove_file(&tmp);
            for f in &res_files { let _ = std::fs::remove_file(f); }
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
            let mut sandbox_spec: Option<String> = None;
            let mut show = false;
            let mut debug_mode = false;
            let mut debug_step = false;
            let mut debug_breaks: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut debug_boe = true;
            let mut i = 3;
            let mut script_args: Vec<String> = Vec::new();
            while i < args.len() {
                match args[i].as_str() {
                    "--holes" => { i += 1; if i >= args.len() { usage(); } holes_path = Some(args[i].clone()); }
                    "--trace" => { i += 1; if i >= args.len() { usage(); } trace_path = Some(args[i].clone()); }
                    "--resolve-cmd" => { i += 1; if i >= args.len() { usage(); } resolve_cmd = Some(args[i].clone()); }
                    "--sandbox" => { i += 1; if i >= args.len() { usage(); } sandbox_spec = Some(args[i].clone()); }
                    "--show" => show = true,
                    "--debug" => { debug_mode = true; debug_step = true; }
                    "--step" => { debug_mode = true; debug_step = true; }
                    "--break" => {
                        i += 1;
                        if i >= args.len() { usage(); }
                        debug_mode = true;
                        for b in args[i].split(',') { let b = b.trim(); if !b.is_empty() { debug_breaks.insert(b.to_string()); } }
                    }
                    "--break-on-error" => { debug_mode = true; debug_boe = true; }
                    "--no-break-on-error" => debug_boe = false,
                    "--" => { script_args = args[i + 1..].to_vec(); break; }
                    other if other.starts_with('-') => { eprintln!("unknown option: {other}"); usage(); }
                    _ => { script_args = args[i..].to_vec(); break; }
                }
                i += 1;
            }
            stdlib::set_script_args(script_args);
            apply_sandbox_spec(sandbox_spec.as_deref());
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
                            .env("AIL_NODE", &node.name).env("AIL_CONTRACT", &contract_s).env("AIL_HINT", hint_s)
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
            let debug = if debug_mode {
                Some(DebugOpts { breaks: debug_breaks, step: debug_step, break_on_error: debug_boe })
            } else { None };
            match run_plan(&plan, &RunOptions { holes, hole_meta, debug }) {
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
        "add" => {
            let mut positional: Vec<String> = Vec::new();
            let mut sha_flag: Option<String> = None;
            let mut reg_flag: Option<String> = None;
            let mut i = 2usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--sha256" => { i += 1; if i >= args.len() { usage(); } sha_flag = Some(args[i].clone()); }
                    "--registry" => { i += 1; if i >= args.len() { usage(); } reg_flag = Some(args[i].clone()); }
                    a if a.starts_with("--") => fail(&AilError::new("E_ARGS", format!("add: unknown option {a}"))),
                    a => positional.push(a.to_string()),
                }
                i += 1;
            }
            if positional.len() < 2 { usage(); }
            let alias = positional[0].clone();
            let source = positional[1].clone();
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let mf = cwd.join("ail.json");
            let mut manifest: BTreeMap<String, Value> = if mf.is_file() {
                let text = std::fs::read_to_string(&mf).unwrap_or_default();
                match parse_json(&text) {
                    Ok(v) => v.as_map_ref().map(|m| m.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()).unwrap_or_default(),
                    Err(e) => fail(&AilError::new("E_IO", format!("add: invalid ail.json: {e}"))),
                }
            } else {
                let mut m = BTreeMap::new();
                m.insert("name".to_string(), Value::str(cwd.file_name().and_then(|x| x.to_str()).unwrap_or("project")));
                m.insert("version".to_string(), Value::str("0.1.0"));
                m
            };
            let vendor = cwd.join("vendor");
            if let Err(e) = std::fs::create_dir_all(&vendor) { fail(&AilError::new("E_IO", format!("add: create vendor: {e}"))); }
            let is_url = source.starts_with("http://") || source.starts_with("https://");
            let local = PathBuf::from(&source);
            let (dep_rel, dest_display, entry_display): (String, String, String);
            if !is_url && local.exists() {
                // ---- local file or directory (original behavior) ----
                if local.is_dir() {
                    let entry = if local.join("main.ail").is_file() { "main.ail" } else if local.join("lib.ail").is_file() { "lib.ail" } else {
                        fail(&AilError::new("E_IO", "add: directory module must contain main.ail or lib.ail"));
                    };
                    let dest = vendor.join(&alias);
                    let _ = std::fs::remove_dir_all(&dest);
                    if let Err(e) = copy_dir_all(&local, &dest) { fail(&AilError::new("E_IO", format!("add: copy {}: {e}", local.display()))); }
                    dep_rel = format!("vendor/{alias}/{entry}");
                    dest_display = dest.to_string_lossy().to_string();
                    entry_display = dest.join(entry).to_string_lossy().to_string();
                } else if local.is_file() {
                    let fname = if alias.ends_with(".ail") { alias.clone() } else { format!("{alias}.ail") };
                    let dest = vendor.join(&fname);
                    if let Err(e) = std::fs::copy(&local, &dest) { fail(&AilError::new("E_IO", format!("add: copy {}: {e}", local.display()))); }
                    dep_rel = format!("vendor/{fname}");
                    dest_display = dest.to_string_lossy().to_string();
                    entry_display = dest_display.clone();
                } else {
                    fail(&AilError::new("E_IO", format!("add: unsupported source {}", local.display())));
                }
            } else {
                // ---- remote URL or registry name[@version] ----
                let (final_url, expected_sha, entry_hint): (String, Option<String>, Option<String>);
                if is_url {
                    final_url = source.clone();
                    expected_sha = sha_flag.clone();
                    entry_hint = None;
                } else {
                    let (name, ver) = match source.split_once('@') {
                        Some((n, v)) => (n.to_string(), Some(v.to_string())),
                        None => (source.clone(), None),
                    };
                    let reg = reg_flag.clone()
                        .or_else(|| manifest.get("registry").and_then(|v| v.as_str_ref()).map(|s| s.to_string()))
                        .or_else(|| std::env::var("AIL_REGISTRY").ok())
                        .unwrap_or_else(|| fail(&AilError::new("E_IO", "add: no registry configured (set \"registry\" in ail.json, AIL_REGISTRY, or --registry URL)")));
                    let base = reg.trim_end_matches('/').to_string();
                    let idx_url = format!("{base}/{}/{}.json", name, ver.unwrap_or_else(|| "latest".to_string()));
                    let idx_path = std::env::temp_dir().join(format!("ail_idx_{}_{}.json", std::process::id(), alias));
                    if let Err(e) = package_download(&idx_url, &idx_path) { fail(&e); }
                    let idx_text = std::fs::read_to_string(&idx_path).unwrap_or_default();
                    let _ = std::fs::remove_file(&idx_path);
                    let idx = match parse_json(&idx_text) {
                        Ok(v) => v,
                        Err(e) => fail(&AilError::new("E_IO", format!("add: invalid registry index {idx_url}: {e}"))),
                    };
                    let u = idx.as_map_ref().and_then(|m| m.get("url")).and_then(|v| v.as_str_ref()).map(|s| s.to_string())
                        .unwrap_or_else(|| fail(&AilError::new("E_IO", format!("add: registry index {idx_url} has no \"url\""))));
                    final_url = if u.starts_with("http://") || u.starts_with("https://") { u } else { format!("{base}/{}/{}", name, u.trim_start_matches('/')) };
                    let idx_sha = idx.as_map_ref().and_then(|m| m.get("sha256")).and_then(|v| v.as_str_ref()).map(|s| s.to_string());
                    expected_sha = match (sha_flag.clone(), idx_sha) {
                        (Some(a), Some(b)) if !a.eq_ignore_ascii_case(&b) => fail(&AilError::new("E_IO", format!("add: --sha256 {a} conflicts with registry sha256 {b}"))),
                        (Some(a), _) => Some(a),
                        (None, b) => b,
                    };
                    entry_hint = idx.as_map_ref().and_then(|m| m.get("entry")).and_then(|v| v.as_str_ref()).map(|s| s.to_string());
                }
                let tmp_archive = std::env::temp_dir().join(format!("ail_pkg_{}_{}.bin", std::process::id(), alias));
                if let Err(e) = package_download(&final_url, &tmp_archive) { fail(&e); }
                let got_sha = match package_sha256(&tmp_archive) { Ok(h) => h, Err(e) => { let _ = std::fs::remove_file(&tmp_archive); fail(&e); } };
                if let Some(want) = &expected_sha {
                    if !got_sha.eq_ignore_ascii_case(want) {
                        let _ = std::fs::remove_file(&tmp_archive);
                        fail(&AilError::new("E_IO", format!("add: sha256 mismatch for {final_url}: expected {want}, got {got_sha}")));
                    }
                }
                let url_path = final_url.split('?').next().unwrap_or(&final_url).to_string();
                if url_path.ends_with(".ail") {
                    let fname = if alias.ends_with(".ail") { alias.clone() } else { format!("{alias}.ail") };
                    let dest = vendor.join(&fname);
                    if let Err(e) = std::fs::copy(&tmp_archive, &dest) { let _ = std::fs::remove_file(&tmp_archive); fail(&AilError::new("E_IO", format!("add: write {}: {e}", dest.display()))); }
                    let _ = std::fs::remove_file(&tmp_archive);
                    dep_rel = format!("vendor/{fname}");
                    dest_display = dest.to_string_lossy().to_string();
                    entry_display = dest_display.clone();
                } else {
                    let dest = vendor.join(&alias);
                    let _ = std::fs::remove_dir_all(&dest);
                    if let Err(e) = package_extract(&tmp_archive, &dest) { let _ = std::fs::remove_file(&tmp_archive); fail(&e); }
                    let _ = std::fs::remove_file(&tmp_archive);
                    let entry = match entry_hint {
                        Some(h) if dest.join(&h).is_file() => h,
                        Some(h) => fail(&AilError::new("E_IO", format!("add: registry entry \"{h}\" not found in package"))),
                        None => package_find_entry(&dest).unwrap_or_else(|| fail(&AilError::new("E_IO", "add: package must contain main.ail or lib.ail (or a single .ail file), or declare \"entry\""))),
                    };
                    dep_rel = format!("vendor/{alias}/{entry}");
                    dest_display = dest.to_string_lossy().to_string();
                    entry_display = dest.join(&entry).to_string_lossy().to_string();
                }
            }
            let mut deps: BTreeMap<String, Value> = manifest.get("deps").and_then(|v| v.as_map_ref()).map(|m| m.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()).unwrap_or_default();
            deps.insert(alias.clone(), Value::str(dep_rel.as_str()));
            manifest.insert("deps".to_string(), Value::map(deps));
            if let Err(e) = std::fs::write(&mf, Value::map(manifest).to_json().unwrap_or_else(|_| "{}".into())) {
                fail(&AilError::new("E_IO", format!("add: write ail.json: {e}")));
            }
            println!("{{\"alias\":{},\"path\":{},\"entry\":{},\"manifest\":{}}}",
                value::json_quote(&alias), value::json_quote(&dest_display), value::json_quote(&entry_display), value::json_quote(&mf.to_string_lossy()));
            exit(0);
        }
        "pack" => {
            let positional: Vec<String> = args[2..].iter().cloned().collect();
            let dir = if positional.len() >= 2 { PathBuf::from(&positional[1]) } else { std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")) };
            if !dir.is_dir() { fail(&AilError::new("E_IO", format!("pack: {} is not a directory", dir.display()))); }
            let mf = dir.join("ail.json");
            let (pname, pver) = if mf.is_file() {
                let text = std::fs::read_to_string(&mf).unwrap_or_default();
                let m = parse_json(&text).ok();
                let n = m.as_ref().and_then(|v| v.as_map_ref()).and_then(|mm| mm.get("name")).and_then(|v| v.as_str_ref()).map(|s| s.to_string()).unwrap_or_else(|| "package".to_string());
                let v = m.as_ref().and_then(|v| v.as_map_ref()).and_then(|mm| mm.get("version")).and_then(|v| v.as_str_ref()).map(|s| s.to_string()).unwrap_or_else(|| "0.1.0".to_string());
                (n, v)
            } else {
                ("package".to_string(), "0.1.0".to_string())
            };
            let out = if !positional.is_empty() { PathBuf::from(&positional[0]) } else { dir.join(format!("{pname}-{pver}.zip")) };
            let mut entries: BTreeMap<String, Value> = BTreeMap::new();
            package_walk(&dir, &dir, &mut entries);
            if entries.is_empty() { fail(&AilError::new("E_IO", format!("pack: no .ail files or ail.json in {}", dir.display()))); }
            let nfiles = entries.len();
            cli_builtin("zip_create", vec![Value::str(out.to_string_lossy().as_ref()), Value::map(entries)])
                .unwrap_or_else(|e| fail(&e));
            println!("{{\"path\":{},\"files\":{}}}", value::json_quote(&out.to_string_lossy()), nfiles);
            exit(0);
        }
        "service" => {
            let mut target: Option<String> = None;
            let mut name_opt: Option<String> = None;
            let mut user_mode = true;
            let mut out_dir: Option<String> = None;
            let mut workdir: Option<String> = None;
            let mut restart_opt: Option<String> = None;
            let mut envs: BTreeMap<String, Value> = BTreeMap::new();
            let mut print_only = false;
            let mut reload = false;
            let mut now = false;
            let mut i = 2usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--name" => { i += 1; name_opt = Some(args.get(i).cloned().unwrap_or_else(|| fail(&AilError::new("E_ARGS", "service: --name requires a value")))); }
                    "--user" => { user_mode = true; }
                    "--system" => { user_mode = false; }
                    "--dir" => { i += 1; out_dir = Some(args.get(i).cloned().unwrap_or_else(|| fail(&AilError::new("E_ARGS", "service: --dir requires a value")))); }
                    "--workdir" => { i += 1; workdir = Some(args.get(i).cloned().unwrap_or_else(|| fail(&AilError::new("E_ARGS", "service: --workdir requires a value")))); }
                    "--restart" => { i += 1; restart_opt = Some(args.get(i).cloned().unwrap_or_else(|| fail(&AilError::new("E_ARGS", "service: --restart requires a value")))); }
                    "--env" => {
                        i += 1;
                        let kv = args.get(i).cloned().unwrap_or_else(|| fail(&AilError::new("E_ARGS", "service: --env requires KEY=VALUE")));
                        let (k, v) = kv.split_once('=').unwrap_or_else(|| fail(&AilError::new("E_ARGS", format!("service: --env expects KEY=VALUE, got `{kv}`"))));
                        envs.insert(k.to_string(), Value::str(v));
                    }
                    "--print" => { print_only = true; }
                    "--reload" => { reload = true; }
                    "--now" => { now = true; reload = true; }
                    other if other.starts_with("--") => { fail(&AilError::new("E_ARGS", format!("service: unknown flag `{other}`"))); }
                    other => {
                        if target.is_some() { fail(&AilError::new("E_ARGS", format!("service: unexpected argument `{other}`"))); }
                        target = Some(other.to_string());
                    }
                }
                i += 1;
            }
            let target = target.unwrap_or_else(|| fail(&AilError::new("E_ARGS", "service: expected a plan (.ail) or binary path")));
            let tpath = PathBuf::from(&target);
            let abs = std::fs::canonicalize(&tpath).unwrap_or_else(|_| tpath.clone());
            if !abs.exists() { fail(&AilError::new("E_IO", format!("service: {} does not exist", abs.display()))); }
            let is_plan = abs.extension().and_then(|e| e.to_str()) == Some("ail");
            let default_name = abs.file_stem().and_then(|s| s.to_str()).unwrap_or("ail-app").chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).collect::<String>();
            let name = name_opt.unwrap_or(default_name);
            let mut opts: BTreeMap<String, Value> = BTreeMap::new();
            opts.insert("name".to_string(), Value::str(name.as_str()));
            if is_plan { opts.insert("plan".to_string(), Value::str(abs.to_string_lossy().as_ref())); }
            else { opts.insert("binary".to_string(), Value::str(abs.to_string_lossy().as_ref())); }
            let wd = workdir.or_else(|| if is_plan { abs.parent().map(|p| p.to_string_lossy().to_string()) } else { None });
            if let Some(w) = wd { opts.insert("workdir".to_string(), Value::str(w)); }
            if let Some(r) = restart_opt { opts.insert("restart".to_string(), Value::str(r)); }
            if !envs.is_empty() { opts.insert("env".to_string(), Value::map(envs)); }
            let unit = cli_builtin("systemd_unit", vec![Value::map(opts)]).unwrap_or_else(|e| fail(&e));
            let unit_text = unit.as_str_ref().map(|s| s.to_string()).unwrap_or_default();
            if print_only {
                print!("{unit_text}");
                exit(0);
            }
            let dir = match out_dir {
                Some(d) => PathBuf::from(d),
                None => {
                    if user_mode {
                        if let Ok(x) = std::env::var("XDG_CONFIG_HOME") { PathBuf::from(x).join("systemd/user") }
                        else if let Ok(h) = std::env::var("HOME") { PathBuf::from(h).join(".config/systemd/user") }
                        else { PathBuf::from(".") }
                    } else { PathBuf::from("/etc/systemd/system") }
                }
            };
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| fail(&AilError::new("E_IO", format!("service: create {}: {e}", dir.display()))));
            let unit_path = dir.join(format!("{name}.service"));
            std::fs::write(&unit_path, unit_text.as_bytes()).unwrap_or_else(|e| fail(&AilError::new("E_IO", format!("service: write {}: {e}", unit_path.display()))));
            let mut reloaded = false;
            let mut reload_error: Option<String> = None;
            let mut started = false;
            let mut start_error: Option<String> = None;
            if reload {
                let scope: &[&str] = if user_mode { &["--user"] } else { &[] };
                let mut cmd = std::process::Command::new("systemctl");
                cmd.args(scope).args(["daemon-reload"]);
                match cmd.output() {
                    Ok(o) if o.status.success() => { reloaded = true; }
                    Ok(o) => { reload_error = Some(String::from_utf8_lossy(&o.stderr).trim().to_string()); }
                    Err(e) => { reload_error = Some(format!("systemctl not available: {e}")); }
                }
                if now {
                    let mut cmd = std::process::Command::new("systemctl");
                    cmd.args(scope).args(["enable", "--now", &format!("{name}.service")]);
                    match cmd.output() {
                        Ok(o) if o.status.success() => { started = true; }
                        Ok(o) => { start_error = Some(String::from_utf8_lossy(&o.stderr).trim().to_string()); }
                        Err(e) => { start_error = Some(format!("systemctl not available: {e}")); }
                    }
                }
            }
            let mut out = format!("{{\"path\":{},\"name\":{},\"service\":{},\"bytes\":{},\"reloaded\":{}",
                value::json_quote(&unit_path.to_string_lossy()), value::json_quote(&name), value::json_quote(&format!("{name}.service")), unit_text.len(), reloaded);
            if let Some(e) = reload_error { out.push_str(&format!(",\"reload_error\":{}", value::json_quote(&e))); }
            if reload && now { out.push_str(&format!(",\"started\":{}", started)); }
            if let Some(e) = start_error { out.push_str(&format!(",\"start_error\":{}", value::json_quote(&e))); }
            out.push('}');
            println!("{out}");
            exit(0);
        }
        "test" => {
            let mut files: Vec<PathBuf> = Vec::new();
            let mut sandbox_spec: Option<String> = None;
            let mut ti = 2;
            while ti < args.len() {
                if args[ti] == "--sandbox" {
                    ti += 1;
                    if ti >= args.len() { usage(); }
                    sandbox_spec = Some(args[ti].clone());
                    ti += 1;
                    continue;
                }
                let p = PathBuf::from(&args[ti]);
                if p.is_dir() {
                    collect_ail_files(&p, &mut files);
                } else {
                    files.push(p);
                }
                ti += 1;
            }
            apply_sandbox_spec(sandbox_spec.as_deref());
            if files.is_empty() { usage(); }
            files.sort();
            files.dedup();
            let mut entries: Vec<String> = Vec::new();
            let mut passed = 0usize;
            let mut failed = 0usize;
            let mut fail_code = 0i32;
            for f in &files {
                let t0 = std::time::Instant::now();
                let outcome: Result<usize, AilError> = (|| {
                    let plan = load_plan(f, &mut Vec::new(), &mut std::collections::HashSet::new())?;
                    let errors = static_check(&plan);
                    if let Some(e) = errors.into_iter().next() { return Err(e); }
                    run_plan(&plan, &RunOptions { holes: HashMap::new(), hole_meta: HashMap::new(), debug: None })?;
                    Ok(plan.nodes.len())
                })();
                let ms = t0.elapsed().as_millis();
                let fname = value::json_quote(&f.to_string_lossy());
                match outcome {
                    Ok(nodes) => {
                        passed += 1;
                        entries.push(format!("{{\"file\":{fname},\"ok\":true,\"nodes\":{nodes},\"ms\":{ms}}}"));
                    }
                    Err(e) => {
                        failed += 1;
                        if fail_code == 0 { fail_code = e.exit_code(); }
                        entries.push(format!(
                            "{{\"file\":{fname},\"ok\":false,\"ms\":{ms},\"error\":{}}}",
                            e.to_json()
                        ));
                    }
                }
            }
            println!("{{\"ok\":{},\"passed\":{passed},\"failed\":{failed},\"tests\":[{}]}}",
                if failed == 0 { "true" } else { "false" }, entries.join(","));
            exit(if failed == 0 { 0 } else { fail_code.max(1) });
        }
        "fmt" => {
            let mut write = false;
            let mut check = false;
            let mut files: Vec<String> = Vec::new();
            for a in &args[2..] {
                match a.as_str() {
                    "--write" | "-w" => write = true,
                    "--check" => check = true,
                    other if other.starts_with('-') => { eprintln!("unknown option: {other}"); usage(); }
                    other => files.push(other.to_string()),
                }
            }
            if files.is_empty() { usage(); }
            if !write && !check && files.len() > 1 {
                fail(&AilError::new("E_ARGS", "ail fmt prints one file to stdout; use --write for several"));
            }
            let mut paths: Vec<PathBuf> = Vec::new();
            for f in &files {
                let p = PathBuf::from(f);
                if p.is_dir() { collect_ail_files(&p, &mut paths); }
                else if p.extension().and_then(|x| x.to_str()) == Some("ail") { paths.push(p); }
                else { fail(&AilError::new("E_ARGS", format!("not a .ail file or directory: {f}"))); }
            }
            paths.sort();
            paths.dedup();
            if paths.is_empty() { fail(&AilError::new("E_IO", "no .ail files found")); }
            let mut bad = 0usize;
            for p in &paths {
                let file = p.to_string_lossy().to_string();
                let src = match std::fs::read_to_string(p) {
                    Ok(s) => s,
                    Err(e) => fail(&AilError::new("E_IO", format!("cannot read {file}: {e}"))),
                };
                let plan = match parser::parse(&src) {
                    Ok(p) => p,
                    Err(msg) => fail(&AilError::new("E_PARSE", format!("{file}: {msg}"))),
                };
                let formatted = ast::format_plan_with_comments(&plan, &src);
                if check {
                    if formatted != src {
                        eprintln!("{}", AilError::new("E_FMT", format!("{file} is not canonically formatted")).to_json());
                        bad += 1;
                    }
                    continue;
                }
                if write {
                    if let Err(e) = std::fs::write(p, &formatted) { fail(&AilError::new("E_IO", format!("write {file}: {e}"))); }
                } else {
                    print!("{formatted}");
                }
            }
            exit(if bad > 0 { 1 } else { 0 });
        }
        "errors" => {
            let mut json_out = false;
            let mut filters: Vec<String> = Vec::new();
            for a in &args[2..] {
                if a == "--json" { json_out = true; }
                else if a == "-h" || a == "--help" { usage(); }
                else if a.starts_with('-') { fail(&AilError::new("E_ARGS", format!("unknown option for errors: {a}"))); }
                else { filters.push(a.clone()); }
            }
            for f in &filters {
                if errors::lookup(f).is_none() {
                    fail(&AilError::new("E_ARGS", format!("unknown error code: {f}")));
                }
            }
            let rows: Vec<&errors::ErrorInfo> = if filters.is_empty() {
                errors::ALL.iter().collect()
            } else {
                filters.iter().filter_map(|f| errors::lookup(f)).collect()
            };
            if json_out {
                let parts: Vec<String> = rows.iter().map(|e| format!(
                    "{{\"code\":{},\"exit_code\":{},\"category\":{},\"summary\":{}}}",
                    value::json_quote(e.code), e.exit_code, value::json_quote(e.category), value::json_quote(e.summary)
                )).collect();
                println!("[{}]", parts.join(","));
            } else {
                for e in rows {
                    println!("{:<14} {:<3} {:<10} {}", e.code, e.exit_code, e.category, e.summary);
                }
            }
            exit(0);
        }
        "repl" => {
            repl();
            exit(0);
        }
        _ => usage(),
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let q = dst.join(entry.file_name());
        if p.is_dir() { copy_dir_all(&p, &q)?; } else { std::fs::copy(&p, &q)?; }
    }
    Ok(())
}

fn cli_builtin(name: &str, args: Vec<Value>) -> Result<Value, AilError> {
    match stdlib::dispatch(name, &args, "cli", &HashMap::new()) {
        Some(r) => r,
        None => Err(AilError::new("E_ARGS", format!("internal: unknown builtin {name}"))),
    }
}

fn package_download(url: &str, path: &Path) -> Result<(), AilError> {
    let mut opts = BTreeMap::new();
    opts.insert("timeout_s".to_string(), Value::Int(60));
    let r = cli_builtin("http_download", vec![Value::str(url), Value::str(path.to_string_lossy().as_ref()), Value::map(opts)])?;
    let status = r.as_map_ref().and_then(|m| m.get("status")).and_then(|v| v.as_int()).unwrap_or(0);
    if status < 200 || status >= 400 {
        return Err(AilError::new("E_HTTP", format!("add: GET {url} returned HTTP {status}")));
    }
    Ok(())
}

fn package_sha256(path: &Path) -> Result<String, AilError> {
    let data = std::fs::read(path).map_err(|e| AilError::new("E_IO", format!("read {}: {e}", path.display())))?;
    let v = cli_builtin("sha256", vec![Value::bytes(data)])?;
    Ok(v.as_str_ref().map(|s| s.to_string()).unwrap_or_default())
}

fn package_find_entry(dir: &Path) -> Option<String> {
    let mut files = Vec::new();
    collect_ail_files(dir, &mut files);
    if files.is_empty() { return None; }
    let mut best: Option<(u8, usize, String)> = None;
    for f in &files {
        let rel = f.strip_prefix(dir).ok()?.to_string_lossy().replace('\\', "/");
        let name = f.file_name().and_then(|x| x.to_str()).unwrap_or("");
        let score = if name == "main.ail" { 0u8 } else if name == "lib.ail" { 1 } else { 2 };
        let comps = rel.split('/').count();
        let better = match &best { None => true, Some((bs, bc, _)) => (score, comps) < (*bs, *bc) };
        if better { best = Some((score, comps, rel)); }
    }
    let (score, _, rel) = best?;
    if score == 2 && files.len() != 1 { return None; }
    Some(rel)
}

fn package_extract(archive: &Path, dest: &Path) -> Result<(), AilError> {
    std::fs::create_dir_all(dest).map_err(|e| AilError::new("E_IO", format!("add: mkdir {}: {e}", dest.display())))?;
    let mut head = [0u8; 4];
    let n = std::fs::File::open(archive).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).unwrap_or(0);
    let is_zip = n >= 4 && &head[..4] == b"PK\x03\x04";
    let bname = if is_zip { "zip_extract" } else { "tar_extract" };
    cli_builtin(bname, vec![Value::str(archive.to_string_lossy().as_ref()), Value::str(dest.to_string_lossy().as_ref())])
        .map_err(|e| AilError::new("E_IO", format!("add: extract {}: {}", archive.display(), e.msg)))?;
    Ok(())
}

fn package_walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, Value>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return; };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|x| x.to_str()).unwrap_or("");
        if p.is_dir() {
            if name == "vendor" || name == "target" || name == ".git" || name.starts_with('.') { continue; }
            package_walk(&p, base, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("ail") || name == "ail.json" {
            if let Ok(rel) = p.strip_prefix(base) {
                if let Ok(data) = std::fs::read(&p) {
                    out.insert(rel.to_string_lossy().replace('\\', "/"), Value::bytes(data));
                }
            }
        }
    }
}

fn collect_ail_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() { collect_ail_files(&p, out); }
            else if p.extension().and_then(|x| x.to_str()) == Some("ail") { out.push(p); }
        }
    }
}

fn repl_json(v: &Value) -> String {
    if let Ok(s) = v.to_json() { return s; }
    if let Some(m) = v.as_map_ref() {
        let parts: Vec<String> = m.iter().map(|(k, val)| format!("{}:{}", value::json_quote(k), repl_json(val))).collect();
        return format!("{{{}}}", parts.join(","));
    }
    if let Some(xs) = v.as_list_ref() {
        let parts: Vec<String> = xs.iter().map(|x| repl_json(x)).collect();
        return format!("[{}]", parts.join(","));
    }
    value::json_quote(&v.display())
}

fn repl_needs_more(src: &str) -> bool {
    let b = src.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' { i += 2; continue; }
            if c == q { quote = None; }
            i += 1;
            continue;
        }
        match c {
            b'"' | b'\'' => quote = Some(c),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    depth > 0 || quote.is_some()
}

fn repl_has_assignment(line: &str) -> bool {
    let b = line.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' { i += 2; continue; }
            if c == q { quote = None; }
            i += 1;
            continue;
        }
        match c {
            b'"' | b'\'' => quote = Some(c),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' if depth == 0 => {
                let prev = if i > 0 { b[i - 1] } else { 0 };
                let next = if i + 1 < b.len() { b[i + 1] } else { 0 };
                if next != b'=' && next != b'>' && prev != b'=' && prev != b'<' && prev != b'>' && prev != b'!' {
                    return true;
                }
                if next == b'=' { i += 1; }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn repl() {
    use std::io::{BufRead, IsTerminal};
    use std::sync::Arc;
    let interactive = std::io::stdin().is_terminal();
    let stdin = std::io::stdin();
    let mut env: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    let mut node_sources: Vec<String> = Vec::new();
    let empty_holes: HashMap<String, Value> = HashMap::new();
    loop {
        if interactive { eprint!("ail> "); let _ = std::io::stderr().flush(); }
        let mut line = String::new();
        match stdin.lock().read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let first = line.trim();
        if first.is_empty() { continue; }
        if first.starts_with(':') {
            match first {
                ":q" | ":quit" | ":exit" => break,
                ":help" => {
                    println!("{}", value::json_quote("commands: :help :env :plan :reset :quit; input: assignment `name = expr` / `name: type = expr` or expression (unclosed (), [], {} or strings continue on the next line with ...>)"));
                }
                ":env" => {
                    let parts: Vec<String> = env.iter().map(|(k, v)| format!("{}:{}", value::json_quote(k), repl_json(v))).collect();
                    println!("{{{}}}", parts.join(","));
                }
                ":plan" => {
                    println!("{}", value::json_quote(&node_sources.join("\n")));
                }
                ":reset" => { env.clear(); node_sources.clear(); }
                other => { eprintln!("{}", AilError::new("E_ARGS", format!("unknown repl command {other}")).to_json()); }
            }
            continue;
        }
        let mut buf = first.to_string();
        while repl_needs_more(&buf) {
            if interactive { eprint!("...> "); let _ = std::io::stderr().flush(); }
            let mut cont = String::new();
            match stdin.lock().read_line(&mut cont) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => break,
            }
            buf.push('\n');
            buf.push_str(cont.trim_end_matches('\n').trim_end_matches('\r'));
        }
        let line = buf.trim();
        // Assignment only when there is a top-level single `=` (ignoring ==, =>, <=, >=, !=).
        let is_assignment = repl_has_assignment(line);
        let (name_opt, expr, contract) = if is_assignment {
            match parser::parse(&format!("{line}\n")).ok().and_then(|p| {
                if p.nodes.len() == 1 { p.nodes.into_iter().next() } else { None }
            }) {
                Some(n) => (Some(n.name), n.expr, n.contract),
                None => {
                    eprintln!("{}", AilError::new("E_PARSE", format!("cannot parse assignment: {line}")).to_json());
                    continue;
                }
            }
        } else {
            match parser::parse(&format!("__repl = {line}\n")).ok().and_then(|p| p.nodes.into_iter().next()) {
                Some(n) => (None, n.expr, None),
                None => {
                    eprintln!("{}", AilError::new("E_PARSE", format!("cannot parse: {line}")).to_json());
                    continue;
                }
            }
        };
        let globals = Arc::new(env.clone());
        match eval::eval_expr_top(&expr, &globals, &[], "repl", &empty_holes) {
            Ok(v) => {
                if let Some(ct) = &contract {
                    if !ct.matches(&v) {
                        eprintln!("{}", AilError::new("E_CONTRACT", format!("value violates contract {}", ct.show())).with_node("repl").to_json());
                        continue;
                    }
                }
                if let Some(n) = &name_opt {
                    env.insert(n.clone(), v.clone());
                    node_sources.push(line.to_string());
                    println!("{{\"name\":{},\"value\":{}}}", value::json_quote(n), repl_json(&v));
                } else {
                    println!("{}", repl_json(&v));
                }
            }
            Err(e) => eprintln!("{}", e.to_json()),
        }
    }
}
