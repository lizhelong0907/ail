use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn bin() -> &'static str { env!("CARGO_BIN_EXE_ail") }

fn tmp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("ail-test-{}-{}-{}", std::process::id(), tag, n));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

static PORT_NEXT: AtomicUsize = AtomicUsize::new(0);

/// Allocate `n` consecutive TCP ports from a per-process window (no overlap between tests that run
/// in parallel in the same test binary, and outside the ranges used by the remaining fixed-port tests).
fn alloc_ports(n: usize) -> Vec<u16> {
    // Stay below the Linux ephemeral range (32768-60999): fixtures that bind inside it can lose a
    // port to an outbound client connection from another test running at the same time.
    let base = 15000usize + (std::process::id() as usize % 100) * 130;
    let start = PORT_NEXT.fetch_add(n, Ordering::SeqCst);
    (0..n).map(|k| (base + start + k) as u16).collect()
}

/// Kills and reaps spawned fixture processes when dropped (including on test panic).
struct ChildGuard(Vec<std::process::Child>);

impl ChildGuard {
    fn new() -> ChildGuard { ChildGuard(Vec::new()) }
    fn spawn_py(&mut self, args: Vec<String>) {
        let c = Command::new("python3").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
        self.0.push(c);
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        for c in self.0.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    }
}

fn wait_ports(ports: &[u16], label: &str) {
    for &p in ports {
        let mut ok = false;
        for _ in 0..200 {
            if std::net::TcpStream::connect(("127.0.0.1", p)).is_ok() { ok = true; break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ok, "{label} fixture on {p} did not start");
    }
}

/// Wait for a spawned AIL server to print its readiness line on stdout (does not open a TCP
/// connection, so it cannot consume an accept slot from a bounded accept loop).
fn wait_ready_line(child: &mut std::process::Child, want: &str) {
    let stdout = child.stdout.take().expect("child stdout piped");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead;
        let mut r = std::io::BufReader::new(stdout);
        let mut line = String::new();
        let _ = r.read_line(&mut line);
        let _ = tx.send(line);
        let mut rest = String::new();
        let _ = std::io::Read::read_to_string(&mut r, &mut rest);
    });
    let line = rx.recv_timeout(std::time::Duration::from_secs(15)).expect("server readiness line timed out");
    assert!(line.contains(want), "server readiness line: {line:?}");
}

fn write_plan(dir: &Path, src: &str) -> PathBuf {
    let p = dir.join("plan.ail");
    fs::write(&p, src).unwrap();
    p
}

/// Cap concurrent `ail build` invocations (each spawns a rustc that uses ~0.6–1.5 GB) so the
/// full suite stays below the 8G memory cap even with 18 test threads running AOT tests.
static BUILD_SLOTS: std::sync::Mutex<usize> = std::sync::Mutex::new(5);
static BUILD_CV: std::sync::Condvar = std::sync::Condvar::new();

struct BuildSlot;
impl Drop for BuildSlot {
    fn drop(&mut self) {
        let mut n = BUILD_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        *n += 1;
        BUILD_CV.notify_one();
    }
}

fn acquire_build_slot() -> BuildSlot {
    let mut n = BUILD_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    while *n == 0 { n = BUILD_CV.wait(n).unwrap_or_else(|e| e.into_inner()); }
    *n -= 1;
    BuildSlot
}

fn run(args: &[&str]) -> (i32, String, String) {
    let _slot = if args.first() == Some(&"build") { Some(acquire_build_slot()) } else { None };
    let out = Command::new(bin()).args(args).output().expect("spawn ail");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn plan_graph_runs_independent_nodes_in_parallel() {
    let dir = tmp_dir("parallel");
    let plan = write_plan(&dir, r#"
a = sleep_ms(250)
b = sleep_ms(250)
c = verify(true == true, "ok")
"#);
    let t0 = Instant::now();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    let ms = t0.elapsed().as_millis();
    assert_eq!(code, 0, "stderr: {err}");
    assert!(ms < 480, "two independent 250ms nodes should overlap, took {ms}ms");
}

#[test]
fn contract_pass_fail_and_exit_code() {
    let dir = tmp_dir("contract");
    let good = write_plan(&dir, "x: number = 1 + 2\ny: list<number> = [1, 2, 3]\n");
    let (code, _, err) = run(&["run", good.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    let bad = dir.join("bad.ail");
    fs::write(&bad, "x: number = \"nope\"\n").unwrap();
    // Literal mismatches are caught statically now.
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 15, "stderr: {err}");
    assert!(err.contains("E_STATIC") && err.contains("\"node\":\"x\""), "stderr: {err}");

    // A value whose kind cannot be inferred is caught at runtime with E_CONTRACT.
    let runtime_bad = dir.join("runtime_bad.ail");
    fs::write(&runtime_bad, "m = parse_json(\"{\\\"k\\\": \\\"s\\\"}\")\nx: number = get(m, \"k\")\n").unwrap();
    let (code, _, err) = run(&["run", runtime_bad.to_str().unwrap()]);
    assert_eq!(code, 10, "stderr: {err}");
    assert!(err.contains("E_CONTRACT"), "stderr: {err}");
}

#[test]
fn record_and_optional_contracts() {
    let dir = tmp_dir("record");
    let ok = write_plan(&dir, "p: record{x: number, y: string} = {x: 1, y: \"a\"}\nmaybe: number? = nil\n");
    let (code, _, err) = run(&["run", ok.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    let bad = dir.join("bad.ail");
    fs::write(&bad, "p: record{x: number} = {x: \"s\"}\n").unwrap();
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 15, "literal record field mismatch is now E_STATIC, stderr: {err}");
    assert!(err.contains("E_STATIC") && err.contains("at field `x`"), "stderr: {err}");
}

#[test]
fn static_checks_contract_shapes() {
    let dir = tmp_dir("shapes");
    let ok = write_plan(&dir, r#"
type Point = record{x: number, y: number}
type Shape = record{kind: string, at: Point} | record{kind: string, r: number}
p: record{x: number} = {x: 1, extra: 2}
ps: list<record{x: number}> = [{x: 1}, {x: 2}]
s1: Shape = {kind: "dot", at: {x: 1, y: 2}}
s2: Shape = {kind: "circle", r: 5}
m: map<string, number> = {a: 1, b: 2}
maybe: number? = nil
maybe2: number? = 3
mixed: list<number | string> = [1, "a"]
"#);
    let (code, _, err) = run(&["check", ok.to_str().unwrap()]);
    assert_eq!(code, 0, "valid shapes must pass: {err}");

    let cases: Vec<(&str, &str)> = vec![
        ("p: record{x: number, y: string} = {x: 1, y: 2}\n", "at field `y`"),
        ("p: record{x: number, y: number} = {x: 1}\n", "missing field `y`"),
        ("xs: list<number> = [1, \"a\"]\n", "at item 2"),
        ("ps: list<record{x: number}> = [{x: 1}, {x: \"s\"}]\n", "at item 2"),
        ("s: string | number = true\n", "union"),
        ("o: number? = \"s\"\n", "contract number wants number"),
        ("m: map<string, number> = {a: 1, b: \"s\"}\n", "at key `b`"),
        ("m: map<number, number> = {a: 1}\n", "map keys must be strings"),
        ("type Point = record{x: number, y: number}\ntype Line = record{a: Point, b: Point}\nl: Line = {a: {x: 1, y: 2}, b: {x: 3, y: \"z\"}}\n", "at field `b`"),
    ];
    for (i, (src, want)) in cases.iter().enumerate() {
        let f = dir.join(format!("bad{i}.ail"));
        fs::write(&f, src).unwrap();
        let (code, out, _) = run(&["check", f.to_str().unwrap()]);
        assert_eq!(code, 15, "case {i} should be E_STATIC: {out}");
        assert!(out.contains("E_STATIC") && out.contains(want), "case {i} want `{want}`, got: {out}");
    }
}

#[test]
fn static_checks_contract_shape_through_node_references() {
    let dir = tmp_dir("shaperefs");
    let ok = write_plan(&dir, r#"
type Point = record{x: number, y: number}
a: list<number> = [1, 2]
b: list<number> | list<string> = a
p: record{x: number, y: number} = {x: 1, y: 2}
m: map<string, number> = p
o: string? = nil
r: record{x: string?} = {x: o}
pt: Point = {x: 1, y: 2}
pt2: Point? = pt
print(len(b), len(m), len(r), pt2)
"#);
    let (code, _, err) = run(&["check", ok.to_str().unwrap()]);
    assert_eq!(code, 0, "compatible node references must pass: {err}");
    let cases: Vec<(&str, &str)> = vec![
        ("a: list<number> = [1, 2]\nb: list<string> = a\n", "element"),
        ("p: record{x: number, y: string} = {x: 1, y: \"a\"}\nq: record{x: string, y: string} = p\n", "at field `x`"),
        ("p: record{x: number} = {x: 1}\nq: record{x: number, y: string} = p\n", "missing field `y`"),
        ("p: record{x: number, y: string} = {x: 1, y: \"a\"}\nm: map<string, string> = p\n", "at key `x`"),
        ("m: map<string, number> = {a: 1}\nn: map<string, string> = m\n", "value: contract string wants string, expression is number"),
        ("a: number | nil = nil\nb: string? = a\n", "cannot accept a value of type number | nil"),
        ("type P = record{x: number}\np: P = {x: 1}\nq: record{x: string} = p\n", "at field `x`"),
        ("a: list<number> = [1]\nb: list<string> = a\n", "contract list<string> element"),
    ];
    for (i, (src, want)) in cases.iter().enumerate() {
        let f = dir.join(format!("badref{i}.ail"));
        fs::write(&f, src).unwrap();
        let (code, out, _) = run(&["check", f.to_str().unwrap()]);
        assert_eq!(code, 15, "case {i} should be E_STATIC: {out}");
        assert!(out.contains("E_STATIC") && out.contains(want), "case {i} want `{want}`, got: {out}");
    }
    // the same errors are caught at run time too (exit 15, before execution)
    let bad = dir.join("badref0.ail");
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 15, "run must also reject at check time: {err}");
}

#[test]
fn verify_failure_is_exit_10() {
    let dir = tmp_dir("verify");
    let plan = write_plan(&dir, "ok = verify(1 == 2, \"one is not two\")\n");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 10);
    assert!(err.contains("E_VERIFY") && err.contains("one is not two"), "stderr: {err}");
}

#[test]
fn hole_requires_resolution_and_checks_contract() {
    let dir = tmp_dir("hole");
    let plan = write_plan(&dir, "answer: number = ?{number}\nok = verify(answer == 42, \"answer is 42\")\n");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 13);
    assert!(err.contains("E_HOLE"), "stderr: {err}");

    let holes = dir.join("holes.json");
    fs::write(&holes, r#"{"answer": 42}"#).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap(), "--holes", holes.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    let wrong = dir.join("wrong.json");
    fs::write(&wrong, r#"{"answer": "forty-two"}"#).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap(), "--holes", wrong.to_str().unwrap()]);
    assert_eq!(code, 10, "stderr: {err}");
    assert!(err.contains("E_CONTRACT"), "stderr: {err}");
}

#[test]
fn check_reports_static_errors_as_json_exit_15() {
    let dir = tmp_dir("static");
    let good = write_plan(&dir, "a = 1\nb = a + 1\n");
    let (code, out, _) = run(&["check", good.to_str().unwrap()]);
    assert_eq!(code, 0);
    assert!(out.contains("\"ok\":true"), "stdout: {out}");

    let bad = dir.join("bad.ail");
    fs::write(&bad, "a = unknown_thing + 1\n").unwrap();
    let (code, out, _) = run(&["check", bad.to_str().unwrap()]);
    assert_eq!(code, 15);
    assert!(out.contains("E_STATIC") && out.contains("unknown_thing"), "stdout: {out}");

    let dup = dir.join("dup.ail");
    fs::write(&dup, "a = 1\na = 2\n").unwrap();
    let (code, out, _) = run(&["check", dup.to_str().unwrap()]);
    assert_eq!(code, 15);
    assert!(out.contains("duplicate node"), "stdout: {out}");
}

#[test]
fn glob_read_write_json_dataflow() {
    let dir = tmp_dir("dataflow");
    fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    fs::write(dir.join("b.txt"), "three\n").unwrap();
    fs::write(dir.join("c.md"), "ignore\n").unwrap();
    let plan = write_plan(&dir, r#"
root = dir
files: list<string> = glob("**/*.txt", {root: root})
rows = map(files, fn(f) => {file: f, n: len(lines(read_file(f)))})
report = join_path(root, "report.json")
written = write_file(report, json(rows))
back = parse_json(read_file(written))
total: number = fold(map(back, fn(r) => r["n"]), 0, fn(acc, x) => acc + x)
v1 = verify(len(back) == 2, "two txt files")
v2 = verify(total == 3, "three lines in total")
"#);
    let src = fs::read_to_string(&plan).unwrap().replace("root = dir", &format!("root = {:?}", dir.to_str().unwrap()));
    fs::write(&plan, src).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let report = fs::read_to_string(dir.join("report.json")).unwrap();
    assert!(report.contains("a.txt") && report.contains("b.txt") && !report.contains("c.md"), "report: {report}");
}

#[test]
fn lambdas_filter_fold_indexing_and_parse_json() {
    let dir = tmp_dir("lambdas");
    let plan = write_plan(&dir, r#"
xs = [1, 2, 3, 4, 5, 6]
evens = filter(xs, fn(x) => x % 2 == 0)
sq = map(evens, fn(x) => x * x)
total: number = fold(sq, 0, fn(acc, x) => acc + x)
v1 = verify(total == 56, "4+16+36 = 56")
v2 = verify(xs[0] == 1, "indexing works")
obj = parse_json("{\"a\": {\"b\": 7}}")
v3 = verify(obj["a"]["b"] == 7, "nested json")
m = {k: "v"}
v4 = verify(get(m, "k") == "v" && get(m, "missing") == nil, "map get")
v5 = verify(has(m, "k") && len(keys(m)) == 1, "keys/has")
s = join(",", map(["a", "b"], fn(x) => upper(x)))
v6 = verify(s == "A,B", "join/upper")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn resolve_cycle_is_detected() {
    let dir = tmp_dir("cycle");
    let plan = write_plan(&dir, "a = b + 1\nb = a + 1\n");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("E_CYCLE"), "stderr: {err}");
}

#[test]
fn trace_records_provenance() {
    let dir = tmp_dir("trace");
    let plan = write_plan(&dir, "a = 1\nb: number = a + 1\n");
    let trace = dir.join("trace.jsonl");
    let (code, _, err) = run(&["run", plan.to_str().unwrap(), "--trace", trace.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let body = fs::read_to_string(&trace).unwrap();
    assert!(body.contains("\"node\":\"a\"") && body.contains("\"node\":\"b\""));
    assert!(body.contains("\"deps\":[\"a\"]") && body.contains("\"contract\":true"));
}

#[test]
fn profile_summarizes_trace_and_flags_bad_lines() {
    let dir = tmp_dir("profile");
    let plan = write_plan(&dir, "slow = when sleep_ms(30) { _ => 1 }\nfast = 1\ntotal = slow + fast\n");
    let trace = dir.join("trace.jsonl");
    let (code, _, err) = run(&["run", plan.to_str().unwrap(), "--trace", trace.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, out, err) = run(&["profile", trace.to_str().unwrap()]);
    assert_eq!(code, 0, "profile stderr: {err}");
    assert!(out.contains("profile ") && out.contains("total_ms") && out.contains("slow"), "stdout: {out}");
    let slow_line = out.lines().find(|l| l.trim_end().ends_with("slow")).unwrap_or("");
    let slow_ms: u64 = slow_line.split_whitespace().next().and_then(|t| t.parse().ok()).unwrap_or(0);
    assert!(slow_ms >= 30, "slow should be top by total ms: {out}");
    let (code, out, err) = run(&["profile", trace.to_str().unwrap(), "--json", "-n", "1"]);
    assert_eq!(code, 0, "profile json stderr: {err}");
    assert!(out.contains("\"node\":\"slow\"") && out.contains("\"calls\":1") && out.contains("\"contract_failures\":0") && !out.contains("\"node\":\"fast\""), "json: {out}");
    let (code, _, err) = run(&["profile", dir.join("missing.jsonl").to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("E_IO"), "stderr: {err}");
    let bad = dir.join("bad.jsonl");
    fs::write(&bad, "{\"node\":\"x\",\"ms\":1}\n{not json}\n").unwrap();
    let (code, _, err) = run(&["profile", bad.to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("E_PARSE") && err.contains("bad.jsonl:2"), "stderr: {err}");
}

#[test]
fn dns_resolve_mx_srv_txt_records_and_tcp_fallback() {
    let dir = tmp_dir("dnsrec");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fake = manifest.join("tests/fixtures/dns_fake.py");
    let port: u16 = alloc_ports(1)[0];
    let spawn_srv = || Command::new("python3").args([fake.to_str().unwrap(), &port.to_string()])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut c1 = spawn_srv();
    let mut ok = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() { ok = true; break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ok, "dns fixture did not start");
    let src = r#"# --- dns MX/SRV/TXT + CNAME following + TCP truncation fallback ---
a = net_resolve("example.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "A"})
aaaa = net_resolve("example.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "AAAA"})
mx = net_resolve("example.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "MX"})
srv = net_resolve("_sip._tcp.example.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "SRV"})
txt = net_resolve("example.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "TXT"})
txt2 = net_resolve("long.example.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "TXT"})
alias = net_resolve("alias.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "A"})
alias2 = net_resolve("alias2.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "A"})
alias2mx = net_resolve("alias2mx.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "MX"})
big = net_resolve("big.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "A"})
miss = attempt(fn() => net_resolve("missing.test", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "MX"}), e => e["code"])
ipl = attempt(fn() => net_resolve("203.0.113.9", {server: "127.0.0.1", port: __P__, timeout_ms: 3000, type: "MX"}), e => e["code"])
v = verify(a == ["203.0.113.7"] and aaaa == ["2001:db8::7"] and mx == [{preference: 10, exchange: "mail1.example.test"}, {preference: 20, exchange: "mail.example.test"}] and srv == [{priority: 5, weight: 10, port: 5060, target: "sip.example.test"}, {priority: 10, weight: 0, port: 5061, target: "sip2.example.test"}] and txt == ["v=spf1 -all"] and txt2 == ["part1part2"] and alias == ["203.0.113.7"] and alias2 == ["203.0.113.7"] and alias2mx == [{preference: 10, exchange: "mail1.example.test"}, {preference: 20, exchange: "mail.example.test"}] and big == ["198.51.100.9"] and miss == "E_NET" and ipl == "E_NET", "dns MX/SRV/TXT + CNAME + TCP fallback")
print("dns-ok", v)
"#.replace("__P__", &port.to_string());
    let plan = dir.join("dnsrec.ail");
    fs::write(&plan, src).unwrap();
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    let _ = c1.kill(); let _ = c1.wait();
    assert_eq!(code, 0, "dns records interp stderr: {err}");
    assert!(out.contains("dns-oktrue"), "interp stdout: {out}");
    // AOT parity
    let mut c2 = spawn_srv();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let bin = dir.join("dnsrec_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "dns records build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    let _ = c2.kill(); let _ = c2.wait();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), out, "interp and AOT output differ");
}

#[test]
fn parse_and_runtime_errors_are_json() {
    let dir = tmp_dir("errors");
    let p = write_plan(&dir, "x = = 1\n");
    let (code, _, err) = run(&["run", p.to_str().unwrap()]);
    assert_eq!(code, 13);
    assert!(err.contains("E_PARSE"), "stderr: {err}");
}

#[test]
fn sh_builtin_captures_output() {
    let dir = tmp_dir("sh");
    let plan = write_plan(&dir, r#"
r = sh("echo hello")
v1 = verify(r["code"] == 0, "exit 0")
v2 = verify(trim(r["out"]) == "hello", "captured stdout")
v3 = verify(r["err"] == "", "empty stderr")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn example_scan_report_and_hole_plan_run() {
    let root = env!("CARGO_MANIFEST_DIR");
    let scan = format!("{root}/examples/scan_report.ail");
    let (code, _, err) = run(&["run", &scan]);
    assert_eq!(code, 0, "scan_report stderr: {err}");

    let hole = format!("{root}/examples/hole_plan.ail");
    let values = format!("{root}/examples/hole_values.json");
    let (code, _, err) = run(&["run", &hole, "--holes", &values]);
    assert_eq!(code, 0, "hole_plan stderr: {err}");
    let (code, _, err) = run(&["run", &hole]);
    assert_eq!(code, 13, "hole without values stderr: {err}");
    assert!(err.contains("E_HOLE"), "stderr: {err}");
}

#[test]
fn when_pattern_dispatch_guards_and_typed_bindings() {
    let dir = tmp_dir("when");
    let plan = write_plan(&dir, r#"
classify = fn(n) => when n {
  0 => "zero",
  x: number if x > 0 => "pos",
  x => "neg"
}
a = classify(0)
b = classify(5)
c = classify(-3)
ok1 = verify(a == "zero" && b == "pos" && c == "neg", "classify")

sum = when [10, 20] {
  [] => 0,
  [x] => x,
  [x, y] => x + y,
  _ => -1
}
ok2 = verify(sum == 30, "list destructure")

labeled = when {name: "ail", n: 1} {
  {name: n, extra: _} => "bad",
  {name: n, n: k} => n + str(k)
}
ok3 = verify(labeled == "ail1", "map pattern: " + labeled)

nested = when [1, [2, 3]] {
  [x, [y, z]] => x + y + z
  _ => 0
}
ok4 = verify(nested == 6, "nested patterns")

fallthrough = when "x" {
  n: number => n,
  s: string => "str:" + s,
  _ => "other"
}
ok5 = verify(fallthrough == "str:x", "typed binding fallthrough")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    let bad_static = dir.join("nomatch_static.ail");
    fs::write(&bad_static, "x = when 7 { 0 => 1 }\n").unwrap();
    let (code, _, err) = run(&["run", bad_static.to_str().unwrap()]);
    assert_eq!(code, 15, "literal when with no matching arm should be E_STATIC, stderr: {err}");
    assert!(err.contains("E_STATIC"), "stderr: {err}");

    let bad = dir.join("nomatch.ail");
    fs::write(&bad, "n = int(\"7\")\nx = when n { 0 => 1 }\n").unwrap();
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("E_MATCH"), "stderr: {err}");
}

#[test]
fn fold_numeric_specialization_preserves_order_and_fallback() {
    let dir = tmp_dir("foldspec");
    let plan = write_plan(&dir, r#"
xs = [10, 3, 2]
sub: number = fold(xs, 20, fn(acc, x) => acc - x)
div: number = fold(xs, 120, fn(acc, x) => acc / x)
mul: number = fold(xs, 1, fn(acc, x) => acc * x)
swapped: number = fold([1, 2, 3], 0, fn(acc, x) => x + acc)
words = fold(["a", "b"], "", fn(acc, x) => acc + x)
ok = verify(sub == 5 && div == 2 && mul == 60 && swapped == 6 && words == "ab", "fold semantics")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn bare_nodes_lambda_sugar_and_list_builtins() {
    let dir = tmp_dir("sugar");
    let plan = write_plan(&dir, r#"
make = mkdir(join_path("/tmp", "ail-sugar-test"))
f = write_file(join_path(make, "x.txt"), "a\n\nb\n")
verify(count_lines(read_file(f)) == 2, "two non-empty lines")
xs = [3, 1, 2]
verify(sum(xs) == 6 && min(xs) == 1 && max(xs) == 3, "aggregates")
verify(sort(xs) == [1, 2, 3] && rev(xs) == [2, 1, 3], "sort/rev")
verify(count([1, 2, 1], 1) == 2, "count")
dbl = x => x * 2
add = (a, b) => a + b
verify(map(xs, dbl) == [6, 2, 4], "single-param sugar")
verify(fold(xs, 0, add) == 6, "two-param sugar")
verify(any(xs, x => x > 2) && !all(xs, x => x > 2), "any/all")
print("sugar ok")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let _ = fs::remove_dir_all("/tmp/ail-sugar-test");
}

#[test]
fn effect_conflict_detected_and_resolved_by_data_dependency() {
    let dir = tmp_dir("effects");
    let conflict = write_plan(&dir, r#"
a = write_file("/tmp/ail-conflict.txt", "1")
b = write_file("/tmp/ail-conflict.txt", "2")
"#);
    let (code, out, _) = run(&["check", conflict.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out}");
    assert!(out.contains("E_EFFECT") && out.contains("writes"), "stdout: {out}");

    let ordered = dir.join("ordered.ail");
    fs::write(&ordered, r#"
a = write_file("/tmp/ail-conflict.txt", "1")
b = write_file("/tmp/ail-conflict.txt", read_file(a))
v = verify(read_file(b) == "1", "second write depends on the first")
"#).unwrap();
    let (code, _, err) = run(&["run", ordered.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let _ = fs::remove_file("/tmp/ail-conflict.txt");
}

#[test]
fn resolve_cmd_fills_hole_verifies_and_caches() {
    let dir = tmp_dir("resolver");
    let plan = write_plan(&dir, "answer: number = ?{number}\nok = verify(answer == 42, \"resolved\")\n");
    let cache = dir.join("cache.json");
    let resolver = format!("sh {}/examples/hole_resolver.sh", env!("CARGO_MANIFEST_DIR"));
    let (code, _, err) = run(&["run", plan.to_str().unwrap(), "--holes", cache.to_str().unwrap(), "--resolve-cmd", &resolver]);
    assert_eq!(code, 0, "stderr: {err}");
    let saved = fs::read_to_string(&cache).unwrap();
    assert!(saved.contains("\"answer\":42"), "cache: {saved}");

    // Second run uses the cache only.
    let (code, _, err) = run(&["run", plan.to_str().unwrap(), "--holes", cache.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    // Resolver returning a value that violates the contract is rejected.
    let (code, _, err) = run(&["run", plan.to_str().unwrap(), "--resolve-cmd", "echo '\"nope\"'"]);
    assert_eq!(code, 10, "stderr: {err}");
    assert!(err.contains("E_CONTRACT"), "stderr: {err}");
}

#[test]
fn read_write_json_roundtrip() {
    let dir = tmp_dir("jsonio");
    let plan = write_plan(&dir, r#"
root = mkdir(join_path("/tmp", "ail-jsonio-test"))
p = write_json(join_path(root, "x.json"), {a: 1, b: [2, 3], s: "ok"})
back = read_json(p)
verify(back["a"] == 1 && sum(back["b"]) == 5 && back["s"] == "ok", "json roundtrip")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let _ = fs::remove_dir_all("/tmp/ail-jsonio-test");
}

#[test]
fn http_get_and_post_against_local_server() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = if req.starts_with("POST") { "posted-ok" } else { "hello-http" };
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    let dir = tmp_dir("http");
    let plan = write_plan(&dir, &format!(r#"
g = http_get("http://{addr}/")
p = http_post("http://{addr}/echo", "ping")
ok1 = verify(g["status"] == 200 && g["body"] == "hello-http", "http_get")
ok2 = verify(p["status"] == 200 && p["body"] == "posted-ok", "http_post")
"#));
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    server.join().unwrap();
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn bytecode_vm_closures_and_higher_order_calls() {
    let dir = tmp_dir("vm");
    let plan = write_plan(&dir, r#"
offset = 10
square = x => x * x
sum_sq = fold([1, 2, 3], 0, (acc, x) => acc + square(x))
verify(sum_sq == 14, "nested lambda call")
compose = (f, x) => f(x)
verify(compose(square, 4) == 16, "lambda value called from lambda")
make = a => (b => a + b)
add5 = make(5)
verify(add5(7) == 12, "closure captures local from outer lambda")
with_global = x => x + offset
verify(map([1, 2], with_global) == [11, 12], "global capture")
flags = [x => x > 1 && x < 4, x => x == 0 || x == 2]
verify(flags[0](2) && !flags[0](5) && flags[1](0) && flags[1](2), "short-circuit && ||")
verify(map([1, 2], x => {v: x * 2}) == [{v: 2}, {v: 4}], "map literal in lambda")
classify = x => when x { 0 => "zero", _ => "other" }
verify(map([0, 1], classify) == ["zero", "other"], "when falls back to interpreter")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn errors_carry_line_numbers() {
    let dir = tmp_dir("lines");
    let bad = dir.join("contract.ail");
    fs::write(&bad, "a = 1\n\nb: number = \"nope\"\n").unwrap();
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 15);
    assert!(err.contains("\"node\":\"b\"") && err.contains("\"line\":3"), "stderr: {err}");

    let static_bad = dir.join("static.ail");
    fs::write(&static_bad, "ok = 1\nmissing = ghost + 1\n").unwrap();
    let (code, out, _) = run(&["check", static_bad.to_str().unwrap()]);
    assert_eq!(code, 15);
    assert!(out.contains("\"line\":2"), "stdout: {out}");
}

#[test]
fn exact_integers_beyond_f64_precision() {
    let dir = tmp_dir("ints");
    let plan = write_plan(&dir, r#"
big = 1000000000 * 1000000000
v1 = verify(big == 1000000000000000000, "i64 multiplication is exact")
edge = verify(9007199254740993 == 9007199254740992 + 1, "2^53+1 stays exact")
sqsum = fold(range(0, 1000000), 0, (acc, x) => acc + x * x)
v2 = verify(sqsum == 333332833333500000, "sum of squares to 1e6 is exact")
v3 = verify(sum(range(0, 1000001)) == 500000500000, "sum is exact and fast")
v4 = verify(7 / 2 == 3.5 && 8 / 2 == 4 && type(8 / 2) == "number", "division rules")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn collection_helpers_and_large_sort() {
    let dir = tmp_dir("coll");
    let plan = write_plan(&dir, r#"
words = ["bb", "a", "ccc", "dd"]
by_len = sort_by(words, w => len(w))
v1 = verify(by_len == ["a", "bb", "dd", "ccc"], "sort_by len")
v2 = verify(find([1, 2, 3], x => x > 1) == 2 && find([1], x => x > 5) == nil, "find")
v3 = verify(find_index([4, 5, 6], x => x == 6) == 2 && find_index([4], x => x == 9) == -1, "find_index")
v4 = verify(flat_map([1, 2], x => [x, x * 10]) == [1, 10, 2, 20], "flat_map")
v5 = verify(zip([1, 2, 3], ["a", "b"]) == [[1, "a"], [2, "b"]], "zip")
v6 = verify(uniq([1, 2, 1, 3, 2]) == [1, 2, 3], "uniq")
v7 = verify(slice([10, 20, 30, 40], 1, 3) == [20, 30] && slice([1], 5, 9) == [], "slice")
v8 = verify(replace("a-b-c", "-", "+") == "a+b+c", "replace")
rev_big = rev(range(0, 5000))
sorted_big = sort(rev_big)
v9 = verify(sorted_big[0] == 0 && sorted_big[4999] == 4999, "sort 5000 items")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn static_contract_kind_check_and_unbound_suggestion() {
    let dir = tmp_dir("static_kind");
    let bad = dir.join("kind.ail");
    fs::write(&bad, "count: string = 42\n").unwrap();
    let (code, out, _) = run(&["check", bad.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out}");
    assert!(out.contains("contract string wants string, expression is number"), "stdout: {out}");

    let hole_bad = dir.join("hole.ail");
    fs::write(&hole_bad, "x: number = ?{string}\n").unwrap();
    let (code, out, _) = run(&["check", hole_bad.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out}");
    assert!(out.contains("E_STATIC"), "stdout: {out}");

    let typo = dir.join("typo.ail");
    fs::write(&typo, "counter = 1\ntotal = countr + 1\n").unwrap();
    let (code, out, _) = run(&["check", typo.to_str().unwrap()]);
    assert_eq!(code, 15);
    assert!(out.contains("did you mean `counter`?"), "stdout: {out}");
}

#[test]
fn env_and_cwd_builtins() {
    let dir = tmp_dir("env");
    let plan = write_plan(&dir, r#"
v = env("AIL_TEST_VAR")
missing = env("AIL_TEST_MISSING_XYZ")
fallback = env("AIL_TEST_MISSING_XYZ", "default")
here = cwd()
v1 = verify(v == "hello" && missing == nil && fallback == "default", "env")
v2 = verify(contains(here, "/"), "cwd is a path")
"#);
    let out = Command::new(bin()).args(["run", plan.to_str().unwrap()]).env("AIL_TEST_VAR", "hello").output().unwrap();
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn use_imports_plans_and_detects_cycles() {
    let dir = tmp_dir("use");
    fs::write(dir.join("lib.ail"), "double = x => x * 2\n").unwrap();
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub/inner.ail"), "use \"../lib.ail\"\nquad = x => double(double(x))\n").unwrap();
    let main = dir.join("main.ail");
    fs::write(&main, "use \"sub/inner.ail\"\nverify(quad(3) == 12, \"nested use works\")\nverify(double(5) == 10, \"lib node visible\")\n").unwrap();
    let (code, _, err) = run(&["run", main.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, out, _) = run(&["check", main.to_str().unwrap()]);
    assert_eq!(code, 0, "stdout: {out}");

    // cycle
    fs::write(dir.join("a.ail"), "use \"b.ail\"\nx = 1\n").unwrap();
    fs::write(dir.join("b.ail"), "use \"a.ail\"\ny = 2\n").unwrap();
    let (code, _, err) = run(&["run", dir.join("a.ail").to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("E_IMPORT") && err.contains("cycle"), "stderr: {err}");

    // missing file
    let missing = dir.join("missing.ail");
    fs::write(&missing, "use \"nope.ail\"\nz = 3\n").unwrap();
    let (code, _, err) = run(&["run", missing.to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("E_IO"), "stderr: {err}");
}

#[test]
fn resolver_confidence_and_source_land_in_trace() {
    let dir = tmp_dir("conf");
    let plan = write_plan(&dir, "answer: number = ?{number}\nverify(answer == 42, \"confident answer\")\n");
    let trace = dir.join("trace.jsonl");
    let cmd = "echo '{\"value\": 42, \"confidence\": 0.8, \"source\": \"stub-model\"}'";
    let (code, _, err) = run(&["run", plan.to_str().unwrap(), "--resolve-cmd", cmd, "--trace", trace.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let body = fs::read_to_string(&trace).unwrap();
    assert!(body.contains("\"confidence\":0.8") && body.contains("\"source\":\"stub-model\""), "trace: {body}");
}

#[test]
fn when_compiles_and_runs_in_vm_with_closures_and_nesting() {
    let dir = tmp_dir("vmwhen");
    let plan = write_plan(&dir, r#"
bucket = (limit, x) => when x {
  n if n > limit => "big",
  n: number if n == 0 => "zero",
  n => "small"
}
b = map([0, 3, 9, -1], x => bucket(5, x))
v1 = verify(b == ["zero", "small", "big", "small"], "guard with outer param")
sum = xs => when xs {
  [] => 0,
  [x] => x,
  [x, y] => x + y,
  _ => -1
}
v2 = verify(map([[5], [2, 3], [1, 2, 3], []], sum) == [5, 5, -1, 0], "list destructure in vm")
nested = x => when x {
  0 => "z",
  n if n > 0 => when n % 2 { 0 => "even", _ => "odd" },
  _ => "neg"
}
v3 = verify(map([0, 4, 3, -2, 1], nested) == ["z", "even", "odd", "neg", "odd"], "nested when in vm")
rec = m => when m {
  {kind: "a", n: n} => n + 1,
  {kind: "b"} => 0,
  _ => -1
}
v4 = verify(map([{kind: "a", n: 4}, {kind: "b"}, {kind: "c"}], rec) == [5, 0, -1], "map pattern in vm")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    let bad = dir.join("nomatch_vm.ail");
    fs::write(&bad, "f = x => when x { 0 => \"zero\" }\nv = map([1], f)\n").unwrap();
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("E_MATCH"), "stderr: {err}");
}

#[test]
fn read_after_literal_write_is_an_effect_conflict() {
    let dir = tmp_dir("rw_conflict");
    let bad = dir.join("bad.ail");
    fs::write(&bad, "w = write_file(\"/tmp/ail-rw.txt\", \"hi\")\nr = read_file(\"/tmp/ail-rw.txt\")\nv = verify(r == \"hi\", \"read it\")\n").unwrap();
    let (code, out, _) = run(&["check", bad.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out}");
    assert!(out.contains("E_EFFECT") && out.contains("bind the write"), "stdout: {out}");

    let good = dir.join("good.ail");
    fs::write(&good, "w = write_file(\"/tmp/ail-rw.txt\", \"hi\")\nr = read_file(w)\nv = verify(r == \"hi\", \"read it\")\n").unwrap();
    let (code, _, err) = run(&["run", good.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let _ = fs::remove_file("/tmp/ail-rw.txt");
}

#[test]
fn and_or_not_aliases_and_parse_error_lines() {
    let dir = tmp_dir("aliases");
    let plan = write_plan(&dir, "a = 2\nb = a > 1 and not (a > 5) or false\nv = verify(b == true, \"aliases\")\n");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    let eqmap = dir.join("eqmap.ail");
    fs::write(&eqmap, "m = {a = 1, b = 2}\nv = verify(m[\"a\"] + m[\"b\"] == 3, \"eq map\")\n").unwrap();
    let (code, _, err) = run(&["run", eqmap.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn effect_conflict_keys_cover_node_paths_and_nested_reads() {
    let dir = tmp_dir("eff_keys");
    let bad = dir.join("bad.ail");
    fs::write(&bad, r#"
dir = mkdir("/tmp/ail-effkeys")
p = join_path(dir, "out.txt")
write_file(p, "hi")
check = verify(read_file(p) == "hi", "read back")
"#).unwrap();
    let (code, out, _) = run(&["check", bad.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out}");
    assert!(out.contains("E_EFFECT") && out.contains("bind the write"), "stdout: {out}");

    let good = dir.join("good.ail");
    fs::write(&good, r#"
dir = mkdir("/tmp/ail-effkeys")
p = join_path(dir, "out.txt")
w = write_file(p, "hi")
check = verify(read_file(w) == "hi", "read back")
"#).unwrap();
    let (code, _, err) = run(&["run", good.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let _ = fs::remove_dir_all("/tmp/ail-effkeys");
}

#[test]
fn wrong_argument_order_error_includes_signature() {
    let dir = tmp_dir("sig");
    let plan = write_plan(&dir, "xs = [1, 2]\nys = map(x => x * 2, xs)\n");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 15, "wrong argument order is caught statically: {err}");
    assert!(err.contains("builtin `map` argument 1 expects list, got fn"), "stderr: {err}");
}

#[test]
fn glob_vs_write_in_same_dir_conflict_and_parent_ordering() {
    let dir = tmp_dir("globconf");
    let bad = dir.join("bad.ail");
    fs::write(&bad, r#"
d = mkdir("/tmp/ail-globconf")
f = write_file(join_path(d, "a.txt"), "x")
found = glob("*.txt", {root: d})
v = verify(len(found) == 1, "one file")
"#).unwrap();
    let (code, out, _) = run(&["check", bad.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out}");
    assert!(out.contains("E_EFFECT") && out.contains("parent(path)"), "stdout: {out}");

    let good = dir.join("good.ail");
    fs::write(&good, r#"
d = mkdir("/tmp/ail-globconf")
f = write_file(join_path(d, "a.txt"), "x")
found = glob("*.txt", {root: parent(f)})
v = verify(len(found) == 1 && found[0] == f, "one file")
"#).unwrap();
    let (code, _, err) = run(&["run", good.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let _ = fs::remove_dir_all("/tmp/ail-globconf");
}

fn build_aot(dir: &Path, plan_src: &str, extra: &[&str]) -> (i32, PathBuf, String) {
    let plan = dir.join("plan.ail");
    fs::write(&plan, plan_src).unwrap();
    let out = dir.join("plan_bin");
    let mut args = vec!["build".to_string(), plan.to_str().unwrap().to_string(), "-o".to_string(), out.to_str().unwrap().to_string()];
    for e in extra { args.push(e.to_string()); }
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (code, _, err) = run(&arg_refs);
    (code, out, err)
}

#[test]
fn aot_build_produces_working_native_binary() {
    let dir = tmp_dir("aot");
    let src = r#"
sq = x => x * x
total: number = fold(range(0, 10), 0, (acc, x) => acc + sq(x))
v1 = verify(total == 285, "sum of squares 0..9")
cls = n => when n {
  0 => "zero",
  x if x < 0 => "neg",
  x: number if x < 10 => "small",
  _ => "big"
}
v2 = verify(map([-2, 0, 3, 42], cls) == ["neg", "zero", "small", "big"], "when")
flag = (a, b) => a and not b or false
v3 = verify(flag(true, false) && !flag(true, true), "short-circuit aliases")
val = when {kind: "x", n: 5} { {kind: "x", n: n} => n * 2, _ => -1 }
v4 = verify(val == 10, "map pattern")
big = 1000000000 * 1000000000
v5 = verify(big == 1000000000000000000, "exact int")
"#;
    let (code, bin, err) = build_aot(&dir, src, &[]);
    assert_eq!(code, 0, "build failed: {err}");
    let out = Command::new(&bin).output().expect("run built binary");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn aot_build_handles_holes_and_error_exit_codes() {
    let dir = tmp_dir("aot_holes");
    // unresolved hole at runtime -> exit 13
    let (code, bin, err) = build_aot(&dir, "answer: number = ?{number}\nok = verify(answer == 42, \"hole\")\n", &[]);
    assert_eq!(code, 0, "build failed: {err}");
    let out = Command::new(&bin).output().unwrap();
    assert_eq!(out.status.code(), Some(13), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    // hole baked at build time -> exit 0
    let holes = dir.join("holes.json");
    fs::write(&holes, r#"{"answer": 42}"#).unwrap();
    let (code, bin, err) = build_aot(&dir, "answer: number = ?{number}\nok = verify(answer == 42, \"hole\")\n", &["--holes", holes.to_str().unwrap()]);
    assert_eq!(code, 0, "build failed: {err}");
    let out = Command::new(&bin).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    // verify failure -> exit 10
    let (code, bin, err) = build_aot(&dir, "v = verify(false, \"boom\")\n", &[]);
    assert_eq!(code, 0, "build failed: {err}");
    let out = Command::new(&bin).output().unwrap();
    assert_eq!(out.status.code(), Some(10));
    assert!(String::from_utf8_lossy(&out.stderr).contains("E_VERIFY"));

    // static contract error is rejected at build time with exit 15
    let (code, _, err) = build_aot(&dir, "x: number = \"nope\"\n", &[]);
    assert_eq!(code, 15, "stderr: {err}");
    assert!(err.contains("E_STATIC"), "stderr: {err}");
}

fn build_aot_file(_dir: &Path, plan: &Path, out: &Path, extra: &[&str]) -> (i32, String, String) {
    let mut args: Vec<String> = vec!["build".into(), plan.to_str().unwrap().into(), "-o".into(), out.to_str().unwrap().into()];
    for e in extra { args.push(e.to_string()); }
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run(&arg_refs)
}

#[test]
fn aot_build_produces_standalone_binary_handling_language_features() {
    let dir = tmp_dir("aot");
    fs::write(dir.join("lib.ail"), "double = x => x * 2\n").unwrap();
    let plan = dir.join("main.ail");
    fs::write(&plan, r#"
use "lib.ail"
sq = x => x * x
total: number = fold(range(0, 10), 0, (acc, x) => acc + sq(x))
v1 = verify(total == 285, "sum of squares via imported lib")
cls = n => when n {
  0 => "zero",
  x if x < 0 => "neg",
  x: number if x < 10 => "small",
  _ => "big"
}
v2 = verify(map([-2, 0, 3, 42], cls) == ["neg", "zero", "small", "big"], "when")
rec = when {kind: "x", n: 5} {
  {kind: "x", n: n} => n * 2,
  _ => -1
}
v3 = verify(rec == 10, "map pattern")
flag = (a, b) => a and not b or false
v4 = verify(flag(true, false) && !flag(true, true), "short circuit")
v5 = verify(double(21) == 42, "imported node")
ans: number = ?{number}
v6 = verify(ans == 42, "baked hole")
s1: number = sum(range(0, 1000000))
v7 = verify(s1 == 499999500000, "fused sum(range)")
s2: number = fold(range(0, 1000000), 0, (acc, x) => acc + x * x)
v8 = verify(s2 == 333332833333500000, "fused fold(range) exact")
s3: number = fold(range(5, 2), 7, (a, x) => a + x)
v9 = verify(s3 == 7, "empty range fold")
s4: number = fold([1, 2, 3], 0, (a, x) => a + x * 2)
v10 = verify(s4 == 12, "list int fast path")
s5: number = sum(range(0.5, 3))
v11 = verify(s5 == 4.5, "float range fallback")
v12 = verify(all([1, 2, 3], x => x > 0) && !all([1, -1], x => x > 0), "inline all")
v13 = verify(any([1, 2, 3], x => x == 2) && !any([1, 2], x => x > 5), "inline any")
v14 = verify(find([1, 2, 3], x => x > 1) == 2 && find([1], x => x > 5) == nil, "inline find")
v15 = verify(find_index([1, 2, 3], x => x == 3) == 2 && find_index([1], x => x > 9) == -1, "inline find_index")
v16 = verify(flat_map([1, 2], x => [x, x * 10]) == [1, 10, 2, 20], "inline flat_map")
v17 = verify(map(range(0, 5), x => x * x) == [0, 1, 4, 9, 16], "fused map(range)")
v18 = verify(filter(range(0, 10), x => x % 2 == 0) == [0, 2, 4, 6, 8], "fused filter(range)")
v19 = verify(filter(range(0.5, 3), x => x > 1) == [1.5, 2.5], "float range fallback filter")
ov = fold([9223372036854775807, 1], 0, (acc, x) => acc + x)
v20 = verify(ov == 9223372036854775808.0, "overflow fallback equals interpreter")
fact = n => when n {
  0 => 1,
  _ => n * fact(n - 1)
}
v21 = verify(fact(10) == 3628800, "recursive lambda fact")
fib = n => when n {
  0 => 0,
  1 => 1,
  _ => fib(n - 1) + fib(n - 2)
}
v22 = verify(fib(15) == 610, "recursive lambda fib")
v23 = verify(attempt(fn() => read_file("/nonexistent-ail-aot"), e => e["code"]) == "E_IO", "attempt E_IO")
v24 = verify(attempt(fn() => 21 * 2, e => 0) == 42, "attempt success")
m = {a: 1, b: 2}
m3 = put(m, "b", 20)
v25 = verify(m["b"] == 2 && m3["b"] == 20 && !has(m3, "c"), "persistent put")
v26 = verify(put(m3, "c", 3)["c"] == 3, "put insert")
merged = merge({a: 1, b: 2}, {b: 9, c: 3})
v27 = verify(merged == {a: 1, b: 9, c: 3} && merge({a: 1}, {b: 2}, {a: 3}) == {a: 3, b: 2}, "merge")
v28 = verify(entries(merged) == [["a", 1], ["b", 9], ["c", 3]], "entries")
v29 = verify(values(merged) == [1, 9, 3] && values([4, 5]) == [4, 5], "values")
fw1 = fold_while([1, 2, 3, 4], 0, (acc, x) => when acc + x { 6 => nil, _ => acc + x })
v30 = verify(fw1 == 3, "fold_while stops on nil")
fw2 = fold_while([1, 2, 3, 4], 0, (acc, x) => acc < 4, (acc, x) => acc + x)
v31 = verify(fw2 == 6, "fold_while pred/fn")
v32 = verify(get_or({a: 1}, "b", 7) == 7 && get_or({a: 1}, "a", 7) == 1, "get_or")
v33 = verify(update({a: 1}, "a", 0, v => v + 1) == {a: 2} && update({}, "k", 5, v => v * 2) == {k: 10}, "update")
v34 = verify(let a = 2 in let b = a * 3 in b + 1 == 7, "let binding")
fw3 = fold_while([10, 20, 30, 40, 50, 60], 0, (acc, x) => let n = acc + x in when n > 100 { true => stop(n), _ => continue(n) })
v35 = verify(fw3 == 150, "fold_while stop/continue with let")
v36 = verify_eq(2 + 2, 4, {hint: "four"})
m36 = attempt(fn() => verify_eq([1, 2], [1, 3], {hint: "arr"}), e => e["msg"])
v37 = verify(contains(m36, "expected [1,2]") == false && contains(m36, "got [1,2]") && contains(m36, "arr"), "verify_eq message")
val37 = validate([{file: "a", lines: 3}, {file: 1, lines: "x"}], {type: "list", items: {file: "string", lines: "number"}})
v38 = verify(val37["ok"] == false && len(val37["errors"]) == 2, "validate")
g37 = gather([fn() => 1 + 1, fn() => 3 * 3])
v39 = verify(g37 == [2, 9], "gather")
g38 = gather([fn() => read_file("/nonexistent-ail-gather"), fn() => 42], {on_error: "collect"})
v40 = verify(g38[0]["ok"] == false && g38[0]["error"]["code"] == "E_IO" && g38[1]["value"] == 42, "gather collect")
tx37 = transaction([fn() => 1, fn() => 2 + 3], {rollback: fn() => 0})
v41 = verify(tx37 == [1, 5], "transaction")
"#).unwrap();
    let holes = dir.join("holes.json");
    fs::write(&holes, r#"{"ans": 42}"#).unwrap();
    let out = dir.join("native_bin");
    let (code, _, err) = build_aot_file(&dir, &plan, &out, &["--holes", holes.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    assert!(out.exists(), "binary not produced");
    // Run in an empty environment from / to prove it is standalone.
    let r = Command::new(&out).env_clear().current_dir("/").output().unwrap();
    assert_eq!(r.status.code(), Some(0), "run stderr: {}", String::from_utf8_lossy(&r.stderr));
}

#[test]
fn aot_parallel_layers_and_error_exit_codes() {
    let dir = tmp_dir("aot_more");

    // Parallel layer preserved in native binary.
    let par = dir.join("par.ail");
    fs::write(&par, "a = sleep_ms(220)\nb = sleep_ms(220)\nc = verify(a == nil && b == nil, \"parallel done\")\n").unwrap();
    let par_bin = dir.join("par_bin");
    let (code, _, err) = build_aot_file(&dir, &par, &par_bin, &[]);
    assert_eq!(code, 0, "build stderr: {err}");
    let t0 = Instant::now();
    let r = Command::new(&par_bin).output().unwrap();
    let ms = t0.elapsed().as_millis();
    assert_eq!(r.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&r.stderr));
    assert!(ms < 400, "native parallel layer should overlap, took {ms}ms");

    // verify failure -> exit 10 with JSON error.
    let vf = dir.join("vf.ail");
    fs::write(&vf, "v = verify(1 == 2, \"boom\")\n").unwrap();
    let vf_bin = dir.join("vf_bin");
    let (code, _, err) = build_aot_file(&dir, &vf, &vf_bin, &[]);
    assert_eq!(code, 0, "build stderr: {err}");
    let r = Command::new(&vf_bin).output().unwrap();
    assert_eq!(r.status.code(), Some(10));
    let vf_err = String::from_utf8_lossy(&r.stderr).to_string();
    assert!(vf_err.contains("E_VERIFY"), "stderr: {vf_err}");
    assert!(vf_err.contains("\"line\":1"), "AOT error should carry source line: {vf_err}");

    // unresolved hole -> exit 13 E_HOLE.
    let hole = dir.join("hole.ail");
    fs::write(&hole, "x: number = ?{number}\n").unwrap();
    let hole_bin = dir.join("hole_bin");
    let (code, _, err) = build_aot_file(&dir, &hole, &hole_bin, &[]);
    assert_eq!(code, 0, "build stderr: {err}");
    let r = Command::new(&hole_bin).output().unwrap();
    assert_eq!(r.status.code(), Some(13));
    assert!(String::from_utf8_lossy(&r.stderr).contains("E_HOLE"));

    // static contract error fails at build time with exit 15.
    let bad = dir.join("bad.ail");
    fs::write(&bad, "x: number = \"nope\"\n").unwrap();
    let bad_bin = dir.join("bad_bin");
    let (code, _, err) = build_aot_file(&dir, &bad, &bad_bin, &[]);
    assert_eq!(code, 15, "stderr: {err}");
    assert!(err.contains("E_STATIC"));
}


#[test]
fn recursion_attempt_and_cycle_rules() {
    let dir = tmp_dir("rec");
    let plan = write_plan(&dir, r#"
fact = n => when n {
  0 => 1,
  _ => n * fact(n - 1)
}
v1 = verify(fact(10) == 3628800, "factorial")
fib = n => when n {
  0 => 0,
  1 => 1,
  _ => fib(n - 1) + fib(n - 2)
}
v2 = verify(fib(15) == 610, "fibonacci")
v3 = verify(attempt(fn() => read_file("/nonexistent-ail"), e => e["code"]) == "E_IO", "attempt E_IO")
v4 = verify(attempt(fn() => 21 * 2, e => 0) == 42, "attempt success")
v5 = verify(attempt(fn() => verify(false, "boom"), e => e["code"]) == "E_VERIFY", "attempt E_VERIFY")
one = int("1")
v6 = verify(attempt(fn() => when one { 0 => "a" }, e => e["code"]) == "E_MATCH", "attempt E_MATCH")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, out, _) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stdout: {out}");

    // Non-function self reference is still a cycle.
    let cyc = dir.join("cyc.ail");
    fs::write(&cyc, "a = a + 1\n").unwrap();
    let (code, _, err) = run(&["run", cyc.to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("E_CYCLE"), "stderr: {err}");
}


#[test]
fn map_put_merge_entries_values_and_fold_while() {
    let dir = tmp_dir("maps2");
    let plan = write_plan(&dir, r#"
m = {a: 1, b: 2}
m2 = put(m, "b", 20)
v1 = verify(m["b"] == 2 && m2["b"] == 20, "put is persistent")
merged = merge({a: 1, b: 2}, {b: 9, c: 3})
v2 = verify(merged == {a: 1, b: 9, c: 3}, "merge right wins")
v3 = verify(merge({a: 1}, {b: 2}, {a: 3}) == {a: 3, b: 2}, "variadic merge")
v4 = verify(entries(merged) == [["a", 1], ["b", 9], ["c", 3]], "entries pairs sorted")
v5 = verify(values(merged) == [1, 9, 3] && values([4, 5]) == [4, 5], "values")
s1 = fold_while([1, 2, 3, 4], 0, (acc, x) => when acc + x { 6 => nil, _ => acc + x })
v6 = verify(s1 == 3, "fold_while nil stops returning previous acc")
s2 = fold_while([1, 2, 3, 4], 0, (acc, x) => acc < 4, (acc, x) => acc + x)
v7 = verify(s2 == 6, "fold_while with predicate")
s3 = fold_while([1, 2, 3], 0, (acc, x) => acc + x)
v8 = verify(s3 == 6, "fold_while full fold")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    let bad = dir.join("bad.ail");
    fs::write(&bad, "x = put({a: 1}, \"a\", 2)\n").unwrap();
    let (code, _, err) = run(&["check", bad.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let bad2 = dir.join("bad2.ail");
    fs::write(&bad2, "x = put(1, \"a\", 2)\nprint(x)\n").unwrap();
    let (code, _, err) = run(&["run", bad2.to_str().unwrap()]);
    assert_eq!(code, 15, "wrong literal kind is caught statically: {err}");
    assert!(err.contains("builtin `put` argument 1 expects map, got number"), "stderr: {err}");
    let bad3 = dir.join("bad3.ail");
    fs::write(&bad3, "x = merge({a: 1}, 2)\nprint(x)\n").unwrap();
    let (code, _, err) = run(&["run", bad3.to_str().unwrap()]);
    assert_eq!(code, 15, "wrong literal kind is caught statically: {err}");
    assert!(err.contains("builtin `merge` argument 2 expects map, got number"), "stderr: {err}");
    let bad4 = dir.join("bad4.ail");
    fs::write(&bad4, "x = fold_while([1, 2], 0)\nprint(x)\n").unwrap();
    let (code, _, err) = run(&["run", bad4.to_str().unwrap()]);
    assert_eq!(code, 15, "wrong builtin arity is caught statically: {err}");
    assert!(err.contains("builtin `fold_while` expects 3-4 args, got 2"), "stderr: {err}");
}


#[test]
fn let_bindings_get_or_update_and_stop_continue() {
    let dir = tmp_dir("ai_add");
    let plan = write_plan(&dir, r#"
words = ["apple", "banana", "apple", "cherry", "banana", "apple"]
counts = fold(words, {}, (acc, w) => let old = get_or(acc, w, 0) in update(acc, w, 0, v => v + 1))
v1 = verify(counts == {apple: 3, banana: 2, cherry: 1}, "get_or + update counts")
v2 = verify(get_or(counts, "apple", 9) == 3 && get_or(counts, "zz", 9) == 9, "get_or")
v3 = verify(update(counts, "apple", 100, v => v + 1)["apple"] == 4 && counts["apple"] == 3, "update persistent")
res = fold_while([10, 20, 30, 40, 50, 60], 0, (acc, x) => let n = acc + x in when n > 100 { true => stop(n), _ => continue(n) })
v4 = verify(res == 150, "fold_while stop/continue")
res2 = fold_while([1, 2, 3, 4], 0, (acc, x) => when acc + x { 6 => nil, _ => acc + x })
v5 = verify(res2 == 3, "fold_while legacy nil stop")
res3 = fold_while([10, 20, 30, 40, 50, 60], 0, (acc, x) => acc <= 100, (acc, x) => acc + x)
v6 = verify(res3 == 150, "fold_while predicate form")
v7 = verify(let a = 2 in let b = a * 3 in b + 1 == 7, "nested let")
v8 = verify(let xs = [1, 2, 3] in len(map(xs, x => let y = x * 2 in y + 1)) == 3, "let in inline lambda")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, out, _) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stdout: {out}");
}


#[test]
fn ai_proposed_verify_eq_validate_gather_transaction_and_hole_annotations() {
    let dir = tmp_dir("ai5");
    let plan = write_plan(&dir, r#"
v1 = verify_eq({a: 1}, {a: 1})
m1 = attempt(fn() => verify_eq([1, 2], [1, 3], {hint: "arr mismatch"}), e => e["msg"])
v2 = verify(contains(m1, "expected [1,3], got [1,2]") && contains(m1, "arr mismatch"), "verify_eq msg")
bad = validate([{file: "a", lines: 3}, {file: 1, lines: "x"}], {type: "list", items: {file: "string", lines: "number"}})
v3 = verify(bad["ok"] == false && len(bad["errors"]) == 2 && contains(bad["errors"][0], "$[1].file"), "validate errors")
good = validate({file: "a", lines: 2}, {file: "string", lines: "number"})
v4 = verify(good["ok"] == true && len(good["errors"]) == 0, "validate ok")
miss = validate({}, {file: "string"})
v5 = verify(miss["ok"] == false && contains(miss["errors"][0], "missing required key"), "validate missing")
g = gather([fn() => 1 + 1, fn() => 3 * 3])
v6 = verify(g == [2, 9], "gather order")
g2 = gather([fn() => read_file("/nonexistent-ail-gather"), fn() => 42], {on_error: "collect"})
v7 = verify(g2[0]["ok"] == false && g2[0]["error"]["code"] == "E_IO" && g2[1]["ok"] == true && g2[1]["value"] == 42, "gather collect")
g3 = attempt(fn() => gather([fn() => read_file("/nonexistent-ail-gather"), fn() => 42]), e => e["code"])
v8 = verify(g3 == "E_IO", "gather fail")
t = transaction([fn() => 1, fn() => 2 + 3], {rollback: fn() => 0})
v9 = verify(t == [1, 5], "transaction ok")
marker = "/tmp/ail-test-tx-marker.txt"
r1 = attempt(fn() => transaction([fn() => 7, fn() => verify(false, "tx boom")], {rollback: e => write_file(marker, e["code"])}), e => e["code"])
v10 = verify(r1 == "E_VERIFY" && read_file(marker) == "E_VERIFY", "transaction rollback")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");

    // Parallel gather: two 180ms sleeps should overlap.
    let par = dir.join("par.ail");
    fs::write(&par, "r = gather([fn() => sleep_ms(180), fn() => sleep_ms(180)])\nv = verify(len(r) == 2, \"par\")\n").unwrap();
    let t0 = Instant::now();
    let (code, _, err) = run(&["run", par.to_str().unwrap()]);
    let ms = t0.elapsed().as_millis();
    assert_eq!(code, 0, "stderr: {err}");
    assert!(ms < 340, "gather should run thunks in parallel, took {ms}ms");

    // Hole hint/must: runtime, AOT, and resolver hint env.
    let hp = dir.join("holes.ail");
    fs::write(&hp, "rows = ?{list<number>, hint: \"load rows from data\", must: len(rows) > 0}\nv = verify(len(rows) > 0, \"nonempty\")\n").unwrap();
    let good_h = dir.join("good.json");
    fs::write(&good_h, "{\"rows\": [1, 2]}").unwrap();
    let bad_h = dir.join("bad.json");
    fs::write(&bad_h, "{\"rows\": []}").unwrap();
    let (code, _, err) = run(&["run", hp.to_str().unwrap(), "--holes", good_h.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, _, err) = run(&["run", hp.to_str().unwrap(), "--holes", bad_h.to_str().unwrap()]);
    assert_eq!(code, 10, "stderr: {err}");
    assert!(err.contains("E_CONTRACT") && err.contains("load rows from data"), "stderr: {err}");
    let (code, _, err) = run(&["run", hp.to_str().unwrap()]);
    assert_eq!(code, 13, "stderr: {err}");
    assert!(err.contains("hint: load rows from data"), "stderr: {err}");
    let out_bin = dir.join("holes_bin");
    let (code, _, err) = run(&["build", hp.to_str().unwrap(), "--holes", good_h.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0);
    let out_bin_bad = dir.join("holes_bin_bad");
    let (code, _, err) = run(&["build", hp.to_str().unwrap(), "--holes", bad_h.to_str().unwrap(), "-o", out_bin_bad.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    let o = Command::new(&out_bin_bad).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 10);
    assert!(String::from_utf8_lossy(&o.stderr).contains("violated `must`"));

    let hint_plan = dir.join("hint.ail");
    fs::write(&hint_plan, "x = ?{string, hint: \"hello-hint\"}\nprint(x)\n").unwrap();
    let res_script = dir.join("resolve.sh");
    fs::write(&res_script, "#!/bin/sh\nprintf '\"%s\"' \"$AIL_HINT\"\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&res_script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&res_script, perms).unwrap();
        let (code, out, err) = run(&["run", hint_plan.to_str().unwrap(), "--resolve-cmd", res_script.to_str().unwrap()]);
        assert_eq!(code, 0, "stderr: {err}");
        assert!(out.contains("hello-hint"), "stdout: {out}");
    }
}


#[test]
fn numeric_fast_paths_preserve_interpreter_semantics_and_fall_back() {
    let dir = tmp_dir("fastpaths");
    let plan = write_plan(&dir, r#"
v1 = verify(sum(range(0, 5)) == 10, "sum range")
v2 = verify(sum(range(1, 4)) == 6, "sum range 1")
v3 = verify(sum(range(0.5, 3)) == 4.5, "sum float range")
v4 = verify(fold(range(0, 5), 0, (acc, x) => acc + x * x) == 30, "fold range fast")
v5 = verify(map(range(0, 4), x => x * x) == [0, 1, 4, 9], "map range fast")
v6 = verify(filter(range(0, 6), x => x % 2 == 0) == [0, 2, 4], "filter range fast")
v7 = verify(map(filter(range(0, 6), x => x % 2 == 0), x => x * 10 + 1) == [1, 21, 41], "fused chain")
v8 = verify(map([1, 2, 3], x => x + 1) == [2, 3, 4], "map list fast")
v9 = verify(filter([1, 2, 3, 4], x => x > 2) == [3, 4], "filter list fast")
v10 = verify(all([2, 4, 6], x => x % 2 == 0) && any([1, 3, 4], x => x % 2 == 0), "all any fast")
v11 = verify(find([5, 9, 12], x => x > 9) == 12 && find_index([5, 9, 12], x => x > 9) == 2, "find fast")
ov = map([9223372036854775807], x => x + 1)
v12 = verify(ov == [9223372036854775807 + 1], "map overflow fallback")
ov2 = fold(range(0, 3), 9223372036854775807, (acc, x) => acc + x)
v13 = verify(ov2 == 9223372036854775807 + 1 + 2, "fold range overflow fallback")
e1 = attempt(fn() => filter([1, 0, 2], x => 10 % x == 0), err => err["code"])
v14 = verify(e1 == "E_TYPE", "rem zero fallback error")
e2 = attempt(fn() => map([1, "a"], x => x * 2), err => err["code"])
v15 = verify(e2 == "E_TYPE", "non-int map fallback error")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {err}");
    let out_bin = dir.join("fp_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}


#[test]
fn unboxed_int_lists_behave_like_lists_everywhere() {
    let dir = tmp_dir("ints");
    let plan = write_plan(&dir, r#"xs = range(-2, 4)
v1 = verify(len(xs) == 6 && xs[0] == -2 && xs[5] == 3, "len/index negative range")
v2 = verify(get(xs, 2) == 0 && get(xs, 99) == nil && has(xs, 5) && !has(xs, 6), "get/has")
v3 = verify(sum(xs) == 3 && min(xs) == -2 && max(xs) == 3, "sum/min/max")
v4 = verify(type(xs) == "list" && json(xs) == "[-2,-1,0,1,2,3]" && str(range(0, 3)) == "[0, 1, 2]", "type/json/str")
v5 = verify(xs == [-2, -1, 0, 1, 2, 3] && [0, 1, 2] == range(0, 3), "equality mixed")
v6 = when range(0, 3) { [a, b, c] => verify(a == 0 && b == 1 && c == 2, "pattern bind"), _ => false }
v7 = verify(rev(range(0, 3)) == [2, 1, 0] && slice(range(0, 5), 1, 3) == [1, 2], "rev/slice")
v8 = verify(sort(rev(range(0, 3))) == [0, 1, 2] && zip(range(0, 2), ["a", "b"]) == [[0, "a"], [1, "b"]], "sort/zip")
v9 = verify(join("-", map(range(0, 3), x => str(x))) == "0-1-2", "map non-numeric fallback")
v10 = verify(map(range(0, 4), x => x * x) == [0, 1, 4, 9] && filter(range(0, 6), x => x % 2 == 0) == [0, 2, 4], "map/filter ints")
v11 = verify(all(range(0, 3), x => x >= 0) && any(range(0, 3), x => x == 2) && find(range(0, 5), x => x > 2) == 3 && find_index(range(0, 5), x => x > 2) == 3, "all/any/find")
v12 = verify(fold_while(range(0, 5), 0, (acc, x) => when acc + x { 3 => stop(3), _ => acc + x }) == 3, "fold_while ints")
v13 = verify(values(range(0, 3)) == [0, 1, 2], "values")
m = {items: range(0, 3)}
v14 = verify(len(m["items"]) == 3 && m["items"] == [0, 1, 2], "map value ints")
v15 = verify(validate(range(0, 3), {type: "list", items: "number"})["ok"] == true && validate(range(0, 3), {type: "list", items: "string"})["ok"] == false, "validate ints")
xs2: list<number> = range(0, 3)
v16 = verify(len(xs2) == 3, "contract list<number> on ints")
v17 = verify(count(range(0, 5), 2) == 1, "count via materialize")
v18 = verify(len(flat_map(range(0, 2), x => [x, x])) == 4, "flat_map via materialize")
v19 = verify(range(5, 5) == [] && len(range(3, 0)) == 0, "empty ranges")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {err}");
    let out_bin = dir.join("ints_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}


#[test]
fn unboxed_string_lists_behave_like_lists_everywhere() {
    let dir = tmp_dir("strs");
    let plan = write_plan(&dir, r#"text = "alpha\nbeta\ngamma"
xs = lines(text)
v1 = verify(len(xs) == 3 && xs[0] == "alpha" && xs[2] == "gamma", "len/index")
v2 = verify(get(xs, 1) == "beta" && get(xs, 9) == nil && has(xs, 2) && !has(xs, 3), "get/has")
v3 = verify(type(xs) == "list" && json(xs) == "[\"alpha\",\"beta\",\"gamma\"]", "type/json")
v4 = verify(xs == ["alpha", "beta", "gamma"] && ["a", "b"] == split("a,b", ","), "equality")
v5 = when xs { [a, b, c] => verify(a == "alpha" && b == "beta" && c == "gamma", "pattern"), _ => false }
v6 = verify(join("-", xs) == "alpha-beta-gamma", "join")
v7 = verify(map(xs, x => upper(x)) == ["ALPHA", "BETA", "GAMMA"], "map materialize")
v8 = verify(rev(split("a,b,c", ",")) == ["c", "b", "a"] && sort(split("c,a,b", ",")) == ["a", "b", "c"], "rev/sort")
v9 = verify(values(xs) == ["alpha", "beta", "gamma"], "values")
m = {rows: xs}
v10 = verify(m["rows"][1] == "beta" && len(m["rows"]) == 3, "map value")
v11 = verify(validate(xs, {type: "list", items: "string"})["ok"] == true && validate(xs, {type: "list", items: "number"})["ok"] == false, "validate")
ys: list<string> = xs
v12 = verify(len(ys) == 3, "contract list<string>")
v13 = verify(str(split("a,b", ",")) == "[\"a\", \"b\"]", "str display")
v14 = verify(fold(split("a,b,c", ","), "", (acc, x) => acc + x) == "abc", "fold materialize")
zs = map(range(0, 4), i => str(i))
v15 = verify(zs == ["0", "1", "2", "3"] && len(zs) == 4 && zs[3] == "3" && json(zs) == "[\"0\",\"1\",\"2\",\"3\"]", "range str table")
zs2 = map(range(1, 4), i => str(i * 2 + 1))
v16 = verify(zs2 == ["3", "5", "7"] && zs2[1] == "5", "range str expr table")
zs3 = map(range(0, 3), i => str(i * 2))
v17 = verify(zs3 == ["0", "2", "4"], "range str expr one arg")
tpl1 = map(range(0, 3), i => "row-" + str(i))
v18 = verify(tpl1 == ["row-0", "row-1", "row-2"], "range str template")
tpl2 = map(range(1, 4), i => str(i) + "/" + str(i * i))
v19 = verify(tpl2 == ["1/1", "2/4", "3/9"], "range str multi template")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {err}");
    let out_bin = dir.join("strs_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}


#[test]
fn compact_value_handles_big_ints_edges_and_threads() {
    let dir = tmp_dir("compact_edges");
    let plan = write_plan(&dir, r#"big = 9223372036854775807
neg = -9223372036854775807
mid = 140737488355328
mids = 140737488355327
v1 = verify(big == 9223372036854775807 && neg == -9223372036854775807, "big ints")
v2 = verify(big - 1 == 9223372036854775806 && neg + 1 == -9223372036854775806, "big arithmetic")
v3 = verify(mid - 1 == mids && mids + 1 == mid, "int48 boundary")
v4 = verify([big, mid, mids, neg] == [big, mid, mids, neg] && rev([1, big]) == [big, 1], "big in lists")
v5 = verify(json(big) == "9223372036854775807" && json(neg) == "-9223372036854775807", "big json")
v6 = verify(str(big) == "9223372036854775807" && str(1.5) == "1.5", "number display")
r = range(9223372036854775805, 9223372036854775807)
v7 = verify(len(r) == 2 && get(r, 0) == 9223372036854775805 && r[1] == 9223372036854775806, "big range ints")
v8 = verify(min([mid, mids]) == mids && max([mid, mids]) == mid, "min/max")
m = {k: {nested: [big, neg]}}
v9 = verify(m["k"]["nested"][0] == big && len(m["k"]["nested"]) == 2, "nested map/list")
v10 = verify(fold([big, big], 0, (acc, x) => acc + x) == 18446744073709552000, "big overflow f64 fallback")
g = gather([fn() => big, fn() => neg, fn() => mid], {on_error: "fail"})
v11 = verify(g == [big, neg, mid], "gather threads with big ints")
v12 = verify(validate([big, 1.5, "s"], {type: "list", items: "any"})["ok"] == true, "validate mixed")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {err}");
    let out_bin = dir.join("edges_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}


#[test]
fn unboxed_float_lists_and_float_fast_paths() {
    let dir = tmp_dir("unboxed_float_lists_and_float_fast_paths");
    let plan = write_plan(&dir, r#"xs = map(range(0, 4), i => i / 2.0)
v1 = verify(len(xs) == 4 && xs[1] == 0.5 && get(xs, 3) == 1.5 && get(xs, 9) == nil && has(xs, 2), "floats len/index")
v2 = verify(json(xs) == "[0,0.5,1,1.5]" && str(xs) == "[0, 0.5, 1, 1.5]" && type(xs) == "list", "floats json/str/type")
v3 = verify(xs == [0, 0.5, 1, 1.5] && [0, 0.5] == map(range(0, 2), i => i / 2.0), "floats equality")
v4 = verify(sum(xs) == 3 && min(xs) == 0 && max(xs) == 1.5, "floats sum/min/max")
v5 = verify(fold(xs, 0.0, (acc, x) => acc + x) == 3 && fold(xs, 0, (acc, x) => acc + x) == 3, "floats fold num/int init")
v6 = verify(map(xs, x => x * 2.0 + 1.0) == [1, 2, 3, 4], "floats map")
v7 = when xs { [a, b, c, d] => verify(a == 0 && b == 0.5 && c == 1 && d == 1.5, "floats pattern"), _ => false }
v8 = verify(validate(xs, {type: "list", items: "number"})["ok"] == true && validate(xs, {type: "list", items: "string"})["ok"] == false, "floats validate")
ys: list<number> = xs
v9 = verify(len(ys) == 4, "floats contract")
v10 = verify(values(xs) == xs && rev(xs) == [1.5, 1, 0.5, 0], "floats values/rev")
v11 = verify(map(range(0, 3), i => i / 2.0) == [0, 0.5, 1], "floats map range")
z = map(range(1, 4), i => 1.0 / i)
v12 = verify(z[0] == 1 && z[1] == 0.5 && z[2] > 0.33 && z[2] < 0.34, "floats reciprocal")
v13 = verify((1 / 2.0) + (3 / 2.0) == 2 && 5 % 2.0 == 1, "float ops")
v14 = verify((2 * 3) / 2.0 == 3, "int compound semantics")
e1 = attempt(fn() => map([0.0], x => 1.0 / x), (e) => e["code"] == "E_TYPE")
v15 = verify(e1, "float divide by zero error")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {err}");
    let out_bin = dir.join("bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}


#[test]
fn plan_optimizer_fuses_map_fold_and_simplifies_projections() {
    let dir = tmp_dir("plan_optimizer_fuses_map_fold_and_simplifies_projections");
    let plan = write_plan(&dir, r#"xs = map(range(0, 100), i => {id: i, score: i % 17})
total = fold(xs, 0, (acc, r) => acc + r["score"])
ys = map(range(0, 10), i => [i, i + 1])
s2 = fold(ys, 0, (acc, p) => acc + p[0])
v2 = verify(s2 == 45, "nested fusion")
z = map(range(0, 4), i => i + 1)
v3 = verify(fold(z, 0, (acc, p) => acc + p * p) == 30, "p used twice")
w = map(range(0, 3), i => [i, i + 1])
v4 = verify(fold(w, 0, (acc, p) => acc + p[1]) == 6, "projection index 1")
m = map(range(0, 3), i => i * 2)
v5 = verify(len(m) == 3 && fold(m, 0, (acc, x) => acc + x) == 6 && m[2] == 4, "multi-use map")
v6 = verify(xs[5]["score"] == 5 && xs[5]["id"] == 5 && len(xs) == 100, "inlined map value")
acc = 100
c = map(range(0, 3), i => i + acc)
v7 = verify(fold(c, 0, (acc, p) => p + acc) == 303, "capture names")
v8 = verify(fold(map(range(0, 5), i => [i, i]), 0, (a, q) => a + q[1]) == 10, "direct fusion")
mr = map(range(0, 100), i => {id: i, score: i % 17})
mt = fold(mr, 0, (acc, r) => acc + r["score"])
mn = len(mr)
v9 = verify(mt == 785 && mn == 100 && mr[7]["score"] == 7, "multi-use rows fold + table")
ml = map(range(0, 10), i => [i, i + 1])
ms = fold(ml, 0, (acc, p) => acc + p[0])
v10 = verify(ms == 45 && len(ml) == 10 && ml[3][1] == 4, "multi-use nested fold + table")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {err}");
    let out_bin = dir.join("bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn unboxed_record_and_matrix_tables_behave_like_lists_everywhere() {
    let dir = tmp_dir("unboxed_record_and_matrix_tables_behave_like_lists_everywhere");
    let plan = write_plan(&dir, r#"rows = map(range(0, 5), i => {id: i, score: i % 17})
v1 = verify(len(rows) == 5 && rows[2]["id"] == 2 && rows[4]["score"] == 4 && get(rows, 1)["id"] == 1 && get(rows, 9) == nil, "recs len/get/index")
v2 = verify(json(rows) == "[{\"id\":0,\"score\":0},{\"id\":1,\"score\":1},{\"id\":2,\"score\":2},{\"id\":3,\"score\":3},{\"id\":4,\"score\":4}]", "recs json")
v3 = verify(rows == [{id: 0, score: 0}, {id: 1, score: 1}, {id: 2, score: 2}, {id: 3, score: 3}, {id: 4, score: 4}], "recs equality")
v4 = when rows { [a, b, c, d, e] => verify(a["id"] == 0 && e["score"] == 4, "recs pattern"), _ => false }
v5 = verify(validate(rows, {type: "list", items: {type: "map", values: "number"}})["ok"] == true, "recs validate")
v6 = verify(map(rows, r => r["score"]) == [0, 1, 2, 3, 4], "recs map materialize")
v7 = verify(values(rows) == rows && type(rows) == "list" && str(rows[0]) == "{id: 0, score: 0}", "recs values/type/str")
v8 = attempt(fn() => rows[9], (e) => e["code"] == "E_INDEX")
v9 = verify(has(rows, 4) && !has(rows, 5), "recs has")
ra = map(range(0, 3), i => {a: i})
rb = map(range(0, 3), i => {b: i})
v10 = verify(!(ra == rb) && ra == [{a: 0}, {a: 1}, {a: 2}], "recs keys matter")
xs = map(range(0, 4), i => [i, i + 1])
v11 = verify(len(xs) == 4 && xs[2] == [2, 3] && get(xs, 1) == [1, 2] && get(xs, 9) == nil, "matrix len/get/index")
v12 = verify(json(xs) == "[[0,1],[1,2],[2,3],[3,4]]" && str(xs[1]) == "[1, 2]" && type(xs) == "list", "matrix json/str/type")
v13 = verify(xs == [[0, 1], [1, 2], [2, 3], [3, 4]], "matrix equality")
v14 = when xs { [a, b, c, d] => verify(a == [0, 1] && d == [3, 4], "matrix pattern"), _ => false }
v15 = verify(validate(xs, {type: "list", items: {type: "list", items: "number"}})["ok"] == true, "matrix validate")
v16 = verify(map(xs, p => p[0] + p[1]) == [1, 3, 5, 7], "matrix map materialize")
v17 = verify(values(xs) == xs && has(xs, 3) && !has(xs, 4), "matrix values/has")
v18 = attempt(fn() => xs[9], (e) => e["code"] == "E_INDEX")
ones = map(range(0, 3), i => [i * 2])
threes = map(range(0, 2), i => [i, i + 1, i + 2])
fours = map(range(0, 2), i => [i, i + 1, i + 2, i + 3])
v19 = verify(ones == [[0], [2], [4]] && threes == [[0, 1, 2], [1, 2, 3]] && fours == [[0, 1, 2, 3], [1, 2, 3, 4]], "matrix widths 1/3/4")
v20 = verify(!(xs == [[0, 1]]), "matrix shape equality")
huge = 999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999.0
neg_inf = 0.0 - huge
v21 = verify(neg_inf == 0.0 - huge && type(neg_inf) == "number" && !(neg_inf == 0.0), "negative infinity tag edge")
"#);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {err}");
    let out_bin = dir.join("bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn stdlib_text_dates_csv_regex_sqlite_crypto_io_and_seq_work_in_interp_and_aot() {
    let dir = tmp_dir("stdlib_core");
    let db = dir.join("test.db");
    let plan_src = r#"# CLI (simple and explicit spec share the same argv)
c = cli()
v1 = verify(len(c["positional"]) == 2 && c["positional"][0] == "alpha" && c["flags"]["port"] == "8123" && c["flags"]["verbose"] == true, "cli simple")
cs = cli({flags: {port: "int", verbose: "bool", name: "string"}, defaults: {name: "def"}})
v2 = verify(cs["flags"]["port"] == 8123 && cs["flags"]["verbose"] == true && cs["flags"]["name"] == "def", "cli spec")
v3 = verify(args() == ["--port=8123", "--verbose", "alpha", "beta"], "args")
v4 = verify(arg("port", 0) == "8123" && arg("missing", "d") == "d", "arg")
# stdin / read_line
line = read_line()
rest = let _ = line in read_stdin()
v5 = verify(line == "hello" && rest == "world\nmore", "stdin")
# crypto / encoding
v6 = verify(b64_encode("hello world") == "aGVsbG8gd29ybGQ=" && b64_decode("aGVsbG8gd29ybGQ=") == "hello world", "base64")
v7 = verify(hex_encode("AB") == "4142" && hex_decode("4142") == "AB", "hex")
v8 = verify(sha256("abc") == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "sha256")
v9 = verify(hmac_sha256("key", "The quick brown fox jumps over the lazy dog") == "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8", "hmac")
z = zlib_compress("hello hello hello hello hello hello")
v10 = verify(z != "" && zlib_decompress(z) == "hello hello hello hello hello hello", "zlib")
# url
v11 = verify(url_encode("a b&c/中") == "a%20b%26c%2F%E4%B8%AD" && url_decode("a%20b+c%2F") == "a b c/", "url codec")
q = parse_query("a=1&b=hello+world&empty=")
v12 = verify(q["a"] == "1" && q["b"] == "hello world" && q["empty"] == "", "parse_query")
u = parse_url("https://example.com:8080/a/b?x=1#frag")
v13 = verify(u["scheme"] == "https" && u["host"] == "example.com" && u["port"] == 8080 && u["path"] == "/a/b" && u["query"] == "x=1" && u["fragment"] == "frag", "parse_url")
# dates
d = date_parse("2024-02-29T12:34:56.789Z")
v14 = verify(d == date_parse("2024-02-29T14:34:56.789+02:00"), "date tz")
p = date_parts(d)
v15 = verify(p["year"] == 2024 && p["month"] == 2 && p["day"] == 29 && p["hour"] == 12 && p["minute"] == 34 && p["second"] == 56 && p["ms"] == 789 && p["weekday"] == 4 && p["yearday"] == 60, "date parts")
v16 = verify(date_format(d) == "2024-02-29T12:34:56.789Z" && date_format(d, "%Y/%m/%d %H:%M:%S") == "2024/02/29 12:34:56", "date format")
v17 = verify(date_from_parts({year: 2024, month: 2, day: 29, hour: 12, minute: 34, second: 56, ms: 789}) == d, "date from parts")
v18 = verify(date_add(d, 1, "d") == date_parse("2024-03-01T12:34:56.789Z") && date_diff(d, date_add(d, 90, "m"), "h") == 1, "date add/diff")
# CSV
csv = "name,age,note\n\"Alice, A.\",30,\"said \"\"hi\"\"\"\nBob,,\"line1\nline2\"\n"
t = csv_parse(csv)
v19 = verify(t["headers"] == ["name", "age", "note"] && len(t["rows"]) == 2 && t["rows"][0][0] == "Alice, A." && t["rows"][0][2] == "said \"hi\"" && t["rows"][1][2] == "line1\nline2", "csv parse")
ta = csv_parse("a,b\n1,2.5\n3,true\n", {types: true})
v20 = verify(ta["rows"][0] == [1, 2.5] && ta["rows"][1] == [3, true], "csv types")
recs = csv_records("name,age\nAlice,30\nBob,25\n")
v21 = verify(recs[0]["name"] == "Alice" && recs[1]["age"] == "25" && len(recs) == 2, "csv records")
out = csv_write([{name: "A,B", age: 10}, {name: "C\"D", age: 20}])
v22 = verify(out == "age,name\n10,\"A,B\"\n20,\"C\"\"D\"\n", "csv write")
v23 = attempt(fn() => csv_parse("a,\"unclosed"), (e) => e["code"] == "E_CSV")
# regex
v24 = verify(re_test("^a.c$", "abc") && !re_test("^a.c$", "abcd") && re_test("(?i)HELLO", "hello"), "re test")
v25 = verify(re_find("\\d+", "abc 123 def 456") == "123" && re_find("zzz", "abc") == nil, "re find")
v26 = verify(re_find_all("\\d+", "abc 123 def 456") == ["123", "456"], "re find all")
m = re_match("(\\w+)@(\\w+)\\.com", "mail: bob@example.com!")
v27 = verify(m["match"] == "bob@example.com" && m["start"] == 6 && m["end"] == 21 && m["groups"] == ["bob", "example"], "re match")
v28 = verify(re_replace("(\\w+)-(\\d+)", "a-1 b-22", "$2:$1") == "1:a 22:b" && re_replace("<.*?>", "<a><b>", "X") == "XX", "re replace")
v29 = verify(re_split("[,;]\\s*", "a, b;c,d") == ["a", "b", "c", "d"], "re split")
v30 = verify(re_test("[A-Z]{2,4}", "xx ABCD yy") && re_test("^[^0-9]+$", "abc") && re_test("(?:ab)+", "abab") && re_test("a|b|c", "xbx"), "re classes/alt")
v31 = verify(re_replace("(a)(b)?", "ab a", "$1$2!") == "ab! a!", "re optional group")
v32 = verify(attempt(fn() => re_test("(", "x"), (e) => e["code"] == "E_REGEX"), "re error")
v62 = verify(re_test("foo(?=bar)", "foobar") && !re_test("foo(?=bar)", "foobaz") && re_test("foo(?!bar)", "foobaz") && re_test("(?<=foo)bar", "foobar") && !re_test("(?<!foo)bar", "foobar"), "re lookaround")
nm = re_match("(?P<user>\\w+)@(?<host>\\w+\\.\\w+)", "bob@example.com")
v63 = verify(nm["named"]["user"] == "bob" && nm["named"]["host"] == "example.com" && re_replace("(?P<user>\\w+)@(?<host>\\w+)", "bob@example", "${user} at ${host}") == "bob at example" && re_test("(?<w>\\w+)-\\k<w>", "ab-ab"), "re named groups")
epoch0 = date_parse("2024-01-01T00:00:00Z")
dp = date_parts(epoch0, 330)
v64 = verify(date_format(epoch0, "%Y-%m-%d %H:%M %z %:z", -300) == "2023-12-31 19:00 -0500 -05:00" && date_format(epoch0, "%z %:z", 330) == "+0530 +05:30" && dp["hour"] == 5 && dp["minute"] == 30 && dp["epoch_ms"] == epoch0 && dp["tz_offset_min"] == 330, "date tz format/parts")
v65 = verify(date_from_parts({year: 2023, month: 12, day: 31, hour: 19, minute: 0, tz_offset_min: -300}) == epoch0 && date_from_parts({year: 2024, month: 1, day: 1, hour: 5, minute: 30, tz_offset_min: 330}) == epoch0 && attempt(fn() => date_parts(epoch0, 2000), (e) => e["code"] == "E_DATE"), "date tz from parts")
# HTML helpers
h = "<html><head><style>x{}</style><script>alert(1)</script></head><body><h1>Hello &amp; welcome</h1><p>line &lt;two&gt;</p><a href=\"/a?x=1&amp;y=2\">A</a><a href='b.html'>B</a></body></html>"
v33 = verify(html_text(h) == "Hello & welcome line <two> A B", "html text")
v34 = verify(html_escape("<a & 'b'>") == "&lt;a &amp; &#39;b&#39;&gt;" && html_unescape("&lt;a &amp; &#39;b&#39;&gt;") == "<a & 'b'>", "html escape")
v35 = verify(html_links(h) == ["/a?x=1&y=2", "b.html"], "html links")
# bytes and binary I/O
bt = bytes_from_text("hello世界")
v44 = verify(type(bt) == "bytes" && len(bt) == 11 && bt[0] == 104 && bt[8] == 231 && get(bt, 1) == 101 && get(bt, 99) == nil && has(bt, 10) && !has(bt, 11), "bytes basics")
v45 = verify(bytes_to_text(bt) == "hello世界" && bytes_to_text_lossy(bt) == "hello世界" && bytes_from_ints(bytes_to_ints(bt)) == bt, "bytes text/ints")
v46 = verify(bytes_slice(bt, 0, 5) == bytes_from_text("hello") && bytes_slice(bt, -6) == bytes_from_text("世界"), "bytes slice")
v47 = verify(bytes_concat(bytes_from_text("ab"), bytes_from_text("cd")) == bytes_from_text("abcd"), "bytes concat")
v48 = verify(bytes_to_text(b64_decode_bytes(b64_encode(bt))) == "hello世界" && bytes_to_text(hex_decode_bytes(hex_encode(bt))) == "hello世界", "bytes codecs")
v49 = verify(sha256(bt) == sha256("hello世界") && hmac_sha256(bytes_from_text("key"), bt) == hmac_sha256("key", "hello世界"), "bytes hash")
zb = zlib_compress_bytes(bt)
v50 = verify(type(zb) == "bytes" && zlib_decompress_bytes(zb) == bt && zlib_decompress(zlib_compress(bt)) == "hello世界", "bytes zlib")
v51 = verify(validate(bt, "bytes")["ok"] == true && validate(bt, "string")["ok"] == false, "bytes validate")
bf = "__BYTEFILE__"
wb = write_bytes(bf, bt)
ab = append_bytes(wb, bytes_from_text("!"))
rb = read_bytes(ab)
v52 = verify(rb == bytes_concat(bt, bytes_from_text("!")) && file_size(ab) == 12 && bytes_to_text(rb) == "hello世界!", "bytes file io")
v53 = verify(attempt(fn() => bytes_to_text(bytes_from_ints([255, 254])), (e) => e["code"] == "E_ENCODING") && attempt(fn() => bytes_from_ints([256]), (e) => e["code"] == "E_TYPE") && attempt(fn() => bt[99], (e) => e["code"] == "E_INDEX"), "bytes errors")
# crypto / gzip
v66 = verify(sha512("abc") == "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f" && sha512("") == "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e", "sha512")
gk = hex_decode_bytes("00000000000000000000000000000000")
gn = hex_decode_bytes("000000000000000000000000")
gg0 = aes_gcm_encrypt(gk, "", {nonce: gn})
gg1 = aes_gcm_encrypt(gk, hex_decode_bytes("00000000000000000000000000000000"), {nonce: gn})
v67 = verify(len(gg0["ciphertext"]) == 0 && hex_encode(gg0["tag"]) == "58e2fccefa7e3061367f1d57a4e7455a" && hex_encode(gg1["ciphertext"]) == "0388dace60b6a392f328c2b971b2fe78" && hex_encode(gg1["tag"]) == "ab6e47d42cec13bdf53a67b21257bddf" && aes_gcm_decrypt(gk, gn, gg1["ciphertext"], gg1["tag"]) == hex_decode_bytes("00000000000000000000000000000000"), "aes-gcm vectors")
ga = aes_gcm_encrypt(bytes_from_text("secret key 12345"), "hello 世界", {aad: "hdr"})
v68 = verify(len(ga["nonce"]) == 12 && len(ga["tag"]) == 16 && aes_gcm_decrypt(bytes_from_text("secret key 12345"), ga["nonce"], ga["ciphertext"], ga["tag"], "hdr") == bytes_from_text("hello 世界") && attempt(fn() => aes_gcm_decrypt(bytes_from_text("secret key 12345"), ga["nonce"], ga["ciphertext"], bytes_concat(bytes_slice(ga["tag"], 0, 15), bytes_from_ints([0])), "hdr"), (e) => e["code"] == "E_CRYPTO"), "aes-gcm roundtrip/tamper")
ckey = hex_decode_bytes("2b7e151628aed2a6abf7158809cf4f3c")
civ = hex_decode_bytes("000102030405060708090a0b0c0d0e0f")
cpt = hex_decode_bytes("6bc1bee22e409f96e93d7e117393172a")
cct = aes_cbc_encrypt(ckey, civ, cpt)
v69 = verify(len(cct) == 32 && hex_encode(bytes_slice(cct, 0, 16)) == "7649abac8119b246cee98e9b12e9197d" && aes_cbc_decrypt(ckey, civ, cct) == cpt && aes_cbc_decrypt(bytes_from_text("kkkkkkkkkkkkkkkk"), bytes_from_ints(range(0, 16)), aes_cbc_encrypt(bytes_from_text("kkkkkkkkkkkkkkkk"), bytes_from_ints(range(0, 16)), "hello world 1234567890!")) == bytes_from_text("hello world 1234567890!"), "aes-cbc vector/roundtrip")
v70 = verify(len(random_bytes(32)) == 32 && random_bytes(16) != random_bytes(16) && ct_equal("abc", "abc") && !ct_equal("abc", "abd") && attempt(fn() => aes_cbc_decrypt(random_bytes(32), random_bytes(16), cct), (e) => e["code"] == "E_CRYPTO"), "random/ct_equal/cbc error")
gzt = "hello 世界 " + str(42)
gzb = gzip_compress_bytes(gzt)
v71 = verify(type(gzb) == "bytes" && len(gzb) > 10 && gzb[0] == 31 && gzb[1] == 139 && bytes_to_text(gzip_decompress_bytes(gzb)) == gzt, "gzip bytes roundtrip")
v72 = verify(gzip_decompress(gzip_compress(gzt)) == gzt && gzip_decompress_bytes(gzip_compress_bytes("")) == bytes_from_text("") && attempt(fn() => gzip_decompress_bytes(bytes_from_text("not gzip")), (e) => e["code"] == "E_ZLIB"), "gzip text/empty/error")
# html/xml DOM parsing and selectors
hdoc = html_parse("<!doctype html><html><body><!-- c --><div id='main' class='box wide'><h1>Hello &amp; 世界</h1><ul><li class='item'><a href='/a?x=1&amp;y=2'>One</a></li><li class='item active'><a href='/b'>Two</a></li></ul><img src='x.png'><input disabled><p>unclosed<p>next</div></body></html>")
hitems = html_select(hdoc, ".item")
v54 = verify(len(hitems) == 2 && node_text(hitems[0]) == "One" && node_attr(hitems[1], "class") == "item active", "html select class")
hlinks = html_select(hdoc, "li.active a")
v55 = verify(len(hlinks) == 1 && node_attr(hlinks[0], "href") == "/b" && node_text(hlinks[0]) == "Two", "html descendant chain")
v56 = verify(len(html_select(hdoc, "a[href]")) == 2 && len(html_select(hdoc, "a[href=/b]")) == 1 && len(html_select(hdoc, "img[src], h1")) == 2, "html attr/multi selectors")
v57 = verify(node_text(html_select(hdoc, "h1")[0]) == "Hello & 世界" && node_text(hdoc) == "Hello & 世界 One Two unclosed next", "html node_text")
v58 = verify(len(html_select(hdoc, "div#main li")) == 2 && len(html_select(hdoc, "p")) == 2 && len(html_select(hdoc, "input")) == 1, "html id/unclosed/void")
xdoc = xml_parse("<?xml version=\"1.0\"?><root version=\"1\"><item id=\"a\">One <b>bold</b></item><item id=\"b\"><![CDATA[<raw> & text]]></item><empty/></root>")
xitems = xml_find(xdoc, "item")
v59 = verify(len(xitems) == 2 && node_attr(xitems[0], "id") == "a" && node_text(xitems[0]) == "One bold" && node_text(xitems[1]) == "<raw> & text", "xml parse/select")
v60 = verify(attempt(fn() => xml_parse("<a><b></a></b>"), (e) => e["code"] == "E_XML") && attempt(fn() => xml_parse("<a>"), (e) => e["code"] == "E_XML") && attempt(fn() => xml_parse("<a x=\"1\" x=\"2\"/>"), (e) => e["code"] == "E_XML"), "xml errors")
v61 = verify(len(xml_find(xml_parse("<a><b>&lt;x&gt;</b></a>"), "b")) == 1 && node_text(xml_parse("<a><b>&lt;x&gt;</b></a>")) == "<x>", "xml entities")
# streaming file/process I/O
iod = "__IODIR__"
iof = join_path(iod, "s.bin")
iol = join_path(iod, "lines.txt")
io_r = seq([
  fn() => write_bytes(iof, bytes_from_ints(range(0, 10))),
  fn() => verify(file_stat(iof)["exists"] == true && file_stat(iof)["is_file"] == true && file_stat(iof)["is_dir"] == false && file_stat(iof)["size"] == 10 && type(file_stat(iof)["mtime_ms"]) == "number" && file_stat(join_path(iod, "nope"))["exists"] == false && read_bytes_range(iof, 3, 4) == bytes_from_ints([3, 4, 5, 6]) && read_bytes_range(iof, 8) == bytes_from_ints([8, 9]) && read_bytes_range(iof, 99) == bytes_from_ints([]), "file_stat/range"),
  fn() => let _ = write_bytes_at(iof, 4, bytes_from_ints([40, 41])) in verify(read_bytes_range(iof, 0) == bytes_from_ints([0, 1, 2, 3, 40, 41, 6, 7, 8, 9]), "write_bytes_at"),
  fn() => let _ = write_file(iol, "one\r\ntwo\n\nthree") in verify(read_lines(iol) == ["one", "two", "", "three"] && read_lines(write_file(join_path(iod, "empty.txt"), "")) == [], "read_lines"),
  fn() => exec_stream("cat", [], {input: "a\nb\n"}),
  fn() => exec_stream("cat", [], {input: bytes_from_ints([0, 1, 2, 255])}),
  fn() => sh_stream("printf 'one\\ntwo\\n'"),
  fn() => sh_stream("printf $MYVAR", {env: {MYVAR: "hi"}}),
  fn() => sh_stream("printf 'l1\\nl2\\n'", {on_line: fn(ev) => log("info", "line_evt", {stream: ev["stream"], line: ev["line"]})})
])
v73 = verify(io_r[4]["code"] == 0 && io_r[4]["out"] == "a\nb\n" && bytes_to_text(io_r[4]["out_bytes"]) == "a\nb\n", "exec_stream input")
v74 = verify(io_r[5]["code"] == 0 && io_r[5]["out_bytes"] == bytes_from_ints([0, 1, 2, 255]), "exec_stream binary")
v75 = verify(io_r[6]["code"] == 0 && io_r[6]["out"] == "one\ntwo\n" && io_r[7]["out"] == "hi" && io_r[8]["out"] == "l1\nl2\n", "sh_stream env/on_line")
# sqlite (seq gives explicit side-effect ordering)
db = "__DB__"
dbres = seq([
  fn() => sqlite_batch(db, [
    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, score REAL, active BOOLEAN, data BLOB)",
    {sql: "INSERT INTO users (name, score, active, data) VALUES (?, ?, ?, ?)", params: ["Alice", 9.5, true, bytes_from_text("hi")]},
    {sql: "INSERT INTO users (name, score, active, data) VALUES (:name, :score, :active, :data)", params: {name: "Bob", score: 7, active: false, data: nil}}
  ]),
  fn() => sqlite_exec(db, "UPDATE users SET score = score + 1 WHERE name = ?", ["Alice"]),
  fn() => sqlite_query(db, "SELECT name, score FROM users WHERE score >= ? ORDER BY name", [8.5]),
  fn() => sqlite_query(db, "SELECT id, name, score, active, data FROM users ORDER BY id"),
  fn() => sqlite_batch(":memory:", ["CREATE TABLE t (x INTEGER)", {sql: "INSERT INTO t VALUES (?)", params: [42]}, "SELECT x FROM t"]),
  fn() => sqlite_batch(":memory:", ["CREATE TABLE j (v TEXT)", {sql: "INSERT INTO j VALUES (?)", params: [{a: 1}]}, "SELECT v FROM j"]),
  fn() => attempt(fn() => sqlite_batch(db, ["INSERT INTO users (name) VALUES ('Rollback')", "INSERT INTO missing VALUES (1)"]), (e) => e),
  fn() => sqlite_query(db, "SELECT * FROM users WHERE name = 'Rollback'")
])
r = dbres[0]
v36 = verify(r[0]["changes"] == 0 && r[1]["changes"] == 1 && r[1]["last_id"] == 1 && r[2]["last_id"] == 2, "sqlite batch exec")
upd = dbres[1]
v37 = verify(upd["changes"] == 1 && dbres[2] == [{name: "Alice", score: 10.5}], "sqlite update/query")
rows = dbres[3]
v38 = verify(len(rows) == 2 && rows[0]["id"] == 1 && rows[0]["name"] == "Alice" && rows[0]["score"] == 10.5 && rows[0]["active"] == 1 && type(rows[0]["data"]) == "bytes" && bytes_to_text(rows[0]["data"]) == "hi" && rows[1]["name"] == "Bob" && rows[1]["score"] == 7 && rows[1]["active"] == 0 && rows[1]["data"] == nil, "sqlite rows types")
v39 = verify(dbres[4][2]["rows"] == [{x: 42}], "sqlite memory")
v40 = verify(dbres[6]["code"] == "E_DB" && dbres[7] == [], "sqlite rollback")
v41 = verify(parse_json(dbres[5][2]["rows"][0]["v"])["a"] == 1, "sqlite json bind")
# logging / debug / fail return values
v42 = verify(debug("d", 42) == 42 && log("info", "hello", {k: 1}) == nil, "debug/log")
v43 = verify(attempt(fn() => fail("boom"), (e) => e["code"] == "E_USER" && e["msg"] == "boom"), "fail")
"#;
    let binfile = dir.join("test.bin");
    let iodir = dir.join("io");
    let src = plan_src.replace("__DB__", db.to_str().unwrap()).replace("__BYTEFILE__", binfile.to_str().unwrap()).replace("__IODIR__", iodir.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let mut child = Command::new(bin()).args(["run", plan.to_str().unwrap(), "--", "--port=8123", "--verbose", "alpha", "beta"])
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    use std::io::Write;
    child.stdin.as_mut().unwrap().write_all(b"hello\nworld\nmore").unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert_eq!(out.status.code().unwrap_or(-1), 0, "interp stderr: {stderr}");
    assert!(stderr.contains("\"debug\":\"d\"") && stderr.contains("\"level\":\"info\"") && stderr.contains("line_evt"), "stderr: {stderr}");
    let out_bin = dir.join("bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let _ = fs::remove_file(&db);
    let mut child = Command::new(&out_bin).args(["--port=8123", "--verbose", "alpha", "beta"])
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    child.stdin.as_mut().unwrap().write_all(b"hello\nworld\nmore").unwrap();
    let o = child.wait_with_output().unwrap();
    let ae = String::from_utf8_lossy(&o.stderr).to_string();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {ae}");
    assert!(ae.contains("line_evt"), "aot stderr missing on_line events: {ae}");
}

#[test]
fn stdlib_http_server_client_import_dedup_and_search_path_work() {
    let dir = tmp_dir("stdlib_http_imports");
    // import dedup + extension-less import + diamond
    fs::write(dir.join("lib.ail"), "shared = 40 + 2\n").unwrap();
    fs::write(dir.join("a.ail"), "use \"lib\"\na = shared + 1\n").unwrap();
    fs::write(dir.join("b.ail"), "use \"lib\"\nb = shared + 2\n").unwrap();
    let main = dir.join("main.ail");
    fs::write(&main, "use \"a\"\nuse \"b\"\nv = verify(a == 43 && b == 44, \"imports dedup\")\n").unwrap();
    let (code, _, err) = run(&["run", main.to_str().unwrap()]);
    assert_eq!(code, 0, "imports stderr: {err}");
    // AIL_PATH search path
    let pathdir = tmp_dir("stdlib_path");
    fs::write(pathdir.join("extlib.ail"), "answer = 7 * 6\n").unwrap();
    let usemain = dir.join("use_path.ail");
    fs::write(&usemain, "use \"extlib\"\nv = verify(answer == 42, \"search path\")\n").unwrap();
    let o = Command::new(bin()).env("AIL_PATH", &pathdir).args(["run", usemain.to_str().unwrap()]).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "path stderr: {}", String::from_utf8_lossy(&o.stderr));
    // file utilities
    let opsdir = dir.join("ops");
    let fileplan = dir.join("files.ail");
    fs::write(&fileplan, r#"d = mkdir("__OPS__")
f = join_path(d, "a.txt")
w = write_file(f, "one")
a = append_file(w, " two")
s = file_size(a)
c = copy_file(a, join_path(d, "b.txt"))
r = rename(c, join_path(d, "c.txt"))
names = list_dir(parent(r))
v_file = verify(s == 7 && names == ["a.txt", "c.txt"] && read_file(r) == "one two", "file ops")
cleanup = seq([fn() => v_file, fn() => remove_file(r), fn() => remove_file(a)])
"#.replace("__OPS__", opsdir.to_str().unwrap())).unwrap();
    let (code, _, err) = run(&["run", fileplan.to_str().unwrap()]);
    assert_eq!(code, 0, "file ops stderr: {err}");
    // HTTP server: GET, POST with headers, 404, handler error -> 500
    let port: u16 = alloc_ports(1)[0];
    let dl_src = dir.join("dl_source.bin");
    let dl_pat: Vec<u8> = (0..1024).map(|i| (i % 251) as u8).collect();
    fs::write(&dl_src, &dl_pat).unwrap();
    let dl_dst = dir.join("downloaded.bin");
    let src = r#"server = http_serve(__PORT__, req => when req["path"] { "/hello" => {status: 200, headers: {"Content-Type": "text/plain"}, body: "hi"}, "/echo" => {status: 201, body: {method: req["method"], body: req["body"], blen: len(req["body_bytes"]), hdr: req["headers"]["x-test"]}}, "/bin" => {status: 200, body: bytes_from_ints([0, 1, 2, 255])}, "/file" => {status: 200, headers: {"Content-Type": "application/octet-stream"}, body_file: "__DLFILE__"}, "/redir" => {status: 302, headers: {"Location": "/hello"}, body: ""}, "/rel" => {status: 303, headers: {"Location": "./hello"}, body: ""}, "/boom" => fail("boom"), _ => nil }, {max_requests: 10, timeout_ms: 8000})
client = seq([
  fn() => let _ = sleep_ms(800) in http_request("http://127.0.0.1:__PORT__/hello"),
  fn() => http_request("http://127.0.0.1:__PORT__/echo", {method: "POST", headers: {"X-Test": "yes"}, body: "abc"}),
  fn() => http_get("http://127.0.0.1:__PORT__/missing"),
  fn() => exec("curl", ["-sS", "http://127.0.0.1:__PORT__/boom"]),
  fn() => http_request("http://127.0.0.1:__PORT__/bin"),
  fn() => http_request("http://127.0.0.1:__PORT__/redir"),
  fn() => http_request("http://127.0.0.1:__PORT__/rel"),
  fn() => http_download("http://127.0.0.1:__PORT__/file", "__DLPATH__")
])
v1 = verify(client[0]["status"] == 200 && client[0]["body"] == "hi" && client[0]["headers"]["content-type"] == "text/plain" && client[0]["url"] == "http://127.0.0.1:__PORT__/hello" && type(client[0]["body_bytes"]) == "bytes", "http hello")
e = parse_json(client[1]["body"])
v2 = verify(client[1]["status"] == 201 && e["method"] == "POST" && e["body"] == "abc" && e["blen"] == 3 && e["hdr"] == "yes", "http echo")
v3 = verify(client[2]["status"] == 404 && client[2]["body"] == "not found", "http 404")
v4 = verify(parse_json(client[3]["out"])["code"] == "E_USER", "http 500")
v5 = verify(client[4]["status"] == 200 && client[4]["body_bytes"] == bytes_from_ints([0, 1, 2, 255]), "http binary body")
v6 = verify(client[5]["status"] == 200 && client[5]["body"] == "hi" && client[5]["url"] == "http://127.0.0.1:__PORT__/hello", "http redirect absolute")
v7 = verify(client[6]["status"] == 200 && client[6]["body"] == "hi" && client[6]["url"] == "http://127.0.0.1:__PORT__/hello", "http redirect relative")
v8 = verify(client[7]["status"] == 200 && client[7]["bytes"] == 1024 && read_bytes("__DLPATH__") == read_bytes("__DLFILE__"), "http_download/body_file")
"#.replace("__PORT__", &port.to_string()).replace("__DLFILE__", dl_src.to_str().unwrap()).replace("__DLPATH__", dl_dst.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "http interp stderr: {err}");
    let out_bin = dir.join("http_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "http build stderr: {err}");
    let o = Command::new(&out_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "http aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    // raw HTTP/1.1 checks: keep-alive, chunked request body, pipelined requests
    let port2 = port + 1;
    let raw_plan_path = dir.join("http_raw_server.ail");
    let raw_src = r#"server = http_serve(__PORT__, req => when req["path"] { "/hi" => "hello", "/echo" => {status: 200, body: {body: req["body"], blen: len(req["body_bytes"])}}, _ => nil }, {max_requests: 5, timeout_ms: 8000})
v = verify(server["served"] == 5, "raw server served")
"#.replace("__PORT__", &port2.to_string());
    fs::write(&raw_plan_path, raw_src).unwrap();
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let spawn_raw_server = || Command::new(bin()).args(["run", raw_plan_path.to_str().unwrap()]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let srv = spawn_raw_server();
    let mut ready = false;
    for _ in 0..150 {
        if TcpStream::connect(("127.0.0.1", port2)).is_ok() { ready = true; break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ready, "raw http server did not start");
    fn read_raw_resp(stream: &mut TcpStream, label: &str) -> (u16, String, Vec<u8>) {
        let mut buf: Vec<u8> = Vec::new();
        let mut byte = [0u8; 1];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut byte) {
                Ok(1) => buf.push(byte[0]),
                Ok(_) => panic!("eof reading headers: {label}"),
                Err(e) => panic!("read error reading headers ({label}): {e}"),
            }
        }
        let pos = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&buf[..pos]).to_string();
        let mut lines = head.split("\r\n");
        let status: u16 = lines.next().unwrap().split_whitespace().nth(1).unwrap().parse().unwrap();
        let mut hdrs = String::new();
        let mut clen = 0usize;
        for l in lines {
            hdrs.push_str(l); hdrs.push('\n');
            if l.to_ascii_lowercase().starts_with("content-length:") {
                clen = l.split(':').nth(1).unwrap().trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; clen];
        if clen > 0 {
            match stream.read_exact(&mut body) {
                Ok(()) => {}
                Err(e) => panic!("read error reading body ({label}): {e}"),
            }
        }
        (status, hdrs, body)
    }
    // 1) keep-alive: two requests on one connection
    let mut c = TcpStream::connect(("127.0.0.1", port2)).unwrap();
    c.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    c.write_all(b"GET /hi HTTP/1.1\r\nHost: x\r\nConnection: keep-alive\r\n\r\n").unwrap();
    let (st, hd, body) = read_raw_resp(&mut c, "ka1");
    assert_eq!(st, 200);
    assert_eq!(body, b"hello");
    assert!(hd.to_ascii_lowercase().contains("connection: keep-alive"), "headers: {hd}");
    c.write_all(b"GET /hi HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let (st, hd, body) = read_raw_resp(&mut c, "ka2");
    assert_eq!((st, body.as_slice()), (200, b"hello".as_slice()));
    assert!(hd.to_ascii_lowercase().contains("connection: close"), "headers: {hd}");
    drop(c);
    // 2) chunked request body with extension
    let mut c = TcpStream::connect(("127.0.0.1", port2)).unwrap();
    c.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    c.write_all(b"POST /echo HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4;e=1\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n").unwrap();
    let (st, _, body) = read_raw_resp(&mut c, "chunked");
    assert_eq!(st, 200);
    let body_s = String::from_utf8_lossy(&body).to_string();
    assert!(body_s.contains("Wikipedia") && body_s.contains("\"blen\":9"), "chunked body: {body_s}");
    drop(c);
    // 3) pipelined two requests on one connection
    let mut c = TcpStream::connect(("127.0.0.1", port2)).unwrap();
    c.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    c.write_all(b"GET /hi HTTP/1.1\r\nHost: x\r\n\r\nGET /hi HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let (st1, _, b1) = read_raw_resp(&mut c, "pipe1");
    let (st2, _, b2) = read_raw_resp(&mut c, "pipe2");
    assert_eq!((st1, b1.as_slice()), (200, b"hello".as_slice()));
    assert_eq!((st2, b2.as_slice()), (200, b"hello".as_slice()));
    drop(c);
    let raw_out = srv.wait_with_output().unwrap();
    assert_eq!(raw_out.status.code().unwrap_or(-1), 0, "raw server stderr: {}", String::from_utf8_lossy(&raw_out.stderr));
    // cli spec separate-value form in interpreter
    let spec_plan = dir.join("cli_spec.ail");
    fs::write(&spec_plan, "cs = cli({flags: {port: \"int\", verbose: \"bool\", name: \"string\", ratio: \"number\"}, defaults: {port: 1, name: \"none\"}})\nv = verify(cs[\"flags\"][\"port\"] == 9000 && cs[\"flags\"][\"verbose\"] == true && cs[\"flags\"][\"name\"] == \"alice\" && cs[\"flags\"][\"ratio\"] == 0.5 && cs[\"positional\"] == [\"p1\", \"p2\"], \"cli spec\")\n").unwrap();
    let (code, _, err) = run(&["run", spec_plan.to_str().unwrap(), "--", "--port", "9000", "--verbose", "--name", "alice", "--ratio", "0.5", "p1", "p2"]);
    assert_eq!(code, 0, "cli spec stderr: {err}");
}

#[test]
fn cli_test_fmt_repl_deps_and_aot_trace_work() {
    let dir = tmp_dir("tooling");
    // error provenance deps in interpreter and AOT
    let deps_plan = dir.join("deps.ail");
    fs::write(&deps_plan, "a = 1\nb = a + 2\nc = verify(b == 99, \"bad\")\n").unwrap();
    let (code, _, err) = run(&["run", deps_plan.to_str().unwrap()]);
    assert_eq!(code, 10, "deps interp err: {err}");
    assert!(err.contains("\"deps\":[\"a\",\"b\"]"), "deps interp json: {err}");
    let deps_bin = dir.join("deps_bin");
    let (code, _, err) = run(&["build", deps_plan.to_str().unwrap(), "-o", deps_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "deps build: {err}");
    let o = Command::new(&deps_bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 10);
    let ae = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(ae.contains("\"deps\":[\"a\",\"b\"]"), "deps aot json: {ae}");
    // ail test runner
    let tdir = dir.join("testsuite");
    fs::create_dir_all(tdir.join("sub")).unwrap();
    fs::write(tdir.join("sub/pass.ail"), "a = 1\nv = verify(a == 1, \"pass\")\n").unwrap();
    fs::write(tdir.join("fail.ail"), "a = 1\nv = verify(a == 2, \"fail\")\n").unwrap();
    let (code, out, err) = run(&["test", tdir.to_str().unwrap()]);
    assert_eq!(code, 10, "test dir exit: {err}");
    assert!(out.contains("\"ok\":false") && out.contains("\"passed\":1") && out.contains("\"failed\":1") && out.contains("\"deps\":[\"a\"]"), "test summary: {out}");
    let (code, out, _) = run(&["test", tdir.join("sub/pass.ail").to_str().unwrap()]);
    assert_eq!(code, 0);
    assert!(out.contains("\"ok\":true") && out.contains("\"passed\":1"), "pass summary: {out}");
    // fmt canonical + check + write + parse/run
    let fmt_in = dir.join("fmt.ail");
    let src = "a: number = 1+2\nb = map([1,2,3], x => x * 2)\nd = n => when n { 0 => 1, _ if n > 0 => let y = n - 1 in d(y), _ => fail(\"neg\") }\nh = ?{number, hint: \"answer\", must: a == 3}\nm = {\"Content-Type\": \"text/plain\", plain: true}\ns = \"line\\nquote\\\"slash\\\\\"\n";
    fs::write(&fmt_in, src).unwrap();
    let (code, formatted, err) = run(&["fmt", fmt_in.to_str().unwrap()]);
    assert_eq!(code, 0, "fmt stderr: {err}");
    assert!(formatted.contains("a: number = 1 + 2") && formatted.contains("\"Content-Type\": \"text/plain\""), "formatted: {formatted}");
    // comments, blank lines and trailing comments survive formatting; minimal parens keep precedence
    let csrc = "# top comment\nx = 1  # trailing\ny = x + 2\n\n# section\nz = (y * 3) + (1 * 2)\nw = map([1,2,3], i => (i + 1) * 2)\n# tail\n";
    let cfile = dir.join("fmt_comments.ail");
    fs::write(&cfile, csrc).unwrap();
    let (code, cformatted, err) = run(&["fmt", cfile.to_str().unwrap()]);
    assert_eq!(code, 0, "fmt comments: {err}");
    for needle in ["# top comment", "x = 1  # trailing", "\n\n# section\n", "z = y * 3 + 1 * 2", "w = map([1, 2, 3], i => ((i + 1) * 2))", "# tail\n"] {
        assert!(cformatted.contains(needle), "comment fmt missing {needle:?} in:\n{cformatted}");
    }
    fs::write(&cfile, &cformatted).unwrap();
    let (code, _, err) = run(&["fmt", "--check", cfile.to_str().unwrap()]);
    assert_eq!(code, 0, "comment fmt idempotent: {err}");
    let (code, _, err) = run(&["check", cfile.to_str().unwrap()]);
    assert_eq!(code, 0, "comment fmt check: {err}");
    // fmt accepts several files and directories; --check reports every noncanonical file
    let fdir = dir.join("fmtdir");
    fs::create_dir_all(fdir.join("sub")).unwrap();
    fs::write(fdir.join("a.ail"), "a = 1\n").unwrap();
    fs::write(fdir.join("sub/b.ail"), "b=2+3\n").unwrap();
    let (code, _, err) = run(&["fmt", "--check", fdir.to_str().unwrap()]);
    assert_eq!(code, 1, "dir fmt check should fail: {err}");
    assert!(err.contains("sub/b.ail") || err.contains("b.ail"), "dir fmt check names file: {err}");
    let (code, _, err) = run(&["fmt", "-w", fdir.to_str().unwrap()]);
    assert_eq!(code, 0, "dir fmt write: {err}");
    let (code, _, err) = run(&["fmt", "--check", fdir.to_str().unwrap()]);
    assert_eq!(code, 0, "dir fmt check after write: {err}");
    assert_eq!(fs::read_to_string(fdir.join("sub/b.ail")).unwrap(), "b = 2 + 3\n");
    let fmt_out = dir.join("fmt_out.ail");
    fs::write(&fmt_out, &formatted).unwrap();
    let (code, chk, err) = run(&["check", fmt_out.to_str().unwrap()]);
    assert_eq!(code, 0, "formatted check: {chk} {err}");
    let (code, _, _) = run(&["fmt", "--check", fmt_in.to_str().unwrap()]);
    assert_eq!(code, 1, "noncanonical check should fail");
    let (code, _, err) = run(&["fmt", "-w", fmt_in.to_str().unwrap()]);
    assert_eq!(code, 0, "fmt -w: {err}");
    let (code, _, err) = run(&["fmt", "--check", fmt_in.to_str().unwrap()]);
    assert_eq!(code, 0, "fmt check after write: {err}");
    let run_plan = dir.join("fmt_run.ail");
    fs::write(&run_plan, "a = 1 + 2\nb = map([1,2,3], x => x * 2)\nc = when b { [2,4,6] => \"yes\", _ => \"no\" }\nv = verify(a == 3 && c == \"yes\", \"fmt roundtrip\")\n").unwrap();
    let (code, formatted, err) = run(&["fmt", run_plan.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    fs::write(&run_plan, formatted).unwrap();
    let (code, _, err) = run(&["run", run_plan.to_str().unwrap()]);
    assert_eq!(code, 0, "formatted run: {err}");
    // REPL via piped stdin
    let mut child = Command::new(bin()).args(["repl"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    use std::io::Write;
    child.stdin.as_mut().unwrap().write_all(b"x = 1 + 2\nx * 3\nf = (a, b) => a + b\nf(2, 4)\npoly = (1 +\n  2)\npoly * 4\n:env\n:quit\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code().unwrap_or(-1), 0);
    let ro = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(ro.contains("{\"name\":\"x\",\"value\":3}") && ro.contains("\n9\n") && ro.contains("\n6\n") && ro.contains("{\"name\":\"poly\",\"value\":3}") && ro.contains("\n12\n") && ro.contains("\"x\":3"), "repl stdout: {ro}");
    // AOT trace via AIL_TRACE
    let trace_plan = dir.join("trace.ail");
    fs::write(&trace_plan, "a = 1\nb = sleep_ms(20)\nc = a + 1\n").unwrap();
    let trace_bin = dir.join("trace_bin");
    let (code, _, err) = run(&["build", trace_plan.to_str().unwrap(), "-o", trace_bin.to_str().unwrap()]);
    assert_eq!(code, 0, "trace build: {err}");
    let trace_file = dir.join("trace.jsonl");
    let o = Command::new(&trace_bin).env("AIL_TRACE", &trace_file).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0);
    let tr = fs::read_to_string(&trace_file).unwrap();
    assert!(tr.contains("\"node\":\"a\"") && tr.contains("\"node\":\"b\"") && tr.contains("\"node\":\"c\"") && tr.contains("\"deps\":[\"a\"]") && tr.contains("\"ms\":"), "aot trace: {tr}");
}

#[test]
fn module_aliases_manifest_and_vendoring_work() {
    let dir = tmp_dir("pkg");
    let src = dir.join("mathsrc");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("main.ail"), "base = 10\ntwice = base * 2\nadd = x => x + twice\n").unwrap();
    let proj = dir.join("proj");
    fs::create_dir_all(&proj).unwrap();
    let main = proj.join("main.ail");
    fs::write(&main, "use \"math\" as m\nuse \"math\" as n\nv = verify(m::base == 10 && m::twice == 20 && m::add(5) == 25 && n::base + m::twice == 30, \"aliases\")\n").unwrap();
    let out = Command::new(bin()).current_dir(&proj).args(["add", "math", src.to_str().unwrap()]).output().unwrap();
    assert_eq!(out.status.code().unwrap_or(-1), 0, "add stderr: {}", String::from_utf8_lossy(&out.stderr));
    let out_s = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out_s.contains("\"alias\":\"math\""), "add output: {out_s}");
    let manifest = fs::read_to_string(proj.join("ail.json")).unwrap();
    assert!(manifest.contains("\"math\":\"vendor/math/main.ail\""), "manifest: {manifest}");
    assert!(proj.join("vendor/math/main.ail").is_file());
    let (code, _, err) = run(&["run", main.to_str().unwrap()]);
    assert_eq!(code, 0, "alias run stderr: {err}");
    let bin_path = dir.join("alias_bin");
    let (code, _, err) = run(&["build", main.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "alias build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "alias aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    // file module vendoring + manifest resolution
    let util = dir.join("util.ail");
    fs::write(&util, "val = 42\n").unwrap();
    let use_file = proj.join("use_file.ail");
    fs::write(&use_file, "use \"util\" as u\nv = verify(u::val == 42, \"file alias\")\n").unwrap();
    let out = Command::new(bin()).current_dir(&proj).args(["add", "util", util.to_str().unwrap()]).output().unwrap();
    assert_eq!(out.status.code().unwrap_or(-1), 0, "add file stderr: {}", String::from_utf8_lossy(&out.stderr));
    let (code, _, err) = run(&["run", use_file.to_str().unwrap()]);
    assert_eq!(code, 0, "file alias stderr: {err}");
    assert!(proj.join("vendor/util.ail").is_file());
    // verify fmt preserves aliases
    let (code, formatted, err) = run(&["fmt", main.to_str().unwrap()]);
    assert_eq!(code, 0, "fmt aliases stderr: {err}");
    assert!(formatted.contains("use \"math\" as m") && formatted.contains("use \"math\" as n"), "fmt aliases: {formatted}");
}


#[test]
fn builtin_tls_https_client_verifies_and_streams() {
    let dir = tmp_dir("tls");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cert = manifest.join("tests/fixtures/tls_cert.pem");
    let key = manifest.join("tests/fixtures/tls_key.pem");
    let server_py = manifest.join("tests/fixtures/https_server.py");
    let port: u16 = alloc_ports(1)[0];
    let mut srv = Command::new("python3").args([server_py.to_str().unwrap(), &port.to_string(), cert.to_str().unwrap(), key.to_str().unwrap()])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut ready = false;
    for _ in 0..120 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() { ready = true; break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ready, "https fixture server did not start");
    let dl_path = dir.join("tls_download.bin");
    let src = r#"u = "https://127.0.0.1:__PORT__"
cert = "__CERT__"
rej = attempt(fn() => http_request(u + "/hello"), (e) => e["code"])
v0 = verify(rej == "E_TLS", "self-signed rejected")
ok = http_request(u + "/hello", {ca_file: cert})
v1 = verify(ok["status"] == 200 && ok["body"] == "hello tls" && ok["url"] == u + "/hello" && ok["headers"]["content-type"] == "text/plain" && type(ok["body_bytes"]) == "bytes", "https ca_file")
lh = http_request("https://localhost:__PORT__/hello", {ca_file: cert})
v2 = verify(lh["status"] == 200 && lh["body"] == "hello tls", "https dns hostname")
v3 = verify(http_request(u + "/bin", {verify_tls: false})["body_bytes"] == bytes_from_ints([0, 1, 2, 255]), "https binary")
v4 = verify(http_request(u + "/chunked", {verify_tls: false})["body"] == "abcdef", "https chunked")
rd = http_request(u + "/redirect", {ca_file: cert})
v5 = verify(rd["status"] == 200 && rd["body"] == "hello tls" && rd["url"] == u + "/hello", "https redirect")
put = http_request(u + "/echo", {method: "PUT", body: bytes_from_ints([1, 2, 3]), verify_tls: false})
v6 = verify(put["body_bytes"] == bytes_from_ints([1, 2, 3]) && put["headers"]["x-method"] == "PUT", "https put")
post = http_post(u + "/echo", "abc", {verify_tls: false})
v7 = verify(post["body"] == "abc" && post["headers"]["x-method"] == "POST", "https http_post")
get = http_get(u + "/hello", {verify_tls: false})
v8 = verify(get["body"] == "hello tls", "https http_get")
dl = http_download(u + "/bin", "__DLPATH__", {verify_tls: false})
v9 = verify(dl["status"] == 200 && dl["bytes"] == 4 && read_bytes("__DLPATH__") == bytes_from_ints([0, 1, 2, 255]), "https download")
dl2p = "__DLPATH2__"
dl2 = http_download(u + "/redirect", dl2p, {ca_file: cert})
v10 = verify(dl2["status"] == 200 && dl2["url"] == u + "/hello" && read_file(dl2p) == "hello tls", "https download redirect")
v11 = verify(attempt(fn() => http_request(u + "/hello", {ca_file: "__KEY__"}), (e) => e["code"] == "E_TLS"), "bad ca_file")
gz = http_request(u + "/gzip", {verify_tls: false, decompress: true})
v12 = verify(len(gz["body"]) == 200 && gz["body"] == "hello gzip response hello gzip response hello gzip response hello gzip response hello gzip response hello gzip response hello gzip response hello gzip response hello gzip response hello gzip response ", "https gzip decompress")
df = http_request(u + "/deflate", {verify_tls: false, decompress: true})
v13 = verify(len(df["body"]) == 230 && df["body"] == "hello deflate response hello deflate response hello deflate response hello deflate response hello deflate response hello deflate response hello deflate response hello deflate response hello deflate response hello deflate response ", "https deflate decompress")
rawgz = http_request(u + "/gzip", {verify_tls: false})
v14 = verify(len(rawgz["body_bytes"]) < 200, "decompress default off")
"#.replace("__PORT__", &port.to_string())
       .replace("__CERT__", cert.to_str().unwrap())
       .replace("__KEY__", key.to_str().unwrap())
       .replace("__DLPATH__", dl_path.to_str().unwrap())
       .replace("__DLPATH2__", dir.join("tls_dl2.bin").to_str().unwrap());
    let plan = dir.join("tls.ail");
    fs::write(&plan, src).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    let _ = srv.kill();
    let _ = srv.wait();
    assert_eq!(code, 0, "tls interp stderr: {err}");
    let bin_path = dir.join("tls_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "tls build stderr: {err}");
    let mut srv2 = Command::new("python3").args([server_py.to_str().unwrap(), &port.to_string(), cert.to_str().unwrap(), key.to_str().unwrap()])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut ready2 = false;
    for _ in 0..120 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() { ready2 = true; break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ready2, "https fixture server did not restart");
    let o = Command::new(&bin_path).output().unwrap();
    let _ = srv2.kill();
    let _ = srv2.wait();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "tls aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn builtin_tls_server_and_mutual_tls_work() {
    let dir = tmp_dir("tls_server");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cert = manifest.join("tests/fixtures/tls_cert.pem");
    let key = manifest.join("tests/fixtures/tls_key.pem");
    let port: u16 = 61000 + (std::process::id() % 1000) as u16;
    let port2 = port + 1;
    let src = r#"cert = "__CERT__"
key = "__KEY__"
srv = http_serve(__PORT__, req => when req["path"] {
  "/hello" => {status: 200, headers: {"Content-Type": "application/json"}, body: {msg: "hi tls", tls: req["tls"], method: req["method"]}},
  "/bin" => {status: 200, body: bytes_from_ints([0, 1, 2, 255])},
  "/redirect" => {status: 302, headers: {"Location": "/hello"}, body: ""},
  _ => nil
}, {max_requests: 6, timeout_ms: 5000, tls_cert: cert, tls_key: key})
srv2 = http_serve(__PORT2__, req => {status: 200, body: "mtls ok"}, {max_requests: 1, timeout_ms: 5000, tls_cert: cert, tls_key: key, tls_client_ca: cert})
probe = (url, opts) => loop_while({tries: 0, out: nil}, fn(st) => st["tries"] < 60 and (st["out"] == nil or st["out"]["code"] == "E_HTTP"), fn(st) => let _ = sleep_ms(250) in let r = attempt(fn() => http_request(url, opts), (e) => {code: e["code"], msg: e["msg"]}) in {tries: st["tries"] + 1, out: r})
cl = seq([
  fn() => probe("https://127.0.0.1:__PORT__/hello", {})["out"],
  fn() => http_request("https://127.0.0.1:__PORT__/hello", {ca_file: cert}),
  fn() => http_request("https://localhost:__PORT__/hello", {ca_file: cert}),
  fn() => http_request("https://127.0.0.1:__PORT__/bin", {ca_file: cert}),
  fn() => http_request("https://127.0.0.1:__PORT__/redirect", {ca_file: cert}),
  fn() => http_post("https://127.0.0.1:__PORT__/hello", "x", {ca_file: cert})
])
v0 = verify(cl[0]["code"] == "E_TLS", "https server rejects untrusted (got " + str(cl[0]) + ")")
j1 = parse_json(cl[1]["body"])
v1 = verify(cl[1]["status"] == 200 && j1["msg"] == "hi tls" && j1["tls"] == true && j1["method"] == "GET", "https server ca_file")
v2 = verify(cl[2]["status"] == 200 && parse_json(cl[2]["body"])["msg"] == "hi tls", "https server localhost")
v3 = verify(cl[3]["body_bytes"] == bytes_from_ints([0, 1, 2, 255]), "https server binary")
v4 = verify(cl[4]["status"] == 200 && parse_json(cl[4]["body"])["msg"] == "hi tls" && cl[4]["url"] == "https://127.0.0.1:__PORT__/hello", "https server redirect")
v5 = verify(cl[5]["status"] == 200 && parse_json(cl[5]["body"])["method"] == "POST", "https server post")
cl2 = seq([
  fn() => probe("https://127.0.0.1:__PORT2__/x", {ca_file: cert})["out"],
  fn() => http_request("https://127.0.0.1:__PORT2__/x", {ca_file: cert, cert_file: cert, key_file: key})
])
v6 = verify(cl2[0]["code"] == "E_TLS", "mtls rejects missing client cert (got " + str(cl2[0]) + ")")
v7 = verify(cl2[1]["status"] == 200 && cl2[1]["body"] == "mtls ok", "mtls client cert succeeds")
"#.replace("__CERT__", cert.to_str().unwrap())
   .replace("__KEY__", key.to_str().unwrap())
   .replace("__PORT__", &port.to_string())
   .replace("__PORT2__", &port2.to_string());
    let plan = dir.join("tls_server.ail");
    fs::write(&plan, src).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "tls server interp stderr: {err}");
    let bin_path = dir.join("tls_server_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "tls server build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "tls server aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}


#[test]
fn selectors_timezone_zip_multipart_work_in_interp_and_aot() {
    let dir = tmp_dir("newcaps");
    let zip_in = dir.join("in.zip");
    let zip_out = dir.join("out");
    // Create a deflated test archive with Python's zipfile when available.
    let py = Command::new("python3").args(["-c", r#"
import sys, zipfile
p = sys.argv[1]
with zipfile.ZipFile(p, 'w', zipfile.ZIP_DEFLATED) as z:
    z.writestr('dir/', '')
    z.writestr('dir/a.txt', 'hello zip deflate ' * 100)
    z.writestr('数据.bin', bytes(range(256)) * 3)
    z.writestr('empty.txt', '')
"#, zip_in.to_str().unwrap()]).status();
    assert!(py.map(|s| s.success()).unwrap_or(false), "python3 zipfile fixture failed");
    let tz_ok = ["/usr/share/zoneinfo/America/New_York", "/usr/share/lib/zoneinfo/America/New_York"].iter().any(|p| Path::new(p).exists())
        || std::env::var("TZDIR").ok().map(|d| Path::new(&d).join("America/New_York").exists()).unwrap_or(false);
    let tz_part = if tz_ok {
        r#"
jan = date_parse("2024-01-15T12:00:00Z")
jul = date_parse("2024-07-15T12:00:00Z")
vtz1 = verify(tz_offset("America/New_York", jan) == -300 && tz_offset("America/New_York", jul) == -240, "tz offsets")
vtz2 = verify(date_format(jan, "%Y-%m-%d %H:%M %z", "America/New_York") == "2024-01-15 07:00 -0500" && date_format(jul, "%Y-%m-%d %H:%M %z", "America/New_York") == "2024-07-15 08:00 -0400", "tz format")
vtz3 = verify(date_from_parts({year: 2024, month: 7, day: 15, hour: 8, minute: 0, tz: "America/New_York"}) == jul, "tz from parts")
vtz4 = verify(date_format(jul, "%Y-%m-%d %H:%M", "Europe/London") == "2024-07-15 13:00" && date_format(jul, "%H %z", "+08:00") == "20 +0800", "tz other")
vtz5 = verify(attempt(fn() => date_format(jan, "%Y", "No/Such_Zone"), (e) => e["code"]) == "E_DATE", "tz bad")
"#
    } else { "" };
    let src = r#"
doc = html_parse("<div id='main'><p class='a b'>p1</p><section><p class='b'>p2</p><a href='/docs/a.html' data-x='foo bar'>link</a><a href='https://x.org/b.pdf'>pdf</a></section><ul><li class='active'>1</li><li>2</li></ul></div>")
vs1 = verify(len(html_select(doc, "div > p")) == 1 && node_text(html_select(doc, "div > p")[0]) == "p1", "select child")
vs2 = verify(len(html_select(doc, "div p")) == 2 && len(html_select(doc, "section > p")) == 1, "select desc")
vs3 = verify(len(html_select(doc, "a[href^='/docs']")) == 1 && len(html_select(doc, "a[href$='.pdf']")) == 1, "select prefix suffix")
vs4 = verify(len(html_select(doc, "a[href*='x.org']")) == 1 && len(html_select(doc, "a[data-x~='bar']")) == 1, "select contains word")
vs5 = verify(len(html_select(doc, "li[class!='active']")) == 1 && len(html_select(doc, "a[data-x='foo bar']")) == 1, "select neq quoted")
vs6 = verify(len(xml_find(xml_parse("<r><a><b id='1'>x</b></a><b id='2'>y</b></r>"), "r > b")) == 1, "select xml child")
__TZPART__
vh1 = verify(md5("") == "d41d8cd98f00b204e9800998ecf8427e" && md5("abc") == "900150983cd24fb0d6963f7d28e17f72" && sha1("") == "da39a3ee5e6b4b0d3255bfef95601890afd80709" && sha1("abc") == "a9993e364706816aba3e25717850c26c9cd0d89d", "md5 sha1 vectors")
vh2 = verify(hmac_sha512("key", "msg") == "1e4b55b925ccc28ed90d9d18fc2393fcbe164c0d84e67e173cc5aa486b7afc106633c66bdc309076f5f8d9fdbbb62456f894f2c23377fbcc12f4ab2940eb6d70", "hmac sha512 vector")
zs = zip_list("__ZIPIN__")
vz1 = verify(len(zs) == 4 && zs[0]["name"] == "dir/" && zs[0]["is_dir"] == true && zs[1]["method"] == "deflate" && zs[1]["size"] == 1800, "zip list")
vz2 = verify(len(zip_read("__ZIPIN__", "dir/a.txt")) == 1800 && re_test("^hello zip", bytes_to_text(zip_read("__ZIPIN__", "dir/a.txt"))), "zip read text")
vz3 = verify(bytes_to_ints(zip_read("__ZIPIN__", "数据.bin"))[0] == 0 && len(zip_read("__ZIPIN__", "数据.bin")) == 768 && len(zip_read("__ZIPIN__", "empty.txt")) == 0, "zip read bin")
zf = zip_extract("__ZIPIN__", "__ZIPOUT__")
vz4 = verify(len(zf) == 3 && len(read_bytes(join_path("__ZIPOUT__", "数据.bin"))) == 768 && re_test("^hello zip", read_file(join_path("__ZIPOUT__", "dir/a.txt"))), "zip extract")
vz5 = verify(attempt(fn() => zip_read("__ZIPIN__", "nope"), (e) => e["code"]) == "E_ZIP", "zip missing")
zc = zip_create("__ZIPCREATED__", [{"name": "big.txt", "data": "compress me compress me compress me compress me compress me compress me compress me compress me"}, {"name": "small.txt", "data": "x"}, {"name": "sub/", "data": nil}, {"name": "sub/c.bin", "data": bytes_from_ints([1,2,255])}])
vz6 = verify(len(zip_list(zc)) == 4 && bytes_to_text(zip_read(zc, "big.txt")) == "compress me compress me compress me compress me compress me compress me compress me compress me" && bytes_to_ints(zip_read(zc, "sub/c.bin")) == [1,2,255], "zip create")
mp = multipart_encode([{name: "title", value: "hello world"}, {name: "file", filename: "a.bin", data: bytes_from_ints([0,1,2,255]), content_type: "application/x-bin"}], {boundary: "BOUND"})
vm1 = verify(mp["content_type"] == "multipart/form-data; boundary=BOUND", "mp meta")
parts = multipart_parse(mp["content_type"], mp["body"])
vm2 = verify(len(parts) == 2 && parts[0]["name"] == "title" && bytes_to_text(parts[0]["data"]) == "hello world" && parts[0]["filename"] == nil, "mp field")
vm3 = verify(parts[1]["name"] == "file" && parts[1]["filename"] == "a.bin" && parts[1]["content_type"] == "application/x-bin" && bytes_to_ints(parts[1]["data"]) == [0,1,2,255], "mp file")
vm4 = verify(attempt(fn() => multipart_encode([{name: "x\r\ny", value: "z"}]), (e) => e["code"]) == "E_ARGS", "mp injection")
"#
        .replace("__TZPART__", tz_part)
        .replace("__ZIPIN__", zip_in.to_str().unwrap())
        .replace("__ZIPOUT__", zip_out.to_str().unwrap())
        .replace("__ZIPCREATED__", dir.join("created.zip").to_str().unwrap());
    let plan = dir.join("newcaps.ail");
    fs::write(&plan, src).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "newcaps interp stderr: {err}");
    let bin_path = dir.join("newcaps_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "newcaps build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "newcaps aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    // Validate created archive with Python zipfile when available.
    let check = Command::new("python3").args(["-c", r#"
import sys, zipfile
z = zipfile.ZipFile(sys.argv[1])
assert z.testzip() is None
assert z.read('big.txt') == b'compress me compress me compress me compress me compress me compress me compress me compress me'
assert z.read('sub/c.bin') == bytes([1,2,255])
"#, dir.join("created.zip").to_str().unwrap()]).status();
    if let Ok(st) = check { assert!(st.success(), "python zipfile rejects created archive"); }
}

#[test]
fn tar_toml_yaml_math_and_fs_helpers_work_in_interp_and_aot() {
    let dir = tmp_dir("formats");
    let tar_in = dir.join("in.tar.gz");
    let long_name = format!("very/long/{}file.txt", "segment_".repeat(15));
    let py = Command::new("python3").args(["-c", r#"
import sys, tarfile, io
p = sys.argv[1]
long = 'very/long/' + 'segment_' * 15 + 'file.txt'
with tarfile.open(p, 'w:gz', format=tarfile.PAX_FORMAT) as t:
    info = tarfile.TarInfo('dir/'); info.type = tarfile.DIRTYPE; t.addfile(info)
    data = b'hello tar world ' * 100
    info = tarfile.TarInfo('dir/a.txt'); info.size = len(data); t.addfile(info, io.BytesIO(data))
    info = tarfile.TarInfo(long); info.size = 5; t.addfile(info, io.BytesIO(b'long!'))
"#, tar_in.to_str().unwrap()]).status();
    assert!(py.map(|s| s.success()).unwrap_or(false), "python3 tarfile fixture failed");
    let toml_file = dir.join("in.toml");
    fs::write(&toml_file, r#"title = "TOML Example"
"quoted"."dotted key" = "x"
a.b.c = 3

[owner]
name = "Tom"
dob = 1979-05-27T07:32:00Z

[database]
ports = [8000, 8001, 8002]
temp_targets = { cpu = 79.5, case = 72.0 }
enabled = true
count = 1_000
hex = 0xDEAD_BEEF

[servers.alpha]
ip = "10.0.0.1"

[[products]]
name = "Hammer"

[[products]]
name = "Nail"
color = "gray"

[strings]
multi = """line1
line2 \n "quoted" """
lit = 'C:\Users\test'
mlit = '''
raw
line'''
"#).unwrap();
    let yaml_file = dir.join("in.yaml");
    fs::write(&yaml_file, r#"# demo
name: demo
enabled: true
count: 3
ratio: 1.5
empty: null
note: "a # b" # comment
tags:
  - alpha
  - beta
top_tags:
- one
- two
servers:
  - name: web1
    port: 8080
    opts:
      tls: true
      retries: 2
  - name: web2
    port: 8081
database:
  host: localhost
  ports: [5432, 5433]
  inline: {a: 1, b: [x, y]}
script: |
  line1
  line2
folded: >
  hello
  world
"quoted key": "value: with colon"
"#).unwrap();
    let tar_out = dir.join("created.tgz");
    let src = r#"
tt = tar_list("__TARIN__")
v1 = verify(len(tt) == 3 && tt[0]["name"] == "dir/" && tt[0]["type"] == "dir" && tt[1]["name"] == "dir/a.txt" && tt[1]["size"] == 1600, "tar list")
v2 = verify(len(tar_read("__TARIN__", "dir/a.txt")) == 1600 && bytes_to_text(tar_read("__TARIN__", "__LONG__")) == "long!", "tar read pax long")
tout = tar_extract("__TARIN__", "__TARDEST__")
v3 = verify(len(tout) == 2 && re_test("^hello tar", read_file(join_path("__TARDEST__", "dir/a.txt"))), "tar extract")
tcr = tar_create("__TAROUT__", [{"name": "a.txt", "data": "aaa"}, {"name": "sub/", "data": nil}, {"name": "sub/b.bin", "data": bytes_from_ints([1, 2, 255])}, {"name": "__LONG__", "data": "long!"}])
v4 = verify(len(tar_list(tcr)) == 4 && bytes_to_text(tar_read(tcr, "a.txt")) == "aaa" && bytes_to_ints(tar_read(tcr, "sub/b.bin")) == [1, 2, 255] && bytes_to_text(tar_read(tcr, "__LONG__")) == "long!", "tar create gz")

tm = toml_parse(read_file("__TOMLIN__"))
v5 = verify(tm["title"] == "TOML Example" && tm["owner"]["name"] == "Tom" && tm["owner"]["dob"] == "1979-05-27T07:32:00Z" && tm["a"]["b"]["c"] == 3, "toml basics")
v6 = verify(tm["database"]["ports"] == [8000, 8001, 8002] && tm["database"]["temp_targets"] == {cpu: 79.5, case: 72} && tm["database"]["enabled"] == true && tm["database"]["count"] == 1000 && tm["database"]["hex"] == 3735928559, "toml values")
v7 = verify(len(tm["products"]) == 2 && tm["products"][1]["color"] == "gray" && tm["servers"]["alpha"]["ip"] == "10.0.0.1" && tm["quoted"]["dotted key"] == "x", "toml tables")
v8 = verify(tm["strings"]["multi"] == "line1\nline2 \n \"quoted\" " && tm["strings"]["lit"] == "C:\\Users\\test" && tm["strings"]["mlit"] == "raw\nline", "toml strings")
toutm = toml_write({title: "My App", owner: {name: "Tom", age: 42}, tags: ["a", "b"], items: [{name: "x", v: 1}, {name: "y", v: 2}]})
v9 = verify(toml_parse(toutm) == {title: "My App", owner: {name: "Tom", age: 42}, tags: ["a", "b"], items: [{name: "x", v: 1}, {name: "y", v: 2}]}, "toml roundtrip")
write_file("__TOMLOUT__", toutm)
v10 = verify(attempt(fn() => toml_parse("a = 1\na = 2\n"), (e) => e["code"]) == "E_TOML" && attempt(fn() => toml_parse("[a]\nx=1\n[a]\ny=2\n"), (e) => e["code"]) == "E_TOML", "toml errors")

ym = yaml_parse(read_file("__YAMLIN__"))
v11 = verify(ym["name"] == "demo" && ym["enabled"] == true && ym["count"] == 3 && ym["ratio"] == 1.5 && ym["empty"] == nil && ym["note"] == "a # b", "yaml scalars")
v12 = verify(ym["tags"] == ["alpha", "beta"] && ym["top_tags"] == ["one", "two"] && ym["servers"][0]["opts"]["tls"] == true && ym["servers"][1]["port"] == 8081, "yaml nesting")
v13 = verify(ym["database"]["inline"] == {a: 1, b: ["x", "y"]} && ym["database"]["ports"] == [5432, 5433] && ym["script"] == "line1\nline2\n" && ym["folded"] == "hello world\n" && ym["quoted key"] == "value: with colon", "yaml flow/block")
ymo = {name: "app", enabled: true, count: 3, ratio: 1.5, empty: nil, tags: ["a", "b"], nested: {x: 1, y: [true, false]}, items: [{id: 1, name: "one"}, {id: 2, name: "two"}]}
yout = yaml_write(ymo)
v14 = verify(yaml_parse(yout) == ymo, "yaml roundtrip")
write_file("__YAMLOUT__", yout)
v15 = verify(attempt(fn() => yaml_parse("a: 1\na: 2\n"), (e) => e["code"]) == "E_YAML" && attempt(fn() => yaml_parse("a:\n\tb: 1\n"), (e) => e["code"]) == "E_YAML", "yaml errors")

v16 = verify(abs(-5) == 5 && abs(-2.5) == 2.5 && sqrt(9) == 3.0 && floor(2.9) == 2 && ceil(2.1) == 3 && round(2.5) == 3 && abs(round(1.2345, 2) - 1.23) < 0.000001, "math basic")
v17 = verify(abs(log_base(8, 2) - 3) < 0.000001 && abs(log2(8) - 3) < 0.000001 && abs(log10(1000) - 3) < 0.000001 && abs(ln(exp(1)) - 1) < 0.000001 && abs(sin(pi() / 2) - 1) < 0.000001 && hypot(3, 4) == 5.0, "math log/trig")
v18 = verify(is_inf(exp(1000)) == true && is_nan(exp(1000) / exp(1000)) == true && attempt(fn() => sqrt(-1), (e) => e["code"]) == "E_MATH" && attempt(fn() => ln(0), (e) => e["code"]) == "E_MATH" && attempt(fn() => asin(2), (e) => e["code"]) == "E_MATH", "math errors")
v19 = verify(random_float() >= 0.0 && random_float() < 1.0 && basename("/a/b/c.txt") == "c.txt" && extension("/a/b/c.txt") == ".txt" && extension("/a/b/c") == "", "random/path helpers")
v20 = verify(re_test("^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$", uuid()) && hex_encode(pbkdf2_hmac("sha256", "password", "salt", 2, 32)) == "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43", "uuid pbkdf2")
base = join_path("__DIR__", "tree")
dst = join_path("__DIR__", "tree_copy")
ops = seq([fn() => mkdir(join_path(base, "sub")), fn() => write_file(join_path(base, "sub/a.txt"), "hello"), fn() => copy_tree(base, dst)])
v21 = verify(ops[2] == dst && read_file(join_path(dst, "sub/a.txt")) == "hello", "copy_tree")
ops2 = let _ = v21 in seq([fn() => remove_dir_all(base), fn() => file_exists(base), fn() => file_exists(dst)])
v22 = verify(ops2[0] == base && ops2[1] == false && ops2[2] == true, "remove_dir_all")
ini = ini_parse("[server]\nhost = localhost\nport = 8080\n[client]\nname = app\nurl = http://x/?a=1\n")
v23 = verify(ini["server"]["host"] == "localhost" && ini["client"]["url"] == "http://x/?a=1" && ini_parse(ini_write(ini)) == ini, "ini roundtrip")
v24 = verify(attempt(fn() => ini_parse("[a]\nx=1\n[a]\n"), (e) => e["code"]) == "E_INI" && attempt(fn() => ini_parse("[a]\nx=1\nx=2\n"), (e) => e["code"]) == "E_INI", "ini errors")
"#
        .replace("__TARIN__", tar_in.to_str().unwrap())
        .replace("__TAROUT__", tar_out.to_str().unwrap())
        .replace("__TARDEST__", dir.join("tardest").to_str().unwrap())
        .replace("__LONG__", &long_name)
        .replace("__TOMLIN__", toml_file.to_str().unwrap())
        .replace("__TOMLOUT__", dir.join("out.toml").to_str().unwrap())
        .replace("__YAMLIN__", yaml_file.to_str().unwrap())
        .replace("__YAMLOUT__", dir.join("out.yaml").to_str().unwrap())
        .replace("__DIR__", dir.to_str().unwrap());
    let plan = dir.join("formats.ail");
    fs::write(&plan, src).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "formats interp stderr: {err}");
    let bin_path = dir.join("formats_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "formats build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "formats aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let pycheck = Command::new("python3").args(["-c", r#"
import sys, tarfile, tomllib, yaml
with tarfile.open(sys.argv[1], 'r:gz') as t:
    assert t.extractfile('a.txt').read() == b'aaa'
    assert t.extractfile('sub/b.bin').read() == bytes([1, 2, 255])
    assert t.extractfile('very/long/' + 'segment_' * 15 + 'file.txt').read() == b'long!'
assert tomllib.load(open(sys.argv[2], 'rb'))['owner']['name'] == 'Tom'
assert yaml.safe_load(open(sys.argv[3]))['name'] == 'app'
"#, tar_out.to_str().unwrap(), dir.join("out.toml").to_str().unwrap(), dir.join("out.yaml").to_str().unwrap()]).status();
    if let Ok(st) = pycheck { assert!(st.success(), "python rejects created tar/toml/yaml"); }
}

#[test]
fn websocket_client_server_and_tls_work_in_interp_and_aot() {
    let dir = tmp_dir("ws");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cert = manifest.join("tests/fixtures/tls_cert.pem");
    let key = manifest.join("tests/fixtures/tls_key.pem");
    let port: u16 = 63000 + (std::process::id() % 1000) as u16;
    let port2 = port + 1;
    let src = r#"
srv = ws_serve(__PORT__, msg => when msg["type"] {
  "binary" => {type: "binary", data: bytes_concat(bytes_from_text("B:"), msg["data"])},
  _ => "E:" + msg["data"]
}, {max_connections: 1, timeout_ms: 5000})
res = seq([
  fn() => let _ = sleep_ms(500) in ws_exchange("ws://127.0.0.1:__PORT__/chat", ["hello", bytes_from_ints([1, 2, 3]), {type: "ping", data: "p"}], {expect: 2})
])
r = res[0]
m = r["messages"]
v1 = verify(len(m) == 2 && m[0]["type"] == "text" && m[0]["data"] == "E:hello", "ws text echo")
v2 = verify(m[1]["type"] == "binary" && bytes_to_ints(m[1]["data"]) == [66, 58, 1, 2, 3] && r["url"] == "ws://127.0.0.1:__PORT__/chat", "ws binary echo")
srv2 = ws_serve(__PORT2__, msg => when msg["type"] {
  "binary" => {type: "binary", data: bytes_concat(bytes_from_text("S:"), msg["data"])},
  _ => "S:" + msg["data"]
}, {max_connections: 2, timeout_ms: 5000, tls_cert: "__CERT__", tls_key: "__KEY__"})
res2 = seq([
  fn() => let _ = sleep_ms(500) in attempt(fn() => ws_exchange("wss://127.0.0.1:__PORT2__/", ["x"]), (e) => e["code"]),
  fn() => ws_exchange("wss://127.0.0.1:__PORT2__/secure", ["secure", bytes_from_ints([7, 8])], {ca_file: "__CERT__", expect: 2})
])
v3 = verify(res2[0] == "E_TLS", "wss rejects untrusted")
m2 = res2[1]["messages"]
v4 = verify(len(m2) == 2 && m2[0]["data"] == "S:secure" && bytes_to_ints(m2[1]["data"]) == [83, 58, 7, 8], "wss client")
"#.replace("__PORT__", &port.to_string())
   .replace("__PORT2__", &port2.to_string())
   .replace("__CERT__", cert.to_str().unwrap())
   .replace("__KEY__", key.to_str().unwrap());
    let plan = dir.join("ws.ail");
    fs::write(&plan, src).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "ws interp stderr: {err}");
    let bin_path = dir.join("ws_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "ws build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "ws aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}


#[test]
fn yaml_anchors_zip64_and_encrypted_zip_work_in_interp_and_aot() {
    let dir = tmp_dir("yamlzip");
    let py_z64 = dir.join("py_zip64.zip");
    let py_f64 = dir.join("py_force64.zip");
    let our_enc = dir.join("our_enc.zip");
    let our_z64 = dir.join("our_z64.zip");
    let out_dir = dir.join("extract");
    let py_script = format!(
        "import zipfile\n\
         with zipfile.ZipFile({:?}, 'w', allowZip64=True) as z:\n\
         \x20   for i in range(66000): z.writestr(f'f{{i}}.txt', '')\n\
         with zipfile.ZipFile({:?}, 'w', allowZip64=True) as z:\n\
         \x20   with z.open('big.txt', 'w', force_zip64=True) as f: f.write(b'hello force64')\n",
        py_z64.to_str().unwrap(), py_f64.to_str().unwrap());
    assert!(Command::new("python3").args(["-c", &py_script]).status().unwrap().success(), "python zip64 fixture");
    let src = r#"
y = yaml_parse("defaults: &def\n  host: localhost\n  port: 80\nservice:\n  <<: *def\n  port: 8080\ncopy: *def\nforced: !!str 123\nbin: !!binary aGVsbG8=\nflow: [&x 1, *x]\n")
v1 = verify(y["service"]["host"] == "localhost" && y["service"]["port"] == 8080 && y["copy"]["port"] == 80 && y["forced"] == "123" && y["bin"] == bytes_from_text("hello") && y["flow"] == [1, 1], "yaml anchors/merge/tags")
docs = yaml_parse_all("---\na: 1\n---\nb: 2\n...\n---\n- x\n- y\n")
v2 = verify(len(docs) == 3 && docs[0]["a"] == 1 && docs[1]["b"] == 2 && docs[2] == ["x", "y"] && yaml_parse_all(yaml_write_all(docs)) == docs, "yaml multidoc")
v3 = verify(attempt(fn() => yaml_parse("a: *missing\n"), (e) => e["code"]) == "E_YAML", "yaml bad alias")
res = seq([
  fn() => verify(len(zip_list("__PYZ64__")) == 66000, "zip64 read count"),
  fn() => verify(zip_read("__PYF64__", "big.txt") == bytes_from_text("hello force64"), "zip64 extra"),
  fn() => let bg = join("", map(range(0, 2000), i => "compressible-")) in zip_create("__OURENC__", {"secret.txt": "hello encrypt", "big.txt": bg}, {password: "pw123"}),
  fn() => verify(zip_read("__OURENC__", "secret.txt", {password: "pw123"}) == bytes_from_text("hello encrypt"), "encrypted read"),
  fn() => verify(zip_read("__OURENC__", "big.txt", {password: "pw123"}) == bytes_from_text(join("", map(range(0, 2000), i => "compressible-"))), "encrypted deflate read"),
  fn() => verify(attempt(fn() => zip_read("__OURENC__", "secret.txt", {password: "bad"}), (e) => e["code"]) == "E_ZIP", "wrong password"),
  fn() => verify(attempt(fn() => zip_read("__OURENC__", "secret.txt"), (e) => e["code"]) == "E_ZIP", "missing password"),
  fn() => zip_extract("__OURENC__", "__OUT__", {password: "pw123"}),
  fn() => verify(read_file("__OUT__/secret.txt") == "hello encrypt", "encrypted extract"),
  fn() => zip_create("__OURZ64__", map(range(0, 66000), i => {name: "n" + str(i), data: ""})),
  fn() => verify(len(zip_list("__OURZ64__")) == 66000, "our zip64 count"),
  fn() => verify(zip_read("__OURZ64__", "n65999") == bytes_from_text(""), "our zip64 read"),
  fn() => zip_create("__OURAES__", {"secret.txt": "hello aes", "big.txt": "aes-data-payload"}, {password: "pw123", encryption: "aes256"}),
  fn() => verify(zip_read("__OURAES__", "secret.txt", {password: "pw123"}) == bytes_from_text("hello aes") && attempt(fn() => zip_read("__OURAES__", "secret.txt", {password: "bad"}), (e) => e["code"]) == "E_ZIP", "aes read/wrong pw"),
  fn() => let l = zip_list("__OURAES__") in verify(l[0]["encrypted"] == true && l[0]["encryption"] == "aes-256", "aes list")
])
v4 = verify(len(res) == 15, "zip steps")
"#.replace("__PYZ64__", py_z64.to_str().unwrap())
   .replace("__PYF64__", py_f64.to_str().unwrap())
   .replace("__OURENC__", our_enc.to_str().unwrap())
   .replace("__OUT__", out_dir.to_str().unwrap())
   .replace("__OURZ64__", our_z64.to_str().unwrap())
   .replace("__OURAES__", dir.join("our_aes.zip").to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "yaml/zip interp stderr: {err}");
    let validate_py = format!(
        "import zipfile\n\
         with zipfile.ZipFile({:?}) as z:\n\
         \x20   assert z.read('secret.txt', pwd=b'pw123') == b'hello encrypt'\n\
         \x20   assert z.read('big.txt', pwd=b'pw123') == b'compressible-' * 2000\n\
         \x20   assert all(i.flag_bits & 1 for i in z.infolist())\n\
         with zipfile.ZipFile({:?}) as z:\n\
         \x20   n = z.namelist()\n\
         \x20   assert len(n) == 66000 and n[-1] == 'n65999'\n",
        our_enc.to_str().unwrap(), our_z64.to_str().unwrap());
    let bin_path = dir.join("yamlzip_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "yaml/zip build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "yaml/zip aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert!(Command::new("python3").args(["-c", &validate_py]).status().unwrap().success(), "python validates our encrypted/zip64 archives");
}

#[test]
fn websocket_deflate_and_subprotocols_work_in_interp_and_aot() {
    let dir = tmp_dir("wsdef");
    let port: u16 = alloc_ports(1)[0];
    let src = r#"
srv = ws_serve(__PORT__, msg => when msg["type"] {
  "binary" => {type: "binary", data: bytes_concat(bytes_from_text("B:"), msg["data"]), protocol: msg["protocol"]},
  _ => "T:" + msg["data"] + ":" + msg["protocol"]
}, {max_connections: 3, timeout_ms: 8000, permessage_deflate: true, subprotocols: ["chat", "superchat"]})
res = seq([
  fn() => let _ = sleep_ms(500) in let bg = join("", map(range(0, 1000), i => "ws-deflate-")) in ws_exchange("ws://127.0.0.1:__PORT__/x", [bg, bytes_from_ints([1, 2, 3])], {expect: 2, permessage_deflate: true, subprotocols: ["other", "chat"]}),
  fn() => ws_exchange("ws://127.0.0.1:__PORT__/y", ["second"], {expect: 1, permessage_deflate: true, subprotocols: ["superchat"]}),
  fn() => attempt(fn() => ws_exchange("ws://127.0.0.1:__PORT__/z", ["bad"], {subprotocols: ["nope"]}), (e) => e["code"])
])
r0 = res[0]
m0 = r0["messages"]
v1 = verify(r0["protocol"] == "chat" && r0["permessage_deflate"] == true, "ws deflate negotiated")
v2 = verify(m0[0]["type"] == "text" && startswith(m0[0]["data"], "T:ws-deflate-") && endswith(m0[0]["data"], ":chat") && len(m0[0]["data"]) == 2 + 1000 * 11 + 5, "ws deflate big text")
v3 = verify(m0[1]["type"] == "binary" && bytes_to_ints(m0[1]["data"]) == [66, 58, 1, 2, 3], "ws deflate binary")
v4 = verify(res[1]["protocol"] == "superchat" && res[1]["messages"][0]["data"] == "T:second:superchat", "ws subprotocol 2")
v5 = verify(res[2] == "E_WS", "ws rejects unsupported subprotocol")
"#.replace("__PORT__", &port.to_string());
    let plan = write_plan(&dir, &src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "ws deflate interp stderr: {err}");
    let bin_path = dir.join("wsdef_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "ws deflate build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "ws deflate aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn http2_client_server_tls_alpn_and_curl_interop_work_in_interp_and_aot() {
    let dir = tmp_dir("h2");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cert = manifest.join("tests/fixtures/tls_cert.pem");
    let key = manifest.join("tests/fixtures/tls_key.pem");
    let hp = alloc_ports(3);
    let port: u16 = hp[0];
    let curl_port = hp[2];
    let big_file = dir.join("bigpost.bin");
    fs::write(&big_file, vec![b'Q'; 70000]).unwrap();
    let curl_src = r#"
srv = http_serve(__PORT__, req => when req["path"] {
  "/c" => req["version"],
  "/p" => "L=" + str(len(req["body"])),
  _ => nil
}, {max_requests: 2, timeout_ms: 8000, tls_cert: "__CERT__", tls_key: "__KEY__"})
"#.replace("__PORT__", &curl_port.to_string())
   .replace("__CERT__", cert.to_str().unwrap())
   .replace("__KEY__", key.to_str().unwrap());
    let curl_plan = dir.join("curl_h2.ail");
    fs::write(&curl_plan, curl_src).unwrap();
    let curl_has_h2 = Command::new("curl").arg("-V").output().map(|o| String::from_utf8_lossy(&o.stdout).contains("HTTP2")).unwrap_or(false);
    let mut child = Command::new(bin()).args(["run", curl_plan.to_str().unwrap()]).spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    let out_c = Command::new("curl").args(["-sk", "--http2", "-w", "\nVER=%{http_version}", &format!("https://127.0.0.1:{curl_port}/c")]).output().unwrap();
    let body_c = String::from_utf8_lossy(&out_c.stdout).to_string();
    if curl_has_h2 {
        assert!(body_c.contains("HTTP/2.0") && body_c.contains("VER=2"), "curl h2 GET: {body_c:?} {}", String::from_utf8_lossy(&out_c.stderr));
    } else {
        assert!(body_c.contains("HTTP/1.1") && body_c.contains("VER=1.1"), "curl h1 GET: {body_c:?}");
    }
    let big_str = big_file.to_str().unwrap().to_string();
    let out_p = Command::new("curl").args(["-sk", "--http2", "-H", "Expect:", "-H", "X-Test: c", "--data-binary", &format!("@{big_str}"), &format!("https://127.0.0.1:{curl_port}/p")]).output().unwrap();
    let body_p = String::from_utf8_lossy(&out_p.stdout).to_string();
    assert_eq!(body_p.trim(), "L=70000", "curl h2 POST large: {body_p:?} {}", String::from_utf8_lossy(&out_p.stderr));
    let _ = child.wait();
    let src = r#"
srv1 = http_serve(__PORT__, req => when req["path"] {
  "/hello" => {status: 200, headers: {"X-Ver": req["version"], "Content-Type": "text/plain"}, body: "V=" + req["version"] + "|P=" + req["path"] + "|Q=" + req["query"]},
  "/post" => {status: 200, body: "L=" + str(len(req["body"]))},
  _ => nil
}, {max_requests: 2, timeout_ms: 10000})
srv2 = http_serve(__PORT2__, req => when req["path"] {
  "/tls" => {status: 200, headers: {"X-Proto": req["version"]}, body: {v: req["version"], h: req["headers"]["x-test"]}},
  "/big" => join("", map(range(0, 17500), i => "abcd")),
  "/tls1" => {status: 200, body: {v: req["version"]}},
  _ => nil
}, {max_requests: 3, timeout_ms: 10000, tls_cert: "__CERT__", tls_key: "__KEY__"})
client = seq([
  fn() => let _ = sleep_ms(700) in http_request("http://127.0.0.1:__PORT__/hello?x=1", {http2: true, timeout_s: 10}),
  fn() => let bg = join("", map(range(0, 17500), i => "abcd")) in http_request("http://127.0.0.1:__PORT__/post", {method: "POST", http2: true, body: bg, timeout_s: 10}),
  fn() => http_request("https://127.0.0.1:__PORT2__/tls", {ca_file: "__CERT__", headers: {"X-Test": "h2"}, timeout_s: 10}),
  fn() => http_request("https://127.0.0.1:__PORT2__/big", {ca_file: "__CERT__", timeout_s: 10}),
  fn() => http_request("https://127.0.0.1:__PORT2__/tls1", {ca_file: "__CERT__", http2: false, timeout_s: 10})
])
v1 = verify(client[0]["status"] == 200 && client[0]["body"] == "V=HTTP/2.0|P=/hello|Q=x=1" && client[0]["headers"]["x-ver"] == "HTTP/2.0", "h2c GET")
v2 = verify(client[1]["body"] == "L=70000", "h2c POST flow control")
j = parse_json(client[2]["body"])
v3 = verify(client[2]["status"] == 200 && j["v"] == "HTTP/2.0" && j["h"] == "h2" && client[2]["headers"]["x-proto"] == "HTTP/2.0", "TLS ALPN h2 GET")
v4 = verify(len(client[3]["body"]) == 70000 && client[3]["body"] == join("", map(range(0, 17500), i => "abcd")), "TLS h2 big response")
v5 = verify(parse_json(client[4]["body"])["v"] == "HTTP/1.1", "http2 false forces HTTP/1.1")
"#.replace("__PORT__", &port.to_string())
   .replace("__PORT2__", &(port + 1).to_string())
   .replace("__CERT__", cert.to_str().unwrap())
   .replace("__KEY__", key.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "h2 interp stderr: {err}");
    let bin_path = dir.join("h2_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "h2 build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "h2 aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn builtin_sqlite_engine_sql_subset_autoindex_and_file_interop_work_in_interp_and_aot() {
    let dir = tmp_dir("sqlite_engine");
    let db = dir.join("engine.db");
    let pydb = dir.join("from_python.db");
    let src = r#"
db = "__DB__"
r = seq([
  fn() => sqlite_batch(db, [
    "CREATE TABLE people (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, age INT DEFAULT 18, bio TEXT)",
    "INSERT INTO people (name, age, bio) VALUES ('alice', 30, 'hello'), ('bob', NULL, NULL)"
  ]),
  fn() => sqlite_exec(db, "UPDATE people SET age = age + 1, bio = coalesce(bio, 'none') WHERE name = ?", ["bob"]),
  fn() => sqlite_query(db, "SELECT name, age, bio, upper(name) AS up FROM people WHERE age IS NULL OR age BETWEEN 30 AND 40 ORDER BY name DESC LIMIT 2"),
  fn() => sqlite_batch(db, [
    "CREATE TABLE comp (a TEXT, b INTEGER, c TEXT, PRIMARY KEY (a, b), UNIQUE (c))",
    "INSERT INTO comp VALUES ('x', 1, 'z'), ('x', 2, 'y')",
    "DELETE FROM comp WHERE b = 2",
    "DROP TABLE IF EXISTS missing"
  ]),
  fn() => attempt(fn() => sqlite_exec(db, "INSERT INTO comp VALUES ('x', 1, 'q')"), e => e["code"]),
  fn() => attempt(fn() => sqlite_exec(db, "INSERT INTO people (name) VALUES ('alice')"), e => e["code"]),
  fn() => attempt(fn() => sqlite_exec(db, "INSERT INTO people (name) VALUES (NULL)"), e => e["code"]),
  fn() => sqlite_query(db, "SELECT COUNT(*) AS n, SUM(age) AS s, TOTAL(age) AS t FROM people WHERE name = 'none'"),
  fn() => sqlite_query(db, "SELECT c.a, c.b, p.name FROM comp c LEFT JOIN people p ON c.a = p.name ORDER BY c.b"),
  fn() => sqlite_batch(":memory:", ["CREATE TABLE t (k TEXT UNIQUE, v INTEGER)", {sql: "INSERT INTO t (v) VALUES (?)", params: [5]}, "SELECT k, v FROM t"]),
  fn() => sqlite_query(db, "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name"),
  fn() => attempt(fn() => sqlite_batch(db, ["INSERT INTO people (name) VALUES ('rollback')", "INSERT INTO missing VALUES (1)"]), e => e["code"]),
  fn() => sqlite_query(db, "SELECT name FROM people WHERE name = 'rollback'"),
  fn() => sqlite_query(db, "SELECT name FROM sqlite_sequence"),
  fn() => sqlite_query("__PYDB__", "SELECT COUNT(*) AS n, SUM(v) AS s FROM u WHERE v >= 50"),
  fn() => sqlite_query("__PYDB__", "SELECT k, length(b) AS blen FROM big WHERE b IS NOT NULL ORDER BY k")
])
verify(r[0][1]["last_id"] == 2 && r[1]["changes"] == 1 && r[2][0]["age"] == nil && r[2][0]["up"] == "BOB" && len(r[2]) == 2, "sqlite basic")
verify(r[3][0]["changes"] == 0 && r[3][1]["changes"] == 2 && r[3][2]["changes"] == 1 && r[4] == "E_DB" && r[5] == "E_DB" && r[6] == "E_DB", "sqlite constraints")
verify(r[7] == [{n: 0, s: nil, t: 0}] && r[8] == [{a: "x", b: 1, name: nil}] && r[9][2]["rows"] == [{k: nil, v: 5}], "sqlite aggregate/join/memory")
verify(len(r[10]) == 3 && r[11] == "E_DB" && r[12] == [] && r[13] == [{name: "people"}], "sqlite schema/rollback/sequence")
verify(r[14] == [{n: 250, s: 43625}] && r[15] == [{k: "z", blen: 42000}], "sqlite reads python file")
"#.replace("__DB__", db.to_str().unwrap()).replace("__PYDB__", pydb.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    // Python creates a database with a multi-page table, overflow blob, and unique index.
    let prep_py = format!(r#"
import sqlite3, os
p = {:?}
if os.path.exists(p): os.remove(p)
c = sqlite3.connect(p)
c.execute("CREATE TABLE u (k TEXT UNIQUE, v INTEGER)")
c.execute("CREATE TABLE big (k TEXT, b BLOB)")
c.executemany("INSERT INTO u VALUES (?,?)", [(f"k{{i:04d}}", i) for i in range(300)])
c.execute("INSERT INTO big VALUES ('z', ?)", (b"0123456789" * 4200,))
c.commit(); c.close()
"#, pydb.to_str().unwrap());
    assert!(Command::new("python3").args(["-c", &prep_py]).status().unwrap().success(), "python prepares sqlite fixture");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "sqlite engine interp stderr: {err}");
    let _ = fs::remove_file(&db);
    let bin_path = dir.join("sqlite_engine_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin_path.to_str().unwrap()]);
    assert_eq!(code, 0, "sqlite engine build stderr: {err}");
    let o = Command::new(&bin_path).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "sqlite engine aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let check_py = format!(r#"
import sqlite3
p = {:?}
c = sqlite3.connect(p)
assert c.execute("pragma integrity_check").fetchall() == [("ok",)]
names = [r[0] for r in c.execute("select name from sqlite_master where type='table' order by name")]
assert names == ["comp", "people", "sqlite_sequence"], names
assert c.execute("select id,name,age,bio from people order by id").fetchall() == [(1, "alice", 30, "hello"), (2, "bob", None, "none")]
assert c.execute("select * from comp").fetchall() == [("x", 1, "z")]
assert c.execute("select * from sqlite_sequence").fetchall() == [("people", 2)]
c.execute("insert into comp values ('y', 1, 'w')")
c.execute("update people set age = 50 where name = 'alice'")
c.commit()
assert c.execute("pragma integrity_check").fetchall() == [("ok",)]
c.close()
"#, db.to_str().unwrap());
    assert!(Command::new("python3").args(["-c", &check_py]).status().unwrap().success(), "python validates built-in SQLite file");
}

#[test]
fn ffi_calls_libc_symbols_in_interp_and_aot() {
    let dir = tmp_dir("ffi");
    let src = r#"
h = ffi_open("")
pid = ffi_call(h, "getpid", "int()", [])
n = ffi_call(h, "strlen", "long(char*)", ["hello"])
absn = ffi_call(h, "abs", "int(int)", [-42])
dup = ffi_call(h, "strdup", "char*(char*)", ["ail"])
lm = ffi_open("libm.so.6")
root = ffi_call(lm, "sqrt", "double(double)", [9])
bad_sym = attempt(fn() => ffi_call(h, "no_such_symbol_xyz", "int()", []), e => e["code"])
bad_sig = attempt(fn() => ffi_call(h, "strlen", "wat(char*)", ["x"]), e => e["code"])
bad_arity = attempt(fn() => ffi_call(h, "strlen", "long(char*)", []), e => e["code"])
bad_lib = attempt(fn() => ffi_open("/no/such/ail/lib.so"), e => e["code"])
# 副作用没有隐式顺序：用数据流把 close 排在调用之后（when 只是把依赖串起来）
g1 = verify(pid > 0 && n == 5 && absn == 42 && dup == "ail" && len(dup) == 3 && root == 3, "calls")
g2 = verify(bad_sym == "E_FFI" && bad_sig == "E_FFI" && bad_arity == "E_ARGS" && bad_lib == "E_FFI", "errors")
gate = [g1, g2]
closed = ffi_close(when gate { _ => h })
closed2 = ffi_close(when closed { _ => lm })
used_after_close = attempt(fn() => when closed2 { _ => ffi_call(h, "getpid", "int()", []) }, e => e["code"])
verify(closed == nil && closed2 == nil && used_after_close == "E_FFI", "close semantics")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "ffi interp stderr: {err}");
    let src2 = r#"
h2 = ffi_open("")
src = buf_from_bytes(bytes_from_text("hello"))
dst = buf_new(5, 0)
r = ffi_call(h2, "memcpy", "ptr(buffer, buffer, ulong)", [dst, src, 5])
after = bytes_to_text(buf_to_bytes(when r { _ => dst }))
verify(after == "hello", "libc memcpy wrote into the buffer")
"#;
    let plan2 = dir.join("plan2.ail");
    fs::write(&plan2, src2).unwrap();
    let (c2, _, e2) = run(&["run", plan2.to_str().unwrap()]);
    assert_eq!(c2, 0, "ffi buffer interp stderr: {e2}");
    let out2 = dir.join("ffi_buf_bin");
    let (c2, _, e2) = run(&["build", plan2.to_str().unwrap(), "-o", out2.to_str().unwrap()]);
    assert_eq!(c2, 0, "ffi buffer build stderr: {e2}");
    let o2 = Command::new(&out2).output().unwrap();
    assert_eq!(o2.status.code().unwrap_or(-1), 0, "ffi buffer aot stderr: {}", String::from_utf8_lossy(&o2.stderr));
    let out = dir.join("ffi_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "ffi build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "ffi aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn mutable_buffer_ops_work_in_interp_and_aot() {
    let dir = tmp_dir("buf");
    let src = r#"
b0: buffer = buf_new(4, 1)
s0 = bytes_to_ints(buf_to_bytes(b0))
c1 = buf_copy(when s0 { _ => b0 }, 1, bytes_from_text("Hi"), 0, 2)
s1 = bytes_to_ints(buf_to_bytes(c1))
ok = buf_set(when s1 { _ => c1 }, 0, 255)
g = buf_get(when s1 { _ => c1 }, 1)
s2 = bytes_to_ints(buf_to_bytes(ok))
sl = buf_slice(ok, 1, 3)
s3 = bytes_to_ints(sl)
b2 = buf_from_bytes(bytes_from_text("abc"))
p2 = buf_push(b2, 100)
s4 = bytes_to_text(buf_to_bytes(p2))
n = buf_len(p2)
kind = type(b0)
e1 = attempt(fn() => buf_get(b0, 99), e => e["code"])
e2 = attempt(fn() => buf_set(b0, 0, 300), e => e["code"])
e3 = attempt(fn() => buf_new(-1), e => e["code"])
e4 = attempt(fn() => buf_len(bytes_from_text("x")), e => e["code"])
verify(s0 == [1, 1, 1, 1], "new filled")
verify(s1 == [1, 72, 105, 1], "copy bytes into buffer")
verify(g == 72 && s2 == [255, 72, 105, 1], "set + shared handle mutation")
verify(s3 == [72, 105] && s2 == [255, 72, 105, 1], "slice snapshot does not mutate")
verify(s4 == "abcd" && n == 4 && kind == "buffer", "from_bytes/push/len/type")
verify(e1 == "E_INDEX" && e2 == "E_ARGS" && e3 == "E_ARGS" && e4 == "E_TYPE", "errors")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "buffer interp stderr: {err}");
    let out = dir.join("buf_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "buffer build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "buffer aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn loop_while_and_depth_guard_work_in_interp_and_aot() {
    let dir = tmp_dir("loop");
    let src = r#"
# 1+2+...+n via loop_while: state is any value, no recursion → no depth limit
sum_loop = n => loop_while([0, 0], fn(s) => s[1] < n, fn(s) => [s[0] + s[1] + 1, s[1] + 1])
r1 = sum_loop(100000)[0]
# early exit: body returns stop(v) to leave the loop with v
found = loop_while([0, 1], fn(s) => s[0] < 1000, fn(s) => when s[1] * s[1] { q if q > 500 => stop(s[1]), _ => [s[1] + 1, s[1] + 1] })
# mutable buffer inside the loop body
b = buf_new(10, 0)
fill_b = loop_while(0, fn(i) => i < 10, fn(i) => when i { k => when buf_set(b, k, 48 + k) { buf => k + 1 } })
txt = bytes_to_text(buf_to_bytes(when fill_b { _ => b }))
# deep recursion is a catchable E_DEPTH error instead of a process abort
bomb = n => when n { 0 => 0, _ => n + bomb(n - 1) }
shallow = bomb(200)
deep = attempt(fn() => bomb(5000), e => e["code"])
cnt = loop_while(0, fn(i) => i < 100000, fn(i) => i + 1)
frac = loop_while(1.5, fn(x) => x < 3, fn(x) => x + 0.5)
verify(cnt == 100000 && frac == 3, "scalar numeric loop fast path + non-int fallback")
verify(r1 == 5000050000 && shallow == 20100, "loop sum + shallow recursion")
verify(found == 23, "stop() early exit")
verify(txt == "0123456789", "buffer mutation inside loop_while")
verify(deep == "E_DEPTH", "deep recursion -> E_DEPTH")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "loop interp stderr: {err}");
    let out = dir.join("loop_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "loop build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "loop aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn channels_tasks_and_cells_work_in_interp_and_aot() {
    let dir = tmp_dir("conc");
    let src = r#"
ch = channel()
t = task(fn() => when loop_while(0, fn(i) => i < 5, fn(i) => when i { k => when send(ch, k * k) { _ => k + 1 } }) { n => when close(ch) { _ => n } })
total = loop_while(0, fn(s) => true, fn(s) => when recv(ch) { {value: v} => s + v, nil => stop(s) })
r = await(t)
verify(total == 30 && r == 5, "channel producer task: squares sum to 30")

cnt = cell(0)
w1 = task(fn() => loop_while(0, fn(i) => i < 500, fn(i) => when cell_update(cnt, c => c + 1) { _ => i + 1 }))
w2 = task(fn() => loop_while(0, fn(i) => i < 500, fn(i) => when cell_update(cnt, c => c + 1) { _ => i + 1 }))
a1 = await(w1)
a2 = await(w2)
verify(cell_get(cnt) == 1000 && a1 == 500 && a2 == 500, "cell counter across two tasks")

c2 = channel()
close(c2)
empty = recv(c2)
bad_send = attempt(fn() => when empty { _ => send(c2, 1) }, e => e["code"])
bad_await = attempt(fn() => when r { _ => await(t) }, e => e["code"])
verify(empty == nil && bad_send == "E_CHANNEL" && bad_await == "E_CHANNEL", "closed channel + consumed task handle")

b = channel(2)
s1 = send(b, 1)
s2 = send(b, when s1 { _ => 2 })
x1 = try_recv(when s2 { _ => b })
x2 = try_recv(when x1 { _ => b })
x3 = try_recv(when x2 { _ => b })
verify(x1 == {value: 1} && x2 == {value: 2} && x3 == nil, "bounded channel + try_recv")

bad = task(fn() => fail("boom"))
caught = attempt(fn() => await(bad), e => e["code"])
verify(caught == "E_USER", "task error propagates at await")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "conc interp stderr: {err}");
    let out = dir.join("conc_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "conc build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "conc aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn aot_fused_fold_range_fallbacks_compile_and_run() {
    // Regression: the AOT fused fold(range(...)) templates shadowed `__re`/`__ra`/`__rb` with i64
    // and passed them to the runtime `range` fallback without Value::Int — generated Rust didn't compile.
    let dir = tmp_dir("foldrange_aot");
    let src = r#"
s1 = fold(range(10), 0, (acc, x) => acc + x * x)
s2 = fold(range(1, 5), 1, (acc, x) => acc * x)
s3 = sum(range(100))
soft = fold(range(0.5, 3), 0, (acc, x) => acc + x)
v1 = verify(s1 == 285 && s2 == 24 && s3 == 4950, "fold range fused paths")
v2 = verify(soft > 4.4 && soft < 4.6, "range float fallback path")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {err}");
    let out = dir.join("foldrange_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn named_types_work_in_contracts_patterns_imports_and_errors() {
    let dir = tmp_dir("types");
    let lib = dir.join("lib.ail");
    fs::write(&lib, "type Pair = record{a: number, b: number}\n").unwrap();
    let src = r#"
use "lib.ail"
type Point = record{x: number, y: number}
type Points = list<Point>
type MaybePoint = Point?
type Shape = record{kind: string, at: Point} | record{kind: string, r: number}

p: Point = {x: 1, y: 2}
ps: Points = [{x: 0, y: 0}, {x: 3, y: 4}]
opt: MaybePoint = nil
s1: Shape = {kind: "dot", at: {x: 1, y: 2}}
s2: Shape = {kind: "circle", r: 5}
pair: Pair = {a: 10, b: 20}
sq = map(ps, fn(q) => when q { q: Point => q["x"] * q["x"] + q["y"] * q["y"], _ => -1 })
verify(sq == [0, 25] && p["x"] + p["y"] == 3 && pair["a"] + pair["b"] == 30, "named contracts, nested alias, imported type")
verify(s1["kind"] == "dot" && s1["at"]["x"] == 1 && s2["r"] == 5 && opt == nil, "union + optional aliases")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "types interp stderr: {err}");
    let out = dir.join("types_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "types build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "types aot stderr: {}", String::from_utf8_lossy(&o.stderr));

    // literal record missing a field is now caught statically through the alias (E_STATIC, exit 15)
    let bad = dir.join("bad.ail");
    fs::write(&bad, "type Point = record{x: number, y: number}\np: Point = {x: 1}\n").unwrap();
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 15, "missing literal record field should be exit 15, stderr: {err}");
    assert!(err.contains("E_STATIC") && err.contains("missing field `y`"), "stderr: {err}");

    // unknown type name -> E_STATIC (exit 15)
    let unk = dir.join("unknown.ail");
    fs::write(&unk, "x: Nope = 1\n").unwrap();
    let (code, _, err) = run(&["check", unk.to_str().unwrap()]);
    assert_eq!(code, 15, "unknown type should be exit 15, stderr: {err}");
    assert!(err.contains("E_STATIC") && err.contains("unknown type name: Nope"), "stderr: {err}");

    // cyclic alias -> E_STATIC
    let cyc = dir.join("cycle.ail");
    fs::write(&cyc, "type A = list<B>\ntype B = list<A>\nx: A = []\n").unwrap();
    let (code, _, err) = run(&["check", cyc.to_str().unwrap()]);
    assert_eq!(code, 15, "cyclic type should be exit 15, stderr: {err}");
    assert!(err.contains("E_STATIC") && err.contains("cyclic type alias"), "stderr: {err}");

    // conflicting duplicate declaration -> E_STATIC
    let dup = dir.join("dup.ail");
    fs::write(&dup, "type A = number\ntype A = string\nx: A = 1\n").unwrap();
    let (code, _, err) = run(&["check", dup.to_str().unwrap()]);
    assert_eq!(code, 15, "duplicate type should be exit 15, stderr: {err}");
    assert!(err.contains("declared twice"), "stderr: {err}");
}

#[test]
fn self_hosted_std_json_module_works_in_interp_and_aot() {
    let dir = tmp_dir("stdjson");
    let src = r#"
use "std/json"
use "std/json" as j
a = {k: [1, 2.5, "x\"y", nil, true], z: {n: -300}, big: 1.5e3}
enc = json_encode(a)
verify(enc == json(a), "self-hosted encoder matches builtin json()")
verify(json_decode(enc) == a, "self-hosted decoder round-trips")
verify(json_decode("{\"a\":[1,2,{\"b\":\"\\u0041\\ud83d\\ude00\"}]}") == {a: [1, 2, {b: "A😀"}]}, "escapes and surrogate pairs")
verify(attempt(fn() => json_decode("{bad}"), e => e["code"]) == "E_USER", "bad json is a catchable E_USER")
verify(attempt(fn() => json_decode("[1,"), e => e["code"]) == "E_USER", "truncated array is a catchable E_USER")
verify(attempt(fn() => json_decode("1 2"), e => e["code"]) == "E_USER", "trailing data rejected")
verify(j::json_encode([1, {b: nil}]) == "[1,{\"b\":null}]" and j::json_decode("[1, 2]") == [1, 2], "aliased module namespace")
verify(1073741824 == 2 * 512 * 1024 * 1024 and 1.5e3 == 1500 and 2e-3 == 0.002, "exponent literals")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "std/json interp stderr: {err}");
    let out = dir.join("stdjson_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "std/json build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "std/json aot stderr: {}", String::from_utf8_lossy(&o.stderr));

    // unknown embedded module name is E_IMPORT (exit 13)
    let unk = dir.join("unk.ail");
    fs::write(&unk, "use \"std/nope\"\nx = 1\n").unwrap();
    let (code, _, err) = run(&["check", unk.to_str().unwrap()]);
    assert_eq!(code, 13, "unknown std module should be exit 13, stderr: {err}");
    assert!(err.contains("E_IMPORT"), "stderr: {err}");
}

#[test]
fn mutual_recursion_groups_work_in_interp_and_aot() {
    let dir = tmp_dir("mutual");
    let src = r#"
is_even = n => when n { 0 => true, _ => is_odd(n - 1) }
is_odd = n => when n { 0 => false, _ => is_even(n - 1) }
verify(is_even(10) and is_odd(7) and not is_even(3), "two-node mutual recursion")
a = n => when n { 0 => "a", _ => b(n - 1) }
b = n => when n { 0 => "b", _ => c(n - 1) }
c = n => when n { 0 => "c", _ => a(n - 1) }
verify(a(0) == "a" and a(1) == "b" and a(2) == "c" and a(3) == "a", "three-way group")
# members referenced from nested lambdas inside the group
ev = n => when n { 0 => true, _ => len(filter([n - 1], k => od(k))) == 1 }
od = n => when n { 0 => false, _ => len(filter([n - 1], k => ev(k))) == 1 }
verify(ev(6) and od(5) and not ev(5), "group members visible inside nested lambdas")
# group member calling itself directly as well
ping = n => when n {
  0 => "ping",
  _ => when n % 2 { 1 => pong(n - 1), _ => ping(n - 1) }
}
pong = n => when n {
  0 => "pong",
  _ => when n % 2 { 1 => ping(n - 1), _ => pong(n - 1) }
}
verify(ping(4) == "ping" and pong(3) == "pong" and ping(3) == "ping" and pong(4) == "pong", "self and mutual calls mixed")
# a plain node depending on the group
parity = map(range(6), is_even)
verify(parity == [true, false, true, false, true, false], "group value usable as a value elsewhere")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "mutual interp stderr: {err}");
    let out = dir.join("mutual_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "mutual build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "mutual aot stderr: {}", String::from_utf8_lossy(&o.stderr));

    // a cycle touching a non-lambda node is still E_CYCLE (exit 13)
    let cyc = dir.join("cyc.ail");
    fs::write(&cyc, "x = y + 1\ny = x + 1\n").unwrap();
    let (code, _, err) = run(&["run", cyc.to_str().unwrap()]);
    assert_eq!(code, 13, "non-lambda cycle should be exit 13, stderr: {err}");
    assert!(err.contains("E_CYCLE"), "stderr: {err}");
}

#[test]
fn static_checks_catch_arity_and_when_exhaustiveness() {
    let dir = tmp_dir("staticcheck");
    // wrong argument count to a lambda node is rejected at check time
    let p1 = dir.join("arity.ail");
    fs::write(&p1, "f = (a, b) => a + b\nbad = f(1)\n").unwrap();
    let (code, out, err) = run(&["check", p1.to_str().unwrap()]);
    assert_eq!(code, 15, "arity should fail check with exit 15, stdout: {out} stderr: {err}");
    assert!(out.contains("E_STATIC") && out.contains("expects 2 args, got 1"), "stdout: {out} stderr: {err}");
    // and the same program does not run
    let (code, _, err) = run(&["run", p1.to_str().unwrap()]);
    assert_eq!(code, 15, "stderr: {err}");
    assert!(err.contains("E_STATIC"), "stderr: {err}");

    // when over a literal with no matching arm is a static error
    let p2 = dir.join("nomatch_lit.ail");
    fs::write(&p2, "x = when 7 { 0 => 1 }\n").unwrap();
    let (code, out, err) = run(&["check", p2.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out} stderr: {err}");
    assert!(out.contains("E_STATIC") && out.contains("no matching arm"), "stdout: {out} stderr: {err}");

    // when over bool must cover both arms
    let p3 = dir.join("bool_exh.ail");
    fs::write(&p3, "b: bool = 1 == 1\nx = when b { true => 1 }\n").unwrap();
    let (code, out, err) = run(&["check", p3.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out} stderr: {err}");
    assert!(out.contains("E_STATIC") && out.contains("not exhaustive") && out.contains("false"), "stdout: {out} stderr: {err}");

    // when over nil needs a nil arm
    let p4 = dir.join("nil_exh.ail");
    fs::write(&p4, "x = when nil { 1 => 2 }\n").unwrap();
    let (code, out, err) = run(&["check", p4.to_str().unwrap()]);
    assert_eq!(code, 15, "stdout: {out} stderr: {err}");
    assert!(out.contains("E_STATIC"), "stdout: {out} stderr: {err}");

    // shadowing a lambda node name with a local param must not trigger the arity check
    let ok = dir.join("ok.ail");
    fs::write(&ok, "f = (a, b) => a + b\ng = f => f(1)\nok1 = g(x => x * 10)\nb: bool = 2 > 1\nok2 = when b { true => 1, false => 2 }\nok3 = map([1, 2], f2 => f2 + 1)\nverify(ok1 == 10 and ok2 == 1 and ok3 == [2, 3], \"valid plan passes static checks\")\nprint(\"static ok\")\n").unwrap();
    let (code, _, err) = run(&["run", ok.to_str().unwrap()]);
    assert_eq!(code, 0, "valid plan stderr: {err}");
}

#[test]
fn self_hosted_std_csv_module_matches_builtins() {
    let dir = tmp_dir("stdcsv");
    let src = r#"
use "std/csv" as c
texts = ["a,b,c\n1,2,3\n4,5,6\n", "a,\"b,c\",d\n1,\"x\"\"y\",3\n", "h1,h2\r\nv1,v2\r\n", "a,b\n\n1,2\n", "a,b\n\"multi\nline\",2\n", "", "x,y\n1,\n", "a;b\n1;2\n", "  a , b \n 1 , 2 \n"]
optsl = [{}, {header: false}, {delimiter: ";"}, {trim: true}, {types: true}, {header: false, delimiter: ";", trim: true}]
pa = map(texts, fn(t) => map(optsl, fn(o) => attempt(fn() => c::csv_parse_opts(t, o), e => "ERR:" + e["code"])))
pb = map(texts, fn(t) => map(optsl, fn(o) => attempt(fn() => csv_parse(t, o), e => "ERR:" + e["code"])))
verify(pa == pb, "csv_parse_opts matches builtin csv_parse across corpus and options")
verify(c::csv_parse("a,b\n1,2\n") == csv_parse("a,b\n1,2\n"), "csv_parse default opts")
ra = map(texts, fn(t) => attempt(fn() => c::csv_records_opts(t, {}), e => "ERR:" + e["code"]))
rb = map(texts, fn(t) => attempt(fn() => csv_records(t, {}), e => "ERR:" + e["code"]))
verify(ra == rb, "csv_records matches builtin")
rowsm = [[{a: 1, b: "x,y"}, {a: 2, b: nil}], [{a: "q\"z", c: true}], []]
rowsl = [[["p", "q"], [1, "a\"b"]], [["solo"]], []]
verify(map(rowsm, fn(r) => c::csv_write_opts(r, {})) == map(rowsm, csv_write), "csv_write maps match")
verify(map(rowsl, fn(r) => c::csv_write_opts(r, {header: ["h1", "h2"]})) == map(rowsl, fn(r) => csv_write(r, {header: ["h1", "h2"]})), "csv_write lists match")
verify(c::csv_write_opts(rowsm[0], {delimiter: ";"}) == csv_write(rowsm[0], {delimiter: ";"}) and c::csv_write_opts(rowsm[1], {header: false}) == csv_write(rowsm[1], {header: false}), "csv_write opts match")
verify(attempt(fn() => c::csv_parse("a,\"b\n"), e => e["code"]) == "E_CSV" and attempt(fn() => c::csv_parse("a,b\"c\n"), e => e["code"]) == "E_CSV", "csv errors are catchable E_CSV")
verify(c::csv_write_opts(rowsm[1], {header: false}) == "\"q\"\"z\",true\n", "header:false omits the header and still writes keyed cells")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "std/csv interp stderr: {err}");
    let out = dir.join("stdcsv_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "std/csv build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "std/csv aot stderr: {}", String::from_utf8_lossy(&o.stderr));

    // flat import shadows the builtins with the AIL implementations
    let flat = dir.join("flat.ail");
    fs::write(&flat, "use \"std/csv\"\nt = csv_parse(\"a,b\\n1,2\\n\")\nr = csv_write(records)\nrecords = csv_records(\"a,b\\n1,2\\n\")\nverify(t[\"headers\"] == [\"a\", \"b\"] and records == [{a: \"1\", b: \"2\"}] and r == \"a,b\\n1,2\\n\", \"flat import\")\n").unwrap();
    let (code, _, err) = run(&["run", flat.to_str().unwrap()]);
    assert_eq!(code, 0, "std/csv flat stderr: {err}");
}

#[test]
fn self_hosted_std_ini_module_matches_builtins() {
    let dir = tmp_dir("stdini");
    let src = r#"
use "std/ini" as i
texts = ["a = 1\nb = hello\n", "key: value\nother : spaced \n", "[sec]\nx = 1\ny = 2\n\n[sec2]\nz = 3\n", "; comment\n# comment\n[root]\n  continued\n  more\n", "a = 1\na = 2\n", "[s]\n[s]\n", "[unterminated\n", "justtext\n", "[]\n", "  orphan\n", "\n\n\n", "k = 1\n[sec]\na = b = c\n", "a = 1\r\n[s]\r\nb = 2\r\n", "中文 = 值\n[s]\n键 = 值\n", "a = \nempty_val\n", "[a]\n[ b ]\n", "a = 1\n[b]\n  cont\nc = 2\n"]
pa = map(texts, fn(t) => attempt(fn() => i::ini_parse(t), e => "ERR:" + e["code"]))
pb = map(texts, fn(t) => attempt(fn() => ini_parse(t), e => "ERR:" + e["code"]))
verify(pa == pb, "ini_parse matches builtin across corpus (values and error codes)")
verify(i::ini_parse("[s]\nk = v\n") == {s: {k: "v"}} and i::ini_parse("a: 1\nb = two\n") == {a: "1", b: "two"}, "ini_parse shapes")
verify(i::ini_parse("k = a\n  b\n  c\n") == {k: "a\nb\nc"}, "indented continuation joins with newline")
verify(attempt(fn() => i::ini_parse("a = 1\na = 2\n"), e => e["code"]) == "E_INI", "duplicate key is catchable E_INI")
maps = [{}, {a: 1, b: "x\n y"}, {s: {k: 1}, t: {z: "v"}, top: "yes"}, {sec: {}}, {flag: true, n: 1.5}, {s: {nested: {x: 1}}}]
wa = map(maps, fn(m) => attempt(fn() => i::ini_write(m), e => "ERR:" + e["code"]))
wb = map(maps, fn(m) => attempt(fn() => ini_write(m), e => "ERR:" + e["code"]))
verify(wa == wb, "ini_write matches builtin across corpus")
verify(attempt(fn() => i::ini_write(1), e => e["code"]) == "E_TYPE", "ini_write non-map is E_TYPE")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "std/ini interp stderr: {err}");
    let out = dir.join("stdini_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "std/ini build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "std/ini aot stderr: {}", String::from_utf8_lossy(&o.stderr));

    let flat = dir.join("flat.ail");
    fs::write(&flat, "use \"std/ini\"\nm = ini_parse(\"[s]\\nk = v\\n\")\ns = ini_write(m)\nverify(m == {s: {k: \"v\"}} and s == \"[s]\\nk = v\\n\", \"flat import shadows builtins\")\n").unwrap();
    let (code, _, err) = run(&["run", flat.to_str().unwrap()]);
    assert_eq!(code, 0, "std/ini flat stderr: {err}");
}

#[test]
fn self_hosted_std_date_module_matches_builtins() {
    let dir = tmp_dir("stddate");
    let src = r#"
use "std/date" as d
isos = ["2024-07-15", "2024-07-15T12:34:56Z", "2024-07-15T12:34:56.789Z", "2024-07-15 12:34:56+02:00", "2024-07-15T00:00:00-0530", "1970-01-01T00:00:00Z", "1969-12-31T23:59:59.999Z", "2024-02-29", "2023-02-29", "2024-13-01", "2024-00-10", "2024-01-32", "bad", "2024-07-15T25:00:00Z", "2024-07-15T12:60:00Z", "2024-07-15T12:34:56+99:00", "2024-07-15T12:34:56.1Z", "2024-07-15T12:34:56.12Z", "2024-07-15T12:34:56.1234Z", "  2024-07-15T12:34:56Z  ", "2024-07-15T12:34Z", "Mon, 15 Jul 2024 12:34:56 +0200", "15 Jul 2024 12:34:56 GMT", "Tue, 15 Jul 2024 12:34:56 UTC", "bad rfc", "15 Jul 2024 12:34:56 -0430", "15 Jul 2024 12:34:56.5 +00:00", "2000-01-01", "1900-02-28", "2024-01-01T00:00:00+14:00"]
pa = map(isos, fn(s) => attempt(fn() => d::date_parse(s), e => "ERR:" + e["code"]))
pb = map(isos, fn(s) => attempt(fn() => date_parse(s), e => "ERR:" + e["code"]))
verify(pa == pb, "date_parse matches builtin across ISO + RFC2822 corpus (values and E_DATE errors)")
mss = [0, 1737000000000, -1, -86400000, 1700000000123, -1700000000123, 1600000000000, 999999999999]
offs = [0, 330, -300, 0]
p1 = map(mss, fn(m) => map(offs, fn(o) => d::date_parts_tz(m, o) == date_parts(m, o)))
p2 = map(mss, fn(m) => d::date_parts(m) == date_parts(m))
verify(all(p1, fn(r) => all(r, fn(b) => b)) and all(p2, fn(b) => b), "date_parts matches builtin (incl. negative timestamps and offsets)")
fmts = ["%Y-%m-%dT%H:%M:%S%.3fZ", "%F %T", "%Y/%m/%d %H:%M", "%b %d %Y %I:%M %p", "%a %A %e %j %u %w", "%s %z %:z", "%C %y %n%t%%", "%Q", "%R", "lit"]
f1 = map(mss, fn(m) => map(fmts, fn(f) => d::date_format_fmt(m, f) == date_format(m, f)))
f2 = map(mss, fn(m) => map([330, -300], fn(o) => d::date_format_tz(m, "%F %T %z %:z", o) == date_format(m, "%F %T %z %:z", o)))
verify(all(f1, fn(r) => all(r, fn(b) => b)) and all(f2, fn(r) => all(r, fn(b) => b)), "date_format matches builtin across specifiers")
verify(d::date_format(1737000000000) == date_format(1737000000000), "default date_format format")
parts = [{year: 2024, month: 7, day: 15}, {year: 2024, month: 7, day: 15, hour: 12, minute: 34, second: 56, ms: 789, tz_offset_min: 120}, {year: 1969, month: 12, day: 31, hour: 23, minute: 59, second: 59, ms: 999, tz_offset_min: -300}, {year: 2024, month: 2, day: 30}, {year: 2024, month: 7}, {year: 2024, month: 7, day: 15, tz: "UTC"}, {year: 2024, month: 7, day: 15, hour: 25}, {year: 2024, month: 7, day: 15, tz_offset_min: 2000}, {year: 2000, month: 2, day: 29}]
fa = map(parts, fn(m) => attempt(fn() => d::date_from_parts(m), e => "ERR:" + e["code"]))
fb = map(parts, fn(m) => attempt(fn() => date_from_parts(m), e => "ERR:" + e["code"]))
verify(fa == fb, "date_from_parts matches builtin (values and E_DATE errors)")
verify(d::date_add(0, 5, "d") == date_add(0, 5, "d") and d::date_add(1000, -2, "s") == date_add(1000, -2, "s") and attempt(fn() => d::date_add(0, 1, "x"), e => e["code"]) == "E_DATE", "date_add matches builtin")
verify(d::date_diff(1000, 9000, "s") == date_diff(1000, 9000, "s") and d::date_diff(9000, 1000, "ms") == date_diff(9000, 1000, "ms") and d::date_diff(0, 3600000, "h") == date_diff(0, 3600000, "h"), "date_diff matches builtin")
verify(attempt(fn() => d::date_from_parts({year: 2024, month: 7, day: 15, tz: "America/New_York"}), e => e["code"]) == "E_DATE", "IANA zone names are a documented std/date limit (E_DATE), builtin still handles them")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "std/date interp stderr: {err}");
    let out = dir.join("stddate_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "std/date build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "std/date aot stderr: {}", String::from_utf8_lossy(&o.stderr));

    let flat = dir.join("flat.ail");
    fs::write(&flat, "use \"std/date\"\nms = date_parse(\"2024-07-15T12:34:56Z\")\nverify(ms == 1721046896000 and date_parts(ms)[\"year\"] == 2024 and date_format(ms) == \"2024-07-15T12:34:56.000Z\" and date_add(ms, 1, \"h\") - ms == 3600000, \"flat import shadows builtins\")\n").unwrap();
    let (code, _, err) = run(&["run", flat.to_str().unwrap()]);
    assert_eq!(code, 0, "std/date flat stderr: {err}");
}

#[test]
fn self_hosted_std_regex_module_matches_builtins() {
    let dir = tmp_dir("stdregex");
    let src = r#"
use "std/regex" as r
cases = [
  ["abc", "xabcx"], ["a|ab", "ab"], ["(ab)+", "ababab"], ["(a(b(c)))", "abc"], ["[a-c]+", "xxabcxx"],
  ["[^a]+", "aaabbb"], ["[\\d\\s]+", "a12 34b"], ["\\.\\+\\(", "x.+(y"], ["\\bfoo\\b", "a foo b"], ["\\Bfoo", "xfoo"],
  ["^ab", "abab"], ["ab$", "abab ab"], ["a{2,3}", "aaaa"], ["a{0,2}b", "aaab"], ["a+?b", "aaab"],
  ["(\\w+)=\\1", "a=ab=bb=bb"], ["(?i)HeLLo", "say hello"], ["[A-Z]+", "abcDEFghi"], ["x*y", "zzy"],
  ["(?:ab|cd)+e", "xabcdabe"], ["é+", "caféé"], ["a.c", "a\nc"], ["a.c", "abc"], ["(a|b)*c", "bbac"],
  ["^(a|ab)c$", "abc"], ["\\d+\\.\\d+", "v1.25"], ["(x)?y", "y"], ["(x)?y", "xy"]
]
verify(map(cases, fn(c) => r::re_match(c[0], c[1])) == map(cases, fn(c) => re_match(c[0], c[1])), "re_match maps (match/start/end/groups/named) equal to builtin")
verify(map(cases, fn(c) => r::re_find_all(c[0], c[1])) == map(cases, fn(c) => re_find_all(c[0], c[1])), "re_find_all equal to builtin")
verify(map(cases, fn(c) => r::re_replace(c[0], c[1], "<$0>")) == map(cases, fn(c) => re_replace(c[0], c[1], "<$0>")), "re_replace with $0 equal to builtin")
verify(map(cases, fn(c) => r::re_split(c[0], c[1])) == map(cases, fn(c) => re_split(c[0], c[1])), "re_split equal to builtin (non-empty matches)")
verify(map(cases, fn(c) => r::re_find(c[0], c[1])) == map(cases, fn(c) => re_find(c[0], c[1])), "re_find equal to builtin")
verify(r::re_replace("(?P<k>\\w+)=(?<v>\\d+)", "a=1 b=2", "${v}:${k}") == re_replace("(?P<k>\\w+)=(?<v>\\d+)", "a=1 b=2", "${v}:${k}"), "named-group replacement")
verify(r::re_replace("(\\w+)", "x", "${1}${1}$$") == re_replace("(\\w+)", "x", "${1}${1}$$"), "$$ and ${N} escapes")
verify(r::re_test("é+", "caféé") and r::re_match(".", "é") == re_match(".", "é") and r::re_match(".+", "aé中") == re_match(".+", "aé中"), "unicode code points with byte offsets")
verify(attempt(fn() => r::re_test("(abc", "x"), e => e["code"]) == "E_REGEX" and attempt(fn() => r::re_test("[abc", "x"), e => e["code"]) == "E_REGEX" and attempt(fn() => r::re_test("a{3,2}", "x"), e => e["code"]) == "E_REGEX", "malformed patterns are catchable E_REGEX")
verify(attempt(fn() => r::re_test("(?=a)", "a"), e => e["code"]) == "E_REGEX", "lookahead is a documented std/regex limit (builtin supports it)")
big = fold(range(40), "", fn(acc, i) => acc + "ab12 cd34 ")
verify(r::re_find_all("\\d+", big) == re_find_all("\\d+", big) and r::re_replace("(\\w)(\\d)", big, "$2$1") == re_replace("(\\w)(\\d)", big, "$2$1"), "bulk find_all and replace")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "std/regex interp stderr: {err}");
    let out = dir.join("stdregex_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "std/regex build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "std/regex aot stderr: {}", String::from_utf8_lossy(&o.stderr));

    // flat import shadows the builtins (same arities)
    let flat = dir.join("flat.ail");
    fs::write(&flat, "use \"std/regex\"\nverify(re_test(\"a+\", \"baaa\") and re_find(\"\\\\d+\", \"x42\") == \"42\" and re_replace(\"(\\\\d+)\", \"n7\", \"[$1]\") == \"n[7]\" and re_split(\",\", \"a,b\") == [\"a\", \"b\"] and re_find_all(\"a\", \"aa\") == [\"a\", \"a\"], \"flat import shadows builtins\")\n").unwrap();
    let (code, _, err) = run(&["run", flat.to_str().unwrap()]);
    assert_eq!(code, 0, "std/regex flat stderr: {err}");
}

#[test]
fn tail_calls_are_eliminated_in_interp_and_aot() {
    let dir = tmp_dir("tco");
    let src = r#"
cnt = n => when n { 0 => 0, _ => cnt(n - 1) }
sum = (n, acc) => when n { 0 => acc, _ => sum(n - 1, acc + n) }
is_even = n => when n { 0 => true, _ => is_odd(n - 1) }
is_odd = n => when n { 0 => false, _ => is_even(n - 1) }
verify(cnt(500000) == 0, "self tail recursion 500k")
verify(sum(100000, 0) == 5000050000, "two-arg tail recursion with accumulator")
verify(is_even(200001) == false and is_even(200000) == true and is_odd(200000) == false, "mutual tail recursion 200k")
fib = n => when n { 0 => 0, 1 => 1, _ => fib(n - 1) + fib(n - 2) }
verify(fib(20) == 6765, "non-tail recursion still works")
deep = n => when n { 0 => 0, _ => 1 + deep(n - 1) }
verify(deep(100) == 100, "shallow non-tail recursion ok")
verify(attempt(fn() => deep(5000), e => e["code"]) == "E_DEPTH", "non-tail overflow is a catchable E_DEPTH, not a crash")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "tco interp stderr: {err}");
    let out = dir.join("tco_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "tco build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "tco aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn mutable_vec_and_dict_build_large_containers_in_linear_time() {
    let dir = tmp_dir("vecdict");
    let src = r#"
v = vec_new()
vl = loop_while(0, fn(i) => i < 200000, fn(i) => when vec_push(v, i * 2) { _ => i + 1 })
xs = when vl { _ => vec_to_list(v) }
vr = when vl { _ => v }
vs = verify(
  vec_len(vr) == 200000
  and xs[199999] == 399998 and xs[0] == 0
  and vec_get(vr, 5) == 10 and vec_get(vr, -1) == nil and vec_get(vr, 999999) == nil
  and vec_get(vec_set(vr, 10, 777), 10) == 777
  and attempt(fn() => vec_set(vr, 999999, 1), e => e["code"]) == "E_INDEX"
  and vec_pop(vr) == 399998 and vec_len(vr) == 199999 and vec_pop(vec_new()) == nil
  and vec_slice(vr, 0, 3) == [0, 2, 4] and vec_slice(vec_from([1, 2]), 0, 5) == [1, 2]
  and vec_to_list(vec_extend(vec_from([1, 2]), [3, 4])) == [1, 2, 3, 4],
  "vec_push builds 200k in linear time; get/set/pop/slice/extend")
ve = vec_from([1, 2, 3])
vc = when vs { _ => vec_clear(ve) }
verify(vs and vec_to_list(vc) == [] and vec_len(vc) == 0, "vec_clear")
d = dict_new()
dl = loop_while(0, fn(i) => i < 100000, fn(i) => when dict_set(d, "k" + str(i), i) { _ => i + 1 })
dr = when dl { _ => d }
m = dict_to_map(dr)
dv = verify(
  dict_len(dr) == 100000
  and dict_get(dr, "k99999") == 99999 and dict_get(dr, "nope") == nil
  and dict_has(dr, "k1") and not dict_has(dr, "zz")
  and m["k42"] == 42
  and len(dict_keys(dr)) == 100000 and dict_keys(dr)[0] == "k0"
  and dict_len(dict_del(dr, "k42")) == 99999
  and not dict_has(dr, "k42") and dict_get(dr, "k42") == nil,
  "dict_set builds 100k in linear time; to_map/keys/del")
de = dict_extend(dict_from({a: 1}), {b: 2})
verify(dv and dict_to_map(de) == {a: 1, b: 2} and dict_to_map(dict_clear(de)) == {} and put(dict_to_map(dict_new()), "x", 1) == {x: 1}, "dict_extend / dict_clear / from / put parity")
verify(attempt(fn() => dict_set(dict_new(), 1, 2), e => e["code"]) == "E_TYPE" and attempt(fn() => vec_len(999999), e => e["code"]) == "E_CHANNEL", "bad handle / non-string key errors")
big = fold(range(2000), {}, fn(acc, i) => put(acc, "k" + str(i), i))
verify(len(big) == 2000 and big["k1999"] == 1999, "put still works on growing maps")
"#;
    let plan = write_plan(&dir, src);
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check stderr: {err}");
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "vec/dict interp stderr: {err}");
    let out = dir.join("vecdict_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "vec/dict build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "vec/dict aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn aot_loop_while_tuple_state_register_fast_path_matches_interp() {
    let dir = tmp_dir("tupleloop");
    let src = r#"
a = loop_while([0, 0], fn(s) => s[1] < 1000000, fn(s) => [s[0] + s[1] % 7, s[1] + 1])
b = fold(range(1000000), 0, fn(acc, x) => acc + x % 7)
verify(a == [b, 1000000], "tuple fast path matches fold")
t3 = loop_while([1, 2, 0], fn(s) => s[2] < 100, fn(s) => [s[0] + s[1], s[0] * 2 % 1000, s[2] + 1])
f = loop_while([0.5, 0], fn(s) => s[1] < 5, fn(s) => [s[0] * 2, s[1] + 1])
o = loop_while([9223372036854775800, 0], fn(s) => s[1] < 4, fn(s) => [s[0] + 1000, s[1] + 1])
st = loop_while(["x", 0], fn(s) => s[1] < 5, fn(s) => [s[0] + "y", s[1] + 1])
br = loop_while([0, 0], fn(s) => s[1] < 100, fn(s) => when s[1] == 10 { true => stop([s[0], -1]), _ => [s[0] + s[1], s[1] + 1] })
nx = loop_while(0, fn(i) => i < 10, fn(i) => when i == 7 { true => stop(i * 100), _ => i + 1 })
# fast path with outer node bounds (registers snapshotted before the loop) and a non-int bound fallback
nb = 50000
k = 7
ob = loop_while([0, 0], fn(s) => s[1] < nb, fn(s) => [s[0] + s[1] % k, s[1] + 1])
vfy = verify(ob == [fold(range(nb), 0, fn(acc, x) => acc + x % k), nb], "outer-bound tuple fast path")
fb = 5.5
ob2 = loop_while([0, 0], fn(s) => s[1] < fb, fn(s) => [s[0] + 1, s[1] + 1])
print(a[0], a[1], t3, f, o, st, br, nx, ob, ob2)
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "tuple loop interp stderr: {ierr}");
    let out = dir.join("tupleloop_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "tuple loop build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "tuple loop aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let aout = String::from_utf8_lossy(&o.stdout).trim().to_string();
    assert_eq!(iout.trim(), aout, "AOT tuple fast path must match interp");
    assert!(aout.starts_with("29999971000000"), "unexpected output: {aout}");
}

#[test]
fn aot_loop_while_when_register_fast_path_matches_interp() {
    let dir = tmp_dir("whenloop");
    let src = r#"
n = 1000
b1 = loop_while([0, 0], fn(s) => s[1] < n, fn(s) => [s[0] + s[1], when s[1] + 1 { j => j }])
lit = loop_while([0, 0], fn(s) => s[1] < n, fn(s) => [s[0] + when s[1] % 3 { 0 => 10, 1 => 20, k => 30 }, s[1] + 1])
boo = loop_while([0, 0], fn(s) => s[1] < n, fn(s) => [s[0] + when true { true => s[1] % 2, _ => 100 }, s[1] + 1])
grd = loop_while([0, 0], fn(s) => s[1] < n, fn(s) => [s[0] + when s[1] { x if x % 5 == 0 => x, k => 1 }, s[1] + 1])
strp = loop_while([0, 0], fn(s) => s[1] < 10, fn(s) => [s[0] + when s[1] { "x" => 100, nil => 50, _ => 1 }, s[1] + 1])
nest = loop_while([0, 0], fn(s) => s[1] < 10, fn(s) => [s[0] + when true { true => when s[1] % 2 { 0 => 1, _ => 2 }, _ => 0 }, s[1] + 1])
typ = loop_while([0, 0], fn(s) => s[1] < 5, fn(s) => [s[0] + when s[1] { x: number => x, _ => 0 }, s[1] + 1])
ov = loop_while([9223372036854775800, 0], fn(s) => s[1] < 4, fn(s) => [s[0] + when s[1] { 0 => 1000, _ => 1000 }, s[1] + 1])
# guard fails on first arm then matches the wildcard arm
gf = loop_while([0, 0], fn(s) => s[1] < 6, fn(s) => [s[0] * 10 + when s[1] { x if x > 100 => 9, v => v }, s[1] + 1])
print(b1, lit, boo, grd, strp, nest, typ, ov, gf)
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "when loop interp stderr: {ierr}");
    let out = dir.join("whenloop_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "when loop build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "when loop aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let aout = String::from_utf8_lossy(&o.stdout).trim().to_string();
    assert_eq!(iout.trim(), aout, "AOT when-register fast path must match interp");
    // b1 = sum(0..999), 1000
    assert!(aout.starts_with("[499500, 1000]"), "unexpected output: {aout}");
}

#[test]
fn interp_loop_while_register_fast_path_and_fallbacks() {
    let dir = tmp_dir("interploop");
    let src = r#"
flag = true
b1 = loop_while([0, 0], fn(s) => s[1] < 5 && flag, fn(s) => [s[0] + 1, s[1] + 1])
bs = loop_while(false, fn(b) => !b, fn(b) => !b)
lp = loop_while([0, [1, 2]], fn(s) => s[0] < 3, fn(s) => [s[0] + 1, when s[1] { [a, b] => [b, a + b] }])
gr = loop_while([0, 0], fn(s) => s[1] < 100, fn(s) => [s[0] + when s[1] { x if x % 7 == 0 => x, _ => 1 }, s[1] + 1])
ov = loop_while([9223372036854775800, 0], fn(s) => s[1] < 4, fn(s) => [s[0] * 10, s[1] + 1])
print(b1, bs, lp, gr, ov)
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp loop interp stderr: {ierr}");
    let out = dir.join("interploop_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "interp loop build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "interp loop aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let aout = String::from_utf8_lossy(&o.stdout).trim().to_string();
    assert_eq!(iout.trim(), aout, "interp register loop must match AOT");
    assert!(aout.starts_with("[5, 5]true[3, [5, 8]][820, 100]"), "unexpected output: {aout}");
    assert!(aout.contains("92233720368547760000000, 4]"), "overflow should fall back to f64 like generic path: {aout}");
    // `% 0` inside a pure-int loop must fall back and raise the same E_TYPE error as the generic path
    let bad = dir.join("rem0.ail");
    fs::write(&bad, "x = loop_while([0, 0], fn(s) => s[1] < 3, fn(s) => [s[0] + (10 % s[1]), s[1] + 1])\nprint(x)\n").unwrap();
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 13, "modulo by zero should be E_TYPE, stderr: {err}");
    assert!(err.contains("E_TYPE") && err.contains("division by zero"), "stderr: {err}");
}

#[test]
fn loop_while_nested_and_affine_register_fast_paths() {
    let dir = tmp_dir("nestedloop");
    let src = r#"
s1 = loop_while(0, fn(i) => i < 1000000, fn(i) => i + 1)
s2 = loop_while(0, fn(i) => i != 21, fn(i) => i + 3)
s3 = loop_while(10, fn(i) => i > 0, fn(i) => i - 1)
t1 = loop_while([0, 0], fn(s) => s[1] < 1000, fn(s) => [(s[0] + s[1]) % 13, s[1] + 1])
n1 = loop_while([[0, 1], [2, 3]], fn(s) => s[0][0] < 500, fn(s) => [[s[0][0] + 1, (s[0][1] + s[0][0]) % 7], s[1]])
n2 = loop_while([[0, 1], [2, 3]], fn(s) => s[0][0] < 300 && s[1][1] < 1000, fn(s) => [[s[0][0] + 1, s[0][1] + 2], [s[1][0], s[1][1] + 1]])
init = [[1, 2], [3, 4]]
n3 = loop_while(init, fn(s) => s[0][1] < 40, fn(s) => [[s[0][0], s[0][1] + s[0][0]], s[1]])
g1 = loop_while(0, fn(i) => (let q = i < 1000000 in q), fn(i) => (let q = i + 1 in q))
gn1 = loop_while([[0, 1], [2, 3]], fn(s) => (let q = s[0][0] < 500 in q), fn(s) => (let q = [[s[0][0] + 1, (s[0][1] + s[0][0]) % 7], s[1]] in q))
f1 = loop_while([[0.5, 1.5], [2.5, 3.5]], fn(s) => s[0][0] < 5.0, fn(s) => [[s[0][0] + 1.0, s[0][1]], s[1]])
nf = loop_while([[0, true], [2.5, false]], fn(s) => s[0][0] < 10, fn(s) => [s[1], [s[0][0] + 1, s[0][1] == false]])
gnf = loop_while([[0, true], [2.5, false]], fn(s) => (let q = s[0][0] < 10 in q), fn(s) => (let q = [s[1], [s[0][0] + 1, s[0][1] == false]] in q))
tr = loop_while(0, fn(i) => i && i < 2, fn(i) => i + 1)
ov = loop_while([[1, 0]], fn(s) => s[0][1] < 4, fn(s) => [[s[0][0] * 2147483647, s[0][1] + 1]])
ok = verify(s1 == g1 and n1 == gn1 and nf == gnf, "fast register loops match forced-generic loops")
m1 = loop_while({i: 0, a: 1, b: 2}, fn(s) => s["i"] < 50000, fn(s) => (
  let i = s["i"] + 1 in
  let x = s["a"] + s["b"] in
  {i: i, a: x + 1, b: s["b"] + 2}
))
m2 = loop_while({i: 0, sum: 0}, fn(s) => s["i"] < 1000, fn(s) => (
  let v = s["i"] in
  {i: s["i"] + 1, sum: s["sum"] + when v % 2 == 0 { true => v, false => 0 }}
))
m3 = loop_while({i: 0, x: "a"}, fn(s) => s["i"] < 4, fn(s) => {i: s["i"] + 1, x: s["x"] + "b"})
m4 = loop_while({i: 0, a: 1, b: 2}, fn(s) => s["i"] < 5000, fn(s) => {i: s["i"] + 1, a: s["a"] + s["b"], b: s["b"] + 1})
m4g = loop_while({i: 0, a: 1, b: 2}, fn(s) => s["i"] < 5000, fn(s) => (let m = when true { true => {i: s["i"] + 1, a: s["a"] + s["b"], b: s["b"] + 1} } in m))
mok = verify(
  m1 == {i: 50000, a: 2500100001, b: 100002}
  and m2 == {i: 1000, sum: 249500}
  and m3 == {i: 4, x: "abbbb"}
  and m4 == m4g,
  "map state register fast path"
)
_ = seq([fn() => print(json([s1, s2, s3, t1, n1, n2, n3, f1, nf, tr, ov, ok])), fn() => print("map-ok", mok)])
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "nested loop interp stderr: {ierr}");
    let out = dir.join("nestedloop_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "nested loop build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "nested loop aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let aout = String::from_utf8_lossy(&o.stdout).trim().to_string();
    assert_eq!(iout.trim(), aout, "AOT nested/affine loop fast path must match interp");
    assert!(aout.starts_with("[1000000,21,0,[1,1000],[[500,4],[2,3]],[[300,601],[2,303]],[[1,40],[3,4]],[[5.5,1.5],[2.5,3.5]],[[10.5,false],[9,false]],2,[[21267647892944573000000000000000000000,4]],true]"), "unexpected output: {aout}");
    assert!(aout.contains("map-oktrue"), "map loop fast path check failed: {aout}");
    // `% 0` inside a nested fast-path loop must fall back and raise the same E_TYPE error
    let bad = dir.join("nested_rem0.ail");
    fs::write(&bad, "x = loop_while([[0, 0]], fn(s) => s[0][1] < 3, fn(s) => [[s[0][0] % s[0][1], s[0][1] + 1]])\nprint(x)\n").unwrap();
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 13, "nested modulo by zero should be E_TYPE, stderr: {err}");
    assert!(err.contains("E_TYPE") && err.contains("division by zero"), "stderr: {err}");
    let badout = dir.join("nested_rem0_bin");
    let (code, _, err) = run(&["build", bad.to_str().unwrap(), "-o", badout.to_str().unwrap()]);
    assert_eq!(code, 0, "nested rem0 build stderr: {err}");
    let bo = Command::new(&badout).output().unwrap();
    assert_eq!(bo.status.code().unwrap_or(-1), 13, "aot nested modulo by zero should be E_TYPE");
    let berr = String::from_utf8_lossy(&bo.stderr);
    assert!(berr.contains("E_TYPE") && berr.contains("division by zero"), "aot stderr: {berr}");
}

#[test]
fn raw_tcp_udp_unix_sockets_and_dns_work_in_interp_and_aot() {
    let dir = tmp_dir("netraw");
    let src = r#"# --- TCP echo (IPv4, ephemeral port) ---
l = net_tcp_listen("127.0.0.1", 0)
lp = net_local(l)
srv = when lp { _ => task(fn() => when net_accept(l, {timeout_ms: 5000}) {
  c => when net_read(c, 64, {timeout_ms: 5000}) {
    req => when net_write(c, "echo:" + bytes_to_text(req), {timeout_ms: 5000}) {
      _ => when net_close(c) { _ => net_close(l) }
    }
  }
}) }
cli = when lp { _ => net_tcp_connect("127.0.0.1", lp["port"], {timeout_ms: 5000}) }
w = when cli { c => net_write(c, "hello", {timeout_ms: 5000}) }
resp = when w { _ => net_read_exact(cli, 10, {timeout_ms: 5000}) }
peer = when resp { _ => net_peer(cli) }
v1 = verify(w == 5 and bytes_to_text(resp) == "echo:hello" and peer["family"] == "ipv4" and peer["port"] == lp["port"], "tcp echo")
closed = when v1 { _ => net_close(cli) }
v2 = verify(closed and not net_close(cli), "net_close")
done = when v2 { _ => await(srv) }
# --- UDP ---
ua = when done { _ => net_udp_bind("127.0.0.1", 0) }
ub = when done { _ => net_udp_bind("127.0.0.1", 0) }
ubp = when ub { _ => net_local(ub)["port"] }
us = when ubp { _ => net_udp_send(ua, "127.0.0.1", ubp, "ping") }
got = when us { _ => net_udp_recv(ub, {timeout_ms: 2000}) }
miss = when got { _ => net_udp_recv(ub, {timeout_ms: 60}) }
v3 = verify(us == 4 and got != nil and bytes_to_text(got["data"]) == "ping" and got["port"] == net_local(ua)["port"] and miss == nil, "udp send/recv + timeout nil")
# --- fake DNS server on UDP (answers A 1.2.3.4 for any query) ---
dns = when v3 { _ => net_udp_bind("127.0.0.1", 0) }
dport = when dns { _ => net_local(dns)["port"] }
dsrv = when dport { _ => task(fn() => when net_udp_recv(dns, {timeout_ms: 5000}) {
  q => let d = q["data"] in let qi = bytes_to_ints(d) in
    let qend = when loop_while(12, fn(i) => i < len(qi), fn(i) => when qi[i] { 0 => stop(i + 5), _ => i + 1 + qi[i] }) { e => e } in
    let resp = bytes_concat(bytes_concat(bytes_concat(bytes_slice(d, 0, 2), bytes_from_ints([129, 128, 0, 1, 0, 1, 0, 0, 0, 0])), bytes_slice(d, 12, qend)), bytes_from_ints([192, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4])) in
    when net_udp_send(dns, "127.0.0.1", q["port"], resp) { _ => net_close(dns) }
}) }
ips = when dport { _ => net_resolve("fake.example", {server: "127.0.0.1", port: dport, timeout_ms: 3000}) }
ddone = when ips { _ => await(dsrv) }
v4 = verify(ips == ["1.2.3.4"] and net_resolve("127.0.0.1") == ["127.0.0.1"] and net_resolve("::1") == ["::1"], "dns A record + ip literals")
# --- unix sockets ---
sock = "{SOCK}"
_rm = when v4 { _ => attempt(fn() => remove_file(sock), e => nil) }
ul = when _rm { _ => net_unix_listen(sock) }
usrv = when ul { _ => task(fn() => when net_accept(ul, {timeout_ms: 5000}) {
  c => when net_read_exact(c, 3, {timeout_ms: 5000}) { b => when net_write(c, upper(bytes_to_text(b))) { _ => when net_close(c) { _ => net_close(ul) } } }
}) }
uc = when ul { _ => net_unix_connect(sock) }
uw = when uc { c => net_write(c, "abc") }
ur = when uw { _ => net_read_exact(uc, 3, {timeout_ms: 5000}) }
udone = when ur { _ => await(usrv) }
v5 = verify(bytes_to_text(ur) == "ABC" and uw == 3 and udone, "unix socket echo")
_rm2 = when v5 { _ => remove_file(sock) }
print("net ok", _rm2, len(ips), str(dport > 0), str(ddone), str(udone))
"#.replace("{SOCK}", &dir.join("u.sock").display().to_string());
    let plan = write_plan(&dir, &src);
    let (code, _iout, ierr) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "net check stderr: {ierr}");
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "net interp stderr: {ierr}");
    assert!(iout.trim().ends_with("1truetruetrue"), "unexpected net output: {iout}");
    let out = dir.join("net_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "net build stderr: {err}");
    let o = Command::new(&out).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "net aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(iout.trim(), String::from_utf8_lossy(&o.stdout).trim(), "AOT net output must match interp");
}

#[test]
fn pure_rust_tls_ecdsa_mtls_and_hostname_checks() {
    let dir = tmp_dir("puretls");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let (ca, srvpem, srvkey, clipem, clikey, peer) = (
        fx("pure_tls_ca.pem"), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"),
        fx("pure_tls_cli.pem"), fx("pure_tls_cli.key"), fx("pure_tls_peer.py"),
    );
    let pp = alloc_ports(3);
    let (p1, p2, p3) = (pp[0], pp[1], pp[2]);
    let mut s1 = Command::new("python3").args([peer.as_str(), "server", &p1.to_string(), &srvpem, &srvkey])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut s2 = Command::new("python3").args([peer.as_str(), "server_mtls", &p2.to_string(), &srvpem, &srvkey, &ca])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    for p in [p1, p2] {
        let mut ok = false;
        for _ in 0..120 { if std::net::TcpStream::connect(("127.0.0.1", p)).is_ok() { ok = true; break; } std::thread::sleep(std::time::Duration::from_millis(50)); }
        assert!(ok, "pure tls peer server on {p} did not start");
    }
    let src = r#"ca = "__CA__"
srvpem = "__SRVPEM__"
srvkey = "__SRVKEY__"
clipem = "__CLIPEM__"
clikey = "__CLIKEY__"
peer = "__PEER__"
# 1) our client against an OpenSSL TLS 1.3 server with an ECDSA P-256 certificate
r1 = http_request("https://localhost:__P1__/x", {ca_file: ca})
v1 = verify(r1["status"] == 200 and contains(r1["body"], "hello TLS_"), "ecdsa server ok")
# hostname mismatch (cert SAN is DNS:localhost only)
e1 = attempt(fn() => http_request("https://127.0.0.1:__P1__/x", {ca_file: ca}), e => e["msg"])
v2 = verify(contains(e1, "does not match hostname") and attempt(fn() => http_request("https://127.0.0.1:__P1__/x", {ca_file: ca}), e => e["code"]) == "E_TLS", "hostname mismatch rejected")
# verify_tls:false skips hostname + chain checks
r2 = http_request("https://127.0.0.1:__P1__/x", {ca_file: ca, verify_tls: false})
v3 = verify(r2["status"] == 200 and contains(r2["body"], "hello TLS_"), "verify_tls false")
# 2) mTLS against an OpenSSL server that requires a client certificate
e2 = attempt(fn() => http_request("https://localhost:__P2__/x", {ca_file: ca}), e => e["code"])
v4 = verify(e2 == "E_TLS", "mtls without client cert rejected")
r3 = http_request("https://localhost:__P2__/x", {ca_file: ca, cert_file: clipem, key_file: clikey})
v5 = verify(r3["status"] == 200 and contains(r3["body"], "peer=ail-client"), "mtls client cert accepted by openssl server")
# 3) our TLS server (ECDSA key, mTLS required) against an OpenSSL client that verifies us
srv = task(fn() => http_serve(__P3__, req => {status: 200, body: "ail ecdsa tls"}, {max_requests: 1, timeout_ms: 5000, tls_cert: srvpem, tls_key: srvkey, tls_client_ca: ca}))
pc = sh("python3 " + peer + " client localhost __P3__ " + ca + " " + clipem + " " + clikey)
sd = when pc { _ => await(srv) }
v6 = verify(contains(pc["out"], "ail ecdsa tls") and sd["served"] == 1, "openssl client verifies our ecdsa server + mtls")
"#.replace("__CA__", &ca).replace("__SRVPEM__", &srvpem).replace("__SRVKEY__", &srvkey)
   .replace("__CLIPEM__", &clipem).replace("__CLIKEY__", &clikey).replace("__PEER__", &peer)
   .replace("__P1__", &p1.to_string()).replace("__P2__", &p2.to_string()).replace("__P3__", &p3.to_string());
    let plan = dir.join("pure_tls.ail");
    fs::write(&plan, src).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    let _ = s1.kill(); let _ = s1.wait();
    let _ = s2.kill(); let _ = s2.wait();
    assert_eq!(code, 0, "pure tls interp stderr: {err}");
}

#[test]
fn self_hosted_redis_smtp_mqtt_modules_interoperate() {
    let dir = tmp_dir("proto");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let (ca, srvpem, srvkey) = (fx("pure_tls_ca.pem"), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"));
    let pp = alloc_ports(7);
    let (p1, p2, p3, p4, p5, p6, p7) = (pp[0], pp[1], pp[2], pp[3], pp[4], pp[5], pp[6]);
    let smtp_out = dir.join("smtp_out.txt");
    let smtp_out_s = smtp_out.to_str().unwrap().to_string();
    let mut children: Vec<std::process::Child> = Vec::new();
    let mut spawn = |args: Vec<String>| {
        let c = Command::new("python3").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
        children.push(c);
    };
    spawn(vec![fx("redis_fake.py"), p1.to_string()]);
    spawn(vec![fx("redis_fake.py"), p2.to_string(), srvpem.clone(), srvkey.clone()]);
    spawn(vec![fx("smtp_fake.py"), p3.to_string(), smtp_out_s.clone(), "plain".into()]);
    spawn(vec![fx("smtp_fake.py"), p4.to_string(), smtp_out_s.clone(), "starttls".into(), srvpem.clone(), srvkey.clone()]);
    spawn(vec![fx("smtp_fake.py"), p5.to_string(), smtp_out_s.clone(), "tls".into(), srvpem.clone(), srvkey.clone()]);
    spawn(vec![fx("mqtt_fake.py"), p6.to_string(), "plain".into()]);
    spawn(vec![fx("mqtt_fake.py"), p7.to_string(), "tls".into(), srvpem.clone(), srvkey.clone()]);
    for p in [p1, p2, p3, p4, p5, p6, p7] {
        let mut ok = false;
        for _ in 0..120 {
            if std::net::TcpStream::connect(("127.0.0.1", p)).is_ok() { ok = true; break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ok, "protocol fixture server on {p} did not start");
    }
    let src = r#"use "std/redis" as r
use "std/smtp" as m
use "std/mqtt" as q
ca = "__CA__"
# ---- redis (plain + TLS) ----
rh = r::redis_connect("127.0.0.1", __P1__)
rs = seq([
  fn() => r::redis_cmd(rh, ["PING"]),
  fn() => r::redis_cmd(rh, ["SET", "k1", "value one"]),
  fn() => r::redis_cmd(rh, ["GET", "k1"]),
  fn() => r::redis_cmd(rh, ["GET", "missing"]),
  fn() => r::redis_cmd(rh, ["INCR", "ctr"]),
  fn() => r::redis_cmd(rh, ["ECHO", "hi there"]),
  fn() => r::redis_cmd(rh, ["BIN"]),
  fn() => attempt(fn() => r::redis_cmd(rh, ["FAIL"]), e => e["code"]),
  fn() => r::redis_cmd(rh, ["LPUSH", "L", "a"]),
  fn() => r::redis_cmd(rh, ["LPUSH", "L", "b"]),
  fn() => r::redis_cmd(rh, ["LRANGE", "L", "0", "-1"]),
  fn() => r::redis_cmd(rh, ["QUIT"])
])
rcl = when rs { _ => r::redis_close(rh) }
v1 = verify(rs[0] == "PONG" and rs[1] == "OK" and rs[2] == "value one" and rs[3] == nil and rs[4] == 1 and rs[5] == "hi there" and rs[6] == "a\r\nb" and rs[7] == "E_REDIS" and rs[10] == ["b", "a"] and rs[11] == "OK" and rcl, "redis plain")
rht = r::redis_connect_tls("localhost", __P2__, {ca_file: ca})
ts = seq([fn() => r::redis_cmd(rht, ["PING"]), fn() => r::redis_cmd(rht, ["SET", "tls", "yes"]), fn() => r::redis_cmd(rht, ["GET", "tls"])])
tcl = when ts { _ => r::redis_close(rht) }
v2 = verify(ts[0] == "PONG" and ts[2] == "yes" and tcl, "redis over TLS 1.3")
# ---- smtp (plain / STARTTLS / implicit TLS) ----
s1 = m::smtp_send({host: "127.0.0.1", port: __P3__, from: "a@x.test", to: ["b@x.test", "c@x.test"], subject: "Hello", body: "line one\n.dot line\nlast", headers: {"X-Test": "yes"}})
s2 = m::smtp_send({host: "localhost", port: __P4__, tls: "starttls", user: "u", pass: "p", from: "a@x.test", to: "b@x.test", subject: "STARTTLS", body: "secret body", ca_file: ca})
s3 = m::smtp_send({host: "localhost", port: __P5__, tls: "tls", user: "u", pass: "p", from: "a@x.test", to: "b@x.test", subject: "Implicit", body: "hi", ca_file: ca})
v3 = verify(s1["ok"] and len(s1["accepted"]) == 2 and s1["code"] == 250 and s2["ok"] and s2["code"] == 250 and s3["ok"] and s3["code"] == 250, "smtp plain + starttls + implicit tls")
e1 = attempt(fn() => m::smtp_send({host: "localhost", port: __P4__, tls: "starttls", from: "a@x.test", to: "b@x.test", body: "x"}), e => e["code"])
v4 = verify(e1 == "E_TLS", "smtp starttls without trusted CA rejected")
# ---- mqtt (plain + TLS) ----
mh = q::mqtt_connect({host: "127.0.0.1", port: __P6__, client_id: "ail-test", user: "u", pass: "p"})
mrs = seq([
  fn() => q::mqtt_publish(mh, "demo/topic", "hello mqtt", {retain: false}),
  fn() => q::mqtt_read(mh, 3000),
  fn() => q::mqtt_publish(mh, "demo/ret", "kept", {retain: true}),
  fn() => q::mqtt_read(mh, 3000),
  fn() => q::mqtt_subscribe(mh, "demo/#", 7),
  fn() => q::mqtt_ping(mh),
  fn() => q::mqtt_read(mh, 400),
  fn() => q::mqtt_disconnect(mh)
])
v5 = verify(mrs[0] == 24 and mrs[1]["topic"] == "echo/demo/topic" and mrs[1]["payload"] == "hello mqtt" and mrs[3]["payload"] == "[retained]kept" and mrs[4]["type"] == 9 and len(mrs[4]["body"]) == 3 and mrs[5] and mrs[6] == nil and mrs[7], "mqtt plain")
mht = q::mqtt_connect({host: "localhost", port: __P7__, tls: true, ca_file: ca, client_id: "ail-tls"})
mtrs = seq([
  fn() => q::mqtt_publish(mht, "t/1", "secure", {}),
  fn() => q::mqtt_read(mht, 3000),
  fn() => q::mqtt_disconnect(mht)
])
v6 = verify(mtrs[1]["topic"] == "echo/t/1" and mtrs[1]["payload"] == "secure" and mtrs[2], "mqtt over TLS 1.3")
"#.replace("__CA__", &ca)
   .replace("__P1__", &p1.to_string()).replace("__P2__", &p2.to_string()).replace("__P3__", &p3.to_string())
   .replace("__P4__", &p4.to_string()).replace("__P5__", &p5.to_string()).replace("__P6__", &p6.to_string()).replace("__P7__", &p7.to_string());
    let plan = dir.join("proto.ail");
    fs::write(&plan, src).unwrap();
    let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
    for c in children.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    assert_eq!(code, 0, "protocol modules interp stderr: {err}");
    let body = fs::read_to_string(&smtp_out).unwrap();
    assert!(body.contains("X-Test: yes") && body.contains("..dot line") && body.contains("secret body") && body.contains("Subject: Implicit"), "smtp transcript missing pieces: {body}");
    assert_eq!(body.matches("=== tls=1 ===").count(), 2, "starttls + implicit tls should both be encrypted: {body}");
    // AOT run against fresh fixture servers
    let mut children2: Vec<std::process::Child> = Vec::new();
    let _ = fs::remove_file(&smtp_out);
    let mut spawn2 = |args: Vec<String>| {
        let c = Command::new("python3").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
        children2.push(c);
    };
    spawn2(vec![fx("redis_fake.py"), p1.to_string()]);
    spawn2(vec![fx("redis_fake.py"), p2.to_string(), srvpem.clone(), srvkey.clone()]);
    spawn2(vec![fx("smtp_fake.py"), p3.to_string(), smtp_out_s.clone(), "plain".into()]);
    spawn2(vec![fx("smtp_fake.py"), p4.to_string(), smtp_out_s.clone(), "starttls".into(), srvpem.clone(), srvkey.clone()]);
    spawn2(vec![fx("smtp_fake.py"), p5.to_string(), smtp_out_s.clone(), "tls".into(), srvpem.clone(), srvkey.clone()]);
    spawn2(vec![fx("mqtt_fake.py"), p6.to_string(), "plain".into()]);
    spawn2(vec![fx("mqtt_fake.py"), p7.to_string(), "tls".into(), srvpem.clone(), srvkey.clone()]);
    std::thread::sleep(std::time::Duration::from_millis(1000));
    let bin = dir.join("proto_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "protocol modules build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    for c in children2.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    assert_eq!(o.status.code().unwrap_or(-1), 0, "protocol modules aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn http_serve_rate_limit_bearer_and_auth_lambda() {
    let dir = tmp_dir("httppol");
    let pp = alloc_ports(2);
    let (p1, p2) = (pp[0], pp[1]);
    let src = r#"h1 = req => when req["path"] {
  "/forbidden" => {allow: false, status: 403, body: "nope", headers: {"Content-Type": "text/plain"}},
  "/boom" => fail("auth exploded", "http"),
  _ => true
}
srv1 = task(fn() => http_serve(__P1__, req => {status: 200, body: "ip=" + req["client_ip"] + ";remote=" + req["remote"]}, {max_requests: 6, timeout_ms: 4000, bearer_token: "tok", auth: h1}))
try_get = (url, opts) => loop_while(0, fn(i) => i < 60, fn(i) => when attempt(fn() => http_get(url, opts), e => nil) {
  nil => when sleep_ms(20) { _ => continue(i + 1) },
  r => stop(r)
})
c1 = when srv1 { _ => seq([
  fn() => try_get("http://127.0.0.1:__P1__/x", {}),
  fn() => http_get("http://127.0.0.1:__P1__/x", {headers: {authorization: "Bearer wrong"}}),
  fn() => http_get("http://127.0.0.1:__P1__/x", {headers: {authorization: "Bearer tok"}}),
  fn() => http_get("http://127.0.0.1:__P1__/forbidden", {headers: {authorization: "Bearer tok"}}),
  fn() => http_get("http://127.0.0.1:__P1__/x", {headers: {authorization: "Bearer tok"}}),
  fn() => http_get("http://127.0.0.1:__P1__/boom", {headers: {authorization: "Bearer tok"}})
]) }
d1 = when c1 { _ => await(srv1) }
srv2 = task(fn() => http_serve(__P2__, req => {status: 200, body: "ok"}, {max_requests: 6, timeout_ms: 4000, rate_limit: {rate: 1, burst: 2}}))
c2 = when srv2 { _ => seq([
  fn() => try_get("http://127.0.0.1:__P2__/a", {}),
  fn() => http_get("http://127.0.0.1:__P2__/a", {}),
  fn() => http_get("http://127.0.0.1:__P2__/a", {}),
  fn() => http_get("http://127.0.0.1:__P2__/a", {}),
  fn() => http_get("http://127.0.0.1:__P2__/a", {}),
  fn() => http_get("http://127.0.0.1:__P2__/a", {})
]) }
d2 = when c2 { _ => await(srv2) }
ok = verify(
  c1[0]["status"] == 401 and contains(c1[0]["headers"]["www-authenticate"], "Bearer") and
  c1[1]["status"] == 401 and c1[2]["status"] == 200 and contains(c1[2]["body"], "ip=127.0.0.1;remote=127.0.0.1:") and
  c1[3]["status"] == 403 and c1[3]["body"] == "nope" and contains(c1[3]["headers"]["content-type"], "text/plain") and
  c1[4]["status"] == 200 and c1[5]["status"] == 500 and contains(c1[5]["body"], "auth exploded") and
  c2[0]["status"] == 200 and c2[1]["status"] == 200 and c2[2]["status"] == 429 and
  c2[2]["headers"]["retry-after"] == "1" and contains(c2[2]["body"], "rate limit exceeded") and c2[5]["status"] == 429 and
  d1["served"] == 6 and d2["served"] == 6,
  "http_serve policy: bearer token, auth lambda, rate limit")
print("http-pol-ok", ok, c1[0]["status"], c1[3]["status"], c2[1]["status"], c2[2]["status"])
"#.replace("__P1__", &p1.to_string()).replace("__P2__", &p2.to_string());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "http policy interp stderr: {ierr}");
    assert!(iout.contains("http-pol-oktrue401403200429"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "http policy build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "http policy aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "interp/AOT parity");
}

#[test]
fn static_checks_v5_elem_kinds_map_values_and_dead_when_arms() {
    let dir = tmp_dir("staticv5");
    let cases: &[(&str, &str)] = &[
        ("a: list<number> = split(\"a,b\", \",\")\n", "wants list of number"),
        ("xs = [\"a\", \"b\"]\nys: list<number> = filter(xs, fn(x) => true)\n", "wants list of number"),
        ("q: map<string, number> = parse_query(\"a=1\")\n", "wants map values of number"),
        ("s = \"x\"\nv = when s { 1 => \"a\", _ => \"b\" }\n", "can never match"),
        ("n = 5\nv = when n { \"a\" => 1, _ => 2 }\n", "can never match"),
        ("xs = [1, 2]\nv = when xs { \"a\" => 1, _ => 2 }\n", "can never match"),
        ("v = len(5)\n", "`len` argument 1 expects"),
        ("v = startswith(5, \"a\")\n", "`startswith` argument 1 expects"),
        ("v = sum(\"abc\")\n", "`sum` argument 1 expects list"),
        ("v = pow(\"a\", 2)\n", "`pow` argument 1 expects number"),
    ];
    for (i, (src, needle)) in cases.iter().enumerate() {
        let f = dir.join(format!("bad{i}.ail"));
        fs::write(&f, src).unwrap();
        let (code, out, err) = run(&["check", f.to_str().unwrap()]);
        assert_eq!(code, 15, "case {i} should fail static check: out={out} err={err}");
        let combined = format!("{out}{err}");
        assert!(combined.contains("E_STATIC") && combined.contains(needle), "case {i}: expected {needle:?} in {combined}");
    }
    let good = r#"csv = "a,b,c"
parts: list<string> = split(csv, ",")
ns: list<number> = range(0, 3)
nums = [1, 2, 3]
ys: list<number> = filter(nums, fn(x) => x > 1)
m: map<string, string> = {k: "v"}
vals: list<string> = values(m)
q: map<string, string> = parse_query("a=1&b=2")
dp: map<string, number> = date_parts(0)
flag = len(parts) > 0
s = "a"
name = when s { "a" => "A", _ => "other" }
plen = when parts { [] => 0, _ => len(parts) }
kind = when flag { true => 1, false => 0 }
num = when 5 { 1 => "a", _ => "b" }
pair = when [1, 2] { [a, b] => a + b, _ => 0 }
o: map<string, number> = {a: 1}
o2: map<string, number> = put(o, "b", 2)
fallthrough = when "x" { n: number => n, t: string => "str:" + t, _ => "other" }
"#;
    let f = dir.join("good.ail");
    fs::write(&f, good).unwrap();
    let (code, out, err) = run(&["check", f.to_str().unwrap()]);
    assert_eq!(code, 0, "good plan should pass check: out={out} err={err}");
}

#[test]
fn self_hosted_protobuf_and_grpc_modules_work() {
    let dir = tmp_dir("grpc");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let (ca, srvpem, srvkey) = (fx("pure_tls_ca.pem"), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"));
    let pp = alloc_ports(2);
    let (p1, p2) = (pp[0], pp[1]);
    let src = r#"use "std/protobuf" as pb
use "std/grpc" as g
# ---- protobuf wire format (reference bytes computed independently) ----
inner = pb::pb_encode([{f: 1, t: "string", v: "nested"}, {f: 2, t: "varint", v: 7}])
msg = pb::pb_encode([
  {f: 1, t: "string", v: "hi"},
  {f: 2, t: "sint", v: -5},
  {f: 3, t: "int64", v: -1},
  {f: 4, t: "double", v: 1.5},
  {f: 5, t: "fixed32", v: 305419896},
  {f: 6, t: "bool", v: true},
  {f: 7, t: "float", v: 2.5},
  {f: 8, t: "sfixed64", v: -2},
  {f: 9, t: "msg", v: inner},
  {f: 10, t: "bytes", v: bytes_from_ints([1, 2, 3])},
  {f: 11, t: "sint64", v: 1234567890123},
  {f: 12, t: "string", v: nil}
])
pb1 = verify(hex_encode(msg) == "0a026869100918ffffffffffffffffff0121000000000000f83f2d7856341230013d0000204041feffffffffffffff4a0a0a066e657374656410075203010203589693d89fee47", "protobuf encode matches reference")
spec = [
  {f: 1, t: "string", name: "name"}, {f: 2, t: "sint", name: "delta"}, {f: 3, t: "int64", name: "neg"},
  {f: 4, t: "double", name: "d"}, {f: 5, t: "fixed32", name: "fx"}, {f: 6, t: "bool", name: "flag"},
  {f: 7, t: "float", name: "fl"}, {f: 8, t: "sfixed64", name: "s64"}, {f: 9, t: "msg", name: "inner"},
  {f: 10, t: "bytes", name: "raw"}, {f: 11, t: "sint64", name: "big"}
]
dec = pb::pb_decode(msg, spec)
nested = pb::pb_decode(dec["inner"], [{f: 1, t: "string", name: "n"}, {f: 2, t: "varint", name: "k"}])
pb2 = verify(
  dec["name"] == "hi" and dec["delta"] == -5 and dec["neg"] == -1 and abs(dec["d"] - 1.5) < 1e-9 and
  dec["fx"] == 305419896 and dec["flag"] == true and abs(dec["fl"] - 2.5) < 1e-6 and dec["s64"] == -2 and
  dec["raw"] == bytes_from_ints([1, 2, 3]) and dec["big"] == 1234567890123 and
  nested["n"] == "nested" and nested["k"] == 7 and not has(dec, "missing"),
  "protobuf decode roundtrip")
rep = pb::pb_encode([{f: 1, t: "varint", v: 10}, {f: 2, t: "string", v: "a"}, {f: 1, t: "varint", v: 20}, {f: 2, t: "string", v: "b"}])
rd = pb::pb_decode(rep, [{f: 1, t: "varint", name: "xs", rep: true}, {f: 2, t: "string", name: "ss", rep: true}])
fl = pb::pb_fields(rep)
pb3 = verify(
  rd["xs"] == [10, 20] and rd["ss"] == ["a", "b"] and len(fl) == 4 and pb::pb_get(fl, 1) == 10 and
  pb::pb_all(fl, 1) == [10, 20] and fl[1]["w"] == 2 and
  pb::pb_read_varint(bytes_from_ints([172, 2]), 0)["v"] == 300 and
  pb::pb_read_varint(bytes_from_ints([255, 255, 255, 255, 255, 255, 255, 255, 255, 1]), 0)["v"] == -1 and
  pb::pb_read_varint(bytes_from_ints([128, 128, 128, 128, 128, 128, 128, 128, 128, 1]), 0)["v"] == -9223372036854775807 - 1,
  "protobuf repeated/fields/varint edges")
# ---- gRPC unary over h2c ----
items = [{f: 1, t: "string", name: "text"}, {f: 2, t: "sint", name: "n"}]
echo = req => when req["path"] {
  "/test.Echo/Echo" => when pb::pb_decode(g::grpc_unframe(req["body_bytes"]), items) {
    m => when m["n"] < 0 {
      true => g::grpc_error(3, "n must be >= 0"),
      _ => g::grpc_reply(pb::pb_encode([{f: 1, t: "string", v: upper(m["text"])}, {f: 2, t: "sint", v: m["n"] * 2}]))
    }
  },
  _ => g::grpc_error(12, "no such method /test.Echo/Nope")
}
srv = task(fn() => http_serve(__P1__, echo, {max_requests: 4, timeout_ms: 4000}))
try_call = cfg => loop_while(0, fn(i) => i < 80, fn(i) => when attempt(fn() => g::grpc_call(cfg), e => nil) {
  nil => when sleep_ms(20) { _ => continue(i + 1) },
  r => stop(r)
})
try_raw = cfg => loop_while(0, fn(i) => i < 80, fn(i) => when attempt(fn() => g::grpc_call_raw(cfg), e => nil) {
  nil => when sleep_ms(20) { _ => continue(i + 1) },
  r => stop(r)
})
base = {url: "http://127.0.0.1:__P1__", method: "/test.Echo/Echo"}
calls = when srv { _ => seq([
  fn() => try_call(merge(base, {request: pb::pb_encode([{f: 1, t: "string", v: "hello"}, {f: 2, t: "sint", v: 21}])})),
  fn() => try_raw(merge(base, {request: pb::pb_encode([{f: 1, t: "string", v: "bad"}, {f: 2, t: "sint", v: -1}])})),
  fn() => try_raw({url: "http://127.0.0.1:__P1__", method: "/test.Echo/Nope", request: bytes_from_text("")}),
  fn() => attempt(fn() => g::grpc_call(merge(base, {request: pb::pb_encode([{f: 1, t: "string", v: "x"}, {f: 2, t: "sint", v: -5}])})), e => e["code"])
]) }
d1 = when calls { _ => await(srv) }
resp1 = when calls { _ => pb::pb_decode(calls[0]["body"], items) }
gr1 = when resp1 { _ => verify(
  calls[0]["status"] == 0 and resp1["text"] == "HELLO" and resp1["n"] == 42 and
  calls[1]["status"] == 3 and calls[1]["message"] == "n must be >= 0" and calls[1]["http_status"] == 200 and
  calls[2]["status"] == 12 and contains(calls[2]["message"], "no such method") and
  calls[3] == "E_GRPC" and d1["served"] == 4,
  "grpc unary echo over h2c") }
# ---- gRPC over TLS (h2 ALPN) ----
tls_echo = req => g::grpc_reply(pb::pb_encode([{f: 1, t: "string", v: upper(pb::pb_decode(g::grpc_unframe(req["body_bytes"]), [{f: 1, t: "string", name: "text"}])["text"])}]))
srv2 = task(fn() => http_serve(__P2__, tls_echo, {max_requests: 1, timeout_ms: 4000, tls_cert: "__CERT__", tls_key: "__KEY__"}))
tcall = when srv2 { _ => seq([fn() => try_call({url: "https://localhost:__P2__", method: "/pkg.Svc/M", request: pb::pb_encode([{f: 1, t: "string", v: "tls grpc"}]), ca_file: "__CA__"})]) }
td = when tcall { _ => await(srv2) }
tout = when tcall { _ => pb::pb_decode(tcall[0]["body"], [{f: 1, t: "string", name: "text"}]) }
gr2 = when tout { _ => verify(tcall[0]["status"] == 0 and tout["text"] == "TLS GRPC" and td["served"] == 1 and td["tls"] == true, "grpc over TLS") }
print("grpc-mod-ok", pb1 and pb2 and pb3 and gr1 and gr2)
"#.replace("__P1__", &p1.to_string()).replace("__P2__", &p2.to_string())
   .replace("__CERT__", &srvpem).replace("__KEY__", &srvkey).replace("__CA__", &ca);
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "protobuf/grpc interp stderr: {ierr}");
    assert!(iout.contains("grpc-mod-oktrue"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "protobuf/grpc build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "protobuf/grpc aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert!(String::from_utf8_lossy(&aout.stdout).contains("grpc-mod-oktrue"), "aot stdout: {}", String::from_utf8_lossy(&aout.stdout));
}

#[test]
fn self_hosted_ftp_pop3_imap_modules_interoperate() {
    let dir = tmp_dir("proto2");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let (ca, srvpem, srvkey) = (fx("pure_tls_ca.pem"), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"));
    let pp = alloc_ports(7);
    let (p1, p2, p3, p4, p5, p6, p7) = (pp[0], pp[1], pp[2], pp[3], pp[4], pp[5], pp[6]);
    let spawn_all = |children: &mut Vec<std::process::Child>| {
        let mut spawn = |args: Vec<String>| {
            let c = Command::new("python3").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
            children.push(c);
        };
        spawn(vec![fx("ftp_fake.py"), p1.to_string()]);
        spawn(vec![fx("pop3_fake.py"), p2.to_string(), "plain".into()]);
        spawn(vec![fx("pop3_fake.py"), p3.to_string(), "starttls".into(), srvpem.clone(), srvkey.clone()]);
        spawn(vec![fx("pop3_fake.py"), p4.to_string(), "tls".into(), srvpem.clone(), srvkey.clone()]);
        spawn(vec![fx("imap_fake.py"), p5.to_string(), "plain".into()]);
        spawn(vec![fx("imap_fake.py"), p6.to_string(), "starttls".into(), srvpem.clone(), srvkey.clone()]);
        spawn(vec![fx("imap_fake.py"), p7.to_string(), "tls".into(), srvpem.clone(), srvkey.clone()]);
        for p in [p1, p2, p3, p4, p5, p6, p7] {
            let mut ok = false;
            for _ in 0..120 {
                if std::net::TcpStream::connect(("127.0.0.1", p)).is_ok() { ok = true; break; }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert!(ok, "protocol fixture server on {p} did not start");
        }
    };
    let src = r#"use "std/ftp" as f
use "std/pop3" as p
use "std/imap" as m
ca = "__CA__"
# ---- ftp (passive mode) ----
fs = f::ftp_connect({host: "127.0.0.1", port: __P1__, user: "alice", pass: "pw"})
fr = seq([
  fn() => f::ftp_pwd(fs),
  fn() => f::ftp_list(fs, ""),
  fn() => f::ftp_size(fs, "/readme.txt"),
  fn() => f::ftp_retr(fs, "/readme.txt"),
  fn() => f::ftp_stor(fs, "/new.txt", "stored via ail\n"),
  fn() => f::ftp_size(fs, "/new.txt"),
  fn() => f::ftp_mkd(fs, "/sub"),
  fn() => f::ftp_cwd(fs, "/sub"),
  fn() => f::ftp_pwd(fs),
  fn() => f::ftp_cdup(fs),
  fn() => f::ftp_rename(fs, "/new.txt", "/moved.txt"),
  fn() => f::ftp_dele(fs, "/moved.txt"),
  fn() => attempt(fn() => f::ftp_size(fs, "/moved.txt"), e => e["code"]),
  fn() => f::ftp_quit(fs)
])
v1 = verify(
  fr[0] == "/" and len(fr[1]) == 2 and fr[1][0]["name"] == "dir" and fr[1][1]["name"] == "readme.txt" and
  fr[1][0]["dir"] and fr[2] == 10 and bytes_to_text(fr[3]) == "hello ftp\n" and fr[4]["size"] == 15 and
  fr[5] == 15 and fr[6] == "/sub" and fr[7] and fr[8] == "/sub" and fr[9] and fr[10] and fr[11] and
  fr[12] == "E_FTP" and fr[13],
  "ftp passive-mode client")
# ---- pop3 (plain) ----
ps = p::pop3_connect({host: "127.0.0.1", port: __P2__, user: "alice", pass: "pw"})
pr = seq([
  fn() => p::pop3_stat(ps),
  fn() => p::pop3_list(ps),
  fn() => p::pop3_uidl(ps),
  fn() => p::pop3_retr(ps, 1),
  fn() => p::pop3_top(ps, 1, 1),
  fn() => p::pop3_dele(ps, 2),
  fn() => p::pop3_stat(ps),
  fn() => p::pop3_rset(ps),
  fn() => p::pop3_stat(ps),
  fn() => p::pop3_noop(ps),
  fn() => p::pop3_quit(ps)
])
v2 = verify(
  pr[0]["count"] == 3 and pr[0]["size"] == 145 and len(pr[1]) == 3 and pr[1][0]["size"] == 59 and
  pr[2][0]["uid"] == "uidl-1" and len(pr[3]["lines"]) == 6 and pr[3]["lines"][4] == ".dot line" and
  len(pr[4]["lines"]) == 4 and pr[6]["count"] == 2 and pr[8]["count"] == 3 and pr[9] and pr[10],
  "pop3 plain client")
# pop3 starttls + implicit tls
p2s = p::pop3_connect({host: "localhost", port: __P3__, tls: "starttls", user: "alice", pass: "pw", ca_file: ca})
p3s = p::pop3_connect({host: "localhost", port: __P4__, tls: "tls", user: "alice", pass: "pw", ca_file: ca})
tr = seq([
  fn() => p::pop3_stat(p2s),
  fn() => p::pop3_quit(p2s),
  fn() => p::pop3_stat(p3s),
  fn() => p::pop3_quit(p3s),
  fn() => attempt(fn() => p::pop3_connect({host: "localhost", port: __P3__, tls: "starttls", user: "alice", pass: "pw"}), e => e["code"])
])
v3 = verify(tr[0]["count"] == 3 and tr[1] and tr[2]["count"] == 3 and tr[3] and tr[4] == "E_TLS", "pop3 starttls + implicit tls")
# ---- imap (plain) ----
is = m::imap_connect({host: "127.0.0.1", port: __P5__, user: "alice", pass: "pw"})
ir = seq([
  fn() => m::imap_list(is, "", "*"),
  fn() => m::imap_select(is, "INBOX"),
  fn() => m::imap_search(is, "ALL"),
  fn() => m::imap_search(is, "UNSEEN"),
  fn() => m::imap_fetch(is, "1", "BODY[]"),
  fn() => m::imap_store(is, "2", "+FLAGS", "\\Seen"),
  fn() => m::imap_search(is, "UNSEEN"),
  fn() => m::imap_append(is, "Sent", "\\Seen", "", "Subject: Appended\r\n\r\nnew mail\r\n"),
  fn() => m::imap_fetch(is, "4", "BODY[]"),
  fn() => m::imap_logout(is)
])
v4 = verify(
  len(ir[0]) == 2 and ir[0][0]["name"] == "INBOX" and ir[0][1]["name"] == "Sent" and ir[0][0]["delim"] == "/" and
  ir[1]["exists"] == 3 and ir[1]["uidnext"] == 104 and ir[1]["uidvalidity"] == 42 and
  ir[2] == [101, 102, 103] and ir[3] == [102] and contains(ir[4]["raw"], "hello one") and
  ir[5]["text"] == "STORE completed" and ir[6] == [] and ir[7]["status"] == "OK" and
  contains(ir[8]["raw"], "Appended") and ir[9],
  "imap4rev1 client")
# imap starttls + implicit tls
i2 = m::imap_connect({host: "localhost", port: __P6__, tls: "starttls", user: "alice", pass: "pw", ca_file: ca})
i3 = m::imap_connect({host: "localhost", port: __P7__, tls: "tls", user: "alice", pass: "pw", ca_file: ca})
itr = seq([
  fn() => m::imap_select(i2, "INBOX"),
  fn() => m::imap_logout(i2),
  fn() => m::imap_select(i3, "INBOX"),
  fn() => m::imap_search(i3, "UNSEEN"),
  fn() => m::imap_logout(i3)
])
v5 = verify(itr[0]["exists"] == 3 and itr[1] and itr[2]["exists"] == 3 and itr[3] == [102] and itr[4], "imap starttls + implicit tls")
print("proto2-ok", v1 and v2 and v3 and v4 and v5)
"#.replace("__CA__", &ca)
   .replace("__P1__", &p1.to_string()).replace("__P2__", &p2.to_string()).replace("__P3__", &p3.to_string())
   .replace("__P4__", &p4.to_string()).replace("__P5__", &p5.to_string()).replace("__P6__", &p6.to_string()).replace("__P7__", &p7.to_string());
    let plan = dir.join("proto2.ail");
    fs::write(&plan, src).unwrap();
    let mut children: Vec<std::process::Child> = Vec::new();
    spawn_all(&mut children);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    for c in children.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    assert_eq!(code, 0, "ftp/pop3/imap interp stderr: {err}");
    assert!(out.contains("proto2-oktrue"), "stdout: {out}");
    // AOT parity against fresh fixture servers
    let mut children2: Vec<std::process::Child> = Vec::new();
    spawn_all(&mut children2);
    let bin = dir.join("proto2_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "ftp/pop3/imap build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    for c in children2.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    assert_eq!(o.status.code().unwrap_or(-1), 0, "ftp/pop3/imap aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("proto2-oktrue"), "aot stdout: {}", String::from_utf8_lossy(&o.stdout));
}

#[test]
fn self_hosted_postgres_module_interoperates() {
    let dir = tmp_dir("postgres");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let (ca, srvpem, srvkey) = (fx("pure_tls_ca.pem"), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"));
    let pp = alloc_ports(5);
    let (p_scram, p_md5, p_clear, p_trust, p_tls) = (pp[0], pp[1], pp[2], pp[3], pp[4]);
    let spawn_servers = |children: &mut Vec<std::process::Child>| {
        let spawn = |args: Vec<String>, children: &mut Vec<std::process::Child>| {
            let c = Command::new("python3").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
            children.push(c);
        };
        spawn(vec![fx("postgres_fake.py"), p_scram.to_string(), "scram".into()], children);
        spawn(vec![fx("postgres_fake.py"), p_md5.to_string(), "md5".into()], children);
        spawn(vec![fx("postgres_fake.py"), p_clear.to_string(), "cleartext".into()], children);
        spawn(vec![fx("postgres_fake.py"), p_trust.to_string(), "trust".into()], children);
        spawn(vec![fx("postgres_fake.py"), p_tls.to_string(), "scram".into(), srvpem.clone(), srvkey.clone()], children);
        for p in [p_scram, p_md5, p_clear, p_trust, p_tls] {
            let mut ok = false;
            for _ in 0..120 {
                if std::net::TcpStream::connect(("127.0.0.1", p)).is_ok() { ok = true; break; }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert!(ok, "postgres fixture server on {p} did not start");
        }
    };
    let src = r#"use "std/postgres" as pg
ca = "__CA__"
h1 = pg::pg_connect({host: "127.0.0.1", port: __P1__, user: "u", password: "secret", database: "db"})
r1 = seq([
  fn() => pg::pg_query(h1, "SELECT id, name FROM t ORDER BY id"),
  fn() => pg::pg_query(h1, "INSERT INTO t VALUES (3)"),
  fn() => pg::pg_exec(h1, "SELECT $1 AS a, $2 AS b", ["hi there", 42]),
  fn() => pg::pg_exec(h1, "SELECT $1 AS a", [nil]),
  fn() => attempt(fn() => pg::pg_query(h1, "ERROR nope"), e => e["code"]),
  fn() => pg::pg_close(h1),
  fn() => attempt(fn() => pg::pg_connect({host: "127.0.0.1", port: __P1__, user: "u", password: "wrong"}), e => e["code"])
])
v1 = verify(r1[0]["columns"] == ["id", "name"] and r1[0]["rows"] == [["1", "alice"], ["2", nil]] and r1[0]["tag"] == "SELECT 2" and r1[1]["rows"] == [] and r1[1]["tag"] == "INSERT 0 1" and r1[2]["rows"] == [["hi there", "42"]] and r1[2]["columns"] == ["a", "b"] and r1[3]["rows"] == [[nil]] and r1[4] == "E_POSTGRES" and r1[5] and r1[6] == "E_POSTGRES", "postgres simple + extended + error + scram")
h2 = pg::pg_connect({host: "127.0.0.1", port: __P2__, user: "u", password: "secret"})
r2 = seq([fn() => pg::pg_query(h2, "SELECT 1"), fn() => pg::pg_close(h2)])
v2 = verify(r2[0]["rows"] == [["1"]] and r2[1], "postgres md5 auth")
h3 = pg::pg_connect({host: "127.0.0.1", port: __P3__, user: "u", password: "secret"})
r3 = seq([fn() => pg::pg_query(h3, "SELECT 1"), fn() => pg::pg_close(h3)])
v3 = verify(r3[0]["rows"] == [["1"]], "postgres cleartext auth")
h4 = pg::pg_connect({host: "127.0.0.1", port: __P4__, user: "u"})
r4 = seq([fn() => pg::pg_query(h4, "SELECT 1"), fn() => pg::pg_close(h4)])
v4 = verify(r4[0]["rows"] == [["1"]], "postgres trust auth")
h5 = pg::pg_connect({host: "localhost", port: __P5__, user: "u", password: "secret", tls: true, ca_file: ca})
r5 = seq([fn() => pg::pg_query(h5, "SELECT 1"), fn() => pg::pg_close(h5)])
v5 = verify(r5[0]["rows"] == [["1"]] and r5[1], "postgres TLS + SCRAM")
print("pg-ok", r1[0], r1[2], r1[3], r1[4], r5[0])
"#.replace("__CA__", &ca)
   .replace("__P1__", &p_scram.to_string()).replace("__P2__", &p_md5.to_string())
   .replace("__P3__", &p_clear.to_string()).replace("__P4__", &p_trust.to_string()).replace("__P5__", &p_tls.to_string());
    let plan = write_plan(&dir, &src);
    let mut children: Vec<std::process::Child> = Vec::new();
    spawn_servers(&mut children);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    for c in children.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    assert_eq!(code, 0, "postgres module interp stderr: {ierr}");
    assert!(iout.contains("pg-ok"), "stdout: {iout}");
    // AOT build + run against fresh servers
    let mut children2: Vec<std::process::Child> = Vec::new();
    spawn_servers(&mut children2);
    let bin = dir.join("postgres_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "postgres module build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    for c in children2.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    assert_eq!(o.status.code().unwrap_or(-1), 0, "postgres module aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let aout = String::from_utf8_lossy(&o.stdout).to_string();
    assert_eq!(iout, aout, "AOT postgres output must match interp");

    // Real PostgreSQL over the local unix socket (peer auth) when available on this machine.
    let psql_ok = Command::new("psql").args(["-h", "/var/run/postgresql", "-d", "postgres", "-c", "select 1"]).output().map(|o| o.status.success()).unwrap_or(false);
    if psql_ok {
        let user = std::env::var("USER").unwrap_or_else(|_| "postgres".into());
        let real_src = format!(r#"use "std/postgres" as pg
h = pg::pg_connect_unix("/var/run/postgresql/.s.PGSQL.5432", {{user: "{user}", database: "postgres"}})
rs = seq([
  fn() => pg::pg_query(h, "SELECT 1 AS one, 'hi' AS two, NULL AS three"),
  fn() => pg::pg_query(h, "CREATE TEMP TABLE ail_pg_real (id int, name text)"),
  fn() => pg::pg_exec(h, "INSERT INTO ail_pg_real VALUES ($1, $2), ($3, $4)", [1, "alice", 2, nil]),
  fn() => pg::pg_query(h, "SELECT id, name FROM ail_pg_real ORDER BY id"),
  fn() => attempt(fn() => pg::pg_query(h, "SELECT 1/0"), e => e["code"]),
  fn() => pg::pg_close(h)
])
v = verify(rs[0]["rows"] == [["1", "hi", nil]] and rs[2]["tag"] == "INSERT 0 2" and rs[3]["rows"] == [["1", "alice"], ["2", nil]] and rs[4] == "E_POSTGRES" and rs[5], "real postgres")
print("pg-real-ok")
"#);
        let real_plan = dir.join("pg_real.ail");
        fs::write(&real_plan, real_src).unwrap();
        let (code, out, err) = run(&["run", real_plan.to_str().unwrap()]);
        assert_eq!(code, 0, "real postgres stdout: {out} stderr: {err}");
        assert!(out.contains("pg-real-ok"), "stdout: {out}");
    }
}

#[test]
fn postgres_pool_migrations_and_error_drain_work() {
    let dir = tmp_dir("pgpool");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fake = manifest.join("tests/fixtures/postgres_fake.py");
    let port: u16 = alloc_ports(1)[0];
    let mut srv = Command::new("python3").args([fake.to_str().unwrap(), &port.to_string(), "trust"])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut ok = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() { ok = true; break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ok, "postgres fake did not start");
    let mig1 = dir.join("mig1");
    fs::create_dir_all(&mig1).unwrap();
    fs::write(mig1.join("0001_init.sql"), "CREATE TABLE ail_mig_items (id int);\nINSERT INTO ail_mig_items VALUES (1);\n").unwrap();
    fs::write(mig1.join("0002_more.sql"), "INSERT INTO ail_mig_items VALUES (2);\n").unwrap();
    let src = r#"use "std/postgres" as pg
pool = pg::pg_pool({host: "127.0.0.1", port: __P__, user: "u", pool_size: 2})
rs = seq([
  fn() => pg::pg_pool_with(pool, fn(c) => pg::pg_query(c, "SELECT 1")),
  fn() => attempt(fn() => pg::pg_pool_with(pool, fn(c) => pg::pg_query(c, "ERROR boom")), e => e["code"]),
  fn() => pg::pg_pool_with(pool, fn(c) => pg::pg_query(c, "SELECT 1")),
  fn() => pg::pg_pool_with(pool, fn(c) => pg::pg_query(c, "SELECT 1")),
  fn() => pg::pg_pool_with(pool, fn(c) => pg::pg_query(c, "SELECT 1")),
  fn() => pg::pg_pool_with(pool, fn(c) => pg::pg_query(c, "SELECT 1"))
])
v1 = verify(rs[0]["rows"] == [["1"]] and rs[1] == "E_POSTGRES" and rs[2]["rows"] == [["1"]] and rs[3]["rows"] == [["1"]] and rs[4]["rows"] == [["1"]] and rs[5]["rows"] == [["1"]], "pool queries + error drain keeps the connection usable")
pair = seq([fn() => task(fn() => pg::pg_pool_with(pool, fn(c) => pg::pg_query(c, "SELECT 1")["rows"])), fn() => task(fn() => pg::pg_pool_with(pool, fn(c) => pg::pg_query(c, "SELECT 1")["rows"]))])
both = seq([fn() => await(pair[0]), fn() => await(pair[1])])
v2 = verify(both == [[["1"]], [["1"]]], "pool with two concurrent tasks")
closed = when [rs, both] { _ => pg::pg_pool_close(pool) }
v3 = verify(closed == 2, "pool close closes both connections")
h = when closed { _ => pg::pg_connect({host: "127.0.0.1", port: __P__, user: "u"}) }
mig = seq([
  fn() => pg::pg_migrate(h, "__MIG1__"),
  fn() => pg::pg_migrate(h, "__MIG1__"),
  fn() => attempt(fn() => pg::pg_migrate(h, "__MIG2__"), e => e["code"]),
  fn() => pg::pg_close(h)
])
v4 = verify(mig[0] == ["0001_init", "0002_more"] and mig[1] == [] and mig[2] == "E_POSTGRES" and mig[3], "migrations apply once and a bad file fails with E_POSTGRES")
print("pgpool-ok", v1, v2, v3, v4)
"#;
    let mig2 = dir.join("mig2");
    fs::create_dir_all(&mig2).unwrap();
    fs::write(mig2.join("0001_init.sql"), "INSERT INTO ail_mig_items VALUES (10);\n").unwrap();
    fs::write(mig2.join("0002_bad.sql"), "ERROR boom\n").unwrap();
    let plan = dir.join("pgpool.ail");
    let body = src.replace("__P__", &port.to_string()).replace("__MIG1__", mig1.to_str().unwrap()).replace("__MIG2__", mig2.to_str().unwrap());
    fs::write(&plan, &body).unwrap();
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "pgpool stderr: {err}");
    assert!(out.contains("pgpool-oktrue") && out.contains("true"), "stdout: {out}");
    // second run: 0001_init is already recorded, fix the bad file -> only 0002_bad applies
    fs::write(mig2.join("0002_bad.sql"), "INSERT INTO ail_mig_items VALUES (20);\n").unwrap();
    let src2 = r#"use "std/postgres" as pg
h = pg::pg_connect({host: "127.0.0.1", port: __P__, user: "u"})
m = seq([fn() => pg::pg_migrate(h, "__MIG2__"), fn() => pg::pg_migrate(h, "__MIG2__"), fn() => pg::pg_close(h)])
v = verify(m[0] == ["0002_bad"] and m[1] == [] and m[2], "migration retry only applies the previously failed file")
print("pgretry-ok", v)
"#.replace("__P__", &port.to_string()).replace("__MIG2__", mig2.to_str().unwrap());
    let plan2 = dir.join("pgretry.ail");
    fs::write(&plan2, src2).unwrap();
    let (code, out, err) = run(&["run", plan2.to_str().unwrap()]);
    let _ = srv.kill(); let _ = srv.wait();
    assert_eq!(code, 0, "pgretry stderr: {err}");
    assert!(out.contains("pgretry-oktrue"), "stdout: {out}");
}

#[test]
fn self_hosted_mysql_module_interoperates() {
    let dir = tmp_dir("mysql");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let (ca, srvpem, srvkey) = (fx("pure_tls_ca.pem"), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"));
    let pp = alloc_ports(5);
    let (p_nat, p_cache, p_switch, p_full_tls, p_full_plain) = (pp[0], pp[1], pp[2], pp[3], pp[4]);
    let spawn_servers = |children: &mut Vec<std::process::Child>| {
        let spawn = |args: Vec<String>, children: &mut Vec<std::process::Child>| {
            let c = Command::new("python3").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
            children.push(c);
        };
        spawn(vec![fx("mysql_fake.py"), p_nat.to_string(), "native".into()], children);
        spawn(vec![fx("mysql_fake.py"), p_cache.to_string(), "caching_sha2".into()], children);
        spawn(vec![fx("mysql_fake.py"), p_switch.to_string(), "switch".into()], children);
        spawn(vec![fx("mysql_fake.py"), p_full_tls.to_string(), "caching_sha2_full".into(), srvpem.clone(), srvkey.clone()], children);
        spawn(vec![fx("mysql_fake.py"), p_full_plain.to_string(), "caching_sha2_full".into()], children);
        for p in [p_nat, p_cache, p_switch, p_full_tls, p_full_plain] {
            let mut ok = false;
            for _ in 0..120 {
                if std::net::TcpStream::connect(("127.0.0.1", p)).is_ok() { ok = true; break; }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            assert!(ok, "mysql fixture on {p} did not start");
        }
    };
    let src = r#"use "std/mysql" as my
h = my::mysql_connect({host: "127.0.0.1", port: __P1__, user: "u", password: "secret", database: "testdb"})
rs = seq([
  fn() => my::mysql_query(h, "SELECT 1 AS one, 'hi' AS two, NULL AS three"),
  fn() => my::mysql_query(h, "SELECT id, name FROM t ORDER BY id"),
  fn() => my::mysql_query(h, "INSERT INTO t VALUES (1,'a'),(2,'b')"),
  fn() => attempt(fn() => my::mysql_query(h, "ERROR boom"), e => e["code"]),
  fn() => my::mysql_exec(h, "SELECT ? AS a, ? AS b", ["x", nil]),
  fn() => my::mysql_exec(h, "SELECT ? AS a, ? AS b", [42, "y"]),
  fn() => my::mysql_exec(h, "SELECT id, name FROM t WHERE id > ?", [0]),
  fn() => my::mysql_exec(h, "INSERT INTO t VALUES (?, ?)", [1, "z"]),
  fn() => attempt(fn() => my::mysql_exec(h, "ERROR x", []), e => e["code"]),
  fn() => my::mysql_close(h)
])
v1 = verify(rs[0]["columns"] == ["one", "two", "three"] and rs[0]["rows"] == [["1", "hi", nil]] and rs[1]["columns"] == ["id", "name"] and rs[1]["rows"] == [["1", "alice"], ["2", nil]] and rs[2]["affected"] == 2 and rs[2]["insert_id"] == 7 and rs[3] == "E_MYSQL" and rs[4]["rows"] == [["x", nil]] and rs[5]["rows"] == [["42", "y"]] and rs[6]["rows"] == [[1, "alice"], [2, nil]] and rs[7]["affected"] == 1 and rs[7]["insert_id"] == 9 and rs[8] == "E_MYSQL" and rs[9], "mysql native auth + text queries + binary prepared statements")
bad = when rs { _ => attempt(fn() => my::mysql_connect({host: "127.0.0.1", port: __P1__, user: "u", password: "wrong"}), e => e["code"]) }
hc = when bad { _ => my::mysql_connect({host: "127.0.0.1", port: __P2__, user: "u", password: "secret"}) }
rc = seq([fn() => my::mysql_query(hc, "SELECT 1 AS one, 'hi' AS two, NULL AS three"), fn() => my::mysql_close(hc)])
hs = when rc { _ => my::mysql_connect({host: "127.0.0.1", port: __P3__, user: "u", password: "secret"}) }
rsw = seq([fn() => my::mysql_query(hs, "SELECT 1 AS one, 'hi' AS two, NULL AS three"), fn() => my::mysql_close(hs)])
ht = when rsw { _ => my::mysql_connect({host: "localhost", port: __P4__, user: "u", password: "secret", tls: true, ca_file: "__CA__"}) }
rt = seq([fn() => my::mysql_query(ht, "SELECT 1 AS one, 'hi' AS two, NULL AS three"), fn() => my::mysql_close(ht)])
nofull = when rt { _ => attempt(fn() => my::mysql_connect({host: "127.0.0.1", port: __P5__, user: "u", password: "secret"}), e => e["code"]) }
v2 = verify(bad == "E_MYSQL" and rc[0]["rows"] == [["1", "hi", nil]] and rsw[0]["rows"] == [["1", "hi", nil]] and rt[0]["rows"] == [["1", "hi", nil]] and nofull == "E_MYSQL", "mysql caching_sha2 / auth switch / caching_sha2 full auth over TLS")
print("mysql-ok", v1, v2)
"#.replace("__P1__", &p_nat.to_string()).replace("__P2__", &p_cache.to_string())
   .replace("__P3__", &p_switch.to_string()).replace("__P4__", &p_full_tls.to_string())
   .replace("__P5__", &p_full_plain.to_string()).replace("__CA__", &ca);
    let plan = dir.join("mysql.ail");
    fs::write(&plan, src).unwrap();
    let mut children: Vec<std::process::Child> = Vec::new();
    spawn_servers(&mut children);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    for c in children.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    assert_eq!(code, 0, "mysql module interp stderr: {err}");
    assert!(out.contains("mysql-oktrue") && out.contains("true"), "stdout: {out}");
    // AOT run against fresh fixtures
    let mut children2: Vec<std::process::Child> = Vec::new();
    spawn_servers(&mut children2);
    let bin = dir.join("mysql_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "mysql module build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    for c in children2.iter_mut() { let _ = c.kill(); let _ = c.wait(); }
    assert_eq!(o.status.code().unwrap_or(-1), 0, "mysql module aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), out, "interp and AOT output differ");
}

#[test]
fn self_hosted_mongo_module_interoperates() {
    let dir = tmp_dir("mongo");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let pp = alloc_ports(2);
    let (p_plain, p_auth) = (pp[0], pp[1]);
    let src = r#"use "std/mongo" as mo
h = mo::mongo_connect({host: "127.0.0.1", port: __P1__})
docs = map(range(5), fn(i) => {_id: i, name: "n" + str(i), score: i * 1.5, big: {"$int64": 5000000000 + i}, when: {"$date": 1700000000000 + i}, blob: bytes_from_text("b" + str(i))})
r = seq([
  fn() => mo::mongo_ping(h),
  fn() => mo::mongo_insert(h, "app", "items", docs),
  fn() => mo::mongo_insert(h, "app", "items", [{_id: 5, name: "n5", score: 0.5, tags: ["a", "b"], meta: {ok: true, oid: {"$oid": "0123456789abcdef01234567"}}}]),
  fn() => mo::mongo_count(h, "app", "items", {}),
  fn() => mo::mongo_find_opts(h, "app", "items", {}, {batch_size: 2, sort: {_id: 1}}),
  fn() => mo::mongo_find_opts(h, "app", "items", {score: {"$gte": 3}}, {sort: {score: -1}, projection: {name: 1, _id: 0}}),
  fn() => mo::mongo_find_one(h, "app", "items", {_id: 5}),
  fn() => mo::mongo_update(h, "app", "items", {_id: 0}, {"$set": {name: "zero"}, "$inc": {score: 10}}),
  fn() => mo::mongo_update_opts(h, "app", "items", {_id: 99}, {"$set": {name: "new"}}, {upsert: true}),
  fn() => mo::mongo_update_opts(h, "app", "items", {_id: {"$gte": 3, "$lte": 4}}, {"$set": {tag: "hi"}}, {multi: true}),
  fn() => mo::mongo_count(h, "app", "items", {tag: "hi"}),
  fn() => mo::mongo_aggregate(h, "app", "items", [{"$match": {_id: {"$lte": 4}}}, {"$group": {"_id": nil, "total": {"$sum": 1}, "avg_score": {"$avg": "$score"}}}, {"$project": {"_id": 0}}]),
  fn() => mo::mongo_aggregate(h, "app", "items", [{"$match": {_id: {"$gte": 3}}}, {"$sort": {_id: -1}}, {"$limit": 2}, {"$project": {name: 1, _id: 0}}]),
  fn() => mo::mongo_aggregate(h, "app", "items", [{"$match": {tag: "hi"}}, {"$count": "n"}]),
  fn() => mo::mongo_delete(h, "app", "items", {_id: {"$in": [3, 4]}}),
  fn() => mo::mongo_count(h, "app", "items", {}),
  fn() => mo::mongo_delete_one(h, "app", "items", {_id: 99}),
  fn() => mo::mongo_find_one(h, "app", "items", {_id: 99}),
  fn() => mo::mongo_find(h, "app", "items", {}),
  fn() => attempt(fn() => mo::mongo_insert(h, "app", "items", [{_id: 1, name: "dup"}]), e => {code: e["code"], msg: e["msg"]}),
  fn() => attempt(fn() => mo::mongo_command(h, "app", "nosuchcmd", 1, {}), e => {code: e["code"], msg: e["msg"]}),
  fn() => mo::mongo_find_one(h, "app", "items", {_id: 1}),
  fn() => mo::mongo_command(h, "app", "ping", 1, {}),
  fn() => mo::mongo_close(h)
])
cr = r[4]
d5 = r[6]
print("m1:", r[0], r[1]["n"], r[2]["n"], r[3])
print("m2:", len(cr), map(cr, fn(d) => d["_id"]), bytes_to_text(cr[0]["blob"]), cr[0]["big"] == 5000000000, cr[0]["when"] == {"$date": 1700000000000}, type(cr[0]["blob"]) == "bytes")
print("m3:", r[5])
print("m4:", d5["name"], d5["score"], d5["tags"], d5["meta"], d5 == nil)
print("m5:", r[7]["n"], r[7]["nModified"], r[8]["n"], len(r[8]["upserted"]), r[9]["n"], r[10])
print("m6:", r[11], r[12], r[13])
print("m7:", r[14]["n"], r[15], r[17], len(r[18]), map(r[18], fn(d) => d["_id"]))
print("m8:", r[19]["code"], contains(r[19]["msg"], "11000"), contains(r[19]["msg"], "duplicate"), r[20]["code"], contains(r[20]["msg"], "CommandNotFound"))
print("m9:", r[21]["name"], r[22]["ok"], r[23])
h2 = mo::mongo_connect({host: "127.0.0.1", port: __P2__, user: "ail", password: "ailpw", auth_source: "admin"})
a = seq([
  fn() => mo::mongo_ping(h2),
  fn() => mo::mongo_insert(h2, "sec", "c", [{v: 1}, {v: 2}]),
  fn() => mo::mongo_count(h2, "sec", "c", {}),
  fn() => mo::mongo_close(h2)
])
bada = attempt(fn() => mo::mongo_connect({host: "127.0.0.1", port: __P2__, user: "ail", password: "bad"}), e => {code: e["code"], msg: e["msg"]})
h3 = mo::mongo_connect({host: "127.0.0.1", port: __P2__})
unauth = seq([
  fn() => attempt(fn() => mo::mongo_find(h3, "sec", "c", {}), e => {code: e["code"], msg: e["msg"]}),
  fn() => mo::mongo_close(h3)
])
print("m10:", a[0], a[1]["n"], a[2], bada["code"], contains(bada["msg"], "AuthenticationFailed"), unauth[0]["code"], contains(unauth[0]["msg"], "Unauthorized"))
"#
        .replace("__P1__", &p_plain.to_string())
        .replace("__P2__", &p_auth.to_string());
    let plan = dir.join("mongo.ail");
    fs::write(&plan, &src).unwrap();
    let spawn_servers = |children: &mut ChildGuard| {
        children.spawn_py(vec![fx("mongo_fake.py"), p_plain.to_string()]);
        children.spawn_py(vec![fx("mongo_fake.py"), p_auth.to_string(), "auth".into()]);
        wait_ports(&[p_plain, p_auth], "mongo");
    };
    let mut c1 = ChildGuard::new();
    spawn_servers(&mut c1);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    drop(c1);
    assert_eq!(code, 0, "mongo interp stderr: {err}");
    for want in [
        "m1:true516",
        "m2:6[0, 1, 2, 3, 4, 5]b0truetruetrue",
        "m3:[{name: n4}, {name: n3}, {name: n2}]",
        "m4:n50.5[a, b]{oid: {$oid: 0123456789abcdef01234567}, ok: true}false",
        "m5:111122",
        "m6:[{avg_score: 5, total: 5}][{name: new}, {name: n5}][{n: 2}]",
        "m7:25nil4[0, 1, 2, 5]",
        "m8:E_MONGOtruetrueE_MONGOtrue",
        "m9:n11true",
        "m10:true22E_MONGOtrueE_MONGOtrue",
    ] {
        assert!(out.contains(want), "missing {want:?} in interp output: {out}");
    }
    let mut ilines: Vec<&str> = out.lines().collect();
    ilines.sort();
    assert_eq!(ilines.len(), 10, "expected 10 output lines: {out}");
    // AOT parity (print order between parallel plan nodes is not deterministic -> compare sorted lines)
    let mut c2 = ChildGuard::new();
    spawn_servers(&mut c2);
    let bin = dir.join("mongo_bin");
    let (bcode, _, berr) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(bcode, 0, "mongo module build stderr: {berr}");
    let o = Command::new(&bin).output().unwrap();
    drop(c2);
    assert_eq!(o.status.code().unwrap_or(-1), 0, "mongo module aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let aout = String::from_utf8_lossy(&o.stdout).to_string();
    let mut alines: Vec<&str> = aout.lines().collect();
    alines.sort();
    assert_eq!(alines, ilines, "interp and AOT output differ");
}

#[test]
fn mysql_pool_and_migrations_work() {
    let dir = tmp_dir("mypool");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fake = manifest.join("tests/fixtures/mysql_fake.py");
    let port: u16 = alloc_ports(1)[0];
    let mut srv = Command::new("python3").args([fake.to_str().unwrap(), &port.to_string(), "native"])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut ok = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() { ok = true; break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ok, "mysql fixture did not start");
    let mig1 = dir.join("mig1");
    fs::create_dir_all(&mig1).unwrap();
    fs::write(mig1.join("0001_init.sql"), "CREATE TABLE ail_mig_items (id int);\nINSERT INTO ail_mig_items VALUES (1);\n").unwrap();
    fs::write(mig1.join("0002_more.sql"), "INSERT INTO ail_mig_items VALUES (2);\n").unwrap();
    let mig2 = dir.join("mig2");
    fs::create_dir_all(&mig2).unwrap();
    fs::write(mig2.join("0001_init.sql"), "INSERT INTO ail_mig_items VALUES (10);\n").unwrap();
    fs::write(mig2.join("0002_bad.sql"), "CREATE TABLE z (id int);\nERROR boom;\n").unwrap();
    let src = r#"use "std/mysql" as my
pool = my::mysql_pool({host: "127.0.0.1", port: __P__, user: "u", password: "secret", pool_size: 2})
rs = seq([
  fn() => my::mysql_pool_with(pool, fn(c) => my::mysql_query(c, "SELECT 1 AS one, 'hi' AS two, NULL AS three")["rows"]),
  fn() => attempt(fn() => my::mysql_pool_with(pool, fn(c) => my::mysql_query(c, "ERROR boom")), e => e["code"]),
  fn() => my::mysql_pool_with(pool, fn(c) => my::mysql_query(c, "SELECT 1 AS one, 'hi' AS two, NULL AS three")["rows"])
])
pair = seq([fn() => task(fn() => my::mysql_pool_with(pool, fn(c) => my::mysql_query(c, "SELECT id, name FROM t ORDER BY id")["rows"])), fn() => task(fn() => my::mysql_pool_with(pool, fn(c) => my::mysql_query(c, "SELECT 1 AS one, 'hi' AS two, NULL AS three")["rows"]))])
both = seq([fn() => await(pair[0]), fn() => await(pair[1])])
closed = when [rs, both] { _ => my::mysql_pool_close(pool) }
h = when closed { _ => my::mysql_connect({host: "127.0.0.1", port: __P__, user: "u", password: "secret"}) }
ms = seq([
  fn() => my::mysql_migrate(h, "__MIG1__"),
  fn() => my::mysql_migrate(h, "__MIG1__"),
  fn() => attempt(fn() => my::mysql_migrate(h, "__MIG2__"), e => e["code"]),
  fn() => my::mysql_close(h)
])
v = verify(rs[0] == [["1", "hi", nil]] and rs[1] == "E_MYSQL" and rs[2] == [["1", "hi", nil]] and both[0] == [["1", "alice"], ["2", nil]] and closed == 2 and ms[0] == ["0001_init", "0002_more"] and ms[1] == [] and ms[2] == "E_MYSQL" and ms[3], "mysql pool + migrations")
print("mypool-ok", v)
"#;
    let plan = dir.join("mypool.ail");
    fs::write(&plan, src.replace("__P__", &port.to_string()).replace("__MIG1__", mig1.to_str().unwrap()).replace("__MIG2__", mig2.to_str().unwrap())).unwrap();
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "mypool stderr: {err}");
    assert!(out.contains("mypool-oktrue"), "stdout: {out}");
    // fix the bad migration -> only the previously failed file applies on the next call
    fs::write(mig2.join("0002_bad.sql"), "INSERT INTO ail_mig_items VALUES (20);\n").unwrap();
    let src2 = r#"use "std/mysql" as my
h = my::mysql_connect({host: "127.0.0.1", port: __P__, user: "u", password: "secret"})
m = seq([fn() => my::mysql_migrate(h, "__MIG2__"), fn() => my::mysql_migrate(h, "__MIG2__"), fn() => my::mysql_close(h)])
v = verify(m[0] == ["0002_bad"] and m[1] == [] and m[2], "mysql migration retry only applies the previously failed file")
print("myretry-ok", v)
"#.replace("__P__", &port.to_string()).replace("__MIG2__", mig2.to_str().unwrap());
    let plan2 = dir.join("myretry.ail");
    fs::write(&plan2, src2).unwrap();
    let (code, out, err) = run(&["run", plan2.to_str().unwrap()]);
    let _ = srv.kill(); let _ = srv.wait();
    assert_eq!(code, 0, "myretry stderr: {err}");
    assert!(out.contains("myretry-oktrue"), "stdout: {out}");
}

#[test]
fn tls12_client_interoperates_with_legacy_servers() {
    let dir = tmp_dir("tls12");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let (rsa_cert, rsa_key) = (fx("tls_cert.pem"), fx("tls_key.pem"));
    let (ca, srvpem, srvkey, clipem, clikey) = (fx("pure_tls_ca.pem"), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"), fx("pure_tls_cli.pem"), fx("pure_tls_cli.key"));
    let pp = alloc_ports(5);
    let (p1, p2, p3, p4, p5) = (pp[0], pp[1], pp[2], pp[3], pp[4]);
    let mut children = ChildGuard::new();
    children.spawn_py(vec![fx("https_server.py"), p1.to_string(), rsa_cert.clone(), rsa_key.clone(), "tls12".into()]);
    children.spawn_py(vec![fx("https_server.py"), p2.to_string(), rsa_cert.clone(), rsa_key.clone(), "tls12-p256".into()]);
    children.spawn_py(vec![fx("https_server.py"), p3.to_string(), rsa_cert.clone(), rsa_key.clone(), "tls12-aes256".into()]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server".into(), p4.to_string(), srvpem.clone(), srvkey.clone(), "tls12".into()]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server_mtls".into(), p5.to_string(), srvpem.clone(), srvkey.clone(), ca.clone(), "tls12".into()]);
    wait_ports(&[p1, p2, p3, p4, p5], "tls12");
    let src = r#"read_all_soft = t => loop_while(bytes_from_ints([]), fn(acc) => true, fn(acc) => when attempt(fn() => net_read(t, 4096, {timeout_ms: 2000}), e => nil) {
  nil => stop(acc),
  b => when len(b) { 0 => stop(acc), _ => bytes_concat(acc, b) }
})
fetch = (port, host, opts) => let h = net_tcp_connect("127.0.0.1", port, {timeout_ms: 5000}) in let t = net_tls_connect(h, host, opts) in seq([
  fn() => net_write(t, "GET /hello HTTP/1.1\r\nHost: " + host + "\r\nConnection: close\r\n\r\n"),
  fn() => read_all_soft(t),
  fn() => net_close(t)
])
r1 = fetch(__P1__, "127.0.0.1", {ca_file: "__CERT__"})
r2 = fetch(__P2__, "127.0.0.1", {ca_file: "__CERT__"})
r3 = fetch(__P3__, "127.0.0.1", {ca_file: "__CERT__"})
r4 = fetch(__P4__, "localhost", {ca_file: "__CA__"})
r5 = fetch(__P5__, "localhost", {ca_file: "__CA__", cert_file: "__CLI__", key_file: "__CLIKEY__"})
v1 = verify(contains(bytes_to_text(r1[1]), "hello tls") and contains(bytes_to_text(r2[1]), "hello tls") and contains(bytes_to_text(r3[1]), "hello tls") and contains(bytes_to_text(r4[1]), "hello "), "TLS 1.2 RSA cert: x25519 / secp256r1 ECDHE, AES-128-GCM-SHA256 and AES-256-GCM-SHA384")
v2 = verify(contains(bytes_to_text(r5[1]), "peer="), "TLS 1.2 ECDSA P-256 cert with mTLS client certificate")
bad = attempt(fn() => fetch(__P4__, "localhost", {ca_file: "__CERT__"}), e => e["code"])
v3 = verify(bad == "E_TLS", "TLS 1.2 rejects an untrusted server certificate")
print("tls12-ok", v1, v2, v3)
"#.replace("__P1__", &p1.to_string()).replace("__P2__", &p2.to_string()).replace("__P3__", &p3.to_string())
   .replace("__P4__", &p4.to_string()).replace("__P5__", &p5.to_string())
   .replace("__CERT__", &rsa_cert).replace("__CA__", &ca).replace("__CLI__", &clipem).replace("__CLIKEY__", &clikey);
    let plan = dir.join("tls12.ail");
    fs::write(&plan, src).unwrap();
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    drop(children);
    assert_eq!(code, 0, "tls12 interp stderr: {err}");
    assert!(out.contains("tls12-oktrue") && out.matches("true").count() >= 3, "stdout: {out}");
}

#[test]
fn ed25519_and_p384_certificates_work_in_tls() {
    let dir = tmp_dir("ed384");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let pp = alloc_ports(10);
    let (p1, p2, p3, p4) = (pp[0], pp[1], pp[2], pp[3]);
    let (p5, p6, p7, p8, p9, p10) = (pp[4], pp[5], pp[6], pp[7], pp[8], pp[9]);
    let mut children = ChildGuard::new();
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server".into(), p1.to_string(), fx("ed25519_srv.pem"), fx("ed25519_srv.key")]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server".into(), p2.to_string(), fx("p384_srv.pem"), fx("p384_srv.key")]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server".into(), p3.to_string(), fx("ed25519_srv.pem"), fx("ed25519_srv.key"), "tls12".into()]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server".into(), p4.to_string(), fx("p384_srv.pem"), fx("p384_srv.key"), "tls12".into()]);
    // mTLS servers: trust the Ed25519 / P-384 CAs so our client can present those client certificates
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server_mtls".into(), p5.to_string(), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"), fx("ed25519_ca.pem")]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server_mtls".into(), p6.to_string(), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"), fx("ed25519_ca.pem"), "tls12".into()]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server_mtls".into(), p7.to_string(), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"), fx("p384_ca.pem")]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server_mtls".into(), p8.to_string(), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"), fx("p384_ca.pem"), "tls12".into()]);
    wait_ports(&[p1, p2, p3, p4, p5, p6, p7, p8], "ed25519/p384");
    let src = r#"read_all_soft = t => loop_while(bytes_from_ints([]), fn(acc) => true, fn(acc) => when attempt(fn() => net_read(t, 4096, {timeout_ms: 2000}), e => nil) {
  nil => stop(acc),
  b => when len(b) { 0 => stop(acc), _ => bytes_concat(acc, b) }
})
fetch = (port, host, opts) => let h = net_tcp_connect("127.0.0.1", port, {timeout_ms: 5000}) in let t = net_tls_connect(h, host, opts) in seq([
  fn() => net_write(t, "GET /hello HTTP/1.1\r\nHost: " + host + "\r\nConnection: close\r\n\r\n"),
  fn() => read_all_soft(t),
  fn() => net_close(t)
])
r1 = fetch(__P1__, "localhost", {ca_file: "__EDCA__"})
r2 = fetch(__P2__, "localhost", {ca_file: "__P384CA__"})
r3 = fetch(__P3__, "localhost", {ca_file: "__EDCA__"})
r4 = fetch(__P4__, "localhost", {ca_file: "__P384CA__"})
bad1 = attempt(fn() => fetch(__P1__, "localhost", {ca_file: "__P384CA__"}), e => e["code"])
bad2 = attempt(fn() => fetch(__P2__, "localhost", {ca_file: "__EDCA__"}), e => e["code"])
v1 = verify(contains(bytes_to_text(r1[1]), "hello ") && contains(bytes_to_text(r2[1]), "hello "), "TLS 1.3 with Ed25519 and ECDSA P-384 server certificates")
v2 = verify(contains(bytes_to_text(r3[1]), "hello ") && contains(bytes_to_text(r4[1]), "hello "), "TLS 1.2 with Ed25519 and ECDSA P-384 server certificates")
r5 = fetch(__P5__, "localhost", {ca_file: "__PURE_CA__", cert_file: "__EDCLI__", key_file: "__EDCLIKEY__"})
r6 = fetch(__P6__, "localhost", {ca_file: "__PURE_CA__", cert_file: "__EDCLI__", key_file: "__EDCLIKEY__"})
r7 = fetch(__P7__, "localhost", {ca_file: "__PURE_CA__", cert_file: "__P384CLI__", key_file: "__P384CLIKEY__"})
r8 = fetch(__P8__, "localhost", {ca_file: "__PURE_CA__", cert_file: "__P384CLI__", key_file: "__P384CLIKEY__"})
v3 = verify(bad1 == "E_TLS" && bad2 == "E_TLS", "Ed25519 and P-384 certificates reject a mismatched CA")
v4 = verify(contains(bytes_to_text(r5[1]), "peer=ail") && contains(bytes_to_text(r5[1]), "ed25519 client") && contains(bytes_to_text(r6[1]), "peer=ail") && contains(bytes_to_text(r6[1]), "ed25519 client") && contains(bytes_to_text(r7[1]), "peer=ail") && contains(bytes_to_text(r7[1]), "p384 client") && contains(bytes_to_text(r8[1]), "peer=ail") && contains(bytes_to_text(r8[1]), "p384 client"), "Ed25519 and P-384 client certificates sign CertificateVerify on TLS 1.3 and 1.2 (mTLS)")
print("ed384-ok", v1, v2, v3, v4)
"#.replace("__P1__", &p1.to_string()).replace("__P2__", &p2.to_string())
   .replace("__P3__", &p3.to_string()).replace("__P4__", &p4.to_string())
   .replace("__P5__", &p5.to_string()).replace("__P6__", &p6.to_string())
   .replace("__P7__", &p7.to_string()).replace("__P8__", &p8.to_string())
   .replace("__EDCA__", &fx("ed25519_ca.pem")).replace("__P384CA__", &fx("p384_ca.pem"))
   .replace("__PURE_CA__", &fx("pure_tls_ca.pem"))
   .replace("__EDCLIKEY__", &fx("ed25519_cli.key")).replace("__EDCLI__", &fx("ed25519_cli.pem"))
   .replace("__P384CLIKEY__", &fx("p384_cli.key")).replace("__P384CLI__", &fx("p384_cli.pem"));
    let plan = dir.join("ed384.ail");
    fs::write(&plan, &src).unwrap();
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "ed384 interp stderr: {err}");
    assert!(out.contains("ed384-oktrue") && out.matches("true").count() >= 4, "interp stdout: {out}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "build failed: {berr}");
    let aout = Command::new(&aot_bin).output().expect("run aot binary");
    let astdout = String::from_utf8_lossy(&aout.stdout).to_string();
    let astderr = String::from_utf8_lossy(&aout.stderr).to_string();
    assert_eq!(aout.status.code(), Some(0), "aot stderr: {astderr}");
    assert_eq!(astdout, out, "interp/AOT output parity");
    // AIL TLS servers signing with Ed25519 / P-384 private keys (TLS 1.3 + TLS 1.2)
    let srv_tpl = r#"l = net_tcp_listen("127.0.0.1", __PORT__)
ready = net_local(l)
listening = print("ready-tls12:", ready["port"])
handled = when ready { rp => loop_while(0, fn(i) => i < 2, fn(i) => when net_accept(l, {timeout_ms: 10000}) {
  nil => stop(i),
  c => when attempt(fn() => net_tls_accept(c, "__CERT__", "__KEY__"), err => {err: true}) {
    {err: _} => i + 1,
    t => when seq([
      fn() => net_read(t, 4096, {timeout_ms: 3000}),
      fn() => net_write(t, "ok:" + str(i), {timeout_ms: 3000}),
      fn() => net_close(t)
    ]) { _ => i + 1 }
  }
}) }
verify(handled == 2, "ed25519/p384 server handled all connections")
print("ed384srv-ok", handled)
"#;
    for (name, port, cert, key) in [("ed", p9, fx("ed25519_srv.pem"), fx("ed25519_srv.key")), ("p384", p10, fx("p384_srv.pem"), fx("p384_srv.key"))] {
        let srcs = srv_tpl.replace("__PORT__", &port.to_string()).replace("__CERT__", &cert).replace("__KEY__", &key);
        fs::write(dir.join(format!("srv_{name}.ail")), srcs).unwrap();
    }
    let mut srvs = ChildGuard::new();
    for name in ["ed", "p384"] {
        srvs.0.push(Command::new(bin()).args(["run", dir.join(format!("srv_{name}.ail")).to_str().unwrap()])
            .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap());
    }
    for c in srvs.0.iter_mut() { wait_ready_line(c, "ready-tls12:"); }
    let pyserv = r#"import ssl, socket, sys
fx = sys.argv[1]; p_ed = int(sys.argv[2]); p_p384 = int(sys.argv[3])
def do(port, ca, version):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.load_verify_locations(ca)
    if version == "1.2":
        ctx.minimum_version = ssl.TLSVersion.TLSv1_2
        ctx.maximum_version = ssl.TLSVersion.TLSv1_2
    s = ctx.wrap_socket(socket.create_connection(("127.0.0.1", port), timeout=5), server_hostname="localhost")
    s.sendall(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
    data = s.recv(100)
    assert data.startswith(b"ok:"), (port, version, data)
    s.close()
do(p_ed, fx + "/ed25519_ca.pem", "1.3")
do(p_ed, fx + "/ed25519_ca.pem", "1.2")
do(p_p384, fx + "/p384_ca.pem", "1.3")
do(p_p384, fx + "/p384_ca.pem", "1.2")
print("ed384-srv-client-ok")
"#;
    let pyservf = dir.join("srv_client.py");
    fs::write(&pyservf, pyserv).unwrap();
    let pyout = Command::new("python3").args([pyservf.to_str().unwrap(), manifest.join("tests/fixtures").to_str().unwrap(), &p9.to_string(), &p10.to_string()]).output().unwrap();
    let mut srv_err = String::new();
    let mut codes = Vec::new();
    for c in srvs.0.drain(..) {
        let o = c.wait_with_output().unwrap();
        codes.push(o.status.code().unwrap_or(-1));
        if o.status.code() != Some(0) { srv_err.push_str(&String::from_utf8_lossy(&o.stderr)); }
    }
    drop(children);
    assert_eq!(pyout.status.code(), Some(0), "python client stderr: {}\nstdout: {}", String::from_utf8_lossy(&pyout.stderr), String::from_utf8_lossy(&pyout.stdout));
    assert!(String::from_utf8_lossy(&pyout.stdout).contains("ed384-srv-client-ok"));
    assert_eq!(codes, vec![0, 0], "TLS server exits: {codes:?} {srv_err}");
}

#[test]
fn tls12_server_serves_openssl_clients() {
    let dir = tmp_dir("tls12srv");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let pp = alloc_ports(3);
    let (pa, pb, pc) = (pp[0], pp[1], pp[2]);
    let tpl = r#"l = net_tcp_listen("127.0.0.1", __PORT__)
ready = net_local(l)
listening = print("ready-tls12:", ready["port"])
handled = when ready { rp => loop_while(0, fn(i) => i < __N__, fn(i) => when net_accept(l, {timeout_ms: 10000}) {
  nil => stop(i),
  c => when attempt(fn() => net_tls_accept(c, "__CERT__", "__KEY__"__OPT__), err => {err: true}) {
    {err: _} => i + 1,
    t => when seq([
      fn() => net_read(t, 4096, {timeout_ms: 3000}),
      fn() => net_write(t, "ok:" + str(i), {timeout_ms: 3000}),
      fn() => net_close(t)
    ]) { _ => i + 1 }
  }
}) }
verify(handled == __N__, "tls12 server handled all connections")
print("tls12srv-ok", handled)
"#;
    let mk = |port: u16, cert: &str, key: &str, opt: &str, n: usize| tpl
        .replace("__PORT__", &port.to_string())
        .replace("__CERT__", cert)
        .replace("__KEY__", key)
        .replace("__OPT__", opt)
        .replace("__N__", &n.to_string());
    let src_a = mk(pa, &fx("tls_cert.pem"), &fx("tls_key.pem"), "", 2);
    let src_b = mk(pb, &fx("pure_tls_srv.pem"), &fx("pure_tls_srv.key"), "", 2);
    let src_c = mk(pc, &fx("pure_tls_srv.pem"), &fx("pure_tls_srv.key"), &format!(", {{client_ca: \"{}\"}}", fx("pure_tls_ca.pem")), 2);
    for (name, src) in [("a", &src_a), ("b", &src_b), ("c", &src_c)] {
        fs::write(dir.join(format!("srv_{name}.ail")), src).unwrap();
    }
    let py = r#"import ssl, socket, sys
fx = sys.argv[1]
pa, pb, pc = int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
def do(port, ca, cipher, cert=None, expect_ok=True):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.load_verify_locations(ca)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.maximum_version = ssl.TLSVersion.TLSv1_2
    ctx.set_ciphers(cipher)
    if cert: ctx.load_cert_chain(cert[0], cert[1])
    if not expect_ok:
        try:
            s = ctx.wrap_socket(socket.create_connection(("127.0.0.1", port), timeout=5), server_hostname="localhost")
            s.sendall(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            data = s.recv(100)
            if data: raise SystemExit("expected failure but got reply")
        except (ssl.SSLError, OSError, ConnectionError):
            return
        return
    s = ctx.wrap_socket(socket.create_connection(("127.0.0.1", port), timeout=5), server_hostname="localhost")
    s.sendall(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
    data = s.recv(100)
    assert data.startswith(b"ok:"), data
    assert s.version() == "TLSv1.2", s.version()
    s.close()
do(pa, fx + "/tls_cert.pem", "ECDHE-RSA-AES128-GCM-SHA256")
do(pa, fx + "/tls_cert.pem", "ECDHE-RSA-AES256-GCM-SHA384")
do(pb, fx + "/pure_tls_ca.pem", "ECDHE-ECDSA-AES128-GCM-SHA256")
do(pb, fx + "/pure_tls_ca.pem", "ECDHE-ECDSA-AES256-GCM-SHA384")
do(pc, fx + "/pure_tls_ca.pem", "ECDHE-ECDSA-AES128-GCM-SHA256", (fx + "/pure_tls_cli.pem", fx + "/pure_tls_cli.key"))
do(pc, fx + "/pure_tls_ca.pem", "ECDHE-ECDSA-AES128-GCM-SHA256", expect_ok=False)
print("py-client-ok")
"#;
    let pyf = dir.join("client.py");
    fs::write(&pyf, py).unwrap();
    let run_client = || {
        let out = Command::new("python3").args([pyf.to_str().unwrap(), manifest.join("tests/fixtures").to_str().unwrap(), &pa.to_string(), &pb.to_string(), &pc.to_string()]).output().unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    // interp servers
    let mut srvs = ChildGuard::new();
    for n in ["a", "b", "c"] {
        let c = Command::new(bin()).args(["run", dir.join(format!("srv_{n}.ail")).to_str().unwrap()])
            .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        srvs.0.push(c);
    }
    for c in srvs.0.iter_mut() { wait_ready_line(c, "ready-tls12:"); }
    let (ccode, cout, cerr) = run_client();
    let mut srv_err = String::new();
    let mut srv_codes = Vec::new();
    for c in srvs.0.drain(..) {
        let out = c.wait_with_output().unwrap();
        srv_codes.push(out.status.code().unwrap_or(-1));
        if out.status.code() != Some(0) { srv_err.push_str(&String::from_utf8_lossy(&out.stderr)); }
    }
    assert_eq!(ccode, 0, "python client stderr: {cerr}\nstdout: {cout}\nserver err: {srv_err}");
    assert!(cout.contains("py-client-ok"), "client stdout: {cout}");
    assert_eq!(srv_codes, vec![0, 0, 0], "server exits: {srv_codes:?} {srv_err}");
}

#[test]
fn concurrency_recv_timeout_and_async_module_work() {
    let dir = tmp_dir("asyncmod");
    let src = r#"use "std/async" as a
ch0 = channel(1)
t0 = seq([
  fn() => recv(ch0, {timeout_ms: 25}),
  fn() => a::timeout(60, fn() => 7),
  fn() => a::timeout(60, fn() => fail("boom", "user")),
  fn() => now_ms()
])
chA = channel(1)
chB = channel(1)
sel = seq([
  fn() => task(fn() => when sleep_ms(30) { _ => send(chB, "B") }),
  fn() => a::select([chA, chB], 1000),
  fn() => a::select([chA], 30),
  fn() => when close(chA) { _ => close(chB) },
  fn() => a::select([chA, chB], 100)
])
h = a::after(10, fn() => 99)
av = await(h)
# timeout expiry must return early (not wait the full 300 ms) and cancel the timed-out task
tm = seq([
  fn() => now_ms(),
  fn() => a::timeout(50, fn() => when sleep_ms(2000) { _ => 1 }),
  fn() => now_ms()
])
el = tm[2] - tm[0]
v = verify(t0[0] == {timeout: true} and t0[1] == {ok: true, value: 7} and t0[2]["ok"] == false and t0[2]["error"]["code"] == "E_USER" and sel[1] == {index: 1, value: "B"} and sel[2] == {timeout: true} and sel[4] == nil and av == 99 and tm[1] == {ok: false, timeout: true} and el >= 40 and el < 1500, "async helpers: recv timeout / timeout / select / after")
print("async-ok", v)
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "async module interp stderr: {ierr}");
    assert!(iout.contains("async-ok"), "stdout: {iout}");
    let bin = dir.join("async_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "async module build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "async module aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(iout.trim(), String::from_utf8_lossy(&o.stdout).trim(), "AOT async output must match interp");
}


#[test]
fn task_cancellation_stops_tasks() {
    let dir = tmp_dir("cancel");
    let src = r#"t1 = task(fn() => loop_while(0, fn(i) => i >= 0, fn(i) => i + 1))
r1 = seq([
  fn() => sleep_ms(40),
  fn() => cancel(t1),
  fn() => attempt(fn() => await(t1), e => e["code"])
])
t2 = task(fn() => attempt(fn() => sleep_ms(500), e => {code: e["code"], c: cancelled()}))
r2 = seq([
  fn() => sleep_ms(30),
  fn() => cancel(t2),
  fn() => await(t2)
])
ch = channel(1)
t3 = task(fn() => recv(ch))
r3 = seq([
  fn() => sleep_ms(30),
  fn() => cancel(t3),
  fn() => now(),
  fn() => attempt(fn() => await(t3), e => e["code"]),
  fn() => now()
])
chb = channel(1)
sent = send(chb, 1)
t4 = when sent { _ => task(fn() => send(chb, 2)) }
r4 = seq([
  fn() => sleep_ms(30),
  fn() => cancel(t4),
  fn() => attempt(fn() => await(t4), e => e["code"])
])
inner = task(fn() => loop_while([0, 0], fn(s) => s[1] >= 0, fn(s) => [s[0] + s[1], s[1] + 1]))
outer = task(fn() => await(inner))
r5 = seq([
  fn() => sleep_ms(40),
  fn() => cancel(outer),
  fn() => attempt(fn() => await(outer), e => e["code"]),
  fn() => attempt(fn() => await(inner), e => e["code"])
])
unk = attempt(fn() => cancel(9999), e => e["code"])
verify(r1[1] and r1[2] == "E_CANCELLED", "cancel stops a CPU loop_while task")
verify(r2[1] and r2[2] == {code: "E_CANCELLED", c: true}, "cancelled() is true inside a cancelled task")
verify(r3[1] and r3[3] == "E_CANCELLED" and int((r3[4] - r3[2]) * 1000.0) < 300, "cancel unblocks recv promptly")
verify(r4[1] and r4[2] == "E_CANCELLED", "cancel unblocks a full-channel send")
verify(r5[1] and r5[2] == "E_CANCELLED" and r5[3] == "E_CANCELLED", "cancellation propagates through await")
verify(cancelled() == false and unk == "E_CHANNEL", "cancelled() is false outside tasks; unknown handles error")
print("cancel-ok", r1[2], r2[2]["c"], r3[3], r4[2], r5[2], r5[3], cancelled(), unk)
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "cancel interp stderr: {ierr}");
    assert!(iout.contains("cancel-okE_CANCELLEDtrueE_CANCELLEDE_CANCELLEDE_CANCELLEDE_CANCELLEDfalseE_CHANNEL"), "stdout: {iout}");
    let bin = dir.join("cancel_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "cancel build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "cancel aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(iout.trim(), String::from_utf8_lossy(&o.stdout).trim(), "AOT cancellation output must match interp");
}

#[test]
fn event_loop_nonblocking_sockets_and_poller() {
    let dir = tmp_dir("evloop");
    let pp = alloc_ports(3);
    let (p_srv, p_cli, p_idle) = (pp[0], pp[1], pp[2]);
    // ---- Part A: single-threaded epoll echo server serving concurrent clients ----
    let srv_src = r#"l = net_tcp_listen("127.0.0.1", __PORT__, {nonblocking: true})
p = poll_new()
reg = poll_add(p, l, ["in"])
ready = print("ready-ev:", net_local(l)["port"])
st = loop_while({conns: dict_new(), n: 0, idle: 0}, fn(s) => s["idle"] < 15, fn(s) => when poll_wait(p, 100) {
  evs => when len(evs) {
    0 => {conns: s["conns"], n: s["n"], idle: s["idle"] + 1},
    _ => when fold_while(evs, {conns: s["conns"], n: s["n"]}, fn(acc, ev) => when ev["handle"] {
      h => when h == l {
        true => when loop_while(acc, fn(a) => true, fn(a) => when net_accept(l) {
          nil => stop(a),
          c => when (net_set_nonblocking(c, true) and poll_add(p, c, ["in"])) { _ => continue({conns: a["conns"], n: a["n"]}) }
        }) { a => a },
        _ => when net_read(h, 4096) {
          nil => acc,
          b => when len(b) {
            0 => when poll_del(p, h) { _ => when (dict_set(acc["conns"], str(h), false) and net_close(h)) { _ => {conns: acc["conns"], n: acc["n"] + 1} } },
            n => when net_write(h, b) { _ => acc }
          }
        }
      }
    }) { acc => {conns: acc["conns"], n: acc["n"], idle: 0} }
  }
})
verify(st["n"] == __CLIENTS__, "epoll echo server served every client")
print("evsrv-ok", st["n"])
"#.replace("__PORT__", &p_srv.to_string()).replace("__CLIENTS__", "30");
    fs::write(dir.join("evsrv.ail"), &srv_src).unwrap();
    let mut srv = Command::new(bin())
        .args(["run", dir.join("evsrv.ail").to_str().unwrap()])
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    wait_ready_line(&mut srv, "ready-ev:");
    let pyclients = r#"import socket, threading, sys
port = int(sys.argv[1]); n = 30
ok = [0]; lock = threading.Lock()
def client(i):
    s = socket.create_connection(("127.0.0.1", port), timeout=5)
    msg = ("hello-%d" % i).encode()
    s.sendall(msg)
    got = b""
    while len(got) < len(msg):
        chunk = s.recv(100)
        if not chunk: break
        got += chunk
    s.close()
    if got == msg:
        with lock: ok[0] += 1
ts = [threading.Thread(target=client, args=(i,)) for i in range(n)]
for t in ts: t.start()
for t in ts: t.join()
assert ok[0] == n, ok
print("clients-ok")
"#;
    let pyf = dir.join("clients.py");
    fs::write(&pyf, pyclients).unwrap();
    let pyo = Command::new("python3").args([pyf.to_str().unwrap(), &p_srv.to_string()]).output().unwrap();
    assert_eq!(pyo.status.code(), Some(0), "clients stderr: {}", String::from_utf8_lossy(&pyo.stderr));
    let so = srv.wait_with_output().unwrap();
    assert_eq!(so.status.code(), Some(0), "echo server stderr: {}\nstdout: {}", String::from_utf8_lossy(&so.stderr), String::from_utf8_lossy(&so.stdout));
    // stdout was drained by wait_ready_line; the server's own `verify(st["n"] == 30)` gates exit code 0.
    // ---- Part B: non-blocking connect + poll out/in client (interp + AOT parity) ----
    let pysrv = r#"import socket, sys
port = int(sys.argv[1])
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port)); s.listen(4)
s.settimeout(180)
try:
    # 3 accepts: 1 for the wait_ports TCP probe, 1 for the interpreter run, 1 for the AOT run
    for _ in range(3):
        c, _ = s.accept()
        d = c.recv(100)
        c.sendall(b"pong:" + d)
        c.close()
finally:
    s.close()
"#;
    let pysf = dir.join("oneshot.py");
    fs::write(&pysf, pysrv).unwrap();
    let mut pys_guard = ChildGuard::new();
    pys_guard.spawn_py(vec![pysf.to_str().unwrap().to_string(), p_cli.to_string()]);
    wait_ports(&[p_cli], "nbclient");
    let cli_src = r#"out = seq([
  fn() => net_tcp_connect("127.0.0.1", __PORT__, {nonblocking: true}),
  fn() => poll_new(),
  fn() => 0,
  fn() => 0
])
h = out[0]
p = out[1]
r = seq([
  fn() => poll_add(p, h, ["out"]),
  fn() => poll_wait(p, 2000),
  fn() => net_connected(h),
  fn() => poll_mod(p, h, ["in"]),
  fn() => net_write(h, "ping"),
  fn() => poll_wait(p, 2000),
  fn() => net_read(h, 100),
  fn() => net_read(h, 100),
  fn() => poll_close(p),
  fn() => net_close(h)
])
d2 = when r[7] { nil => r[6], b => bytes_concat(when r[6] { nil => bytes_from_ints([]), x => x }, b) }
txt = bytes_to_text(when d2 { nil => bytes_from_ints([]), x => x })
z = let q = poll_new() in seq([fn() => poll_wait(q, 0), fn() => poll_close(q)])
empty = z[0]
pc = z[1]
v = verify(len(r[1]) == 1 and r[2] == true and len(r[5]) >= 1 and txt == "pong:ping" and r[8] == true and empty == [] and pc == true, "non-blocking connect + poll out/in + empty poll timeout")
print("evclient-ok", v, txt)
"#.replace("__PORT__", &p_cli.to_string());
    let plan = write_plan(&dir, &cli_src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "nb client interp stderr: {ierr}");
    assert!(iout.contains("evclient-oktruepong:ping"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &cli_src, &[]);
    assert_eq!(bcode, 0, "build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    drop(pys_guard);
    assert_eq!(aout.status.code(), Some(0), "aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "interp/AOT parity");
    let _ = p_idle;
}

#[test]
fn signal_and_file_watch_builtins_work() {
    let dir = tmp_dir("syswatch");
    let wdir1 = dir.join("watched1");
    let wdir2 = dir.join("watched2");
    fs::create_dir_all(&wdir1).unwrap();
    fs::create_dir_all(&wdir2).unwrap();
    let w = wdir1.to_str().unwrap().to_string();
    let w2 = wdir2.to_str().unwrap().to_string();
    let plan_src = r#"me = pid()
sig_h = signal_subscribe(["usr1", "int"])
sender = when sig_h { _ => task(fn() => seq([fn() => sleep_ms(50), fn() => signal_send("usr1")])) }
got = when sender { _ => seq([
  fn() => signal_next(sig_h, 2000),
  fn() => signal_send("int"),
  fn() => signal_next(sig_h, 2000),
  fn() => signal_next(sig_h, 40)
]) }
wd = when got { _ => seq([fn() => watch_dir("__DIR__", {recursive: true}), fn() => dict_new(), fn() => 0]) }
wh = wd[0]
hits = wd[1]
writer = when wh { hh => task(fn() => seq([
  fn() => sleep_ms(60),
  fn() => write_file("__DIR__/a.txt", "one"),
  fn() => write_file("__DIR__/a.txt", "one two"),
  fn() => mkdir("__DIR__/sub"),
  fn() => sleep_ms(60),
  fn() => write_file("__DIR__/sub/b.txt", "bee"),
  fn() => sleep_ms(150)
])) }
loopv = when writer { _ => loop_while({n: 0}, fn(st) => st["n"] < 30, fn(st) => when watch_next(wh, 250) {
  nil => stop(st),
  ev => when fold_while(ev["events"], st["n"], fn(acc, e) => when dict_set(hits, ev["path"] + ":" + e, true) { _ => acc + 1 }) {
    n2 => {n: n2}
  }
}) }
closed = when loopv { _ => watch_close(wh) }
sh_out = sh("sleep 30 >/dev/null 2>&1 & echo $!")
child = int(trim(sh_out["out"]))
sent = signal_send("term", child)
dead = loop_while(pid_alive(child), fn(ok) => ok, fn(_) => when sleep_ms(20) { _ => pid_alive(child) })
d = "__DIR__"
ok = verify(
  me > 0 and pid_alive(me) == true and
  got[0] == "SIGUSR1" and got[2] == "SIGINT" and got[3] == nil and
  dict_has(hits, d + "/a.txt:create") and dict_has(hits, d + "/a.txt:close_write") and
  dict_has(hits, d + "/sub:create") and dict_has(hits, d + "/sub/b.txt:close_write") and
  closed == true and sent == true and dead == false,
  "signal subscribe/next/send + recursive inotify watch")
print("syswatch-ok", ok, sent, dead)
"#.replace("__DIR__", &w);
    let plan = write_plan(&dir, &plan_src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "syswatch interp stderr: {ierr}");
    assert!(iout.contains("syswatch-oktruetruefalse"), "stdout: {iout}");
    let aot_src = plan_src.replace(&w, &w2);
    let (bcode, aot_bin, berr) = build_aot(&dir, &aot_src, &[]);
    assert_eq!(bcode, 0, "syswatch build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "syswatch aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "interp/AOT parity");
}

struct LspProc {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    out: std::io::BufReader<std::process::ChildStdout>,
}

impl LspProc {
    fn start() -> LspProc {
        use std::process::Stdio;
        let mut child = Command::new(bin()).arg("lsp").stdin(Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(Stdio::null()).spawn().expect("spawn ail lsp");
        let stdin = child.stdin.take().unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        LspProc { child, stdin, out }
    }
    fn send(&mut self, body: &str) {
        use std::io::Write;
        write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        self.stdin.flush().unwrap();
    }
    fn recv(&mut self) -> String {
        use std::io::{BufRead, Read};
        let mut len = 0usize;
        loop {
            let mut line = String::new();
            assert!(self.out.read_line(&mut line).unwrap() > 0, "lsp closed stdout unexpectedly");
            let t = line.trim_end_matches(['\r', '\n']);
            if t.is_empty() { break; }
            if let Some(rest) = t.strip_prefix("Content-Length:") { len = rest.trim().parse().unwrap(); }
        }
        let mut buf = vec![0u8; len];
        self.out.read_exact(&mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }
}

impl Drop for LspProc {
    fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); }
}

#[test]
fn lsp_server_and_doc_generation_work() {
    let dir = tmp_dir("lspdoc");
    let plan_path = dir.join("demo.ail");
    let uri = format!("file://{}", plan_path.display());
    let mut p = LspProc::start();
    p.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#);
    let init = p.recv();
    assert!(init.contains("\"completionProvider\"") && init.contains("\"hoverProvider\""), "init: {init}");
    assert!(init.contains("\"name\":\"ail\""), "init: {init}");
    p.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);

    let good = "use \"std/json\" as json\n\ndouble = fn(x) => x * 2\n\nok = double(21)\n";
    fs::write(&plan_path, good).unwrap();
    let open = format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"ail","version":1,"text":{}}}}}}}"#, json_str(good));
    p.send(&open);
    let d0 = p.recv();
    assert!(d0.contains("\"method\":\"textDocument/publishDiagnostics\"") && d0.contains("\"diagnostics\":[]"), "clean doc diags: {d0}");

    // type error → E_STATIC diagnostic on the offending line
    let bad = "bad: number = upper(\"a\")\n";
    fs::write(&plan_path, bad).unwrap();
    p.send(&format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{uri}","version":2}},"contentChanges":[{{"text":{}}}]}}}}"#, json_str(bad)));
    let d1 = p.recv();
    assert!(d1.contains("E_STATIC") && d1.contains("\"line\":0"), "static diag: {d1}");

    // syntax error → E_PARSE
    let broken = "x = (\n";
    p.send(&format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{uri}","version":3}},"contentChanges":[{{"text":{}}}]}}}}"#, json_str(broken)));
    let d2 = p.recv();
    assert!(d2.contains("E_PARSE"), "parse diag: {d2}");

    // module-aware completion: `json::json_d` → std/json exports
    let comp_doc = "use \"std/json\" as json\n\ny = json::json_d\n";
    p.send(&format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{uri}","version":4}},"contentChanges":[{{"text":{}}}]}}}}"#, json_str(comp_doc)));
    let _ = p.recv();
    p.send(&format!(r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/completion","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":2,"character":14}}}}}}"#));
    let comp = p.recv();
    assert!(comp.contains("\"label\":\"json_decode\"") && comp.contains("std/json"), "module completion: {comp}");

    // builtin completion + hover + node hover + documentSymbol
    let hover_doc = "double = fn(x) => x * 2\n\ny = len([1, 2]) + double(1)\n";
    p.send(&format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{uri}","version":5}},"contentChanges":[{{"text":{}}}]}}}}"#, json_str(hover_doc)));
    let _ = p.recv();
    p.send(&format!(r#"{{"jsonrpc":"2.0","id":3,"method":"textDocument/completion","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":2,"character":6}}}}}}"#));
    let comp2 = p.recv();
    assert!(comp2.contains("\"label\":\"len\"") && comp2.contains("builtin"), "builtin completion: {comp2}");
    p.send(&format!(r#"{{"jsonrpc":"2.0","id":4,"method":"textDocument/hover","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":2,"character":5}}}}}}"#));
    let h1 = p.recv();
    assert!(h1.contains("builtin `len`") && h1.contains("1 arg"), "builtin hover: {h1}");
    p.send(&format!(r#"{{"jsonrpc":"2.0","id":5,"method":"textDocument/hover","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":2,"character":24}}}}}}"#));
    let h2 = p.recv();
    assert!(h2.contains("node `double`") && h2.contains("line 1"), "node hover: {h2}");
    p.send(&format!(r#"{{"jsonrpc":"2.0","id":6,"method":"textDocument/documentSymbol","params":{{"textDocument":{{"uri":"{uri}"}}}}}}"#));
    let syms = p.recv();
    assert!(syms.contains("\"name\":\"double\"") && syms.contains("\"name\":\"y\"") && syms.contains("\"kind\":12"), "symbols: {syms}");

    p.send(r#"{"jsonrpc":"2.0","id":7,"method":"shutdown","params":null}"#);
    let sd = p.recv();
    assert!(sd.contains("\"result\":null"), "shutdown: {sd}");
    p.send(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
    let status = p.child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "lsp exit status");

    // `ail doc` markdown reference
    let doc_plan = "type Point = record{x: number, y: number}\np: Point = {x: 1, y: 2}\ndouble = fn(x) => x * 2\nsum2: number = double(p[\"x\"]) + double(p[\"y\"])\n";
    let dp = write_plan(&dir, doc_plan);
    let (code, out, err) = run(&["doc", dp.to_str().unwrap()]);
    assert_eq!(code, 0, "doc stderr: {err}");
    for needle in ["## Types", "type Point = record{x: number, y: number}", "### `sum2`: number", "- deps: `double`, `p`", "```ail"] {
        assert!(out.contains(needle), "doc missing {needle:?} in:\n{out}");
    }
    let out_md = dir.join("demo.md");
    let (code2, _, err2) = run(&["doc", dp.to_str().unwrap(), "-o", out_md.to_str().unwrap()]);
    assert_eq!(code2, 0, "doc -o stderr: {err2}");
    let written = fs::read_to_string(&out_md).unwrap();
    assert!(written.contains("### `double`") && written.contains("### `p`: Point"));
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn run_with_stdin(args: &[&str], input: &str) -> (i32, String, String) {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(bin()).args(args).stdin(Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().expect("spawn ail");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
}

#[test]
fn plan_graph_debugger_steps_breaks_and_inspects() {
    let dir = tmp_dir("debugger");
    let plan_src = "a = 2\nb = a * 3\nc = b + 1\nd = a + 10\nprint(\"out\", c, d)\n";
    let plan = write_plan(&dir, plan_src);
    let pf = plan.to_str().unwrap();

    // --debug: stops after every layer; p prints values, s steps, b adds a break, c continues
    let (code, out, err) = run_with_stdin(&["run", pf, "--debug"], "p a\ns\np b\nb c\nc\nc\n");
    assert_eq!(code, 0, "debug run failed: {err}");
    assert!(out.contains("a = 2") && out.contains("b = 6") && out.contains("out712"), "stdout: {out}");
    assert!(err.contains("[debug] layer 1: a = 2"), "stderr: {err}");
    assert!(err.contains("[debug] layer 2: b = 6") && err.contains("[debug] layer 2: d = 12"), "stderr: {err}");
    assert!(err.contains("[debug] layer 3: * c = 7"), "breakpoint marker missing: {err}");
    assert!(err.contains("(ail) "), "prompt missing: {err}");

    // --break only: stops at breakpoints, not at every layer
    let (code2, out2, err2) = run_with_stdin(&["run", pf, "--break", "d"], "c\n");
    assert_eq!(code2, 0, "break run failed: {err2}");
    assert!(out2.contains("out712"), "stdout: {out2}");
    assert!(!err2.contains("[debug] layer 1:"), "should not stop at layer 1: {err2}");
    assert!(err2.contains("[debug] layer 2: * d = 12"), "stderr: {err2}");

    // --step with closed stdin: auto-continues instead of hanging
    let (code3, out3, err3) = run_with_stdin(&["run", pf, "--step"], "");
    assert_eq!(code3, 0, "step EOF failed: {err3}");
    assert!(out3.contains("out712"), "stdout: {out3}");
    assert!(err3.contains("stdin closed — continuing"), "stderr: {err3}");

    // runtime error pauses the debugger (break-on-error); p inspects completed nodes, c resumes to the error
    let err_plan = write_plan(&dir, "a = 2\nbad = int(\"abc\")\n");
    let (code4, out4, err4) = run_with_stdin(&["run", err_plan.to_str().unwrap(), "--debug"], "p a\np c\nc\n");
    assert_eq!(code4, 13, "E_TYPE exit code: {err4}");
    assert!(out4.contains("a = 2"), "stdout: {out4}");
    assert!(err4.contains("[debug] error in `bad`") && err4.contains("unknown node `c`"), "stderr: {err4}");
    assert!(err4.contains("\"code\":\"E_TYPE\""), "stderr: {err4}");

    // q quits the debugger with E_DEBUG (exit code 5)
    let (code5, _out5, err5) = run_with_stdin(&["run", pf, "--debug"], "q\n");
    assert_eq!(code5, 5, "quit exit code: {err5}");
    assert!(err5.contains("E_DEBUG") || err5.contains("debugger quit"), "stderr: {err5}");
}

#[test]
fn string_accumulator_loop_fast_path_matches_generic() {
    let dir = tmp_dir("strloop");
    let src = r#"suffix = "yz"
a = loop_while("", fn(s) => len(s) < 7, fn(s) => s + "ab")
b = loop_while("", fn(s) => len(s) <= 7, fn(s) => s + "ab")
c = loop_while("hello", fn(s) => len(s) < 3, fn(s) => s + "!")
d = loop_while("", fn(s) => len(s) < 6, fn(s) => s + suffix)
e = loop_while("", fn(s) => len(s) < 7, fn(s) => "z" + s)
f = loop_while("", fn(s) => len(s) < 9, fn(s) => s + str(1 + 2))
lim = 5
h = loop_while("", fn(s) => len(s) < lim, fn(s) => s + str(len(s)))
big = loop_while("", fn(s) => len(s) < 50000, fn(s) => s + "ab")
ok = verify(
  a == "abababab" and b == "abababab" and c == "hello" and d == "yzyzyz" and
  e == "zzzzzzz" and f == "333333333" and h == "01234" and len(big) == 50000 and
  startswith(big, "ab"),
  "string accumulator loop fast path")
t = task(fn() => seq([fn() => loop_while("", fn(s) => len(s) < 2000000000, fn(s) => s + "xy")]))
cl = seq([
  fn() => sleep_ms(30),
  fn() => cancel(t),
  fn() => attempt(fn() => await(t), e => e["code"])
])
cok = verify(cl[2] == "E_CANCELLED", "string loop honours cancellation")
print("strloop-ok", ok, cok, len(big))
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "strloop interp stderr: {ierr}");
    assert!(iout.contains("strloop-oktruetrue50000"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "strloop build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "strloop aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "interp/AOT parity");
}

#[test]
fn float_loop_fast_path_matches_generic() {
    let dir = tmp_dir("floatloop");
    let src = r#"a = loop_while(0.0, fn(x) => x < 1.0, fn(x) => x + 0.1)
b = loop_while([1.5, 0.0], fn(p) => p[1] < 100, fn(p) => [p[0] + p[1] / 7, p[1] + 1])
c = loop_while(0.0, fn(x) => x < 10 && !(x > 8), fn(x) => x + 0.5)
d = loop_while(10.5, fn(x) => x > 0, fn(x) => x - (x % 1) - 0.5)
lim = 3.25
step = 2
e = loop_while(0.25, fn(x) => x < lim, fn(x) => x + 0.5 * step / 2)
z0 = loop_while([9.0, 1.0], fn(p) => p[0] < p[1], fn(p) => [p[0] + 1.0, p[1]])
ok1 = verify(a > 1.09 and a < 1.11 and c == 8.5 and d == -0.5 and e == 3.25 and z0 == [9.0, 1.0], "float scalar loops")
ok2 = verify(b[1] == 100 and b[0] > 708.64 and b[0] < 708.65, "float tuple loop " + str(b[0]))
div0 = attempt(fn() => loop_while(1.0, fn(x) => x < 2, fn(x) => x / 0), er => er["code"])
rem0 = attempt(fn() => loop_while(1.0, fn(x) => x < 2, fn(x) => x % 0), er => er["code"])
ok3 = verify(div0 == "E_TYPE" and rem0 == "E_TYPE", "float div/rem zero")
mix = loop_while([0.5, 0], fn(p) => p[1] < 4, fn(p) => [p[0] + 0.25, p[1] + 1])
ok4 = verify(mix == [1.5, 4], "mixed int/float state falls back " + str(mix))
big = 9007199254740993
fb = loop_while(0.25, fn(x) => x < 2, fn(x) => x + 0.25 + (big - (big - 1)))
ok5 = verify(fb == 2.75, "big outer int precision fallback " + str(fb))
t = task(fn() => seq([fn() => loop_while(0.0, fn(x) => true, fn(x) => x + 0.5)]))
cl = seq([
  fn() => sleep_ms(30),
  fn() => cancel(t),
  fn() => attempt(fn() => await(t), er => er["code"])
])
ok6 = verify(cl[2] == "E_CANCELLED", "float loop honours cancellation")
tt1 = loop_while(0.0, fn(x) => !x, fn(x) => x + 1)
tt2 = loop_while(1.0, fn(x) => !x, fn(x) => x)
t2 = task(fn() => seq([fn() => loop_while(0.0, fn(x) => x, fn(x) => x)]))
cl2 = seq([
  fn() => sleep_ms(30),
  fn() => cancel(t2),
  fn() => attempt(fn() => await(t2), er => er["code"])
])
ok7 = verify(tt1 == 0.0 and tt2 == 1.0 and cl2[2] == "E_CANCELLED", "numeric truthiness (0 is truthy) " + str(tt1) + str(tt2))
m1 = loop_while([0.5, 0], fn(p) => p[1] < 10, fn(p) => [p[0] + 0.5, p[1] + 1])
m2 = loop_while([0.5, 9007199254740992], fn(p) => p[1] != 9007199254740996, fn(p) => [p[0] + 0.25, p[1] + 1])
lim2 = 3.25
k2 = 1
m3 = loop_while([0.25, 0], fn(p) => p[0] < lim2 and p[1] < 10 * k2, fn(p) => [p[0] + 0.5, p[1] + k2])
ok8 = verify(m1 == [5.5, 10] and m2 == [1.5, 9007199254740996] and m3 == [3.25, 6], "mixed int/float state " + str(m1) + str(m2) + str(m3))
b1 = loop_while([0.0, 0, true], fn(p) => p[2], fn(p) => [p[0] + 1.5, p[1] + 1, p[1] < 2])
ok9 = verify(b1 == [4.5, 3, false], "bool/int/float state " + str(b1))
print("floatloop-ok", ok1, ok2, ok3, ok4, ok5, ok6, ok7, ok8, ok9, b[0], m2[1])
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "floatloop interp stderr: {ierr}");
    assert!(iout.contains("floatloop-oktruetruetruetruetruetruetruetruetrue"), "stdout: {iout}");
    assert!(iout.contains("9007199254740996"), "exact big int counter preserved: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "floatloop build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "floatloop aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "interp/AOT parity");
}

#[test]
fn sha256_ni_hardware_path_matches_software_vectors() {
    let dir = tmp_dir("shani");
    let src = r#"a = sha256("abc")
b = sha256("")
c = hmac_sha256("key", "The quick brown fox jumps over the lazy dog")
big = fold(range(1000), "", fn(acc, i) => acc + str(i % 10))
d = sha256(big)
e = sha512("abc")
print("sha", a, b, c, d, len(e))
"#;
    let plan = write_plan(&dir, src);
    let expect = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let hmac = "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8";
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp stderr: {ierr}");
    assert!(iout.contains(expect) && iout.contains(empty) && iout.contains(hmac), "interp out: {iout}");
    let exe = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/release/ail");
    let sw = Command::new(&exe).env("AIL_NO_SHANI", "1").args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert_eq!(sw.status.code(), Some(0), "sw interp stderr: {}", String::from_utf8_lossy(&sw.stderr));
    assert_eq!(String::from_utf8_lossy(&sw.stdout).trim(), iout.trim(), "interp hardware/software parity");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "sha build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "interp/AOT parity");
    let asw = Command::new(&aot_bin).env("AIL_NO_SHANI", "1").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&asw.stdout).trim(), iout.trim(), "AOT hardware/software parity");
}

#[test]
fn chacha20_poly1305_builtins_and_avx2_match_software() {
    let dir = tmp_dir("chacha");
    let src = r#"key = bytes_from_text("0123456789abcdef0123456789abcdef")
nonce = bytes_from_text("0123456789ab")
x = chacha20_xor(key, nonce, "hello world", 1)
e = chacha20_poly1305_encrypt(key, "attack at dawn", {nonce: nonce, aad: "hdr"})
d = chacha20_poly1305_decrypt(key, nonce, e["ciphertext"], e["tag"], "hdr")
badtag = attempt(fn() => chacha20_poly1305_decrypt(key, nonce, e["ciphertext"], bytes_from_text("0123456789abcdef"), "hdr"), er => er["code"])
badaad = attempt(fn() => chacha20_poly1305_decrypt(key, nonce, e["ciphertext"], e["tag"], "hdx"), er => er["code"])
auto = chacha20_poly1305_encrypt(key, "roundtrip")
auto_d = chacha20_poly1305_decrypt(key, auto["nonce"], auto["ciphertext"], auto["tag"])
badkey = attempt(fn() => chacha20_xor(bytes_from_text("short"), nonce, "x"), er => er["code"])
badctr = attempt(fn() => chacha20_xor(key, nonce, "x", -1), er => er["code"])
big = fold(range(4096), "", fn(acc, i) => acc + "abcdefghijklmnop")
bc = chacha20_xor(key, nonce, big, 1)
bp = chacha20_xor(key, nonce, bc, 1)
p_ok = verify(bytes_to_text(bp) == big, "xor roundtrip big")
print("chacha", hex_encode(x), hex_encode(e["ciphertext"]), hex_encode(e["tag"]), bytes_to_text(d),
      badtag, badaad, len(auto["nonce"]), bytes_to_text(auto_d), badkey, badctr, p_ok, len(bc), sha256(bc))
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "chacha interp stderr: {ierr}");
    for needle in [
        "2cae4afa1234ee9f8e5dbd",
        "25bf52f71e7fb9918811bd1d01ce",
        "ebd17dbe40504ebdbd396a14df2f4c02",
        "attack at dawn",
        "E_CRYPTOE_CRYPTO12roundtripE_CRYPTOE_ARGS",
    ] {
        assert!(iout.contains(needle), "interp out missing {needle:?}: {iout}");
    }
    assert!(iout.contains("true65536"), "big roundtrip: {iout}");
    let sw = Command::new(bin()).env("AIL_NO_CHACHA_AVX2", "1").args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert_eq!(sw.status.code(), Some(0), "sw interp stderr: {}", String::from_utf8_lossy(&sw.stderr));
    assert_eq!(String::from_utf8_lossy(&sw.stdout).trim(), iout.trim(), "interp avx2/scalar parity");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "chacha build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "interp/AOT parity");
    let asw = Command::new(&aot_bin).env("AIL_NO_CHACHA_AVX2", "1").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&asw.stdout).trim(), iout.trim(), "AOT avx2/scalar parity");
}

#[test]
fn tls_chacha20_poly1305_suites_interoperate() {
    let dir = tmp_dir("tlschacha");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let have_openssl = Command::new("openssl").arg("version").output().map(|o| o.status.success()).unwrap_or(false);
    let pp = alloc_ports(3);
    let (p1, p2, p3) = (pp[0], pp[1], pp[2]);
    let mut children = ChildGuard::new();
    // TLS 1.2 ChaCha20-Poly1305 only: python ssl pins both version and cipher.
    children.spawn_py(vec![fx("https_server.py"), p1.to_string(), fx("tls_cert.pem"), fx("tls_key.pem"), "chacha12".into()]);
    // TLS 1.3 ChaCha20-Poly1305 only: openssl s_server (optional tool, guarded).
    if have_openssl {
        let args: Vec<String> = vec![
            "s_server".into(), "-accept".into(), format!("127.0.0.1:{p2}"),
            "-cert".into(), fx("tls_cert.pem"), "-key".into(), fx("tls_key.pem"),
            "-tls1_3".into(), "-ciphersuites".into(), "TLS_CHACHA20_POLY1305_SHA256".into(),
            "-www".into(), "-quiet".into(),
        ];
        let mut c = Command::new("openssl");
        c.args(&args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        children.0.push(c.spawn().unwrap());
    }
    let mut wait_list = vec![p1];
    if have_openssl { wait_list.push(p2); }
    wait_ports(&wait_list, "tlschacha");
    // Our TLS client against the ChaCha-only servers.
    let extra_client = if have_openssl {
        format!("r2 = fetch({p2}, \"127.0.0.1\", {{ca_file: \"{}\"}})\nv2 = verify(contains(bytes_to_text(r2[1]), \"200 ok\"), \"TLS 1.3 ChaCha20-Poly1305 client\")\n", fx("tls_cert.pem"))
    } else { String::new() };
    let client_src = format!(r#"read_all_soft = t => loop_while(bytes_from_ints([]), fn(acc) => true, fn(acc) => when attempt(fn() => net_read(t, 4096, {{timeout_ms: 2000}}), e => nil) {{
  nil => stop(acc),
  b => when len(b) {{ 0 => stop(acc), _ => bytes_concat(acc, b) }}
}})
fetch = (port, host, opts) => let h = net_tcp_connect("127.0.0.1", port, {{timeout_ms: 5000}}) in let t = net_tls_connect(h, host, opts) in seq([
  fn() => net_write(t, "GET /hello HTTP/1.1\r\nHost: " + host + "\r\nConnection: close\r\n\r\n"),
  fn() => read_all_soft(t),
  fn() => net_close(t)
])
r1 = fetch({p1}, "127.0.0.1", {{ca_file: "{cert}"}})
v1 = verify(contains(bytes_to_text(r1[1]), "hello tls"), "TLS 1.2 ChaCha20-Poly1305 client")
{extra}v3 = verify(true, "placeholder")
print("chacha-client-ok", v1, v3)
"#, cert = fx("tls_cert.pem"), extra = extra_client);
    let client_plan = dir.join("client.ail");
    fs::write(&client_plan, &client_src).unwrap();
    let (code, out, err) = run(&["run", client_plan.to_str().unwrap()]);
    assert_eq!(code, 0, "chacha client stderr: {err}");
    assert!(out.contains("chacha-client-oktrue"), "client stdout: {out}");
    // Our TLS server against a pinned TLS 1.2 ChaCha20-Poly1305 client (and TLS 1.3 when openssl exists).
    let n = if have_openssl { 2 } else { 1 };
    let srv_src = format!(r#"l = net_tcp_listen("127.0.0.1", {p3})
ready = net_local(l)
listening = print("ready-chacha:", ready["port"])
handled = when ready {{ rp => loop_while(0, fn(i) => i < {n}, fn(i) => when net_accept(l, {{timeout_ms: 10000}}) {{
  nil => stop(i),
  c => when attempt(fn() => net_tls_accept(c, "{cert}", "{key}"), err => {{err: true}}) {{
    {{err: _}} => i + 1,
    t => when seq([
      fn() => net_read(t, 4096, {{timeout_ms: 3000}}),
      fn() => net_write(t, "ok:" + str(i), {{timeout_ms: 3000}}),
      fn() => net_close(t)
    ]) {{ _ => i + 1 }}
  }}
}}) }}
verify(handled == {n}, "chacha tls server handled all connections")
print("chacha-srv-ok", handled)
"#, cert = fx("tls_cert.pem"), key = fx("tls_key.pem"));
    let srv_plan = dir.join("srv.ail");
    fs::write(&srv_plan, &srv_src).unwrap();
    let mut srv = Command::new(bin()).args(["run", srv_plan.to_str().unwrap()])
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    wait_ready_line(&mut srv, "ready-chacha:");
    let py = r#"import ssl, socket, sys
port = int(sys.argv[1]); ca = sys.argv[2]
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
ctx.load_verify_locations(ca)
ctx.minimum_version = ssl.TLSVersion.TLSv1_2
ctx.maximum_version = ssl.TLSVersion.TLSv1_2
ctx.set_ciphers("ECDHE-RSA-CHACHA20-POLY1305")
s = ctx.wrap_socket(socket.create_connection(("127.0.0.1", port), timeout=5), server_hostname="localhost")
s.sendall(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
data = s.recv(100)
assert data.startswith(b"ok:"), data
assert s.version() == "TLSv1.2" and s.cipher()[0] == "ECDHE-RSA-CHACHA20-POLY1305", (s.version(), s.cipher())
print("py-chacha12-ok", s.cipher()[0])
s.close()
"#;
    let pyf = dir.join("py_client.py");
    fs::write(&pyf, py).unwrap();
    let pout = Command::new("python3").args([pyf.to_str().unwrap(), &p3.to_string(), &fx("tls_cert.pem")]).output().unwrap();
    assert_eq!(pout.status.code(), Some(0), "python chacha client failed: {}", String::from_utf8_lossy(&pout.stderr));
    assert!(String::from_utf8_lossy(&pout.stdout).contains("py-chacha12-ok ECDHE-RSA-CHACHA20-POLY1305"), "python out: {}", String::from_utf8_lossy(&pout.stdout));
    if have_openssl {
        use std::io::Write as _;
        let mut c = Command::new("openssl");
        c.args(["s_client".into(), "-connect".to_string(), format!("127.0.0.1:{p3}"),
                "-tls1_3".into(), "-ciphersuites".into(), "TLS_CHACHA20_POLY1305_SHA256".into(),
                "-CAfile".into(), fx("tls_cert.pem"), "-servername".into(), "localhost".into(), "-brief".into()])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let oout = child.wait_with_output().unwrap();
        let combined = format!("{}{}", String::from_utf8_lossy(&oout.stdout), String::from_utf8_lossy(&oout.stderr));
        assert!(combined.contains("Ciphersuite: TLS_CHACHA20_POLY1305_SHA256"), "openssl s_client output: {combined}");
    }
    // wait_ready_line consumes stdout, so server success is checked via its exit code
    // (verify(handled == n) inside the plan fails with a non-zero code if a connection failed).
    let sout = srv.wait_with_output().unwrap();
    assert_eq!(sout.status.code(), Some(0), "chacha tls server stderr: {}", String::from_utf8_lossy(&sout.stderr));
    drop(children);
}

#[test]
fn typed_lambda_parameter_annotations() {
    let dir = tmp_dir("lamtype");
    let src = r#"f = fn(x: number) => x + 1
a = f(2)
g = (s: string, n) => s + str(n)
b = g("v", 3)
h = x: number => x * 2
c = h(5)
err = attempt(fn() => f(get(parse_json("{\"v\": \"oops\"}"), "v")), e => e["code"])
err2 = attempt(fn() => h(get(parse_json("{\"v\": \"bad\"}"), "v")), e => e["code"])
err3 = attempt(fn() => g(get(parse_json("{\"v\": 1}"), "v"), 2), e => e["code"])
rec = fn(n: number) => when n { 0 => 1, k => k * rec(k - 1) }
r = rec(5)
rerr = attempt(fn() => rec(get(parse_json("{\"v\": \"x\"}"), "v")), e => e["code"])
even = fn(n: number) => when n { 0 => true, k => odd(k - 1) }
odd = fn(n: number) => when n { 0 => false, k => even(k - 1) }
eo1 = even(10)
eo2 = odd(7)
eoerr = attempt(fn() => odd(get(parse_json("{\"v\": \"z\"}"), "v")), e => e["code"])
ys: list<number> = map(["a", "b"], fn(s: string) => len(s))
pair = fn(p: list) => len(p)
pl = pair([1, 2, 3])
plerr = attempt(fn() => pair(get(parse_json("{\"a\": 5}"), "a")), e => e["code"])
ok = verify(a == 3 and b == "v3" and c == 10 and err == "E_TYPE" and err2 == "E_TYPE" and err3 == "E_TYPE" and r == 120 and rerr == "E_TYPE" and eo1 and eo2 and eoerr == "E_TYPE" and ys == [1, 1] and pl == 3 and plerr == "E_TYPE", "typed lambda params")
print("lamtype-ok", ok, a, b, c, r, eo1, eo2, ys)
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "lamtype interp stderr: {ierr}");
    assert!(iout.contains("lamtype-oktrue"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "lamtype build failed: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "lamtype aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "lamtype interp/AOT parity");
    let bad_cases: &[(&str, &str)] = &[
        ("xs = [\"a\", \"b\"]\nys = map(xs, fn(x: number) => x + 1)\n", "`map` yields list elements of string"),
        ("f = fn(x: number) => when x { \"a\" => 1, _ => 2 }\ny = f(3)\n", "can never match"),
        ("f = fn(x: number) => x\ny = f(\"s\")\n", "lambda `f` parameter 1 expects number, got string"),
        ("s = loop_while(\"x\", fn(v: number) => true, fn(v: number) => v)\n", "loop_while state is string"),
        ("ys: list<string> = map([1, 2], (n: number) => n + 1)\n", "wants list of string"),
        ("z = (fn(x: number) => x)(\"s\")\n", "lambda parameter `x` expects number, got string"),
    ];
    for (i, (s, needle)) in bad_cases.iter().enumerate() {
        let f = dir.join(format!("bad{i}.ail"));
        fs::write(&f, s).unwrap();
        let (code, out, err) = run(&["check", f.to_str().unwrap()]);
        assert_eq!(code, 15, "lamtype bad {i} should fail static check: out={out} err={err}");
        let combined = format!("{out}{err}");
        assert!(combined.contains("E_STATIC") && combined.contains(needle), "lamtype bad {i}: expected {needle:?} in {combined}");
    }
}

#[test]
fn when_inference_map_values_and_typed_map_callback() {
    let dir = tmp_dir("wheninfer");
    let good = r#"m: map<string, number> = {"a": 1}
v = when get(m, "a") { 1 => "one", n: number => "num", _ => "other" }
g = when get_or(m, "b", 0) { n: number => n + 1, _ => -1 }
w = when get(parse_json("{\"a.b\": \"s\"}"), "a.b") { "s" => 1, _ => 2 }
ys: list<string> = map(["a", "b"], (s: string) => upper(s))
zs: list<number> = map(["ab", "c"], (s: string) => len(s))
d = parse_json("{\"a\":\"x\"}")
q = when get(d, "a") { "x" => 1, _ => 2 }
ok = verify(v == "one" and g == 1 and w == 1 and ys == ["A", "B"] and zs == [2, 1] and q == 1, "when infer runtime")
print("wheninfer-ok", ok, v, g, w)
"#;
    let plan = write_plan(&dir, good);
    let (code, out, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "wheninfer good check failed: out={out} err={err}");
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "wheninfer interp stderr: {ierr}");
    assert!(iout.contains("wheninfer-oktrue"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, good, &[]);
    assert_eq!(bcode, 0, "wheninfer build failed: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "wheninfer aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "wheninfer interp/AOT parity");
    let bad: &[(&str, &str)] = &[
        ("m: map<string, number> = {\"a\": 1}\nv = when get(m, \"a\") { \"str\" => 1, _ => 2 }\n", "can never match"),
        ("m: map<string, number> = {\"a\": 1}\nx = get(m, \"a\")\ny = when x { \"s\" => 1, _ => 2 }\n", "can never match"),
        ("m: map<string, number> = {\"a\": 1}\nv = when get_or(m, \"b\", 0) { true => 1, _ => 2 }\n", "can never match"),
        ("ys: list<string> = map([1, 2], (n: number) => n + 1)\n", "wants list of string"),
        ("ys: list<number> = map([\"a\"], (s: string) => upper(s))\n", "wants list of number"),
        ("m = {k: \"s\"}\nx: number = get(m, \"k\")\n", "expression is string"),
    ];
    for (i, (s, needle)) in bad.iter().enumerate() {
        let f = dir.join(format!("bad{i}.ail"));
        fs::write(&f, s).unwrap();
        let (code, out, err) = run(&["check", f.to_str().unwrap()]);
        assert_eq!(code, 15, "wheninfer bad {i} should fail static check: out={out} err={err}");
        let combined = format!("{out}{err}");
        assert!(combined.contains("E_STATIC") && combined.contains(needle), "wheninfer bad {i}: expected {needle:?} in {combined}");
    }
}

#[test]
fn blocking_net_ops_cancellable_promptly() {
    let dir = tmp_dir("netcancel");
    let src = r#"l = net_tcp_listen("127.0.0.1", 0)
lport = net_local(l)
port = lport["port"]
ta = task(fn() => net_accept(l))
ra = seq([fn() => sleep_ms(150), fn() => cancel(ta), fn() => attempt(fn() => await(ta), e => e["code"])])
cli = when ra { _ => net_tcp_connect("127.0.0.1", port) }
rt = when ra { _ => task(fn() => when net_accept(l, {timeout_ms: 5000}) { c => when net_read(c, 64) { d => bytes_to_text(d) } }) }
rr = when rt { _ => seq([fn() => sleep_ms(200), fn() => cancel(rt), fn() => attempt(fn() => await(rt), e => e["code"])]) }
cli2 = when rr { _ => net_tcp_connect("127.0.0.1", port) }
rt2 = when rr { _ => task(fn() => when net_accept(l, {timeout_ms: 5000}) { c => net_read_exact(c, 100) }) }
rre = when rt2 { _ => seq([fn() => sleep_ms(200), fn() => cancel(rt2), fn() => attempt(fn() => await(rt2), e => e["code"])]) }
peer = when rre { _ => task(fn() => when net_accept(l, {timeout_ms: 5000}) { c => sleep_ms(8000) }) }
cli3 = when rre { _ => net_tcp_connect("127.0.0.1", port) }
big = bytes_from_text(loop_while("", fn(s) => len(s) < 16 * 1024 * 1024, fn(s) => s + "0123456789abcdef"))
wt = when {a: cli3, b: peer, c: big} { _ => task(fn() => net_write(cli3, big)) }
rw = when wt { _ => seq([fn() => sleep_ms(250), fn() => cancel(wt), fn() => attempt(fn() => await(wt), e => e["code"])]) }
ok = verify(ra[2] == "E_CANCELLED" and rr[2] == "E_CANCELLED" and rre[2] == "E_CANCELLED" and rw[2] == "E_CANCELLED", "net cancel codes: " + str(ra[2]) + " " + str(rr[2]) + " " + str(rre[2]) + " " + str(rw[2]))
print("netcancel-ok", ok, ra[2], rr[2], rre[2], rw[2])
"#;
    let plan = write_plan(&dir, src);
    let t0 = Instant::now();
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    let ms = t0.elapsed().as_millis();
    assert_eq!(code, 0, "netcancel interp stderr: {ierr}");
    assert!(iout.contains("netcancel-oktrue"), "stdout: {iout}");
    assert!(ms < 6000, "cancelling blocking net ops should be prompt, took {ms}ms");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "netcancel build failed: {berr}");
    let t1 = Instant::now();
    let o = Command::new(&aot_bin).output().unwrap();
    let ams = t1.elapsed().as_millis();
    assert_eq!(o.status.code(), Some(0), "netcancel aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "netcancel interp/AOT parity");
    assert!(ams < 6000, "cancelling blocking net ops in AOT should be prompt, took {ams}ms");
}

#[test]
fn ws_serve_policy_rate_limit_bearer_and_auth() {
    let dir = tmp_dir("wspol");
    let ports = alloc_ports(3);
    let src = r#"st1 = ws_serve(__P1__, msg => "E:" + msg["data"], {max_connections: 2, timeout_ms: 4000, bearer_token: "s3cret"})
r1 = seq([
  fn() => let _ = sleep_ms(400) in attempt(fn() => ws_exchange("ws://127.0.0.1:__P1__/", ["hi"]), e => e["code"]),
  fn() => ws_exchange("ws://127.0.0.1:__P1__/", ["hi"], {headers: {authorization: "Bearer s3cret"}})
])
ok1 = verify(r1[0] == "E_WS" and len(r1[1]["messages"]) == 1 and r1[1]["messages"][0]["data"] == "E:hi", "ws bearer policy")
st2 = ws_serve(__P2__, msg => msg["data"], {max_connections: 2, timeout_ms: 4000, rate_limit: 1})
r2 = seq([
  fn() => let _ = sleep_ms(400) in ws_exchange("ws://127.0.0.1:__P2__/", ["a"]),
  fn() => attempt(fn() => ws_exchange("ws://127.0.0.1:__P2__/", ["b"]), e => e["code"])
])
ok2 = verify(len(r2[0]["messages"]) == 1 and r2[1] == "E_WS", "ws rate limit policy")
st3 = ws_serve(__P3__, msg => msg["data"], {max_connections: 2, timeout_ms: 4000, auth: fn(req) => when req["headers"]["x-token"] { "ok" => true, _ => {allow: false, status: 403, body: "denied"} }})
r3 = seq([
  fn() => let _ = sleep_ms(400) in attempt(fn() => ws_exchange("ws://127.0.0.1:__P3__/no", ["a"]), e => e["code"]),
  fn() => ws_exchange("ws://127.0.0.1:__P3__/yes", ["c"], {headers: {"x-token": "ok"}})
])
ok3 = verify(r3[0] == "E_WS" and r3[1]["messages"][0]["data"] == "c", "ws auth policy")
print("wspol-ok", ok1, ok2, ok3)
"#.replace("__P1__", &ports[0].to_string()).replace("__P2__", &ports[1].to_string()).replace("__P3__", &ports[2].to_string());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "wspol interp stderr: {ierr}");
    assert!(iout.contains("wspol-oktruetruetrue"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "wspol build failed: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "wspol aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "wspol interp/AOT parity");
}

#[test]
fn daemonize_detaches_with_pidfile_interp_and_aot() {
    let dir = tmp_dir("daemon");
    // fork: false -> in-process detach (setsid + chdir + stdio redirect + pid file)
    let pidf0 = dir.join("d0.pid");
    let outf0 = dir.join("d0.out");
    let logf0 = dir.join("d0.log");
    let chdir0 = dir.join("work0");
    fs::create_dir_all(&chdir0).unwrap();
    let src0 = format!(r#"d = daemonize({{fork: false, pid_file: "{}", stdout: "{}", stderr: "{}", chdir: "{}"}})
write_bytes("{}", bytes_from_text("pid=" + str(d["pid"]) + " forked=" + str(d["forked"]) + " cwd=" + cwd()))
"#, pidf0.display(), logf0.display(), logf0.display(), chdir0.display(), outf0.display());
    let p0 = dir.join("d0.ail");
    fs::write(&p0, src0).unwrap();
    let (code, _, err) = run(&["run", p0.to_str().unwrap()]);
    assert_eq!(code, 0, "daemonize fork:false stderr: {err}");
    let out0 = fs::read_to_string(&outf0).expect("fork:false output");
    let pid0 = fs::read_to_string(&pidf0).expect("fork:false pidfile");
    assert!(out0.contains(&format!("pid={}", pid0.trim())) && out0.contains("forked=false") && out0.contains(&format!("cwd={}", chdir0.display())), "fork:false output: {out0}");
    // fork: true (default) -> detached child re-runs the plan; parent exits immediately
    let run_case = |tag: &str, use_aot: bool| {
        let pidf = dir.join(format!("{tag}.pid"));
        let outf = dir.join(format!("{tag}.out"));
        let logf = dir.join(format!("{tag}.log"));
        let work = dir.join(format!("work_{tag}"));
        fs::create_dir_all(&work).unwrap();
        let src = format!(r#"d = daemonize({{pid_file: "{}", stdout: "{}", stderr: "{}", chdir: "{}"}})
work = when d {{ info => seq([
  fn() => sleep_ms(400),
  fn() => write_bytes("{}", bytes_from_text("alive pid=" + str(info["pid"]) + " forked=" + str(info["forked"]) + " respawned=" + str(info["respawned"]) + " cwd=" + cwd()))
]) }}
"#, pidf.display(), logf.display(), logf.display(), work.display(), outf.display());
        let plan = dir.join(format!("{tag}.ail"));
        fs::write(&plan, &src).unwrap();
        let pms;
        if use_aot {
            let (bcode, bin, berr) = build_aot(&dir, &src, &[]);
            assert_eq!(bcode, 0, "daemonize {tag} build failed: {berr}");
            let t0 = Instant::now();
            let st = Command::new(&bin).status().unwrap();
            assert_eq!(st.code(), Some(0), "daemonize {tag} aot parent exit");
            pms = t0.elapsed().as_millis();
        } else {
            let t0 = Instant::now();
            let (code, _, err) = run(&["run", plan.to_str().unwrap()]);
            assert_eq!(code, 0, "daemonize {tag} parent exit: {err}");
            pms = t0.elapsed().as_millis();
        }
        assert!(pms < 4000, "daemonize {tag} parent should exit immediately, took {pms}ms");
        // pid file appears quickly
        let mut pid_s = String::new();
        for _ in 0..100 {
            if let Ok(s) = fs::read_to_string(&pidf) { if !s.trim().is_empty() { pid_s = s; break; } }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let pid: u32 = pid_s.trim().parse().unwrap_or_else(|_| panic!("daemonize {tag}: bad pidfile {pid_s:?}"));
        // detached child writes its marker after ~400ms without being waited on
        let mut marker = String::new();
        for _ in 0..100 {
            if let Ok(s) = fs::read_to_string(&outf) { if s.contains("alive") { marker = s; break; } }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(marker.contains(&format!("pid={pid}")) && marker.contains("forked=true") && marker.contains("respawned=true"), "daemonize {tag} marker: {marker:?}");
        assert!(marker.contains(&format!("cwd={}", work.display())), "daemonize {tag} cwd: {marker:?}");
        // let the child finish, then it must be gone
        let mut gone = false;
        for _ in 0..100 {
            if !Path::new(&format!("/proc/{pid}")).exists() { gone = true; break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if !gone { let _ = Command::new("kill").args(["-9", &pid.to_string()]).status(); }
        assert!(gone, "daemonize {tag}: daemon child {pid} did not exit");
    };
    run_case("interp", false);
    run_case("aot", true);
}

#[test]
fn ffi_header_parsing_and_define_structs() {
    let dir = tmp_dir("ffihdr");
    let hdr = dir.join("sample.h");
    fs::write(&hdr, r#"#ifndef SAMPLE_H
#define SAMPLE_H
#define MAX_ITEMS 8
#define SHIFTED (1 << 4)
#define API_EXPORT
typedef unsigned int u32;
typedef struct Point {
    double x __attribute__((aligned(8)));
    double y;
    int flags : 3;
    char name[16];
} Point;
typedef struct Node {
    struct Node *next;
    Point p;
    u32 id;
} Node;
enum Mode { MODE_A = 0, MODE_B, MODE_C = MAX_ITEMS + 2 };
typedef void (*callback_t)(int);
typedef int (*cmp_fn)(const void *, const void *);
static inline int helper(int x) { return x * 2; }
API_EXPORT int add(int a, int b);
const char *greet(const char *name);
double scale(Point *p, double factor, unsigned long count);
int variadic_fmt(const char *fmt, ...);
void reset(void);
size_t strlen(const char *s);
int abs(int x);
double ldexp(double x, int exp);
int libc_func(const char *path, unsigned char *out, size_t n);
#endif
"#).unwrap();
    let src = format!(r#"h = ffi_load_header("{}")
h2 = ffi_parse_header(read_file("{}"))
c = h["constants"]
ty = h["typedefs"]
pt = h["structs"]["Point"]["fields"]
nd = h["structs"]["Node"]["fields"]
fn_add = h["functions"]["add"]
fn_greet = h["functions"]["greet"]
fn_scale = h["functions"]["scale"]
fn_var = h["functions"]["variadic_fmt"]
fn_reset = h["functions"]["reset"]
fn_lc = h["functions"]["libc_func"]
fn_array = h["structs"]["Point"]["fields"][3]
ok0 = verify(
  c["MAX_ITEMS"] == 8 and c["SHIFTED"] == 16 and c["MODE_A"] == 0 and c["MODE_B"] == 1 and c["MODE_C"] == 10
  and h["enums"]["Mode"]["MODE_C"] == 10
  and ty["u32"] == "uint" and ty["callback_t"] == "ptr" and ty["cmp_fn"] == "ptr"
  and len(pt) == 4 and pt[0]["ctype"] == "double" and pt[0]["name"] == "x"
  and pt[2]["name"] == "flags" and pt[2]["ctype"] == "int"
  and fn_array["name"] == "name" and fn_array["ctype"] == "char" and fn_array["array"] == 16
  and len(nd) == 3 and nd[0]["ctype"] == "Node*" and nd[1]["ctype"] == "Point" and nd[2]["ctype"] == "uint"
  and fn_add["sig"] == "int(int, int)" and fn_greet["sig"] == "char*(char*)"
  and fn_scale["sig"] == "double(Point*, double, ulong)"
  and fn_var["sig"] == "int(char*, ...)" and fn_var["variadic"] == true
  and fn_reset["sig"] == "void()"
  and fn_lc["sig"] == "int(char*, void*, size_t)"
  and not has(h["functions"], "helper")
  and h2["functions"]["add"]["sig"] == fn_add["sig"]
  and len(h["warnings"]) == 0, "parsed header fields: " + json(h["warnings"]))
names = ffi_define_structs(h)
v1 = verify(sort(names) == ["Node", "Point"], "defined structs: " + str(names))
lib = ffi_open("")
res = seq([
  fn() => ffi_call(lib, "strlen", h["functions"]["strlen"]["sig"], ["hello"]),
  fn() => ffi_call(lib, "abs", h["functions"]["abs"]["sig"], [-7]),
  fn() => ffi_call(lib, "ldexp", h["functions"]["ldexp"]["sig"], [2.0, 3]),
  fn() => ffi_alloc("Point"),
  fn() => ffi_close(lib)
])
pt_ptr = res[3]
m = seq([
  fn() => ffi_set(pt_ptr, "Point", {{x: 1.5, y: -2.5, flags: 0, name: map(range(16), fn(k) => 0)}}),
  fn() => ffi_get(pt_ptr, "Point"),
  fn() => ffi_free(pt_ptr)
])
g = m[1]
ok = verify(ok0 and v1 and res[0] == 5 and res[1] == 7 and res[2] == 16.0 and abs(g["x"] - 1.5) < 0.000001 and abs(g["y"] + 2.5) < 0.000001, "ffi header calls")
print("ffihdr-ok", ok, res[0], res[1], res[2], sort(names))
"#, hdr.display(), hdr.display());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "ffihdr interp stderr: {ierr}");
    assert!(iout.contains("ffihdr-oktrue"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "ffihdr build failed: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "ffihdr aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "ffihdr interp/AOT parity");
}

#[test]
fn stateful_properties_concurrency_and_large_text() {
    let dir = tmp_dir("density");
    let src = r#"# ---------- stateful property tests over a deterministic LCG ----------
fail = fn(cond) => when cond { true => 0, _ => 1 }
prop = fold_while(range(120), [1, 0], fn(st, _i) =>
  let s = (st[0] * 1103515245 + 12345) % 2147483648 in
  let n = s % 64 in
  let bs = bytes_from_ints(map(range(n), fn(k) => 32 + ((s + k * 37) % 95))) in
  let txt = bytes_to_text(bs) in
  let hx = hex_encode(bs) in
  let z = zlib_compress(txt) in
  let gz = gzip_compress(txt) in
  let arr = map(range(40), fn(k) => (s + k * 13) % 23) in
  let sorted = sort(arr) in
  let jval = {n: n, txt: txt, arr: arr} in
  let ok1 = hex_decode_bytes(hx) == bs
    and zlib_decompress(z) == txt
    and gzip_decompress(gz) == txt
    and url_decode(url_encode(txt)) == txt
    and b64_decode(b64_encode(txt)) == txt
    and parse_json(json(jval)) == jval
    and trim("  " + txt + "\t") == trim(txt)
    and replace(txt, "a", "b") == join("b", split(txt, "a"))
    and upper(lower(txt)) == upper(txt)
    and sum(arr) == sum(sorted)
    and len(uniq(arr)) <= len(arr)
    and len(uniq(arr)) == len(uniq(sorted))
    and fold(zip(sorted, slice(sorted, 1, 40)), true, fn(acc, p) => acc and p[0] <= p[1])
    and len(filter(arr, fn(v) => v % 2 == 0)) + len(filter(arr, fn(v) => v % 2 != 0)) == len(arr) in
  [s, st[1] + fail(ok1)])
pst = prop
pok = verify(pst[1] == 0, "property failures: " + str(pst[1]))
# stateful dict vs persistent map model
dops = fold(range(80), [1, dict_new(), {}], fn(st, _i) =>
  let s = (st[0] * 1103515245 + 12345) % 2147483648 in
  let k = "k" + str(s % 11) in
  let v = s % 1000 in
  let _ = dict_set(st[1], k, v) in
  [s, st[1], put(st[2], k, v)])
d = dops[1]
m = dops[2]
dkeys = dict_keys(d)
dok = verify(len(dkeys) == len(m) and len(dkeys) <= 11 and len(dkeys) > 3 and all(dkeys, fn(k) => dict_get(d, k) == get(m, k)) and dict_to_map(d) == m and dict_len(d) == len(m), "dict/map model mismatch")
# vec model check
vops = fold(range(60), [1, vec_new()], fn(st, _i) =>
  let s = (st[0] * 1103515245 + 12345) % 2147483648 in
  let _ = vec_push(st[1], s % 97) in
  [s, st[1]])
vv = vops[1]
lcg_n = fn(i) => fold(range(i + 1), 1, fn(s, _k) => (s * 1103515245 + 12345) % 2147483648) % 97
vok = verify(vec_len(vv) == 60 and fold(range(60), 0, fn(acc, i) => acc + when vec_get(vv, i) == lcg_n(i) { true => 0, _ => 1 }) == 0, "vec model mismatch")
vget = verify(vec_to_list(vv) == map(range(60), fn(i) => lcg_n(i)), "vec_to_list mismatch")
# ---------- concurrency stress ----------
NT = 24
tasks = map(range(NT), fn(k) => task(fn() => fold(range(1, 400), 0, fn(acc, i) => (acc + i * (k + 1)) % 1000003)))
vals = map(tasks, fn(t) => await(t))
got_sum = fold(vals, 0, fn(a, b) => a + b)
exp_sum = fold(range(NT), 0, fn(acc, k) => acc + fold(range(1, 400), 0, fn(a, i) => (a + i * (k + 1)) % 1000003))
ch = channel(64)
senders = map(range(32), fn(k) => task(fn() => send(ch, k * 3)))
got_msgs = map(range(32), fn(_i) => recv(ch)["value"])
waited = map(senders, fn(t) => await(t))
ssum = fold(got_msgs, 0, fn(a, b) => a + b)
nested = map(range(8), fn(k) => task(fn() => await(task(fn() => k + 1))))
nvals = map(nested, fn(t) => await(t))
cok = verify(got_sum == exp_sum and ssum == 1488 and nvals == [1, 2, 3, 4, 5, 6, 7, 8] and len(waited) == 32, "concurrency mismatch " + str(got_sum) + " " + str(exp_sum) + " " + str(ssum))
ct = task(fn() => loop_while(0, fn(i) => true, fn(i) => i + 1))
cres = seq([fn() => sleep_ms(30), fn() => cancel(ct), fn() => attempt(fn() => await(ct), e => e["code"])])
cancel_ok = verify(cres[2] == "E_CANCELLED", "cancel under stress")
# ---------- large text ----------
parts = map(range(40000), fn(i) => "line-" + str(i) + "-abcdefghijklmnop")
text = join("\n", parts)
ls = split(text, "\n")
hits = filter(ls, fn(l) => contains(l, "999"))
tlen = verify(len(text) > 900000 and len(ls) == 40000 and len(hits) > 0 and count_lines(text) == 40000 and len(upper(text)) == len(text) and len(replace(text, "line-", "row-")) == len(text) - len(ls), "large text " + str(len(text)) + " " + str(len(ls)) + " " + str(len(hits)))
nums = range(20000)
jtxt = json(nums)
pn = parse_json(jtxt)
nsum = sum(pn)
nsum2 = 20000 * 19999 / 2
big_ok = verify(len(jtxt) > 100000 and nsum == nsum2 and len(pn) == 20000, "large json " + str(len(jtxt)) + " " + str(nsum))
h = sha256(text)
hx2 = h
hok = verify(len(h) == 64 and sha256("") != h and h == sha256(text), "large sha256")
print("density-ok", pok, dok, vok, vget, cok, cancel_ok, tlen, big_ok, hok, len(hits), int(ssum), hx2)
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "density interp stderr: {ierr}");
    assert!(iout.contains("density-oktruetruetruetruetruetruetruetruetrue"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "density build failed: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "density aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "density interp/AOT parity");
}


#[test]
fn self_hosted_ssh_and_sftp_module_works() {
    let dir = tmp_dir("ssh");
    let root = dir.join("sftp_root");
    fs::create_dir_all(&root).unwrap();
    let key_path = dir.join("id_ed25519");
    let key_text = "-----BEGIN OPENSSH PRIVATE KEY-----\n\
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\n\
QyNTUxOQAAACCtELfM5aoplrNbXuzzfOh5VUqzoID2iYX0RVdF9wGOlQAAAJC1RlrztUZa\n\
8wAAAAtzc2gtZWQyNTUxOQAAACCtELfM5aoplrNbXuzzfOh5VUqzoID2iYX0RVdF9wGOlQ\n\
AAAECCDTupX4BW9nEiFJ1x9vVGMDP+VCLSmbavahYjnSsEga0Qt8zlqimWs1te7PN86HlV\n\
SrOggPaJhfRFV0X3AY6VAAAABmFpdGVzdAECAwQFBgc=\n\
-----END OPENSSH PRIVATE KEY-----\n";
    fs::write(&key_path, key_text).unwrap();
    let pub_line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK0Qt8zlqimWs1te7PN86HlVSrOggPaJhfRFV0X3AY6V aitest";
    let pp = alloc_ports(2);
    let (p1, p2) = (pp[0], pp[1]);
    let src = r#"use "std/ssh" as ssh
# ---- public-key builtins (RFC 7748 / RFC 8032 / RFC 8439 + RSA/ECDSA vectors) ----
alice_priv = hex_decode_bytes("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
bob_priv = hex_decode_bytes("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb")
alice_pub = x25519(alice_priv)
bob_pub = x25519(bob_priv)
sa = x25519(alice_priv, bob_pub)
sb = x25519(bob_priv, alice_pub)
pk1 = verify(hex_encode(alice_pub) == "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a" and hex_encode(bob_pub) == "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f" and hex_encode(sa) == "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742" and sa == sb, "x25519 rfc7748")
ed_seed = hex_decode_bytes("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
ed_pub = ed25519_public(ed_seed)
ed_sig = ed25519_sign(ed_seed, bytes_from_text(""))
pk2 = verify(hex_encode(ed_pub) == "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a" and hex_encode(ed_sig) == "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b" and ed25519_verify(ed_pub, bytes_from_text(""), ed_sig) and not ed25519_verify(ed_pub, bytes_from_text("x"), ed_sig), "ed25519 rfc8032")
pk3 = verify(hex_encode(poly1305(hex_decode_bytes("85d6be7857556d337f4452fe42d506a80103808afb0db2fd4abff6af4149f51b"), bytes_from_text("Cryptographic Forum Research Group"))) == "a8061dc1305136c6c22b8baf0c0127a9", "poly1305 rfc8439")
vmsg = hex_decode_bytes("61696c322073736820696e7465726f70206d657373616765")
rsa_n = hex_decode_bytes("a860544c762ce98350ce918b3a60eed171ae1aa372e7d1506c68cc8d6dd4ba8e75514b366f0056ee10d88a7d25586000198be1b58b9b0aa10e2c7cdff0bd632f3be516c18422bae86ab185bba916a3214cf6434989b0a80b892d77eff116ecdb0a4d42e258037d8dca16805b207477b1b877aa421d058949a681b845b8e21099")
rsa_e = hex_decode_bytes("010001")
rsa_s = hex_decode_bytes("9a24eadb51cdabb602d5ade960f08ac5adf7425213179047af806782a82ecff011d1ac95ddbfa682356fa85510603cf5f95f7cc817174196087be39d967c5bf8ab3526eb2ad97fa3b22787ff2486dca8b2a0e96331fe043f32355c07c4df2b05d692e5ae6a0fe88a7d5f604a1a8123c1a06849388e09d433e6fb4eafb5688918")
pk4 = verify(rsa_verify_sha256(rsa_n, rsa_e, vmsg, rsa_s) and not rsa_verify_sha256(rsa_n, rsa_e, bytes_from_text("other"), rsa_s) and not rsa_verify_sha256(rsa_e, rsa_e, vmsg, rsa_e), "rsa verify")
ec_x = hex_decode_bytes("d726e2f2acbc9382f50fc8736cf7e3acc1b13f238706afc45c26715c88b8037f")
ec_y = hex_decode_bytes("554e9d3880fe6b6488ad79505bb08743b2a322ddc31cac6ef252caf039ff1dc4")
ec_r = hex_decode_bytes("0f59b5f02778f2d21daea12d1e0abd5d4b871a74588a0885b679932690dfe730")
ec_s = hex_decode_bytes("2e11b579c8061e295580aa24e43b07bd7646380627fdeee59d2137d960b0b07d")
pk5 = verify(ecdsa_p256_verify(ec_x, ec_y, vmsg, ec_r, ec_s) and not ecdsa_p256_verify(ec_x, ec_y, bytes_from_text("no"), ec_r, ec_s), "ecdsa verify")
pk_ok = pk1 and pk2 and pk3 and pk4 and pk5
# ---- flat_map flattens typed list results (regression) ----
fm = verify(flat_map([split("a,b", ","), ["c"], map([1, 2], fn(n) => str(n))], fn(x) => x) == ["a", "b", "c", "1", "2"], "flat_map typed lists")
# ---- loopback SSH server: password exec + publickey SFTP ----
host_seed = hex_decode_bytes("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
st = dict_new()
srv = task(fn() => attempt(fn() => ssh::ssh_serve(__PORT__, {host_key_seed: host_seed, password: (fn(u, p) => u == "u" and p == "pw"), authorized_keys: ["__PUBLINE__"], exec: (fn(cmd) => {status: 3, stdout: "out:" + trim(cmd), stderr: "err:" + cmd}), sftp: true, sftp_root: "__ROOT__", max_connections: 2, timeout_ms: 5000}), e => e))
exec_client = fn() => (
  let c = ssh::ssh_connect({host: "127.0.0.1", port: __PORT__, user: "u", password: "pw", insecure: true, timeout_ms: 3000}) in
  let r = ssh::ssh_exec(c, "hi there") in
  let _ = ssh::ssh_close(c) in
  r)
sftp_client = fn() => (
  let c = ssh::ssh_connect({host: "127.0.0.1", port: __PORT__, user: "u", key_file: "__KEYFILE__", insecure: true, timeout_ms: 3000}) in
  let sf = ssh::sftp_connect(c) in
  let rp = ssh::sftp_realpath(sf, "/a/b/..") in
  let mk = ssh::sftp_mkdir(sf, "/d") in
  let big = fold(range(3000), "", fn(acc, i) => acc + "line-" + str(i) + "-abcdefghij\n") in
  let wr = ssh::sftp_write_file(sf, "/d/big.txt", bytes_from_text(big)) in
  let rd = bytes_to_text(ssh::sftp_read_file(sf, "/d/big.txt")) in
  let stt = ssh::sftp_stat(sf, "/d/big.txt") in
  let ls1 = map(ssh::sftp_readdir(sf, "/"), fn(e) => e["name"]) in
  let rn = ssh::sftp_rename(sf, "/d/big.txt", "/d/renamed.txt") in
  let ls2 = map(ssh::sftp_readdir(sf, "/d"), fn(e) => e["name"]) in
  let rm = ssh::sftp_remove(sf, "/d/renamed.txt") in
  let er1 = attempt(fn() => ssh::sftp_stat(sf, "/nope"), e => e["code"]) in
  let er2 = attempt(fn() => ssh::sftp_rmdir(sf, "/missing"), e => e["code"]) in
  let rd2 = ssh::sftp_rmdir(sf, "/d") in
  let _ = ssh::sftp_close(sf) in
  let _ = ssh::ssh_close(c) in
  {rp: rp, mk: mk, roundtrip: rd == big, size: stt["size"], klen: len(big), kind: stt["type"], ls1: ls1, ls2: ls2, rn: rn, rm: rm, rd2: rd2, er1: er1, er2: er2})
all = when srv { _ => (let _ = seq([
  fn() => sleep_ms(200),
  fn() => dict_set(st, "r1", attempt(fn() => exec_client(), e => e)),
  fn() => dict_set(st, "r2", attempt(fn() => sftp_client(), e => e)),
  fn() => dict_set(st, "srvres", await(srv))
]) in [dict_get(st, "r1"), dict_get(st, "r2"), dict_get(st, "srvres")]) }
bad_srv = task(fn() => attempt(fn() => ssh::ssh_serve(__PORT2__, {host_key_seed: host_seed, password: "right", max_connections: 1, timeout_ms: 600}), e => e))
bad_code = when bad_srv { _ => (let _ = sleep_ms(150) in attempt(fn() => ssh::ssh_connect({host: "127.0.0.1", port: __PORT2__, user: "u", password: "wrong", insecure: true, timeout_ms: 3000}), e => e["code"])) }
bad_done = when bad_code { _ => await(bad_srv) }
r1 = all[0]
r2 = all[1]
sr = all[2]
ok = verify(
  r1["status"] == 3 and r1["stdout"] == "out:hi there" and r1["stderr"] == "err:hi there" and
  r2["rp"] == "/a" and r2["roundtrip"] == true and r2["size"] == r2["klen"] and r2["kind"] == "file" and
  any(r2["ls1"], fn(x) => x == "d") and r2["ls2"] == ["renamed.txt"] and r2["er1"] == "E_SFTP" and r2["er2"] == "E_SFTP" and
  sr["connections"] == 2 and sr["errors"] == 0 and bad_code == "E_SSH" and bad_done["connections"] == 1,
  "ssh + sftp loopback")
print("ssh-pk-ok", ok and pk_ok and fm)
"#.replace("__PORT2__", &p2.to_string()).replace("__PORT__", &p1.to_string())
   .replace("__ROOT__", root.to_str().unwrap())
   .replace("__KEYFILE__", key_path.to_str().unwrap())
   .replace("__PUBLINE__", pub_line);
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "ssh/sftp interp stderr: {ierr}");
    assert!(iout.contains("ssh-pk-oktrue"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "ssh/sftp build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "ssh/sftp aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert!(String::from_utf8_lossy(&aout.stdout).contains("ssh-pk-oktrue"), "aot stdout: {}", String::from_utf8_lossy(&aout.stdout));
}

#[test]
fn self_hosted_amqp_module_interoperates() {
    let dir = tmp_dir("amqp");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = manifest.join("tests/fixtures/amqp_fake.py").to_str().unwrap().to_string();
    let pp = alloc_ports(2);
    let (p1, p1b) = (pp[0], pp[1]);
    let mut guard = ChildGuard::new();
    guard.spawn_py(vec![fx.clone(), p1.to_string(), "guest".into(), "guest".into()]);
    guard.spawn_py(vec![fx, p1b.to_string(), "guest".into(), "guest".into()]);
    wait_ports(&[p1, p1b], "amqp");
    let mk_src = |port: u16| r#"use "std/amqp" as amqp
main = fn() => (
  let h = amqp::amqp_connect({host: "127.0.0.1", port: 25701, user: "guest", password: "guest"}) in
  let q1 = amqp::amqp_queue_declare(h, "q1", {durable: true}) in
  let ex = amqp::amqp_exchange_declare(h, "ex1", "direct", {}) in
  let bd = amqp::amqp_queue_bind(h, "q1", "ex1", "rk1", {}) in
  let big = fold(range(4000), "", fn(acc, i) => acc + "payload-" + str(i) + "\n") in
  let p1 = amqp::amqp_basic_publish(h, "ex1", "rk1", "hello amqp", {content_type: "text/plain", headers: {"x-n": 42, "x-s": "v", "x-b": true, "x-f": 1.5, "x-l": [1, 2]}, delivery_mode: 2, correlation_id: "cid-1", reply_to: "rq", message_id: "m1"}) in
  let p2 = amqp::amqp_basic_publish(h, "", "q1", bytes_from_ints([0, 1, 2, 250]), {content_type: "application/octet-stream"}) in
  let p3 = amqp::amqp_basic_publish(h, "", "q1", big, {content_type: "text/plain"}) in
  let p4 = amqp::amqp_basic_publish(h, "", "q1", "", {content_type: "text/plain"}) in
  let dq = amqp::amqp_queue_declare(h, "q1", {passive: true}) in
  let m1 = amqp::amqp_basic_get(h, "q1", {}) in
  let m2 = amqp::amqp_basic_get(h, "q1", {}) in
  let m3 = amqp::amqp_basic_get(h, "q1", {}) in
  let m4 = amqp::amqp_basic_get(h, "q1", {}) in
  let m5 = amqp::amqp_basic_get(h, "q1", {}) in
  let fa = amqp::amqp_exchange_declare(h, "fx", "fanout", {}) in
  let qa = amqp::amqp_queue_declare(h, "qa", {}) in
  let qb = amqp::amqp_queue_declare(h, "qb", {}) in
  let ba = amqp::amqp_queue_bind(h, "qa", "fx", "", {}) in
  let bb = amqp::amqp_queue_bind(h, "qb", "fx", "", {}) in
  let pf = amqp::amqp_basic_publish(h, "fx", "", "fanout msg", {content_type: "text/plain"}) in
  let ga = amqp::amqp_basic_get(h, "qa", {}) in
  let gb = amqp::amqp_basic_get(h, "qb", {}) in
  let tx = amqp::amqp_exchange_declare(h, "tx", "topic", {}) in
  let qt = amqp::amqp_queue_declare(h, "qt", {}) in
  let bt = amqp::amqp_queue_bind(h, "qt", "tx", "a.*.c", {}) in
  let pt1 = amqp::amqp_basic_publish(h, "tx", "a.b.c", "hit", {content_type: "text/plain"}) in
  let pt2 = amqp::amqp_basic_publish(h, "tx", "a.b.d", "miss", {content_type: "text/plain"}) in
  let gt = amqp::amqp_basic_get(h, "qt", {}) in
  let gt2 = amqp::amqp_basic_get(h, "qt", {}) in
  let ct = amqp::amqp_basic_consume(h, "qa", {consumer_tag: "ct1", no_ack: false}) in
  let pc = amqp::amqp_basic_publish(h, "", "qa", "live", {content_type: "text/plain"}) in
  let dl = amqp::amqp_read_delivery(h, 2000) in
  let ack = amqp::amqp_basic_ack(h, dl["delivery_tag"], false) in
  let pn = amqp::amqp_basic_publish(h, "", "qa", "requeue me", {content_type: "text/plain"}) in
  let dl2 = amqp::amqp_read_delivery(h, 2000) in
  let nk = amqp::amqp_basic_nack(h, dl2["delivery_tag"], {requeue: true}) in
  let gq = amqp::amqp_basic_get(h, "qa", {}) in
  let pb1 = amqp::amqp_basic_publish(h, "", "qb", "purge1", {content_type: "text/plain"}) in
  let pb2 = amqp::amqp_basic_publish(h, "", "qb", "purge2", {content_type: "text/plain"}) in
  let qos = amqp::amqp_basic_qos(h, 10, {}) in
  let pg = amqp::amqp_queue_purge(h, "qb") in
  let qd = amqp::amqp_queue_delete(h, "qt", {}) in
  let er = attempt(fn() => amqp::amqp_queue_declare(h, "nope", {passive: true}), e => e["code"]) in
  let cl = amqp::amqp_close(h) in
  let bad = attempt(fn() => amqp::amqp_connect({host: "127.0.0.1", port: 25701, user: "guest", password: "nope"}), e => e["code"]) in
  let v1 = verify(m1["content_type"] == "text/plain" and bytes_to_text(m1["body"]) == "hello amqp" and m1["headers"]["x-n"] == 42 and m1["headers"]["x-s"] == "v" and m1["headers"]["x-b"] == true and abs(m1["headers"]["x-f"] - 1.5) < 1e-9 and m1["headers"]["x-l"] == [1, 2] and m1["delivery_mode"] == 2 and m1["correlation_id"] == "cid-1" and m1["reply_to"] == "rq" and m1["message_id"] == "m1", "amqp props") in
  let v2 = verify(m2["body"] == bytes_from_ints([0, 1, 2, 250]) and m2["content_type"] == "application/octet-stream" and bytes_to_text(m3["body"]) == big and bytes_to_text(m4["body"]) == "" and m5 == nil, "amqp bodies") in
  let v3 = verify(dq["messages"] == 4 and q1["queue"] == "q1" and bytes_to_text(ga["body"]) == "fanout msg" and bytes_to_text(gb["body"]) == "fanout msg" and bytes_to_text(gt["body"]) == "hit" and gt2 == nil and dl["consumer_tag"] == "ct1" and bytes_to_text(dl["body"]) == "live" and bytes_to_text(gq["body"]) == "requeue me" and pg["messages"] == 2 and qd["messages"] == 0, "amqp routing/consume") in
  let v4 = verify(er == "E_AMQP" and bad == "E_AMQP" and cl == true and ct == "ct1" and qos == true and bd == true and ba == true and bb == true and bt == true, "amqp errors") in
  {ok: v1 and v2 and v3 and v4})
print("amqp-mod-ok", main())
"#.replace("__P1__", &port.to_string()).replace("25701", &port.to_string());
    let src = mk_src(p1);
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "amqp interp stderr: {ierr}\nstdout: {iout}");
    assert!(iout.contains("amqp-mod-ok{ok: true}"), "amqp stdout: {iout}");
    let src_aot = mk_src(p1b);
    let (bcode, aot_bin, berr) = build_aot(&dir, &src_aot, &[]);
    assert_eq!(bcode, 0, "amqp build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "amqp aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert!(String::from_utf8_lossy(&aout.stdout).contains("amqp-mod-ok{ok: true}"), "aot stdout: {}", String::from_utf8_lossy(&aout.stdout));
}

#[test]
fn self_hosted_kafka_module_interoperates() {
    let dir = tmp_dir("kafka");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = manifest.join("tests/fixtures/kafka_fake.py").to_str().unwrap().to_string();
    let pp = alloc_ports(2);
    let (p2, p2b) = (pp[0], pp[1]);
    let mut guard = ChildGuard::new();
    guard.spawn_py(vec![fx.clone(), p2.to_string()]);
    guard.spawn_py(vec![fx, p2b.to_string()]);
    wait_ports(&[p2, p2b], "kafka");
    let mk_src = |port: u16| r#"use "std/kafka" as kafka
main = fn() => (
  let h = kafka::kafka_connect({host: "127.0.0.1", port: 29101}) in
  let c1 = kafka::kafka_create_topic(h, "t1", 2, 1, {}) in
  let c2 = kafka::kafka_create_topic(h, "t1", 2, 1, {}) in
  let c3 = kafka::kafka_create_topic(h, "t2", nil, nil, {}) in
  let md = kafka::kafka_metadata(h, ["t1", "nope"], {}) in
  let big = fold(range(2000), "", fn(acc, i) => acc + "row-" + str(i) + "\n") in
  let pr = kafka::kafka_produce(h, "t1", 1, ["alpha", {key: "k1", value: "beta"}, bytes_from_ints([9, 8, 7])], {}) in
  let pr0 = kafka::kafka_produce(h, "t1", 1, ["fire and forget"], {acks: 0}) in
  let f1 = kafka::kafka_fetch(h, "t1", 1, 0, {}) in
  let f2 = kafka::kafka_fetch(h, "t1", 1, 2, {}) in
  let pbig = kafka::kafka_produce(h, "t2", 0, [big], {}) in
  let fbig = kafka::kafka_fetch(h, "t2", 0, 0, {}) in
  let eo = kafka::kafka_earliest_offset(h, "t1", 1) in
  let lo = kafka::kafka_latest_offset(h, "t1", 1) in
  let fe = attempt(fn() => kafka::kafka_fetch(h, "nope", 0, 0, {}), e => e["code"]) in
  let lo2 = kafka::kafka_latest_offset(h, "t2", 0) in
  let cl = kafka::kafka_close(h) in
  let v0 = verify(crc32("123456789") == 3421780262 and crc32(bytes_from_ints([1, 2, 3])) == 1438416925, "crc32 check") in
  let v1 = verify(c1["error_code"] == 0 and c2["error_code"] == 36 and c3["error_code"] == 0 and len(md["brokers"]) == 1 and md["brokers"][0]["port"] == 29101 and md["topics"][0]["name"] == "t1" and len(md["topics"][0]["partitions"]) == 2 and md["topics"][0]["partitions"][0]["leader"] == 1 and md["topics"][1]["error_code"] == 3, "kafka metadata") in
  let v2 = verify(pr["offset"] == 0 and pr["count"] == 3 and pr0["offset"] == nil and f1["high_watermark"] == 4 and len(f1["messages"]) == 4 and bytes_to_text(f1["messages"][0]["value"]) == "alpha" and bytes_to_text(f1["messages"][1]["key"]) == "k1" and bytes_to_text(f1["messages"][1]["value"]) == "beta" and f1["messages"][2]["value"] == bytes_from_ints([9, 8, 7]) and bytes_to_text(f1["messages"][3]["value"]) == "fire and forget" and f2["messages"][0]["offset"] == 2 and len(f2["messages"]) == 2 and bytes_to_text(fbig["messages"][0]["value"]) == big and eo == 0 and lo == 4 and lo2 == 1 and fe == "E_KAFKA" and kafka::kafka_error_name(3) == "UNKNOWN_TOPIC_OR_PARTITION" and cl == true, "kafka produce/fetch") in
  {ok: v0 and v1 and v2})
print("kafka-mod-ok", main())
"#.replace("29101", &port.to_string());
    let src = mk_src(p2);
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "kafka interp stderr: {ierr}\nstdout: {iout}");
    assert!(iout.contains("kafka-mod-ok{ok: true}"), "kafka stdout: {iout}");
    let src_aot = mk_src(p2b);
    let (bcode, aot_bin, berr) = build_aot(&dir, &src_aot, &[]);
    assert_eq!(bcode, 0, "kafka build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "kafka aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert!(String::from_utf8_lossy(&aout.stdout).contains("kafka-mod-ok{ok: true}"), "aot stdout: {}", String::from_utf8_lossy(&aout.stdout));
}

#[test]
fn package_registry_pack_and_remote_add_work() {
    let dir = tmp_dir("pkgreg");
    let pkg = dir.join("pkgproj");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("ail.json"), r#"{"name": "pkg", "version": "1.0.0"}"#).unwrap();
    fs::write(pkg.join("lib.ail"), "pkg_double = x => x * 2\npkg_hello = s => \"hello \" + s\n").unwrap();
    let reg = dir.join("reg");
    fs::create_dir_all(reg.join("pkg")).unwrap();
    let zip_path = reg.join("pkg/pkg-1.0.0.zip");
    let out = Command::new(bin()).current_dir(&pkg).args(["pack", zip_path.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "pack failed: {}", String::from_utf8_lossy(&out.stderr));
    let pout = String::from_utf8_lossy(&out.stdout);
    assert!(pout.contains("\"files\":2"), "pack stdout: {pout}");
    let sha_plan = write_plan(&dir, &format!("print(sha256(read_bytes({:?})))\n", zip_path.to_str().unwrap()));
    let (sc, sh_out, sh_err) = run(&["run", sha_plan.to_str().unwrap()]);
    assert_eq!(sc, 0, "sha plan stderr: {sh_err}");
    let sha = sh_out.trim().to_string();
    assert_eq!(sha.len(), 64, "sha: {sha}");
    let idx = format!(r#"{{"name": "pkg", "version": "1.0.0", "url": "pkg-1.0.0.zip", "sha256": "{sha}"}}"#);
    fs::write(reg.join("pkg/latest.json"), &idx).unwrap();
    fs::write(reg.join("pkg/1.0.0.json"), &idx).unwrap();
    let ports = alloc_ports(1);
    let port = ports[0];
    let mut guard = ChildGuard::new();
    guard.spawn_py(vec!["-m".into(), "http.server".into(), port.to_string(), "--bind".into(), "127.0.0.1".into(), "--directory".into(), reg.to_string_lossy().to_string()]);
    wait_ports(&[port], "registry");
    let base = format!("http://127.0.0.1:{port}");
    let cons = dir.join("cons");
    fs::create_dir_all(&cons).unwrap();
    let run_in = |args: &[&str]| -> (i32, String, String) {
        let o = Command::new(bin()).current_dir(&cons).args(args).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    let url = format!("{base}/pkg/pkg-1.0.0.zip");
    let (c1, o1, e1) = run_in(&["add", "pkg", &url, "--sha256", &sha]);
    assert_eq!(c1, 0, "add url failed: {e1}\n{o1}");
    assert!(o1.contains("\"alias\":\"pkg\""), "add url out: {o1}");
    let (c2, o2, e2) = run_in(&["add", "pkg2", "pkg@1.0.0", "--registry", &base]);
    assert_eq!(c2, 0, "add registry@ver failed: {e2}\n{o2}");
    let (c3, o3, e3) = run_in(&["add", "pkg3", "pkg", "--registry", &base]);
    assert_eq!(c3, 0, "add registry latest failed: {e3}\n{o3}");
    // manifest registry field (no --registry flag needed)
    let mf = cons.join("ail.json");
    let mut m: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for (k, v) in [("registry", base.as_str())] { m.insert(k.to_string(), v.to_string()); }
    // keep existing deps by simple string edit instead of full JSON round-trip
    let text = fs::read_to_string(&mf).unwrap();
    let patched = text.replacen('{', &format!("{{\"registry\":\"{}\",", base), 1);
    let _ = m;
    fs::write(&mf, patched).unwrap();
    let (c4, o4, e4) = run_in(&["add", "pkg4", "pkg"]) ;
    assert_eq!(c4, 0, "add via manifest registry failed: {e4}\n{o4}");
    let main = "use \"pkg\" as a\nuse \"pkg2\" as b\nuse \"pkg3\" as c\nuse \"pkg4\" as d\nprint(a::pkg_double(21), b::pkg_hello(\"x\"), c::pkg_double(4), d::pkg_hello(\"y\"))\n";
    fs::write(cons.join("main.ail"), main).unwrap();
    let (rc, ro, re) = run_in(&["run", "main.ail"]);
    assert_eq!(rc, 0, "consumer run failed: {re}");
    assert!(ro.contains("42hello x8hello y"), "consumer stdout: {ro}");
    let (bc, _, be) = run_in(&["add", "bad", &url, "--sha256", "0000"]);
    assert_ne!(bc, 0, "sha mismatch should fail");
    assert!(be.contains("sha256 mismatch"), "sha mismatch stderr: {be}");
    let cons2 = dir.join("cons2");
    fs::create_dir_all(&cons2).unwrap();
    let o2res = Command::new(bin()).current_dir(&cons2).args(["add", "noreg", "nosuch@1.0"]).output().unwrap();
    assert!(!o2res.status.success(), "no registry should fail");
    let ne = String::from_utf8_lossy(&o2res.stderr);
    assert!(ne.contains("no registry configured"), "no registry stderr: {ne}");
    let bad_list = Command::new(bin()).current_dir(&cons).args(["add", "x", &format!("{base}/nope")]).output().unwrap();
    assert!(!bad_list.status.success(), "404 index/add should fail");
}

struct FuzzRng(u64);
impl FuzzRng {
    fn new(seed: u64) -> FuzzRng { FuzzRng(seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xDEADBEEFCAFEBABE) }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 17
    }
    fn pick(&mut self, n: usize) -> usize { (self.next() % (n.max(1) as u64)) as usize }
}

struct FuzzGen {
    rng: FuzzRng,
    ints: Vec<String>,
    strs: Vec<String>,
    bools: Vec<String>,
    lists: Vec<String>,
    maps: Vec<String>,
}

impl FuzzGen {
    fn new(seed: u64) -> FuzzGen {
        FuzzGen { rng: FuzzRng::new(seed), ints: Vec::new(), strs: Vec::new(), bools: Vec::new(), lists: Vec::new(), maps: Vec::new() }
    }
    fn g_int(&mut self, d: usize) -> String {
        if d == 0 || self.rng.pick(100) < 18 {
            if !self.ints.is_empty() && self.rng.pick(2) == 0 { return self.ints[self.rng.pick(self.ints.len())].clone(); }
            return format!("{}", self.rng.pick(9));
        }
        match self.rng.pick(13) {
            0 => { let a = self.g_int(d - 1); let b = self.g_int(d - 1); format!("({a} + {b})") }
            1 => { let a = self.g_int(d - 1); let b = self.g_int(d - 1); format!("({a} - {b})") }
            2 => { let a = self.g_int(d - 1); let b = self.g_int(d - 1); format!("(({a} * {b}) % 997)") }
            3 => { let a = self.g_int(d - 1); let k = 1 + self.rng.pick(7); format!("floor({a} / {k})") }
            4 => { let a = self.g_int(d - 1); let k = 2 + self.rng.pick(7); format!("({a} % {k})") }
            5 => { let a = self.g_str(d - 1); format!("len({a})") }
            6 => { let a = self.g_list(d - 1); format!("sum({a})") }
            7 => {
                let sub = self.g_int(d - 1); let a = self.g_int(d - 1); let b = self.g_int(d - 1); let c = self.g_int(d - 1);
                format!("when {sub} {{ 0 => {a}, 1 => {b}, v if v > 5 => v - 1, _ => {c} + 1 }}")
            }
            8 => { let a = self.g_int(d - 1); let b = self.g_int(d - 1); format!("(let t = {a} in t + {b})") }
            9 => { let a = self.g_int(d - 1); format!("loop_while(0, fn(i) => i < 3, fn(i) => i + 1 + (abs({a}) % 5))") }
            10 => "fold_while(range(0, 4), 0, fn(acc, x) => when x { 3 => stop(acc + 1), _ => continue(acc + x) })".to_string(),
            11 => { let l = self.g_list(d - 1); let a = self.g_int(d - 1); format!("sum(map({l}, fn(x: number) => x + ({a} % 3)))") }
            _ => { let l = self.g_list(d - 1); format!("sum(filter({l}, fn(x) => x % 2 == 0))") }
        }
    }
    fn g_str(&mut self, d: usize) -> String {
        if d == 0 || self.rng.pick(100) < 22 {
            if !self.strs.is_empty() && self.rng.pick(2) == 0 { return self.strs[self.rng.pick(self.strs.len())].clone(); }
            return ["\"a\"", "\"bc\"", "\" hello \"", "\"x,y\""][self.rng.pick(4)].to_string();
        }
        match self.rng.pick(8) {
            0 => { let a = self.g_str(d - 1); format!("upper({a})") }
            1 => { let a = self.g_str(d - 1); format!("lower({a})") }
            2 => { let a = self.g_str(d - 1); format!("trim({a})") }
            3 => { let a = self.g_str(d - 1); let b = self.g_str(d - 1); format!("({a} + {b})") }
            4 => { let a = self.g_int(d - 1); format!("str({a})") }
            5 => { let a = self.g_str(d - 1); format!("replace({a}, \"a\", \"z\")") }
            6 => { let a = self.g_int(d - 1); format!("join(\"-\", [\"p\", {a}])") }
            _ => { let sub = self.g_str(d - 1); let b = self.g_str(d - 1); format!("when {sub} {{ \"a\" => \"A\", \"bc\" => \"B\", _ => {b} }}") }
        }
    }
    fn g_bool(&mut self, d: usize) -> String {
        if d == 0 {
            let a = self.g_int(0); let b = self.g_int(0);
            return format!("({a} < {b})");
        }
        match self.rng.pick(6) {
            0 => { let a = self.g_int(d - 1); let b = self.g_int(d - 1); format!("({a} == {b})") }
            1 => { let a = self.g_int(d - 1); let b = self.g_int(d - 1); format!("({a} < {b})") }
            2 => { let a = self.g_bool(d - 1); let b = self.g_bool(d - 1); format!("({a} and {b})") }
            3 => { let a = self.g_bool(d - 1); let b = self.g_bool(d - 1); format!("({a} or {b})") }
            4 => { let a = self.g_str(d - 1); format!("startswith({a}, \"a\")") }
            _ => { let a = self.g_str(d - 1); format!("contains({a}, \"b\")") }
        }
    }
    fn g_list(&mut self, d: usize) -> String {
        if d == 0 || self.rng.pick(100) < 30 {
            if !self.lists.is_empty() && self.rng.pick(2) == 0 { return self.lists[self.rng.pick(self.lists.len())].clone(); }
            let k = 2 + self.rng.pick(3); let add = self.rng.pick(4);
            return format!("map(range(0, {k}), fn(x) => x + {add})");
        }
        match self.rng.pick(9) {
            0 => { let l = self.g_list(d - 1); let a = self.g_int(d - 1); format!("map({l}, fn(x) => x * 2 + ({a} % 3))") }
            1 => { let l = self.g_list(d - 1); format!("filter({l}, fn(x) => x % 2 == 0)") }
            2 => { let l = self.g_list(d - 1); format!("sort({l})") }
            3 => { let l = self.g_list(d - 1); format!("uniq({l})") }
            4 => { let l = self.g_list(d - 1); format!("rev({l})") }
            5 => { let l = self.g_list(d - 1); format!("slice({l}, 0, 2)") }
            6 => { let a = self.g_list(d - 1); let b = self.g_list(d - 1); format!("flat_map([{a}, {b}], fn(x) => x)") }
            7 => { let l = self.g_list(d - 1); let a = self.g_int(d - 1); format!("map({l}, fn(x) => x + ({a} % 4))") }
            _ => { let a = self.g_int(d - 1); let b = self.g_int(d - 1); let c = self.g_int(d - 1); format!("[{a}, {b}, {c}]") }
        }
    }
    fn g_map(&mut self, d: usize) -> String {
        if d == 0 || self.rng.pick(100) < 40 {
            if !self.maps.is_empty() && self.rng.pick(2) == 0 { return self.maps[self.rng.pick(self.maps.len())].clone(); }
            let a = self.g_int(0); let b = self.g_int(0);
            return format!("{{\"a\": {a}, \"b\": {b}}}");
        }
        match self.rng.pick(4) {
            0 => { let m = self.g_map(d - 1); let a = self.g_int(d - 1); format!("put({m}, \"c\", {a})") }
            1 => { let m = self.g_map(d - 1); let a = self.g_int(d - 1); format!("put({m}, \"a\", {a})") }
            2 => { let m = self.g_map(d - 1); let a = self.g_int(d - 1); format!("merge({m}, {{\"z\": {a}}})") }
            _ => { let k = self.rng.pick(9); let a = self.g_int(d - 1); let b = self.g_int(d - 1); format!("{{\"k{k}\": {a}, \"k2\": {b}}}") }
        }
    }
    fn gen_plan(seed: u64) -> String {
        let mut g = FuzzGen::new(seed);
        let mut lines: Vec<String> = Vec::new();
        let n = 6 + g.rng.pick(3);
        let mut last_kind = 0usize;
        for i in 0..n {
            let kind = if i < 2 { g.rng.pick(2) } else { g.rng.pick(5) };
            let dep = 2 + g.rng.pick(2);
            let (name, expr) = match kind {
                0 => { let e = g.g_int(dep); let nm = format!("v{i}"); g.ints.push(nm.clone()); (nm, e) }
                1 => { let e = g.g_str(dep); let nm = format!("v{i}"); g.strs.push(nm.clone()); (nm, e) }
                2 => { let e = g.g_bool(2); let nm = format!("v{i}"); g.bools.push(nm.clone()); (nm, e) }
                3 => { let e = g.g_list(dep); let nm = format!("v{i}"); g.lists.push(nm.clone()); (nm, e) }
                _ => { let e = g.g_map(dep); let nm = format!("v{i}"); g.maps.push(nm.clone()); (nm, e) }
            };
            last_kind = kind;
            lines.push(format!("{name} = {expr}"));
        }
        let last = match last_kind {
            0 => g.ints.last().cloned().unwrap(),
            1 => g.strs.last().cloned().unwrap(),
            2 => g.bools.last().cloned().unwrap(),
            3 => g.lists.last().cloned().unwrap(),
            _ => g.maps.last().cloned().unwrap(),
        };
        lines.push(format!("print(\"fz\", json({last}))"));
        lines.join("\n") + "\n"
    }
}

#[test]
fn aot_compiler_fuzz_random_plans_match_interp() {
    let dir = tmp_dir("aotfuzz");
    for seed in 1u64..=64 {
        let src = FuzzGen::gen_plan(seed);
        let plan = write_plan(&dir, &src);
        let (ic, io, ie) = run(&["run", plan.to_str().unwrap()]);
        assert_eq!(ic, 0, "fuzz seed {seed} interp failed: {ie}\n{src}");
        assert!(io.contains("fz"), "fuzz seed {seed} interp stdout: {io}\n{src}");
        let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
        assert_eq!(bc, 0, "fuzz seed {seed} AOT build failed: {be}\n{src}");
        let out = Command::new(&aot_bin).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "fuzz seed {seed} AOT run failed: {}\n{src}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout), io, "fuzz seed {seed} interp/AOT output mismatch\n{src}");
    }
}

#[test]
fn static_checks_v7_lambda_param_hints_and_get_inference() {
    let dir = tmp_dir("sc7");
    let cases: Vec<(&str, &str)> = vec![
        ("xs: list<string> = split(\"a,b\", \",\")\nr = map(xs, fn(x) => when x { 1 => \"n\", _ => \"s\" })\n", "when arm 1 can never match: subject is string"),
        ("m: map<string, number> = {\"a\": 1}\nk = \"a\" + \"\"\nbad: string = get(m, k)\n", "contract string wants string, expression is number"),
        ("v = get({\"a\": 1, \"b\": 2}, \"a\")\nbad: string = v\n", "contract string wants string, expression is number"),
        ("n = loop_while(0, fn(i) => i < 3, fn(i) => when i { \"x\" => 0, _ => 1 })\n", "when arm 1 can never match: subject is number"),
        ("m: map<string, number> = {\"a\": 1}\nbad: string = get_or(m, \"a\" + \"\", 0)\n", "contract string wants string, expression is number"),
        ("xs: list<number> = [1, 2]\nr = sum(map(xs, fn(x) => when x { \"a\" => 1, _ => 2 }))\n", "when arm 1 can never match: subject is number"),
        ("r = fold([1, 2, 3], \"x\", fn(acc, x) => when acc { 1 => \"a\", _ => \"b\" })\nbad: number = r\n", "when arm 1 can never match: subject is string"),
    ];
    for (i, (src, want)) in cases.iter().enumerate() {
        let plan = write_plan(&dir, src);
        let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
        let combined = format!("{out}{err}");
        assert_eq!(code, 15, "case {i} should be E_STATIC: {combined}");
        assert!(combined.contains("E_STATIC") && combined.contains(want), "case {i}: expected {want:?} in {combined}");
    }
    let pos = "xs: list<string> = split(\"a,b\", \",\")\nm: map<string, number> = {\"a\": 1, \"b\": 2}\nk = \"a\" + \"\"\nn = get(m, k)\nr = map(xs, fn(x) => when x { \"a\" => n, _ => len(x) })\ns = get({\"a\": 1, \"b\": 2}, \"a\")\nt = loop_while(0, fn(i) => i < 3, fn(i) => when i { 0 => i + 1, _ => i + 2 })\nprint(json([n, r, s, t]))\n";
    let plan = write_plan(&dir, pos);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "positive interp failed: {err}");
    assert!(out.contains("[1,[1,1],1,3]"), "positive stdout: {out}");
    let (bc, aot_bin, be) = build_aot(&dir, pos, &[]);
    assert_eq!(bc, 0, "positive AOT build failed: {be}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "positive AOT stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout), out, "positive interp/AOT mismatch");
}

#[test]
fn cross_process_shared_state_sqlite_is_atomic_and_locked() {
    let dir = tmp_dir("shstate");
    let db = dir.join("state.db");
    let db_s = db.to_str().unwrap().to_string();
    let basic_src = r#"p = "__DB__"
r = seq([
  fn() => shared_state_set(p, "a", 1),
  fn() => shared_state_set(p, "b", "hi"),
  fn() => shared_state_update(p, "a", 0, fn(old) => old + 10),
  fn() => shared_state_incr(p, "cnt", 2),
  fn() => shared_state_incr(p, "cnt", 3),
  fn() => shared_state_get(p, "a"),
  fn() => shared_state_get(p, "nope"),
  fn() => shared_state_list(p, ""),
  fn() => shared_state_delete(p, "a"),
  fn() => shared_state_delete(p, "a"),
  fn() => shared_state_list(p, "c")
])
ok = verify(r[0]["created"] and r[0]["prev"] == nil and r[1]["prev"] == nil and r[2]["prev"] == 1 and r[2]["value"] == 11 and r[3] == 2 and r[4] == 5 and r[5] == 11 and r[6] == nil and r[7]["a"] == 11 and r[7]["b"] == "hi" and r[7]["cnt"] == 5 and r[8] and not r[9] and r[10]["cnt"] == 5 and not has(r[10], "a"), "basic shared state")
print("sh-basic", ok)
"#.replace("__DB__", &db_s);
    let plan = write_plan(&dir, &basic_src);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "basic interp failed: {err}");
    assert!(out.contains("sh-basictrue"), "basic stdout: {out}");
    let header = fs::read(&db).unwrap();
    assert!(header.starts_with(b"SQLite format 3\0"), "db file is not SQLite: {:?}", &header[..header.len().min(16)]);
    assert!(dir.join("state.db.lock").exists(), "lock file missing");
    // AOT parity on a fresh database
    let db2 = dir.join("state_aot.db");
    let aot_src = basic_src.replace(&db_s, db2.to_str().unwrap());
    let aot_plan = write_plan(&dir, &aot_src);
    let (icode, iout, ierr) = run(&["run", aot_plan.to_str().unwrap()]);
    assert_eq!(icode, 0, "aot-parity interp failed: {ierr}");
    let db3 = dir.join("state_aot_bin.db");
    let aot_bin_src = basic_src.replace(&db_s, db3.to_str().unwrap());
    let (bcode, aot_bin, berr) = build_aot(&dir, &aot_bin_src, &[]);
    assert_eq!(bcode, 0, "aot build failed: {berr}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "aot run failed: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "interp/AOT stdout mismatch");
    // Multiple processes contending: increments + transactions must not lose updates
    let conc_path = dir.join("conc.ail");
    let conc_src = r#"p = "__DB__"
a = fold(range(0, 20), 0, fn(acc, i) => shared_state_incr(p, "n", 1))
b = fold(range(0, 10), 0, fn(acc, i) => shared_state_tx(p, fn(st) => {state: put(st, "tx", get_or(st, "tx", 0) + 1), result: get_or(st, "tx", 0)})["result"])
print("worker", a, b)
"#.replace("__DB__", &db_s);
    fs::write(&conc_path, &conc_src).unwrap();
    let mut kids = Vec::new();
    for _ in 0..4 {
        kids.push(Command::new(bin()).args(["run", conc_path.to_str().unwrap()]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap());
    }
    for k in kids {
        let o = k.wait_with_output().unwrap();
        assert!(o.status.success(), "worker failed: {}", String::from_utf8_lossy(&o.stderr));
    }
    let fin_src = r#"p = "__DB__"
print(json([shared_state_get(p, "n"), shared_state_get(p, "tx")]))
"#.replace("__DB__", &db_s);
    let fin = write_plan(&dir, &fin_src);
    let (fc, fo, fe) = run(&["run", fin.to_str().unwrap()]);
    assert_eq!(fc, 0, "final read failed: {fe}");
    assert!(fo.contains("[80,40]"), "expected n=80 tx=40 after 4 processes, got: {fo}");
    // Cross-process wait: child waits for a key the parent sets
    let wait_path = dir.join("wait.ail");
    fs::write(&wait_path, format!("p = {:?}\nr = shared_state_wait(p, \"go\", fn(v) => v == \"yes\", 3000)\nprint(json(r))\n", db_s)).unwrap();
    let child = Command::new(bin()).args(["run", wait_path.to_str().unwrap()]).stdout(std::process::Stdio::piped()).spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(150));
    let set_path = write_plan(&dir, &format!("p = {:?}\nprint(shared_state_set(p, \"go\", \"yes\")[\"created\"])\n", db_s));
    let (sc, so, se) = run(&["run", set_path.to_str().unwrap()]);
    assert_eq!(sc, 0, "setter failed: {se}");
    assert!(so.contains("true"), "setter stdout: {so}");
    let co = child.wait_with_output().unwrap();
    assert!(co.status.success(), "waiter failed: {}", String::from_utf8_lossy(&co.stderr));
    let cso = String::from_utf8_lossy(&co.stdout);
    assert!(cso.contains("\"ok\":true") && cso.contains("\"value\":\"yes\""), "wait stdout: {cso}");
    // Wait timeout returns ok=false, no error
    let to_src = format!("p = {:?}\nr = shared_state_wait(p, \"never\", fn(v) => v != nil, 60)\nprint(json(r))\n", db_s);
    let to_plan = write_plan(&dir, &to_src);
    let (tc, to_out, te) = run(&["run", to_plan.to_str().unwrap()]);
    assert_eq!(tc, 0, "timeout wait failed: {te}");
    assert!(to_out.contains("\"ok\":false") && to_out.contains("\"value\":null"), "timeout stdout: {to_out}");
    // Reentrant tx callback on the same path errors instead of deadlocking
    let re_src = format!("p = {:?}\nr = shared_state_tx(p, fn(st) => {{state: put(st, \"x\", 1), result: shared_state_get(p, \"go\")}})\nprint(r[\"result\"])\n", db_s);
    let re_plan = write_plan(&dir, &re_src);
    let (rc, ro, rerr) = run(&["run", re_plan.to_str().unwrap()]);
    assert_ne!(rc, 0, "reentrant tx should fail: {ro}");
    assert!(rerr.contains("E_DB") && rerr.contains("reentrant"), "reentrant stderr: {rerr}");
}

#[test]
fn http_proxy_absolute_connect_auth_env_and_no_proxy() {
    let dir = tmp_dir("httpproxy");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let pp = alloc_ports(4);
    let (p1, p2, p3, p4) = (pp[0], pp[1], pp[2], pp[3]);
    let mut children = ChildGuard::new();
    children.spawn_py(vec![fx("proxy_fake.py"), p1.to_string()]);
    children.spawn_py(vec![fx("proxy_fake.py"), p2.to_string(), "Basic dXNlcjpwYXNz".into()]);
    children.spawn_py(vec![fx("https_server.py"), p3.to_string(), fx("tls_cert.pem"), fx("tls_key.pem")]);
    let webdir = dir.join("web");
    fs::create_dir_all(&webdir).unwrap();
    fs::write(webdir.join("hello.txt"), "direct").unwrap();
    children.spawn_py(vec!["-m".into(), "http.server".into(), p4.to_string(), "--bind".into(), "127.0.0.1".into(), "--directory".into(), webdir.to_string_lossy().to_string()]);
    wait_ports(&[p1, p2, p3, p4], "proxy fixtures");
    let dl = dir.join("dl.txt");
    let mk_plan = |dlp: &str| format!(r#"r1 = http_get("http://example.invalid/hello", {{proxy: "http://127.0.0.1:{p1}"}})
r2 = http_get("http://example.invalid/hello", {{proxy: "http://user:pass@127.0.0.1:{p2}"}})
r3 = http_get("http://example.invalid/hello", {{proxy: "http://user:bad@127.0.0.1:{p2}"}})
r4 = http_get("https://127.0.0.1:{p3}/hello", {{verify_tls: false, proxy: "http://127.0.0.1:{p1}"}})
d = http_download("https://127.0.0.1:{p3}/hello", "{dlp}", {{verify_tls: false, proxy: "http://127.0.0.1:{p1}"}})
ok = verify(r1["status"] == 200 and contains(r1["body"], "proxied GET /hello") and r1["headers"]["x-proxy-host"] == "example.invalid" and r2["status"] == 200 and contains(r2["body"], "auth=Basic dXNlcjpwYXNz") and r3["status"] == 407 and r4["status"] == 200 and r4["body"] == "hello tls" and d["status"] == 200 and read_file(d["path"]) == "hello tls", "proxy paths")
print("proxy-ok", ok)
"#);
    let src = mk_plan(dl.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "proxy interp failed: {err}");
    assert!(out.contains("proxy-oktrue"), "proxy stdout: {out}");
    let dl2 = dir.join("dl_aot.txt");
    fs::remove_file(&dl2).ok();
    let aot_src = mk_plan(dl2.to_str().unwrap());
    let (bcode, aot_bin, berr) = build_aot(&dir, &aot_src, &[]);
    assert_eq!(bcode, 0, "proxy AOT build failed: {berr}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "proxy AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert!(String::from_utf8_lossy(&ao.stdout).contains("proxy-oktrue"), "proxy AOT stdout: {}", String::from_utf8_lossy(&ao.stdout));
    // env HTTP_PROXY + NO_PROXY + proxy:false override
    let env_plan = write_plan(&dir, &format!(r#"a = http_get("http://example.invalid/hello")
b = http_get("http://127.0.0.1:{p4}/hello.txt")
print("env", a["status"], contains(a["body"], "proxied GET /hello"), b["body"])
"#));
    let o = Command::new(bin()).env("HTTP_PROXY", format!("http://127.0.0.1:{p1}")).env("http_proxy", format!("http://127.0.0.1:{p1}")).env_remove("ALL_PROXY").env_remove("all_proxy").env("NO_PROXY", "127.0.0.1,localhost").env_remove("no_proxy").args(["run", env_plan.to_str().unwrap()]).output().unwrap();
    assert!(o.status.success(), "env proxy stderr: {}", String::from_utf8_lossy(&o.stderr));
    let eo = String::from_utf8_lossy(&o.stdout);
    assert!(eo.contains("env200truedirect"), "env proxy stdout: {eo}");
    let off_plan = write_plan(&dir, r#"a = attempt(fn() => http_get("http://example.invalid/hello", {proxy: false}), e => e["code"])
print("off", a)
"#);
    let o2 = Command::new(bin()).env("HTTP_PROXY", format!("http://127.0.0.1:{p1}")).env_remove("ALL_PROXY").env_remove("all_proxy").env("NO_PROXY", "").args(["run", off_plan.to_str().unwrap()]).output().unwrap();
    assert!(o2.status.success(), "proxy:false stderr: {}", String::from_utf8_lossy(&o2.stderr));
    let eo2 = String::from_utf8_lossy(&o2.stdout);
    assert!(eo2.contains("offE_HTTP"), "proxy:false should bypass proxy and fail DNS: {eo2}");
}

#[test]
fn tcp_serve_framework_errors_workers_and_aot_parity() {
    use std::io::{Read as IoRead, Write as IoWrite};
    let dir = tmp_dir("tcpserve");
    let pp = alloc_ports(4);
    let (p1, p2, p3, p4) = (pp[0], pp[1], pp[2], pp[3]);
    let handler = r#"h = conn => (
  let line = loop_while({data: "", done: false}, fn(s) => not s["done"], fn(s) => (
    let r = net_read(conn, 256) in
    when r {
      b: bytes => (
        let txt = s["data"] + bytes_to_text_lossy(b) in
        when (contains(txt, "\n")) { true => {data: txt, done: true}, false => {data: txt, done: len(b) == 0} }
      ),
      _ => {data: s["data"], done: true}
    }
  )) in
  net_write(conn, upper(trim(line["data"])) + "!")
)"#;
    let spawn_server = |port: u16, extra_opts: &str, handler_src: &str, dir: &PathBuf| -> ProcGuard {
        let src = format!("use \"std/tcp_server\" as ts\n{handler_src}\nr = ts::tcp_serve({port}, h, {{{extra_opts}}})\nprint(json(r))\n");
        let path = dir.join(format!("srv_{port}.ail"));
        fs::write(&path, src).unwrap();
        ProcGuard::new(Command::new(bin()).args(["run", path.to_str().unwrap()]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap())
    };
    let check_started = |srv: &mut ProcGuard, port: u16| {
        wait_listen_proc(port);
        if let Some((st, se)) = srv.exited_early() { panic!("server on {port} exited early {st:?}: {se}"); }
    };
    let _roundtrip = |port: u16, req: &'static [u8]| -> Vec<u8> {
        let mut st = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        st.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
        st.write_all(req).unwrap();
        let mut buf = Vec::new();
        let _ = st.read_to_end(&mut buf);
        buf
    };
    // 1. basic 3 concurrent clients, max_workers=2
    let mut srv = spawn_server(p1, "max_connections: 3, timeout_ms: 5000, max_workers: 2", handler, &dir);
    check_started(&mut srv, p1);
    let reqs: &[&'static [u8]] = &[b"hello\n", b"world\n", b"ail\n"];
    let t0 = std::time::Instant::now();
    let mut handles = Vec::new();
    for m in reqs.iter() {
        let m = *m;
        handles.push(std::thread::spawn(move || -> Result<Vec<u8>, String> {
            let start = std::time::Instant::now();
            loop {
                match std::net::TcpStream::connect(("127.0.0.1", p1)) {
                    Ok(mut st) => {
                        st.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
                        st.write_all(m).unwrap();
                        let mut buf = Vec::new();
                        let _ = st.read_to_end(&mut buf);
                        return Ok(buf);
                    }
                    Err(e) => {
                        if start.elapsed() > std::time::Duration::from_secs(2) { return Err(format!("{e} after {:?}", t0.elapsed())); }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                }
            }
        }));
    }
    let outs: Vec<Vec<u8>> = handles.into_iter().map(|h| match h.join().unwrap() { Ok(v) => v, Err(e) => panic!("client error: {e}") }).collect();
    assert_eq!(outs[0], b"HELLO!", "reply 1: {:?}", String::from_utf8_lossy(&outs[0]));
    assert_eq!(outs[1], b"WORLD!", "reply 2: {:?}", String::from_utf8_lossy(&outs[1]));
    assert_eq!(outs[2], b"AIL!", "reply 3: {:?}", String::from_utf8_lossy(&outs[2]));
    let so = srv.finish();
    assert!(so.status.success(), "server 1 failed: {}", String::from_utf8_lossy(&so.stderr));
    let so_t = String::from_utf8_lossy(&so.stdout).to_string();
    assert!(so_t.contains("\"connections\":3") && so_t.contains("\"errors\":0") && so_t.contains("\"stopped\":true"), "server 1 stdout: {so_t}");
    // 2. handler errors are caught and counted
    let bad_handler = r#"h = conn => (
  let r = net_read(conn, 256) in
  when (contains(bytes_to_text_lossy(r), "bad")) { true => fail("boom", "net"), false => net_write(conn, "OK!") }
)"#;
    let mut srv2 = spawn_server(p2, "max_connections: 3, timeout_ms: 5000", bad_handler, &dir);
    check_started(&mut srv2, p2);
    let b1 = std::thread::spawn(move || roundtrip_server(p2, b"bad\n"));
    let b2 = std::thread::spawn(move || roundtrip_server(p2, b"good\n"));
    let b3 = std::thread::spawn(move || roundtrip_server(p2, b"ok\n"));
    let r1 = b1.join().unwrap();
    assert_eq!(b2.join().unwrap(), b"OK!");
    assert_eq!(b3.join().unwrap(), b"OK!");
    assert!(r1.is_empty(), "failing handler should close: {:?}", String::from_utf8_lossy(&r1));
    let so2 = srv2.finish();
    let so2_t = String::from_utf8_lossy(&so2.stdout).to_string();
    assert!(so2_t.contains("\"connections\":3") && so2_t.contains("\"errors\":1") && so2_t.contains("boom"), "server 2 stdout: {so2_t}");
    // 3. max_workers=1 forces backpressure (3 handlers sleeping 40ms => >= ~100ms)
    let slow_handler = r#"h = conn => (
  let r = net_read(conn, 256) in
  let _ = sleep_ms(40) in
  net_write(conn, "SLOW!")
)"#;
    let mut srv3 = spawn_server(p3, "max_connections: 3, timeout_ms: 5000, max_workers: 1", slow_handler, &dir);
    check_started(&mut srv3, p3);
    let t0 = std::time::Instant::now();
    let hs: Vec<_> = (0..3).map(|_| std::thread::spawn(move || roundtrip_server(p3, b"x\n"))).collect();
    for h in hs { assert_eq!(h.join().unwrap(), b"SLOW!"); }
    let elapsed = t0.elapsed();
    assert!(elapsed.as_millis() >= 90, "expected backpressure >= 90ms, got {elapsed:?}");
    let so3 = srv3.finish();
    let so3_t = String::from_utf8_lossy(&so3.stdout).to_string();
    assert!(so3_t.contains("\"connections\":3") && so3_t.contains("\"errors\":0"), "server 3 stdout: {so3_t}");
    // 4. ephemeral port + timeout stop + AOT parity (fixed port for exact stdout comparison)
    let to_src = format!("use \"std/tcp_server\" as ts\n{handler}\nr = ts::tcp_serve(0, h, {{timeout_ms: 120}})\nprint(json(r))\n");
    let to_plan = write_plan(&dir, &to_src);
    let (tc, to_out, te) = run(&["run", to_plan.to_str().unwrap()]);
    assert_eq!(tc, 0, "ephemeral server failed: {te}");
    assert!(to_out.contains("\"connections\":0") && to_out.contains("\"errors\":0") && to_out.contains("\"stopped\":true"), "ephemeral stdout: {to_out}");
    let pv: u16 = to_out.split("\"port\":").nth(1).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|d| d.parse().ok()).unwrap_or(0);
    assert!(pv > 1024, "ephemeral port not reported: {to_out}");
    let fixed_src = format!("use \"std/tcp_server\" as ts\n{handler}\nr = ts::tcp_serve({p4}, h, {{timeout_ms: 120}})\nprint(json(r))\n");
    let fixed_plan = write_plan(&dir, &fixed_src);
    let (fc, fi_out, fe) = run(&["run", fixed_plan.to_str().unwrap()]);
    assert_eq!(fc, 0, "fixed server interp failed: {fe}");
    let (bc, aot_bin, be) = build_aot(&dir, &fixed_src, &[]);
    assert_eq!(bc, 0, "tcp_serve AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "tcp_serve AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), fi_out, "tcp_serve interp/AOT stdout mismatch");
}

fn roundtrip_server(port: u16, req: &[u8]) -> Vec<u8> {
    use std::io::{Read as IoRead, Write as IoWrite};
    let mut st = connect_retry(port);
    st.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
    st.write_all(req).unwrap();
    let mut buf = Vec::new();
    let _ = st.read_to_end(&mut buf);
    buf
}

struct ProcGuard(Option<std::process::Child>);
impl ProcGuard {
    fn new(c: std::process::Child) -> ProcGuard { ProcGuard(Some(c)) }
    fn finish(mut self) -> std::process::Output {
        let c = self.0.take().unwrap();
        c.wait_with_output().unwrap()
    }
    fn exited_early(&mut self) -> Option<(std::process::ExitStatus, String)> {
        let c = self.0.as_mut()?;
        match c.try_wait().unwrap() {
            Some(st) => {
                let mut se = String::new();
                use std::io::Read;
                if let Some(mut e) = c.stderr.take() { let _ = e.read_to_string(&mut se); }
                Some((st, se))
            }
            None => None,
        }
    }
}
impl Drop for ProcGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() { let _ = c.kill(); let _ = c.wait(); }
    }
}

fn connect_retry(port: u16) -> std::net::TcpStream {
    let start = std::time::Instant::now();
    loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(s) => return s,
            Err(e) => {
                if start.elapsed() > std::time::Duration::from_secs(3) {
                    let hexp = format!(":{:04X}", port);
                    let tcp = fs::read_to_string("/proc/net/tcp").unwrap_or_default();
                    let hits: Vec<String> = tcp.lines().filter(|l| l.contains(&hexp)).map(|l| l.trim().to_string()).collect();
                    panic!("connect {port}: {e}; /proc/net/tcp hits: {hits:?}");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

fn wait_listen_proc(port: u16) {
    let needle = format!(":{:04X} 00000000:0000 0A", port);
    let start = std::time::Instant::now();
    loop {
        let tcp = fs::read_to_string("/proc/net/tcp").unwrap_or_default();
        if tcp.lines().any(|l| l.contains(&needle)) { return; }
        if start.elapsed() > std::time::Duration::from_secs(5) { panic!("port {port} never started listening"); }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn packet_codecs_and_raw_socket_support() {
    let dir = tmp_dir("packets");
    let src = r#"c = checksum16(bytes_from_ints([69, 0, 0, 115, 0, 0, 64, 0, 64, 17, 0, 0, 192, 168, 0, 1, 192, 168, 0, 199]))
u0 = udp_packet_build({src_port: 1234, dst_port: 5678, payload: "hi", src: "192.168.0.1", dst: "192.168.0.199"})
p = ipv4_packet_build({src: "192.168.0.1", dst: "192.168.0.199", protocol: "udp", ttl: 64, id: 4660, payload: u0})
ip = ipv4_packet_parse(p)
u = udp_packet_parse(ip["payload"])
ic = icmp_echo_build({id: 7, seq: 3, payload: "ping"})
icp = icmp_packet_parse(ic)
icr = icmp_packet_parse(icmp_echo_build({type: "echo_reply", id: 9, seq: 2, payload: "pong"}))
bad = attempt(fn() => ipv4_packet_parse(bytes_from_ints([69, 0])), e => e["code"] == "E_NET")
raw = attempt(fn() => raw_socket_open({protocol: "icmp"}), e => e["msg"])
closed = when raw { n: number => raw_close(n), _ => false }
rawkind = when raw { n: number => "handle", s: string => s, _ => "unknown" }
ok = verify(c == 47201 and ip["version"] == 4 and ip["header_len"] == 20 and ip["ttl"] == 64 and ip["protocol"] == 17 and ip["id"] == 4660 and ip["checksum_ok"] and ip["src"] == "192.168.0.1" and ip["dst"] == "192.168.0.199" and ip["total_len"] == len(p) and u["src_port"] == 1234 and u["dst_port"] == 5678 and u["length"] == 10 and bytes_to_text_lossy(u["payload"]) == "hi" and icp["type"] == 8 and icp["type_name"] == "echo_request" and icp["id"] == 7 and icp["seq"] == 3 and icp["checksum_ok"] and bytes_to_text_lossy(icp["payload"]) == "ping" and icr["type"] == 0 and icr["type_name"] == "echo_reply" and icr["id"] == 9 and icr["seq"] == 2 and icr["checksum_ok"] and bad, "packets")
print("pkt-ok", ok, rawkind)
"#;
    let plan = write_plan(&dir, src);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "packet interp failed: {err}");
    assert!(out.contains("pkt-oktrue"), "packet stdout: {out}");
    let handled = out.contains("pkttrue") || out.contains("pkt-oktrue handle");
    assert!(handled || out.contains("permission denied") || out.contains("CAP_NET_RAW") || out.contains("not supported"), "raw result unexpected: {out}");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "packet AOT build failed: {berr}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "packet AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), out, "packet interp/AOT mismatch");
}

#[test]
fn systemd_unit_generation_and_service_cli() {
    let dir = tmp_dir("systemdunit");
    let src = r##"u1 = systemd_unit({name: "my-app", binary: "/opt/bin/my app", args: ["serve", "hello world", "50%"], workdir: "/srv/app", env: {B: "two words", A: "1"}, restart: "always", restart_sec: 10, user: "svc", group: "svc", after: ["network-online.target", "time-sync.target"], wanted_by: "multi-user.target", env_file: "/etc/app.env"})
u2 = systemd_unit({name: "run-plan", plan: "/opt/plans/x.ail", description: "My plan"})
u3 = systemd_unit({name: "raw", command: "/usr/bin/echo hi"})
bad = attempt(fn() => systemd_unit({name: "x"}), e => e["code"])
badname = attempt(fn() => systemd_unit({name: "bad name!", command: "/bin/true"}), e => e["code"])
ok = verify(
  contains(u1, "# Generated by AIL systemd_unit")
  and contains(u1, "[Unit]") and contains(u1, "Description=AIL service my-app") and contains(u1, "After=network-online.target time-sync.target")
  and contains(u1, "[Service]") and contains(u1, "Type=simple")
  and contains(u1, "ExecStart=\"/opt/bin/my app\" serve \"hello world\" \"50%%\"")
  and contains(u1, "WorkingDirectory=/srv/app") and contains(u1, "User=svc") and contains(u1, "Group=svc")
  and contains(u1, "EnvironmentFile=/etc/app.env")
  and contains(u1, "Environment=\"A=1\"") and contains(u1, "Environment=\"B=two words\"")
  and contains(u1, "Restart=always") and contains(u1, "RestartSec=10")
  and contains(u1, "[Install]") and contains(u1, "WantedBy=multi-user.target")
  and contains(u2, "run /opt/plans/x.ail") and contains(u2, "Description=My plan") and contains(u2, "WantedBy=default.target") and contains(u2, "Restart=on-failure")
  and contains(u3, "ExecStart=/usr/bin/echo hi")
  and bad == "E_TYPE" and badname == "E_TYPE", "unit")
print("unit-ok", ok)
"##;
    let plan = write_plan(&dir, src);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "unit interp failed: {err}");
    assert!(out.contains("unit-oktrue"), "unit stdout: {out}");
    let (bc, aot_bin, be) = build_aot(&dir, src, &[]);
    assert_eq!(bc, 0, "unit AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "unit AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), out, "unit interp/AOT mismatch");
    // CLI: write a unit for a plan
    let app = dir.join("app.ail");
    fs::write(&app, "print(\"svc\")\n").unwrap();
    let units = dir.join("units");
    let o = Command::new(bin()).args(["service", app.to_str().unwrap(), "--name", "demo-app", "--dir", units.to_str().unwrap(), "--env", "A=B", "--env", "MSG=hello world", "--restart", "always"]).output().unwrap();
    assert!(o.status.success(), "service write failed: {}", String::from_utf8_lossy(&o.stderr));
    let so = String::from_utf8_lossy(&o.stdout);
    assert!(so.contains("\"name\":\"demo-app\"") && so.contains("\"service\":\"demo-app.service\""), "service stdout: {so}");
    let unit_path = units.join("demo-app.service");
    assert!(unit_path.is_file(), "unit file missing");
    let utext = fs::read_to_string(&unit_path).unwrap();
    assert!(utext.contains("Description=AIL service demo-app"), "unit: {utext}");
    assert!(utext.contains(&format!("run {}", app.to_str().unwrap())), "unit ExecStart: {utext}");
    assert!(utext.contains(&format!("WorkingDirectory={}", app.parent().unwrap().to_str().unwrap())), "unit workdir: {utext}");
    assert!(utext.contains("Environment=\"A=B\"") && utext.contains("Environment=\"MSG=hello world\""), "unit env: {utext}");
    assert!(utext.contains("Restart=always") && utext.contains("WantedBy=default.target"), "unit sections: {utext}");
    // --print does not write a file
    let units2 = dir.join("units_print");
    let o2 = Command::new(bin()).args(["service", app.to_str().unwrap(), "--name", "papp", "--dir", units2.to_str().unwrap(), "--print"]).output().unwrap();
    assert!(o2.status.success(), "service --print failed: {}", String::from_utf8_lossy(&o2.stderr));
    let ptext = String::from_utf8_lossy(&o2.stdout);
    assert!(ptext.contains("[Unit]") && ptext.contains("ExecStart="), "print stdout: {ptext}");
    assert!(!units2.join("papp.service").exists(), "--print should not write a file");
    // binary target
    let o3 = Command::new(bin()).args(["service", bin(), "--name", "binapp", "--print"]).output().unwrap();
    assert!(o3.status.success(), "service binary target failed: {}", String::from_utf8_lossy(&o3.stderr));
    let btext = String::from_utf8_lossy(&o3.stdout);
    assert!(btext.contains(&format!("ExecStart={}", bin())), "binary unit: {btext}");
    assert!(!btext.contains(" run "), "binary unit should not add run: {btext}");
    // missing target + invalid name errors are JSON
    let o4 = Command::new(bin()).args(["service", dir.join("missing.ail").to_str().unwrap()]).output().unwrap();
    assert!(!o4.status.success(), "missing target should fail");
    assert!(String::from_utf8_lossy(&o4.stderr).contains("E_IO"), "missing stderr: {}", String::from_utf8_lossy(&o4.stderr));
    let o5 = Command::new(bin()).args(["service", app.to_str().unwrap(), "--name", "bad name!", "--print"]).output().unwrap();
    assert!(!o5.status.success(), "invalid name should fail");
    assert!(String::from_utf8_lossy(&o5.stderr).contains("E_TYPE"), "invalid name stderr: {}", String::from_utf8_lossy(&o5.stderr));
    // --reload reports reloaded true or an error message (host-dependent), still exits 0
    let units3 = dir.join("units_reload");
    let o6 = Command::new(bin()).args(["service", app.to_str().unwrap(), "--name", "rapp", "--dir", units3.to_str().unwrap(), "--reload"]).output().unwrap();
    assert!(o6.status.success(), "service --reload failed: {}", String::from_utf8_lossy(&o6.stderr));
    let rtext = String::from_utf8_lossy(&o6.stdout);
    assert!(rtext.contains("\"reloaded\":true") || rtext.contains("\"reload_error\":"), "reload stdout: {rtext}");
    assert!(units3.join("rapp.service").is_file(), "reload unit file missing");
}

#[test]
fn ffi_v2_structs_callbacks_and_variadics() {
    let dir = tmp_dir("ffi2");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // Compile the C fixture into a shared library (skipped when no C compiler is present).
    let so = dir.join("libffitest.so");
    let cc_ok = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2", "-o", so.to_str().unwrap(), manifest.join("tests/fixtures/ffi_testlib.c").to_str().unwrap(), "-lm"])
        .status().map(|s| s.success()).unwrap_or(false);
    let src = r#"h = ffi_open("")
r = seq([
  fn() => ffi_struct("div_t", "int quot; int rem"),
  fn() => ffi_struct("Point", "double x; double y; double z; double w"),
  fn() => ffi_struct("Mixed", [["a", "int"], ["b", "double"], ["s", "char*"], ["arr", "int[3]"]]),
  fn() => ffi_struct("CPoint", "double x; double y"),
  fn() => ffi_call(h, "ldexp", "double(double, int)", [2.0, 3]),
  fn() => ffi_call(h, "div", "div_t(int, int)", [17, 5]),
  fn() => ffi_alloc("Point"),
  fn() => 0,
  fn() => 0,
  fn() => 0
])
pt = r[6]
m = seq([
  fn() => ffi_set(pt, "Point", {x: 1.5, y: -2.5, z: 3.25, w: 4.0}),
  fn() => ffi_get(pt, "Point"),
  fn() => ffi_alloc("int", 5),
  fn() => 0
])
arr = m[2]
q = seq([
  fn() => fold_while([0, 3, 1, 4, 2], 0, fn(i, v) => when ffi_set(arr + i * 4, "int", v) { _ => i + 1 }),
  fn() => ffi_callback("int(void*, void*)", fn(a, b) => when ffi_get(a, "int") - ffi_get(b, "int") {
    d => when d < 0 { true => -1, _ => when d > 0 { true => 1, _ => 0 } }
  }),
  fn() => 0,
  fn() => 0
])
cmp = q[1]
z = seq([
  fn() => ffi_call(h, "qsort", "void(void*, ulong, ulong, ptr)", [arr, 5, 4, cmp]),
  fn() => map(range(5), fn(i) => ffi_get(arr + i * 4, "int")),
  fn() => ffi_free(arr),
  fn() => ffi_callback_error(cmp),
  fn() => ffi_callback_free(cmp),
  fn() => buf_new(64)
])
buf = z[5]
sn = seq([
  fn() => ffi_call(h, "snprintf", "int(buffer, ulong, char*, ...)", [buf, 64, "%d-%s", 42, "ok"]),
  fn() => bytes_to_text(buf_to_bytes(buf)),
  fn() => ffi_callback("int(int)", fn(x) => fail("boom", "user")),
  fn() => ffi_alloc("int", 2),
  fn() => 0,
  fn() => 0
])
bad = sn[2]
q2 = sn[3]
i2 = seq([fn() => ffi_set(q2, "int", 1), fn() => ffi_set(q2 + 4, "int", 2), fn() => 0])
e = when i2 {
  _ => seq([
    fn() => ffi_call(h, "qsort", "void(void*, ulong, ulong, ptr)", [q2, 2, 4, bad]),
    fn() => ffi_callback_error(bad),
    fn() => ffi_callback_free(bad),
    fn() => ffi_free(q2)
  ])
}
verify(r[4] == 16.0, "mixed double+int args (ldexp)")
verify(r[5] == {quot: 3, rem: 2}, "struct return div_t")
verify(m[1] == {x: 1.5, y: -2.5, z: 3.25, w: 4.0}, "struct memory roundtrip")
verify(z[1] == [0, 1, 2, 3, 4] and z[2] == true and z[3] == nil, "qsort with AIL callback")
verify(contains(sn[1], "42-ok") and sn[0] == 5, "variadic snprintf through buffer")
verify(e[1]["code"] == "E_USER" and e[1]["msg"] == "boom", "callback error is captured")
unknown = attempt(fn() => ffi_call(h, "abs", "int(NoSuchStruct)", []), er => er["code"])
verify(unknown == "E_FFI", "unknown struct type is E_FFI")
libpart = when r {
  _ => seq([
    fn() => ffi_open("__SO__"),
    fn() => 0
  ])
}
libmsgs = when libpart[0] {
  lh => seq([
    fn() => ffi_call(lh, "point_norm", "double(CPoint)", [{x: 3.0, y: 4.0}]),
    fn() => ffi_call(lh, "point_shift_norm", "double(CPoint*, double)", [{x: 1.0, y: 2.0}, 2.0]),
    fn() => ffi_call(lh, "mixed_roundtrip", "Mixed(Mixed)", [{a: 1, b: 2.5, s: "hi", arr: [1, 2, 3]}]),
    fn() => ffi_callback("int(int)", fn(x) => x * 2),
    fn() => 0,
    fn() => 0
  ])
}
cb2 = libmsgs[3]
lib2 = when libmsgs[4] {
  _ => seq([
    fn() => ffi_call(libpart[0], "apply_twice", "int(ptr, int)", [cb2, 5]),
    fn() => ffi_call(libpart[0], "greet", "char*()", []),
    fn() => ffi_callback("char*(int)", fn(x) => "n" + str(x)),
    fn() => 0,
    fn() => 0
  ])
}
cb3 = lib2[2]
lib3 = seq([
  fn() => ffi_call(libpart[0], "call_str", "char*(ptr, int)", [cb3, 7]),
  fn() => ffi_callback_free(cb2),
  fn() => ffi_callback_free(cb3),
  fn() => 0
])
verify(libmsgs[0] == 5.0, "struct by value (Point)")
verify(libmsgs[1] > 3.605 and libmsgs[1] < 3.606, "pointer to struct from map")
verify(libmsgs[2] == {a: 2, b: 5.0, s: "hi", arr: [1, 12, 3]}, "struct with string + int[3] roundtrip")
verify(lib2[0] == 20, "nested callbacks (C calls AIL twice)")
verify(lib2[1] == "hello from C", "char* return")
verify(lib3[0] == "n7", "callback returning char*")
print("ffi2-ok")
"#.replace("__SO__", so.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "ffi2 interp stderr: {ierr}");
    if cc_ok {
        assert!(iout.contains("ffi2-ok"), "stdout: {iout}");
    } else {
        // Without a C compiler only the struct-by-value part is unavailable; libc checks still ran.
        assert!(!ierr.contains("panicked"), "stderr: {ierr}");
    }
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "ffi2 build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "ffi2 aot stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "interp/AOT parity");
}

#[test]
fn aot_loop_while_side_effect_fast_path_matches_interp() {
    let dir = tmp_dir("sidefast");
    let src = r#"
v = vec_new()
n = 2000
a = loop_while([0, 0], fn(s) => s[1] < n, fn(s) => [s[0] + s[1], when vec_push(v, s[1]) { _ => s[1] + 1 }])
lv = when a { _ => vec_to_list(v) }
va = verify(a == [sum(range(n)), n] and len(lv) == n and lv[0] == 0 and lv[n - 1] == n - 1, "tuple side fast path")
v2 = vec_new()
b = loop_while(0, fn(i) => i < 500, fn(i) => when vec_push(v2, i) { _ => i + 1 })
lb = when b { _ => vec_to_list(v2) }
vb = verify(b == 500 and len(lb) == 500 and lb[499] == 499, "scalar side fast path")
v3 = vec_new()
c = loop_while([0, 1000], fn(s) => s[0] < 10, fn(s) => [when vec_push(v3, s[0]) { _ => s[0] + 1 }, s[1] * s[1]])
lc = when c { _ => vec_to_list(v3) }
vc = verify(c[0] == 10 and lc == range(10), "side-effect fallback resumes without replay")
v4 = vec_new()
v5 = vec_new()
d = loop_while([0, 0], fn(s) => s[1] < 50, fn(s) => [s[0], when vec_push(v4, s[1]) { _ => when vec_push(v5, s[1] * 2) { _ => s[1] + 1 } }])
vd = verify(d[1] == 50 and len(vec_to_list(v4)) == 50 and vec_to_list(v5)[49] == 98, "nested two side calls fallback")
vs = vec_from([0, 0, 0])
e = loop_while([0, 0], fn(s) => s[1] < 30, fn(s) => [when vec_set(vs, 0, s[0]) { _ => s[0] + 1 }, s[1] + 1])
ve = verify(e == [30, 30] and vec_get(vs, 0) == 29, "vec_set 3-arg fast path")
d0 = dict_new()
f = loop_while([0, 0], fn(s) => s[1] < 25, fn(s) => [s[0] + s[1], when dict_set(d0, "sum", s[0]) { _ => s[1] + 1 }])
vf = verify(f[1] == 25 and dict_get(d0, "sum") == sum(range(24)), "dict_set literal-key fast path")
d1 = dict_new()
g = loop_while([0, 0], fn(s) => s[1] < 40, fn(s) => [s[0] + s[1], when dict_set(d1, "k" + str(s[1]), s[0]) { _ => s[1] + 1 }])
vg = verify(g[1] == 40 and dict_len(d1) == 40 and dict_get(d1, "k0") == 0 and dict_get(d1, "k39") == sum(range(39)), "dict_set computed string key fast path")
d2 = dict_new()
h2 = loop_while(0, fn(i) => i < 25, fn(i) => when dict_set(d2, "i" + str(i), i * 2) { _ => i + 1 })
vh = verify(h2 == 25 and dict_len(d2) == 25 and dict_get(d2, "i24") == 48, "scalar dict_set computed key fast path")
v7 = vec_new()
k = loop_while([0, 0], fn(s) => s[1] < 10, fn(s) => [s[0], when vec_push(v7, s[1] * 3 + 1) { _ => s[1] + 1 }])
vk = verify(k[1] == 10 and vec_len(v7) == 10 and vec_get(v7, 9) == 28, "pure int expression arg fast path")
print(a, b, c, d, e, f, g, h2, k, vf, vg, vh, vk, lv[0], lc[9])
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "side loop interp stderr: {ierr}");
    let bin = dir.join("sidefast_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "side loop build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "side loop aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let aout = String::from_utf8_lossy(&o.stdout).trim().to_string();
    assert_eq!(iout.trim(), aout, "AOT side-effect fast loop must match interp");
    // runtime error inside the side call falls back and reports the same E_TYPE in both modes
    let bad = dir.join("badside.ail");
    fs::write(&bad, "z = loop_while(0, fn(i) => i < 3, fn(i) => when vec_push(123, i) { _ => i + 1 })\nprint(z)\n").unwrap();
    let (code, _, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 13, "bad side call interp stderr: {err}");
    assert!(err.contains("E_CHANNEL") && err.contains("vec_push"), "stderr: {err}");
    let bb = dir.join("badside_bin");
    let (code, _, e) = run(&["build", bad.to_str().unwrap(), "-o", bb.to_str().unwrap()]);
    assert_eq!(code, 0, "badside build stderr: {e}");
    let o = Command::new(&bb).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 13, "bad side call aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("E_CHANNEL"), "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

fn fuzz_rng(seed: u64) -> impl FnMut() -> u64 {
    let mut s = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) | 1;
    move || { s ^= s << 13; s ^= s >> 7; s ^= s << 17; s }
}

fn ail_quote(s: &str) -> String {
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

#[test]
fn property_random_program_equivalence_interp_vs_aot() {
    let dir = tmp_dir("prop_prog");
    let mut rng = fuzz_rng(0xC0FFEE_1234);
    // random integer arithmetic trees
    fn rand_int_expr(rng: &mut impl FnMut() -> u64, depth: u32) -> String {
        if depth == 0 || (rng() % 3) == 0 {
            let v = (rng() % 41) as i64 - 20;
            return if v < 0 { format!("({v})") } else { format!("{v}") };
        }
        let op = ["+", "-", "*", "%"][(rng() % 4) as usize];
        let a = rand_int_expr(rng, depth - 1);
        let b = rand_int_expr(rng, depth - 1);
        if op == "%" { format!("({a} % (1 + abs({b})))") } else { format!("({a} {op} {b})") }
    }
    let mut src = String::new();
    let _results: Vec<String> = Vec::new();
    let mut vars: Vec<String> = Vec::new();
    for i in 0..30 {
        let e = rand_int_expr(&mut rng, 4);
        src.push_str(&format!("p{i} = {e}\n"));
        vars.push(format!("p{i}"));
    }
    // random list programs: literal list of ints -> map/filter/fold/sort/uniq/rev/slice/join
    for i in 0..15 {
        let n = (rng() % 6) as usize + 1;
        let xs: Vec<String> = (0..n).map(|_| ((rng() % 21) as i64 - 10).to_string()).collect();
        let k = ((rng() % 7) + 1) as i64;
        let m = ((rng() % 7) + 2) as i64;
        src.push_str(&format!("q{i} = fold(map(filter([{xs}], fn(x) => x % {m} == 0), fn(x) => x * {k}), 0, fn(a, x) => a + x) + len(sort([{xs}])) * 1000 + sum(rev([{xs}])) * 7\n", xs = xs.join(", ")));
        vars.push(format!("q{i}"));
    }
    // random string operations
    let alphabet = ["ab", "cd", "ef", "x", "hello", "A B", ""];
    for i in 0..10 {
        let a = alphabet[(rng() % alphabet.len() as u64) as usize];
        let b = alphabet[(rng() % alphabet.len() as u64) as usize];
        let c = alphabet[(rng() % alphabet.len() as u64) as usize];
        src.push_str(&format!("t{i} = len(upper(trim(\"  \" + {a} + {b}))) * 100 + len(join(\"-\", split({a} + \".\" + {b} + \".\" + {c}, \".\"))) + len(replace({q}, {a}, {b}))\n", a = ail_quote(a), b = ail_quote(b), c = ail_quote(c), q = ail_quote(alphabet[(rng() % 3) as usize])));
        vars.push(format!("t{i}"));
    }
    // random bool/when chains
    for i in 0..10 {
        let a = (rng() % 100) as i64;
        let b = (rng() % 100) as i64;
        src.push_str(&format!("b{i} = when ({a} % 3 == 0 and ({b} < 50 or {a} > {b})) {{ true => {a} * 2, _ => {b} - 1 }}\n"));
        vars.push(format!("b{i}"));
    }
    // json roundtrip over random structures (nested maps/lists/scalars)
    fn rand_val(rng: &mut impl FnMut() -> u64, depth: u32) -> String {
        if depth == 0 {
            return match rng() % 4 {
                0 => format!("{}", (rng() % 201) as i64 - 100),
                1 => ail_quote(["alpha", "b c", "", "x\"y", "line\nbreak"][(rng() % 5) as usize]),
                2 => if rng() % 2 == 0 { "true".to_string() } else { "false".to_string() },
                _ => "nil".to_string(),
            };
        }
        match rng() % 3 {
            0 => format!("[{}, {}]", rand_val(rng, depth - 1), rand_val(rng, depth - 1)),
            1 => format!("{{a: {}, b: {}}}", rand_val(rng, depth - 1), rand_val(rng, depth - 1)),
            _ => rand_val(rng, 0),
        }
    }
    for i in 0..12 {
        let v = rand_val(&mut rng, 2);
        src.push_str(&format!("j{i} = json({v}) == json(parse_json(json({v})))\n"));
        vars.push(format!("j{i}"));
    }
    src.push_str(&format!("print(json([{}]))\n", vars.join(", ")));
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "property interp stderr: {ierr}");
    let bin = dir.join("prop_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "property build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "property aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    let aout = String::from_utf8_lossy(&o.stdout).trim().to_string();
    assert_eq!(iout.trim(), aout, "random program must produce identical results in interp and AOT");
    // sanity: json roundtrip checks are all true
    let parsed = &aout;
    let booleans = parsed.matches("true").count();
    assert!(booleans >= 12, "expected >= 12 json roundtrip trues in {parsed}");
}

#[test]
fn fuzz_std_parsers_return_structured_results_never_panic() {
    let dir = tmp_dir("fuzz_parse");
    let mut rng = fuzz_rng(0x5EED_9876);
    let alphabet: Vec<char> = "[]{}\":,\\ \n\t\rabcdef019<>/.-_+*?#&%$@!|~^=;()'`".chars().collect();
    let mut inputs: Vec<String> = vec![
        "".into(), "{}".into(), "[]".into(), "[1,2,".into(), "{\"a\":".into(), "\"unterminated".into(),
        "nul".into(), "1e9999".into(), "-0".into(), "99999999999999999999999999".into(),
        "a,b\n1,2".into(), "\"a\"\"b\",c".into(), "a=1\n[sec\nk=v".into(),
        "([a-z+".into(), "*invalid".into(), "(?P<n>a)".into(), "\\".into(), ".*.*.*.*.*.*.*=!".into(),
        "1970-13-45".into(), "2020-02-30T25:61:61Z".into(), "====".into(), "zzzz".into(),
        "<a><b></a>".into(), "---\n- a\n - b".into(), "a = [".into(), "PK\x03\x04".into(),
    ];
    for _ in 0..6 {
        let n = (rng() % 40) as usize;
        inputs.push((0..n).map(|_| alphabet[(rng() % alphabet.len() as u64) as usize]).collect());
    }
    let arr: Vec<String> = inputs.iter().map(|s| ail_quote(s)).collect();
    let src = format!(r#"inputs = [{arr}]
safe = (f, x) => attempt(fn() => {{ok: true, v: f(x)}}, fn(e) => {{ok: false, code: e["code"]}})
checks = seq([
  fn() => map(inputs, fn(x) => safe(parse_json, x)),
  fn() => map(inputs, fn(x) => safe(csv_parse, x)),
  fn() => map(inputs, fn(x) => safe(csv_records, x)),
  fn() => map(inputs, fn(x) => safe(ini_parse, x)),
  fn() => map(inputs, fn(x) => safe(date_parse, x)),
  fn() => map(inputs, fn(x) => safe(b64_decode, x)),
  fn() => map(inputs, fn(x) => safe(hex_decode, x)),
  fn() => map(inputs, fn(x) => safe(url_decode, x)),
  fn() => map(inputs, fn(x) => safe(xml_parse, x)),
  fn() => map(inputs, fn(x) => safe(yaml_parse, x)),
  fn() => map(inputs, fn(x) => safe(toml_parse, x)),
  fn() => map(inputs, fn(x) => safe(re_test, fn(_) => x))
])
flat = flat_map(checks, fn(row) => row)
verify(len(flat) == len(inputs) * 12, "all checks run")
verify(all(flat, fn(r) => r["ok"] == true or (type(r["code"]) == "string" and len(r["code"]) > 1)), "every failure is a structured error map with a code")
verify(all(flat, fn(r) => r["ok"] == true or contains(r["code"], "E_")), "error codes are E_* codes")
print("fuzz ok", len(flat), len(filter(flat, fn(r) => r["ok"] == false)))
"#, arr = arr.join(", "));
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "fuzz interp stderr: {ierr}");
    assert!(iout.contains("fuzz ok"), "fuzz output: {iout}");
    let bin = dir.join("fuzz_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(code, 0, "fuzz build stderr: {err}");
    let o = Command::new(&bin).output().unwrap();
    assert_eq!(o.status.code().unwrap_or(-1), 0, "fuzz aot stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(iout.trim(), String::from_utf8_lossy(&o.stdout).trim(), "fuzz counts must match between interp and AOT");
}

#[test]
fn crypto_malformed_inputs_and_tls_garbage_return_structured_errors() {
    let dir = tmp_dir("crypto_fuzz");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop2 = stop.clone();
    let srv = std::thread::spawn(move || {
        use std::io::{Read, Write};
        listener.set_nonblocking(true).unwrap();
        let garbage = [0x16u8, 0x03, 0x03, 0x00, 0x05, 0xde, 0xad, 0xbe, 0xef, 0x00];
        while !stop2.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut s, _)) => {
                    let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(300)));
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf);
                    let _ = s.write_all(&garbage);
                    let _ = s.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(std::time::Duration::from_millis(5)),
                Err(_) => break,
            }
        }
    });
    let src = r#"mk = (n, salt) => bytes_from_ints(map(range(0, n), fn(i) => (i * 37 + salt * 11 + 5) % 256))
safe = (f) => attempt(fn() => {ok: true, v: f()}, fn(e) => {ok: false, code: e["code"]})
inlist = (xs, v) => any(xs, fn(x) => x == v)
lens = [0, 1, 2, 15, 16, 17, 31, 32, 33, 48]
gcm = flat_map(lens, fn(kl) => flat_map(lens, fn(nl) => map(lens, fn(tl) => safe(fn() => aes_gcm_decrypt(mk(kl, 1), mk(nl, 2), mk(17, 3), mk(tl, 4), "aad")))))
verify(all(gcm, fn(r) => r["ok"] == false and inlist(["E_CRYPTO", "E_ARGS", "E_TYPE"], r["code"])), "gcm malformed inputs fail structured")
cbc = flat_map(lens, fn(kl) => flat_map(lens, fn(il) => map(lens, fn(cl) => safe(fn() => aes_cbc_decrypt(mk(kl, 5), mk(il, 6), mk(cl, 7))))))
verify(all(cbc, fn(r) => r["ok"] == true or inlist(["E_CRYPTO", "E_ARGS"], r["code"])), "cbc malformed inputs structured")
cc = flat_map(lens, fn(kl) => flat_map(lens, fn(nl) => map([0, 1, 16, 17], fn(tl) => safe(fn() => chacha20_poly1305_decrypt(mk(kl, 8), mk(nl, 9), mk(5, 10), mk(tl, 11), "aad")))))
verify(all(cc, fn(r) => r["ok"] == false and inlist(["E_CRYPTO", "E_ARGS"], r["code"])), "chacha aead malformed inputs structured")
ccx = flat_map(lens, fn(kl) => flat_map(lens, fn(nl) => map([0, 1, 5], fn(dl) => safe(fn() => chacha20_xor(mk(kl, 12), mk(nl, 13), mk(dl, 14), 0)))))
verify(all(ccx, fn(r) => r["ok"] == true or inlist(["E_CRYPTO", "E_ARGS"], r["code"])), "chacha xor malformed inputs structured")
poly = map(lens, fn(kl) => safe(fn() => poly1305(mk(kl, 15), mk(7, 16))))
verify(all(poly, fn(r) => r["ok"] == true or inlist(["E_ARGS", "E_CRYPTO"], r["code"])), "poly malformed key structured")
xbad = map(lens, fn(kl) => safe(fn() => x25519(mk(kl, 17), mk(32, 18))))
xzero = safe(fn() => x25519(mk(32, 19), bytes_from_ints(map(range(0, 32), fn(_) => 0))))
xvalid = safe(fn() => x25519(mk(32, 20), mk(32, 21)))
verify(all(xbad, fn(r) => r["ok"] == true or inlist(["E_ARGS", "E_CRYPTO"], r["code"])) and xzero["ok"] == false and xzero["code"] == "E_CRYPTO" and xvalid["ok"] == true, "x25519 malformed/low-order/valid")
edpub = map(lens, fn(l) => safe(fn() => ed25519_public(mk(l, 22))))
edsign = map(lens, fn(l) => safe(fn() => ed25519_sign(mk(l, 23), mk(5, 24))))
edver = flat_map(lens, fn(l) => map([0, 1, 32, 64, 65], fn(sl) => safe(fn() => ed25519_verify(mk(l, 25), "m", mk(sl, 26)))))
verify(all(edpub, fn(r) => r["ok"] == true or inlist(["E_ARGS", "E_CRYPTO"], r["code"])) and all(edsign, fn(r) => r["ok"] == true or inlist(["E_ARGS", "E_CRYPTO"], r["code"])) and all(edver, fn(r) => (r["ok"] == true and r["v"] == false) or (r["ok"] == false and inlist(["E_ARGS", "E_CRYPTO"], r["code"]))), "ed25519 malformed inputs")
p256 = flat_map(lens, fn(xl) => map([0, 1, 16, 32, 33], fn(yl) => safe(fn() => ecdsa_p256_verify(mk(xl, 27), mk(yl, 28), "m", mk(1, 29), mk(1, 30)))))
p521 = flat_map(lens, fn(xl) => map([0, 1, 66, 67], fn(yl) => safe(fn() => ecdsa_p521_verify(mk(xl, 31), mk(yl, 32), "m", mk(1, 33), mk(1, 34)))))
rsa = flat_map([0, 1, 2, 16, 64, 256], fn(nl) => flat_map([0, 1, 2, 16], fn(el) => map([0, 1, 32, 256, 300], fn(sl) => safe(fn() => rsa_verify_sha256(mk(nl, 35), mk(el, 36), "m", mk(sl, 37))))))
verify(all(p256, fn(r) => (r["ok"] == true and r["v"] == false) or (r["ok"] == false and inlist(["E_ARGS", "E_CRYPTO"], r["code"]))) and all(p521, fn(r) => (r["ok"] == true and r["v"] == false) or (r["ok"] == false and inlist(["E_ARGS", "E_CRYPTO"], r["code"]))) and all(rsa, fn(r) => (r["ok"] == true and r["v"] == false) or (r["ok"] == false and inlist(["E_ARGS", "E_CRYPTO", "E_TYPE"], r["code"]))), "ecdsa/rsa malformed inputs")
badstrs = ["", "a", "abc", "zz", "!!!", "====", "AA=A", "0x12", " 12 "]
hexr = map(badstrs, fn(s) => safe(fn() => hex_decode(s)))
b64r = map(badstrs, fn(s) => safe(fn() => b64_decode(s)))
verify(all(hexr, fn(r) => r["ok"] == true or r["code"] == "E_ENCODING") and all(b64r, fn(r) => r["ok"] == true or r["code"] == "E_ENCODING"), "encoding malformed strings")
tlsr = safe(fn() => http_get("https://127.0.0.1:" + env("AIL_BAD_TLS_PORT") + "/", {verify_tls: false, timeout_ms: 3000}))
verify(tlsr["ok"] == false and tlsr["code"] == "E_TLS", "malformed TLS server rejected with E_TLS")
print("crypto-fuzz-ok", len(gcm) + len(cbc) + len(cc) + len(ccx) + len(poly) + len(xbad) + len(edpub) + len(edsign) + len(edver) + len(p256) + len(p521) + len(rsa) + len(hexr) + len(b64r))
"#;
    let plan = write_plan(&dir, src);
    let ires = Command::new(bin()).args(["run", plan.to_str().unwrap()])
        .env("AIL_BAD_TLS_PORT", &port).output().unwrap();
    let (bc, aot_bin, be) = build_aot(&dir, src, &[]);
    let ares = if bc == 0 {
        Some(Command::new(&aot_bin).env("AIL_BAD_TLS_PORT", &port).output().unwrap())
    } else { None };
    stop.store(true, Ordering::Relaxed);
    srv.join().unwrap();
    assert_eq!(bc, 0, "crypto fuzz AOT build failed: {be}");
    let iout = String::from_utf8_lossy(&ires.stdout).to_string();
    let ierr = String::from_utf8_lossy(&ires.stderr).to_string();
    assert_eq!(ires.status.code(), Some(0), "crypto fuzz interp failed: out={iout} err={ierr}");
    assert!(iout.contains("crypto-fuzz-ok"), "crypto fuzz interp output: {iout} {ierr}");
    let ares = ares.unwrap();
    let aout = String::from_utf8_lossy(&ares.stdout).to_string();
    let aerr = String::from_utf8_lossy(&ares.stderr).to_string();
    assert_eq!(ares.status.code(), Some(0), "crypto fuzz AOT failed: out={aout} err={aerr}");
    assert_eq!(iout.trim(), aout.trim(), "crypto fuzz interp/AOT output mismatch");
}

#[test]
fn function_contracts_and_structural_interfaces_work_in_interp_and_aot() {
    let dir = tmp_dir("iface_fn");
    let src = r#"type Request = record{path: string, n: number}
type Response = record{status: number, body: string}
type Handler = interface{handle: fn(Request) => Response}
type MaybeHandler = Handler?

handlers: list<Handler> = [
  {handle: fn(req: Request) => {status: 200, body: "ok:" + req["path"]}},
  {handle: fn(req: Request) => {status: 201, body: "created:" + str(req["n"])}, extra: true}
]
r1 = handlers[0]["handle"]({path: "/a", n: 1})
r2 = handlers[1]["handle"]({path: "/b", n: 2})
verify(r1["status"] == 200 and r1["body"] == "ok:/a" and r2["status"] == 201 and r2["body"] == "created:2", "interface list")

pick = (flag) => when flag { true => {handle: fn(req: Request) => {status: 200, body: "dyn"}}, false => {handle: fn(req: Request) => {status: 201, body: "other"}} }
dyn: Handler = pick(true)
verify(dyn["handle"]({path: "/d", n: 3})["body"] == "dyn", "dynamic interface")

maybe: MaybeHandler = nil
verify(maybe == nil, "optional interface nil")

double: fn(number) => number = fn(x) => x * 2
verify(double(4) == 8, "fn node contract")
lenfn: fn(string) => number = len
verify(lenfn("abcd") == 4, "builtin fn contract")
apply = (f: fn(number) => number, x: number) => f(x)
verify(apply(fn(x) => x + 1, 2) == 3, "fn param contract")
higher: fn(fn(number) => number) => number = fn(f) => f(10)
verify(higher(fn(x) => x * 3) == 30, "nested fn contract")
ops: record{twice: fn(number) => number} = {twice: fn(x) => x * 2}
verify(ops["twice"](6) == 12, "record fn field")

e1 = attempt(fn() => ((h: Handler) => h)({handle: fn() => {status: 200, body: "bad"}}), fn(e) => e["code"])
e2 = attempt(fn() => ((f: fn(number) => number) => f)(fn(x, y) => x), fn(e) => e["code"])
verify(e1 == "E_TYPE" and e2 == "E_TYPE", "runtime fn arity contract")
print("DONE", json({ok: true, r1: r1, r2: r2, e1: e1, e2: e2}))
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interface interp failed: out={iout} err={ierr}");
    assert!(iout.contains("DONE") && iout.contains("\"ok\":true"), "interface stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "interface AOT build failed: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "interface AOT failed: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "interface interp/AOT parity");
}

#[test]
fn function_and_interface_contracts_static_and_runtime_errors() {
    let dir = tmp_dir("iface_err");
    let bad_cases: &[(&str, &str)] = &[
        ("f: fn(number) => number = fn(x, y) => x\n", "expects 1 parameter(s), lambda has 2"),
        ("f: fn(number) => string = fn(x) => x + 1\n", "return: contract string wants string, expression is number"),
        ("f: fn(number) => number = fn(x: string) => 1\n", "at parameter `x`"),
        ("f: fn(number) => number = 5\n", "wants fn, expression is number"),
        ("f: fn(number) => number = fn(x) => x\ny = f(\"s\")\n", "parameter 1 expects number, got string"),
        ("g = (f: fn(number) => number) => f(\"s\")\n", "parameter 1 expects number, got string"),
        ("type I = interface{x: number}\ny: I = {x: 1}\n", "interface field `x` must be a function type"),
        ("type I = interface{x: number}\n", "interface field `x` must be a function type"),
        ("type I = interface{f: fn(number) => number}\ny: I = {}\n", "missing field `f`"),
        ("type I = interface{f: fn(number) => number}\ncall = (h: I) => h[\"f\"](1, 2)\n", "call to `f` expects 1 args, got 2"),
        ("type I = interface{f: fn(number) => number}\ncall = (h: I) => h[\"f\"](\"x\")\n", "call to `f` parameter 1 expects number, got string"),
        ("type I = interface{f: fn(number) => number}\ny: I = {f: fn() => 1}\n", "expects 1 parameter(s), lambda has 0"),
    ];
    for (i, (src, needle)) in bad_cases.iter().enumerate() {
        let f = dir.join(format!("bad{i}.ail"));
        fs::write(&f, src).unwrap();
        let (code, out, err) = run(&["check", f.to_str().unwrap()]);
        assert_eq!(code, 15, "iface bad {i} should fail static check: out={out} err={err}");
        let combined = format!("{out}{err}");
        assert!(combined.contains("E_STATIC") && combined.contains(needle), "iface bad {i}: expected {needle:?} in {combined}");
    }
    let runtime_cases: &[(&str, &str)] = &[
        ("type I = interface{f: fn(number) => number}\npick = (b) => when b { true => {f: 1}, false => {f: fn(x) => x} }\nx: I = pick(true)\n", "wrong field type"),
        ("type I = interface{f: fn(number) => number}\npick = (b) => when b { true => {f: fn() => 1}, false => {f: fn(x) => x} }\nx: I = pick(true)\n", "wrong field arity"),
        ("pick = (b) => when b { true => fn(x, y) => x, false => fn(x) => x }\nf: fn(number) => number = pick(true)\n", "wrong fn node arity"),
        ("type I = interface{f: fn() => number}\npick = (b) => when b { true => {f: 5}, false => {f: fn() => 1} }\nx: I = pick(true)\n", "non-fn field"),
    ];
    for (_i, (src, label)) in runtime_cases.iter().enumerate() {
        let plan = write_plan(&dir, src);
        let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
        assert_eq!(code, 10, "iface runtime {label} interp exit: out={out} err={err}");
        let combined = format!("{out}{err}");
        assert!(combined.contains("E_CONTRACT"), "iface runtime {label} missing E_CONTRACT: {combined}");
        let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
        assert_eq!(bcode, 0, "iface runtime {label} AOT build: {berr}");
        let o = Command::new(&aot_bin).output().unwrap();
        assert_eq!(o.status.code(), Some(10), "iface runtime {label} AOT exit: {}", String::from_utf8_lossy(&o.stderr));
        let ae = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(ae.contains("E_CONTRACT"), "iface runtime {label} AOT missing E_CONTRACT: {ae}");
    }
}

#[test]
fn interface_embedding_flattens_and_composes_fields_interp_and_aot() {
    let dir = tmp_dir("iface_embed");
    let src = r#"type Reader = interface{read: fn() => string}
type Writer = interface{write: fn(string) => number}
type ReadWriter = interface{Reader, Writer}
type Service = interface{ReadWriter, close: fn() => bool, Reader}
type WithExplicit = interface{Reader, read: fn() => string, label: fn() => string}

make = (prefix) => {read: fn() => prefix + "r", write: fn(s) => len(s), close: fn() => true, extra: "x"}
svc: Service = make("x")
r = svc["read"]()
w = svc["write"]("abcd")
c = svc["close"]()
verify(r == "xr" and w == 4 and c == true and svc["extra"] == "x", "embedded interface")
base: Reader = make("y")
verify(base["read"]() == "yr", "embedded value satisfies base interface")
rw: ReadWriter = {read: fn() => "r", write: fn(s) => len(s)}
verify(rw["read"]() == "r" and rw["write"]("ab") == 2, "rw")
we: WithExplicit = {read: fn() => "r", label: fn() => "l"}
verify(we["read"]() == "r" and we["label"]() == "l", "explicit duplicate")
box: record{svc: Service} = {svc: svc}
verify(box["svc"]["close"](), "nested interface")
use_svc = (s: Service) => s["read"]() + str(s["write"]("abc")) + str(s["close"]())
verify(use_svc(svc) == "xr3true", "typed param embedded interface")
e = attempt(fn() => use_svc({read: fn() => "a", write: fn(s) => 1}), fn(e) => e["code"])
verify(e == "E_TYPE", "missing embedded field runtime")
print("EMBED", json({ok: true, r: r, w: w, c: c, e: e, extra: svc["extra"]}))
"#;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "embed interp failed: out={iout} err={ierr}");
    assert!(iout.contains("EMBED") && iout.contains("\"ok\":true"), "embed stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "embed AOT build failed: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "embed AOT failed: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "embed interp/AOT parity");

    let bad_cases: &[(&str, &str)] = &[
        ("type P = record{x: number}\ntype X = interface{P}\n", "interface embed `P` must be an interface type"),
        ("type X = interface{Nope}\n", "unknown type name: Nope"),
        ("type A = interface{f: fn() => number}\ntype B = interface{f: fn() => string}\ntype C = interface{A, B}\n", "interface field `f` conflicts"),
        ("type A = interface{B}\ntype B = interface{A}\n", "cyclic type alias"),
        ("type A = interface{A}\n", "cyclic type alias"),
        ("type R = interface{read: fn() => string}\ntype X = interface{R, bad: number}\n", "interface field `bad` must be a function type"),
        ("type R = interface{read: fn() => string}\ntype RW = interface{R, write: fn(string) => number}\nx: RW = {read: fn() => \"a\"}\n", "missing field `write`"),
    ];
    for (i, (bad, needle)) in bad_cases.iter().enumerate() {
        let f = dir.join(format!("bad{i}.ail"));
        fs::write(&f, bad).unwrap();
        let (code, out, err) = run(&["check", f.to_str().unwrap()]);
        assert_eq!(code, 15, "embed bad {i} should fail static check: out={out} err={err}");
        let combined = format!("{out}{err}");
        assert!(combined.contains("E_STATIC") && combined.contains(needle), "embed bad {i}: expected {needle:?} in {combined}");
    }

    let runtime_bad = "type Reader = interface{read: fn() => string}\ntype Service = interface{Reader, close: fn() => bool}\npick = (b) => when b { true => {read: fn() => \"a\", close: 5}, false => {read: fn() => \"b\", close: fn() => true} }\ns: Service = pick(true)\n";
    let rplan = write_plan(&dir, runtime_bad);
    let (code, out, err) = run(&["run", rplan.to_str().unwrap()]);
    assert_eq!(code, 10, "embed runtime interp exit: out={out} err={err}");
    assert!(format!("{out}{err}").contains("E_CONTRACT"), "embed runtime interp: {out}{err}");
    let fmt_plan = write_plan(&dir, "f = fn() => \"r\"\nprint(f())\n");
    let (fcode, fout, ferr) = run(&["fmt", fmt_plan.to_str().unwrap()]);
    assert_eq!(fcode, 0, "fmt failed: {ferr}");
    assert!(fout.contains("fn() =>"), "zero-arg lambda format must stay parseable: {fout}");
    let ftmp = dir.join("fmt_out.ail");
    fs::write(&ftmp, &fout).unwrap();
    let (cc, _, ce) = run(&["check", ftmp.to_str().unwrap()]);
    assert_eq!(cc, 0, "formatted source must check: {ce}");
    let (bcode, aot_bin, berr) = build_aot(&dir, runtime_bad, &[]);
    assert_eq!(bcode, 0, "embed runtime AOT build: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(10), "embed runtime AOT exit: {}", String::from_utf8_lossy(&o.stderr));
    let ae = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(ae.contains("E_CONTRACT"), "embed runtime AOT missing E_CONTRACT: {ae}");
}

#[test]
fn static_checks_catch_builtin_arity_errors() {
    let dir = tmp_dir("static_arity");
    let bad = [
        ("a = len()\n", "builtin `len` expects 1 arg, got 0"),
        ("m = {a: 1}\nb = get(m)\n", "builtin `get` expects 2 args, got 1"),
        ("v = vec_new()\nw = vec_push(v)\n", "builtin `vec_push` expects 2 args, got 1"),
        ("r = range()\n", "builtin `range` expects 1-2 args, got 0"),
        ("x = split(\"a\", \"b\", \"c\")\n", "builtin `split` expects 2 args, got 3"),
        ("x = merge({a: 1})\n", "builtin `merge` expects at least 2 args, got 1"),
        ("x = fold_while([1, 2], 0)\n", "builtin `fold_while` expects 3-4 args, got 2"),
        ("x = attempt(fn() => 1, (e) => 2, 3)\n", "builtin `attempt` expects 2 args, got 3"),
        ("x = len(1, 2)\n", "builtin `len` expects 1 arg, got 2"),
    ];
    for (i, (src, want)) in bad.iter().enumerate() {
        let p = dir.join(format!("bad{i}.ail"));
        fs::write(&p, src).unwrap();
        let (code, out, err) = run(&["check", p.to_str().unwrap()]);
        assert_eq!(code, 15, "check must reject wrong builtin arity ({src}): out={out} err={err}");
        assert!(out.contains("E_STATIC"), "diagnostic code missing ({src}): {out}");
        assert!(out.contains(want) || err.contains(want), "expected `{want}` for `{src}`, got out={out} err={err}");
    }
    // valid forms (variadic, optional args, shadowing) must still pass `check`
    let good = r#"a = print()
print(1, 2, 3)
m = merge({x: 1}, {y: 2}, {z: 3})
u = http_get("http://127.0.0.1:1/")
w = get_or({a: 1}, "b", 7)
xs = [1, 2, 3]
f3 = fold_while(xs, 0, fn(st, x) => continue(st + x))
f4 = fold_while(xs, 0, fn(st, x) => st < 5, fn(st, x) => continue(st + x))
g = attempt(fn() => 1, (e) => 2)
h = gather([fn() => 1, fn() => 2])
v = vec_new()
v2 = vec_push(v, 1)
n = len("abc")
sh = fn(len) => len + 1
k = sh(4)
s = slice("abcdef", 1, 3)
"#;
    let gp = dir.join("good.ail");
    fs::write(&gp, good).unwrap();
    let (code, out, err) = run(&["check", gp.to_str().unwrap()]);
    assert_eq!(code, 0, "valid builtin calls must pass check: out={out} err={err}");
    // module-defined functions shadowing builtin names keep their own arity
    let shadow = "use \"std/json\" as j\nx = j::json_encode({a: 1})\ny = j::json_decode(x)\nverify(y[\"a\"] == 1, \"shadow ok\")\n";
    let sp = dir.join("shadow.ail");
    fs::write(&sp, shadow).unwrap();
    let (code, out, err) = run(&["check", sp.to_str().unwrap()]);
    assert_eq!(code, 0, "qualified module calls unaffected: out={out} err={err}");
}

#[test]
fn static_checks_catch_builtin_argument_kinds() {
    let dir = tmp_dir("static_kinds");
    let bad = [
        ("x = upper(5)\n", "builtin `upper` argument 1 expects string, got number"),
        ("x = join(1, [\"a\"])\n", "builtin `join` argument 1 expects string, got number"),
        ("x = join(\"-\", \"ab\")\n", "builtin `join` argument 2 expects list, got string"),
        ("x = keys([1, 2])\n", "builtin `keys` argument 1 expects map, got list"),
        ("x = entries([1, 2])\n", "builtin `entries` argument 1 expects map, got list"),
        ("xs = [1, 2]\nx = map(fn(y) => y, xs)\n", "builtin `map` argument 1 expects list, got fn"),
        ("xs = [1, 2]\nx = filter(\"ab\", fn(y) => true)\n", "builtin `filter` argument 1 expects list, got string"),
        ("x = range(\"a\")\n", "builtin `range` argument 1 expects number, got string"),
        ("x = int(true)\n", "builtin `int` argument 1 expects string or number, got bool"),
        ("x = put(1, \"a\", 2)\n", "builtin `put` argument 1 expects map, got number"),
        ("x = merge({a: 1}, 2)\n", "builtin `merge` argument 2 expects map, got number"),
        ("x: number = upper(\"a\")\n", "contract number wants number, expression is string"),
        ("x: string = len(\"a\")\n", "contract string wants string, expression is number"),
        ("x: map = join(\"-\", [\"a\"])\n", "contract map wants map, expression is string"),
        ("x: list = str(1)\n", "contract list wants list, expression is string"),
    ];
    for (i, (src, want)) in bad.iter().enumerate() {
        let p = dir.join(format!("kbad{i}.ail"));
        fs::write(&p, src).unwrap();
        let (code, out, err) = run(&["check", p.to_str().unwrap()]);
        assert_eq!(code, 15, "check must reject wrong arg kind ({src}): out={out} err={err}");
        assert!(out.contains("E_STATIC"), "diagnostic code missing ({src}): {out}");
        assert!(out.contains(want) || err.contains(want), "expected `{want}` for `{src}`, got out={out} err={err}");
    }
    let good = r#"s: string = "abc"
n: number = 42
m = {a: 1, b: 2}
xs = [1, 2, 3]
u = upper(s)
j = join("-", split(s, "b"))
ks = keys(m)
vs = values(xs)
vm = values(m)
r = range(n)
i = int(s)
i2 = int(3.5)
mk = merge(m, {c: 3})
ps = put(m, "d", 4)
so = sum(xs)
srt = sort(xs)
lines_count = count_lines("a\nb")
# lambda params are lexically scoped: a shadowed node contract must not leak in
f = fn(n) => n + 1
k = f(n)
# unknown-kind values pass through
dyn = parse_json("{\"a\": 1}")
u2 = upper(get(dyn, "a"))
g = map([1, 2], fn() => {x: 1})
"#;
    let gp = dir.join("kgood.ail");
    fs::write(&gp, good).unwrap();
    let (code, out, err) = run(&["check", gp.to_str().unwrap()]);
    assert_eq!(code, 0, "valid kinds must pass check: out={out} err={err}");
}

#[test]
fn sandbox_policy_enforces_fs_net_exec_env_ffi_and_cli() {
    let dir = tmp_dir("sandbox");
    let allowed = dir.join("allowed");
    let sub = allowed.join("sub");
    let outside = dir.join("outside");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(allowed.join("a.txt"), "hi").unwrap();
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    let a = allowed.to_str().unwrap().to_string();
    let o = outside.to_str().unwrap().to_string();
    let src = format!(
        r#"r = seq([
  fn() => sandbox_get(),
  fn() => sandbox_set({{read: ["{a}"], write: ["{a}"], exec: ["echo"], env: ["HOME"], net: ["127.0.0.1"], ffi: false}}),
  fn() => write_file("{a}/w.txt", "hi2"),
  fn() => read_file("{a}/a.txt"),
  fn() => attempt(fn() => read_file("/etc/hostname"), e => e["code"]),
  fn() => attempt(fn() => write_file("{o}/x.txt", "x"), e => e["code"]),
  fn() => attempt(fn() => read_file("{a}/../outside/secret.txt"), e => e["code"]),
  fn() => attempt(fn() => list_dir("{o}"), e => e["code"]),
  fn() => exec("echo", ["hi"])["out"],
  fn() => attempt(fn() => exec("cat", ["/etc/hostname"]), e => e["code"]),
  fn() => attempt(fn() => sh("echo hi"), e => e["code"]),
  fn() => env("HOME") != nil,
  fn() => attempt(fn() => env("PATH"), e => e["code"]),
  fn() => attempt(fn() => net_tcp_connect("127.0.0.2", 80), e => e["code"]),
  fn() => attempt(fn() => net_tcp_connect("127.0.0.1", 1), e => e["code"]),
  fn() => attempt(fn() => ffi_open(""), e => e["code"]),
  fn() => attempt(fn() => sandbox_set({{read: ["*"]}}), e => e["code"]),
  fn() => sandbox_set({{read: ["{a}/sub"]}}),
  fn() => attempt(fn() => read_file("{a}/a.txt"), e => e["code"]),
  fn() => write_file("{a}/sub/b.txt", "x"),
  fn() => attempt(fn() => sandbox_set({{bogus: true}}), e => e["code"]),
  fn() => attempt(fn() => sandbox_set({{read: 5}}), e => e["code"]),
  fn() => attempt(fn() => read_file("{o}/secret.txt"), e => e["code"])
])
ok = verify(
  r[0]["active"] == false
  and r[1]["active"] == true and r[1]["read"] == ["{a}"] and r[1]["write"] == ["{a}"]
  and r[1]["env"] == ["HOME"] and r[1]["exec"] == ["echo"] and r[1]["ffi"] == false
  and r[2] == "{a}/w.txt" and r[3] == "hi"
  and r[4] == "E_SANDBOX" and r[5] == "E_SANDBOX" and r[6] == "E_SANDBOX" and r[7] == "E_SANDBOX"
  and r[8] == "hi\n"
  and r[9] == "E_SANDBOX" and r[10] == "E_SANDBOX"
  and r[11] == true and r[12] == "E_SANDBOX"
  and r[13] == "E_SANDBOX" and r[14] == "E_NET"
  and r[15] == "E_SANDBOX" and r[16] == "E_SANDBOX"
  and r[17]["read"] == ["{a}/sub"] and r[17]["write"] == ["{a}"]
  and r[18] == "E_SANDBOX" and r[19] == "{a}/sub/b.txt"
  and r[20] == "E_ARGS" and r[21] == "E_TYPE" and r[22] == "E_SANDBOX",
  "sandbox policy enforcement")
print("sandbox-ok", ok)
"#
    );
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "sandbox interp failed: {ierr}");
    assert!(iout.contains("sandbox-oktrue"), "sandbox interp stdout: {iout} {ierr}");
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "sandbox AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "sandbox AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "sandbox interp/AOT mismatch");

    // CLI --sandbox / env / @file / embedded AOT policy / `ail test --sandbox`
    let cli_plan = write_plan(&dir, &format!("print(read_file(\"{a}/a.txt\"))\n"));
    let pol_json = format!("{{\"read\":[\"{a}\"]}}");
    let (c, out, err) = run(&["run", cli_plan.to_str().unwrap(), "--sandbox", &pol_json]);
    assert_eq!(c, 0, "cli --sandbox inline failed: {err}");
    assert_eq!(out.trim(), "hi", "cli inline stdout: {out}");
    let (c, _, err) = run(&["run", cli_plan.to_str().unwrap(), "--sandbox", "strict"]);
    assert_eq!(c, 13, "cli --sandbox strict should deny: {err}");
    assert!(err.contains("E_SANDBOX") && err.contains("sandbox denied read"), "strict stderr: {err}");
    let pf = dir.join("policy.json");
    fs::write(&pf, &pol_json).unwrap();
    for spec in [format!("@{}", pf.display()), pf.display().to_string()] {
        let (c, out, err) = run(&["run", cli_plan.to_str().unwrap(), "--sandbox", &spec]);
        assert_eq!(c, 0, "--sandbox {spec} failed: {err}");
        assert_eq!(out.trim(), "hi");
    }
    let (c, out, err) = run(&["run", cli_plan.to_str().unwrap()]);
    assert_eq!(c, 0, "no sandbox: {err}");
    assert_eq!(out.trim(), "hi");
    // AIL_SANDBOX env honored by interpreter
    let o = Command::new(bin()).args(["run", cli_plan.to_str().unwrap()]).env("AIL_SANDBOX", &pol_json).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "env inline stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "hi");
    let o = Command::new(bin()).args(["run", cli_plan.to_str().unwrap()]).env("AIL_SANDBOX", "strict").output().unwrap();
    assert_eq!(o.status.code(), Some(13), "env strict should deny");
    assert!(String::from_utf8_lossy(&o.stderr).contains("E_SANDBOX"));
    // AOT baked --sandbox policy + runtime env tightening
    let binp = dir.join("sandbox_aot");
    let (c, _, err) = run(&["build", cli_plan.to_str().unwrap(), "-o", binp.to_str().unwrap(), "--sandbox", &pol_json]);
    assert_eq!(c, 0, "build --sandbox failed: {err}");
    let o = Command::new(&binp).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "baked policy stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "hi");
    let o = Command::new(&binp).env("AIL_SANDBOX", "strict").output().unwrap();
    assert_eq!(o.status.code(), Some(13), "baked + env strict should deny");
    assert!(String::from_utf8_lossy(&o.stderr).contains("E_SANDBOX"));
    let pol_other = format!("{{\"read\":[\"{}\"]}}", outside.display());
    let o = Command::new(&binp).env("AIL_SANDBOX", &pol_other).output().unwrap();
    assert_eq!(o.status.code(), Some(13), "env cannot loosen baked policy");
    assert!(String::from_utf8_lossy(&o.stderr).contains("cannot loosen"));
    // ail test --sandbox
    let (c, out, _) = run(&["test", cli_plan.to_str().unwrap(), "--sandbox", "strict"]);
    assert_eq!(c, 13, "test --sandbox strict exit");
    assert!(out.contains("\"failed\":1") && out.contains("E_SANDBOX"), "test --sandbox output: {out}");
    let (c, out, err) = run(&["test", cli_plan.to_str().unwrap(), "--sandbox", &pol_json]);
    assert_eq!(c, 0, "test --sandbox allowed: {err}");
    assert!(out.contains("\"ok\":true"), "test --sandbox output: {out}");
}

#[test]
fn sandbox_os_isolation_landlock_seccomp_works_in_interp_and_aot() {
    if !cfg!(target_os = "linux") { return; }
    let dir = tmp_dir("sandbox_os");
    let allowed = dir.join("allowed");
    let outside = dir.join("outside");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(allowed.join("a.txt"), "hi\n").unwrap();
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    let a = allowed.to_str().unwrap().to_string();
    let o = outside.to_str().unwrap().to_string();
    let src = format!(
        r##"h = ffi_open("")
r = seq([
  fn() => sandbox_get(),
  fn() => sandbox_set({{read: ["{a}"], write: ["{a}"], exec: ["echo"], env: false, net: false, ffi: true, os: true}}),
  fn() => read_file("{a}/a.txt"),
  fn() => write_file("{a}/w.txt", "ok"),
  fn() => ffi_call(h, "open", "int(char*, int, int)", ["{a}/a.txt", 0, 0]),
  fn() => ffi_call(h, "open", "int(char*, int, int)", ["{o}/secret.txt", 0, 0]),
  fn() => ffi_call(h, "open", "int(char*, int, int)", ["{o}/x.txt", 577, 420]),
  fn() => ffi_call(h, "syscall", "long(long,long,long,long,long,long)", [272, 0, 0, 0, 0, 0]),
  fn() => ffi_call(h, "socket", "int(int, int, int)", [2, 1, 0]),
  fn() => exec("echo", ["hi"])["out"],
  fn() => attempt(fn() => read_file("{o}/secret.txt"), e => e["code"]),
  fn() => attempt(fn() => sandbox_set({{os: false}}), e => e["code"]),
  fn() => attempt(fn() => sandbox_set({{os: "yes"}}), e => e["code"])
])
ok = verify(
  r[0]["active"] == false
  and r[1]["active"] == true and r[1]["os"] == true and r[1]["read"] == ["{a}"]
  and r[2] == "hi\n" and r[3] == "{a}/w.txt"
  and r[4] >= 3 and r[5] == -1 and r[6] == -1
  and r[7] == -1 and r[8] == -1
  and r[9] == "hi\n"
  and r[10] == "E_SANDBOX" and r[11] == "E_SANDBOX" and r[12] == "E_TYPE",
  "os sandbox isolation"
)
print("sandbox-os-ok", ok)
"##
    );
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "sandbox os interp failed: {ierr}");
    assert!(iout.contains("sandbox-os-oktrue"), "sandbox os interp stdout: {iout} {ierr}");
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "sandbox os AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "sandbox os AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "sandbox os interp/AOT mismatch");
}

#[test]
fn image_linalg_stats_ml_modules_work_in_interp_and_aot() {
    let dir = tmp_dir("dsml");
    let src = r##"use "std/image" as img
use "std/linalg" as la
use "std/stats" as st
use "std/ml" as ml

im = img::image_new(3, 2, [10, 20, 30, 255])
im2 = img::image_set_pixel(im, 1, 0, [100, 150, 200, 255])
im3 = img::image_set_pixel(im2, 2, 1, [5, 6, 7, 128])
png = img::png_encode(im3)
bmp = img::bmp_encode(im2)
ppm = img::ppm_encode(im2)
png3 = img::png_decode(png)
g = img::image_grayscale(im2)
bl = img::image_blend(im, im2, 0.5)
cr = img::image_crop(im2, 1, 0, 2, 1)
fh = img::image_flip_h(im2)
fv = img::image_flip_v(im2)
r90 = img::image_rotate90(im2)
rs = img::image_resize_nearest(im2, 6, 4)
img_ok = verify(
  img::image_diff(im3, png3) == 0
  and img::image_diff(im3, img::image_decode(png)) == 0
  and img::image_diff(im2, img::bmp_decode(bmp)) == 0
  and img::image_diff(im2, img::image_decode(bmp)) == 0
  and img::image_diff(im2, img::ppm_decode(ppm)) == 0
  and img::image_diff(im2, img::image_decode(ppm)) == 0
  and img::image_pixel(png3, 2, 1) == [5, 6, 7, 128]
  and img::image_pixel(cr, 0, 0) == [100, 150, 200, 255]
  and img::image_pixel(cr, 1, 0) == [10, 20, 30, 255]
  and img::image_pixel(fh, 0, 0) == [10, 20, 30, 255]
  and img::image_pixel(fh, 1, 0) == [100, 150, 200, 255]
  and img::image_pixel(fv, 1, 1) == [100, 150, 200, 255]
  and r90["w"] == 2 and r90["h"] == 3 and img::image_pixel(r90, 0, 0) == [10, 20, 30, 255]
  and rs["w"] == 6 and rs["h"] == 4
  and img::image_pixel(g, 1, 0) == [141, 141, 141, 255]
  and img::image_pixel(bl, 1, 0) == [55, 85, 115, 255]
  and attempt(fn() => img::png_decode(bytes_from_text("nope")), e => e["code"]) == "E_IMAGE"
  and attempt(fn() => img::image_encode(im, "tiff"), e => e["code"]) == "E_IMAGE",
  "image"
)
# PNG fixtures generated by Python zlib using row filters 1/2 and 3/4
pf1 = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d49484452000000030000000208060000009d74661a0000001349444154789c636450f5ca9f02054ca6480000750c07fe2db916740000000049454e44ae426082"))
pf2 = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d49484452000000030000000208060000009d74661a0000001b49444154789c636650f5ca9fb27ce7997b1f99a7b198c2c1145300809a08e9551e366c0000000049454e44ae426082"))
exp_px = [0, 37, 74, 111, 148, 185, 222, 3, 40, 77, 114, 151, 53, 90, 127, 164, 201, 238, 19, 56, 93, 130, 167, 204]
pf_ok = verify(pf1["pix"] == exp_px and pf2["pix"] == exp_px, "png filters 1-4")
gif_static = img::gif_decode(hex_decode_bytes("47494638396104000300820000ff000000ff000000ffffff0000ffffff00ff00000000000021f90401000002002c000000000400030000080d000104103080400181040d0604003b"))
gif_inter = img::gif_decode(hex_decode_bytes("47494638396104000300f20000ff000000ff000000ffffff0000ffffff00ff00000000000021f904010000020021ff0b496d6167654d616769636b0e67616d6d613d302e343534353435002c00000000040003004003060821c354ae24003b"))
gif_frames = img::gif_decode_frames(hex_decode_bytes("474946383961030002008100000a141ec8643232b44600000021ff0b4e45545343415045322e30030100000021f904080a0000002c00000000030002000008090001040000400080800021f90408140000002c000000000300020081c86432f0f0f0000000000000080800010400201040400021f904081e0000002c0000000003000200810a141e32b44600000000000008080003000820304040003b"))
exp_static = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 0, 255, 255, 0, 255, 0, 255, 255, 255, 255, 0, 255, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 0, 255, 255, 0, 255, 0, 255, 255, 255, 255, 0, 255, 255]
exp_inter = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 0, 255, 255, 0, 255, 0, 0, 255, 0, 255, 255, 0, 255, 0, 255, 255, 255, 255, 0, 255, 255, 0, 0, 255, 0, 255, 255, 0, 255, 0, 255, 255, 255, 255, 0, 255, 255]
exp_f0 = [10, 20, 30, 255, 200, 100, 50, 255, 10, 20, 30, 255, 10, 20, 30, 255, 50, 180, 70, 255, 10, 20, 30, 255]
exp_f1 = [200, 100, 50, 255, 240, 240, 240, 255, 200, 100, 50, 255, 200, 100, 50, 255, 240, 240, 240, 255, 200, 100, 50, 255]
exp_f2 = [50, 180, 70, 255, 10, 20, 30, 255, 50, 180, 70, 255, 50, 180, 70, 255, 10, 20, 30, 255, 50, 180, 70, 255]
gif_enc = img::image_encode(im2, "gif")
gif_big = {w: 20, h: 15, pix: flat_map(range(300), fn(i) => [i % 256, (i * 3) % 256, (i * 5) % 256, 255])}
gif_big_enc = img::gif_encode(gif_big)
gif_big_dec = img::gif_decode(gif_big_enc)
gif_ok = verify(
  img::image_diff(gif_static, {w: 4, h: 3, pix: exp_static}) == 0
  and img::image_diff(gif_inter, {w: 4, h: 3, pix: exp_inter}) == 0
  and img::image_diff(gif_static, img::image_decode(hex_decode_bytes("47494638396104000300820000ff000000ff000000ffffff0000ffffff00ff00000000000021f90401000002002c000000000400030000080d000104103080400181040d0604003b"))) == 0
  and len(gif_frames) == 3 and gif_frames[0]["delay_ms"] == 100 and gif_frames[1]["delay_ms"] == 200 and gif_frames[2]["delay_ms"] == 300
  and img::image_diff(gif_frames[0]["image"], {w: 3, h: 2, pix: exp_f0}) == 0
  and img::image_diff(gif_frames[1]["image"], {w: 3, h: 2, pix: exp_f1}) == 0
  and img::image_diff(gif_frames[2]["image"], {w: 3, h: 2, pix: exp_f2}) == 0
  and img::image_diff(im2, img::gif_decode(gif_enc)) == 0
  and bytes_to_text(bytes_slice(gif_enc, 0, 6)) == "GIF89a"
  and gif_big_dec["w"] == 20 and gif_big_dec["h"] == 15 and len(gif_big_dec["pix"]) == 1200
  and img::image_pixel(gif_big_dec, 0, 0) == [0, 0, 0, 255]
  and attempt(fn() => img::gif_decode(bytes_from_text("GIF89a")), e => e["code"]) == "E_IMAGE",
  "gif"
)

a = [[1, 2], [3, 4]]
b2 = [[5, 6], [7, 8]]
inv = la::inverse(a)
pa = la::matmul(inv, a)
inv_err = fold(range(2), 0.0, fn(acc, i) => fold(range(2), acc, fn(acc2, j) => acc2 + abs(pa[i][j] - when i == j { true => 1, _ => 0 })))
lin_ok = verify(
  la::matmul(a, b2) == [[19, 22], [43, 50]]
  and la::transpose(a) == [[1, 3], [2, 4]]
  and la::add(a, a) == [[2, 4], [6, 8]]
  and la::scale(a, 2) == [[2, 4], [6, 8]]
  and la::hadamard(a, b2) == [[5, 12], [21, 32]]
  and la::dot([1, 2, 3], [4, 5, 6]) == 32
  and la::norm([3, 4]) == 5
  and la::normalize([3, 4]) == [0.6, 0.8]
  and la::matvec(a, [1, 1]) == [3, 7]
  and la::vecmat([1, 1], a) == [4, 6]
  and la::outer([1, 2], [3, 4]) == [[3, 4], [6, 8]]
  and la::solve([[2, 1], [1, 3]], [5, 10]) == [1, 3]
  and la::det([[1, 2], [3, 4]]) == -2
  and abs(la::det([[1, 2, 3], [0, 1, 4], [5, 6, 0]]) - 1) < 1e-9
  and la::pow([[1, 1], [1, 0]], 10) == [[89, 55], [55, 34]]
  and la::trace([[1, 2], [3, 4]]) == 5
  and la::identity(3) == [[1, 0, 0], [0, 1, 0], [0, 0, 1]]
  and inv_err < 1e-9
  and attempt(fn() => la::solve([[1, 2], [2, 4]], [1, 2]), e => e["code"]) == "E_LINALG"
  and attempt(fn() => la::matmul(a, [[1, 2, 3]]), e => e["code"]) == "E_LINALG",
  "linalg"
)

xs = [2, 4, 4, 4, 5, 5, 7, 9]
st_ok = verify(
  st::mean(xs) == 5
  and st::median(xs) == 4.5
  and st::mode(xs) == 4
  and st::quantile(xs, 0.5) == 4.5
  and st::percentile(xs, 50) == 4.5
  and st::variance(xs, 0) == 4
  and st::stddev(xs, 0) == 2
  and st::correlation([1, 2, 3], [2, 4, 6]) == 1
  and st::linreg([1, 2, 3], [2, 4, 6])["slope"] == 2
  and st::linreg([1, 2, 3], [2, 4, 6])["intercept"] == 0
  and st::linreg([1, 2, 3], [2, 4, 6])["r2"] == 1
  and st::histogram([1, 2, 3, 4], 2) == {edges: [1, 2.5, 4], counts: [2, 2]}
  and st::moving_average([1, 2, 3, 4], 2) == [1.5, 2.5, 3.5]
  and abs(st::normal_cdf(0) - 0.5) < 1e-9
  and abs(st::normal_cdf(1.96) - 0.975) < 1e-4
  and abs(st::normal_pdf(0, 0, 1) - 0.39894228) < 1e-6
  and abs(st::erf(1) - 0.84270079) < 1e-6
  and attempt(fn() => st::mean([]), e => e["code"]) == "E_STATS",
  "stats"
)

fit = ml::logistic_fit([[0, 0], [0, 1], [1, 0], [1, 1]], [0, 0, 0, 1], {lr: 0.5, epochs: 500})
w = fit["weights"]
bb = fit["bias"]
prob = pt => ml::sigmoid(bb + fold(range(2), 0.0, fn(acc, j) => acc + w[j] * pt[j]))
km = ml::kmeans([[0, 0], [0, 1], [10, 10], [10, 11]], 2, {})
cs = sort_by(km["centroids"], p => p[0])
cm = ml::confusion_matrix([0, 1, 1, 0], [0, 1, 0, 0], [0, 1])
ml_ok = verify(
  ml::sigmoid(0) == 0.5
  and ml::relu(-2) == 0 and ml::relu(3) == 3
  and ml::softmax([0, 0]) == [0.5, 0.5]
  and ml::layer_forward([1, 2], [[1, 0], [0, 1]], [0, 0], "linear") == [1, 2]
  and ml::mlp_forward([{w: [[1, 0]], b: [0], act: "relu"}, {w: [[2]], b: [1]}], [-3, 2]) == [1]
  and ml::knn([[0, 0], [1, 0], [10, 10]], [0, 0, 1], [0.2, 0.1], 2) == 0
  and ml::knn([[0, 0], [1, 0], [10, 10]], [0, 0, 1], [9, 9], 1) == 1
  and fit["loss"] < 0.25
  and prob([0, 0]) < 0.5 and prob([1, 1]) > 0.5
  and abs(cs[0][0] - 0) < 1e-9 and abs(cs[0][1] - 0.5) < 1e-9
  and abs(cs[1][0] - 10) < 1e-9 and abs(cs[1][1] - 10.5) < 1e-9
  and km["labels"][0] != km["labels"][2]
  and km["inertia"] == 1
  and cm["matrix"] == [[2, 0], [1, 1]] and cm["accuracy"] == 0.75
  and attempt(fn() => ml::layer_forward([1], [[1, 2]], [0], "linear"), e => e["code"]) == "E_ML",
  "ml"
)
jpg_g = img::image_decode(read_bytes("__JG__"))
jpg_c = img::image_decode(read_bytes("__JC__"))
jpg_420 = img::image_decode(read_bytes("__J420__"))
jpg_r = img::image_decode(read_bytes("__JR__"))
jpg_prog = img::image_decode(read_bytes("__JP__"))
jpg_orig = {w: 16, h: 16, pix: flat_map(range(16), fn(y) => (
  flat_map(range(16), fn(x) => (
    when x < 8 {
      true => when y < 8 { true => [220, 30, 40, 255], false => [30, 60, 210, 255] },
      false => when y < 8 { true => [20, 180, 70, 255], false => [240, 220, 40, 255] }
    }
  ))
))}
jpg_420_orig = {w: 32, h: 24, pix: flat_map(range(32 * 24), fn(i) => (
  let x = i % 32 in
  let y = floor(i / 32) in
  [(x * 8) % 256, (y * 10) % 256, ((x + y) * 5) % 256, 255]
))}
jpg_420_mean = fold(range(len(jpg_420_orig["pix"])), 0, fn(acc, i) => acc + abs(jpg_420["pix"][i] - jpg_420_orig["pix"][i])) / len(jpg_420_orig["pix"])
jpg_ok = verify(
  jpg_g["w"] == 16 and jpg_g["h"] == 16 and abs(img::image_pixel(jpg_g, 1, 0)[0] - 15) <= 2 and abs(img::image_pixel(jpg_g, 0, 1)[0] - 7) <= 2
  and jpg_c["w"] == 16 and jpg_c["h"] == 16 and img::image_diff(jpg_c, jpg_orig) <= 2
  and img::image_diff(jpg_r, jpg_c) <= 1
  and jpg_420["w"] == 32 and jpg_420["h"] == 24 and jpg_420_mean < 10
  and jpg_prog["w"] == 16 and jpg_prog["h"] == 16 and abs(img::image_pixel(jpg_prog, 0, 0)[0] - 207) <= 2 and abs(img::image_pixel(jpg_prog, 15, 15)[2] - 46) <= 2
  and attempt(fn() => img::jpeg_decode(bytes_from_text("notjpeg")), e => e["code"]) == "E_IMAGE",
  "jpeg"
)
pngv_pal8 = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d494844520000000400000002080300000048768d510000000c504c54450a141ec8643232b446f0f0f09e9b0d6d0000000374524e53ff80007f6d68780000001249444154789c6360606462666066626400000046000d5e728b870000000049454e44ae426082"))
pngv_pal2 = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d494844520000000400000002020300000002c695f00000000c504c54450a141ec8643232b446f0f0f09e9b0d6d0000000374524e53ff80007f6d68780000000c49444154789c639066780200013901004564919b0000000049454e44ae426082"))
pngv_gray2 = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d494844520000000400000002020000000010733a1e0000000274524e5300010194fdae0000000c49444154789c639066780200013901004564919b0000000049454e44ae426082"))
pngv_gray1 = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d4948445200000008000000010100000000cb7bd2ee0000000a49444154789c6358050000ac00ab660be46b0000000049454e44ae426082"))
pngv_gray16 = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d4948445200000003000000021000000000e88fe5850000001649444154789c63606070706868603870e0ff7f0505001d67053f6c9b88f20000000049454e44ae426082"))
pngv_rgba16 = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d49484452000000020000000210060000002226d1670000002a49444154789c63e0e212119193d3d03032b2b171730b0860888a4a49c9cbaba8686aeae999366dc102007d220aa1a82e67e50000000049454e44ae426082"))
pngv_inter_rgba = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d494844520000000b000000090803000001a4bd1689000000206348524d00007a26000080840000fa00000080e8000075300000ea6000003a98000017709cba513c0000012c504c5445000000730069e600d25c1d77cf1de0453a85b83aee2e5793a157fc1774a18a740a0091af739118e691815cae26cfae8f45cb34b8cb9d2ee842a1e8ab1700152e002a45003f5c00548a007ea10093b800a8cf00bd001d23171d382e1d4d451d62731d8c8a1da1a11db6b81dcbe61df5003a46173a5b2e3a705c3a9a733aaf8a3ac4a13ad9cf3a03e63a1800576917577e4557a85c57bd7357d28a57e7b85711cf5726e6573b00748c2e74b64574cb5c74e07374f5a1741fb87434cf7449e6745e1791c42e91d94591ee5c91038a912da19142b89157cf916c00aed217aee72eaefc45ae1173ae3b8aae50a1ae65b8ae7ae6aea400cbf517cb0a2ecb1f5ccb4973cb5e8acb73a1cb88cfcbb2e6cbc700e81817e82d45e8575ce86c73e8818ae896b8e8c0cfe8d5e6e8eaffffff2ea7bc880000001474524e538080808080808080808080808080808080808080ac51ad8d00000001624b4744635cbe2daa0000000774494d4507ea0c1a14291f533e510c0000007b4944415408d705c1836202000040c197b5cce5dab26d5bab968dffff88eec0cef989951ba56a03b34d4859d9c2f078130885a3d204e3a966b15c61b208be1d042591581c45a5566f3299cdffb45cae77e30ba7cbed11797dfe1ff12fc9942c9dc9e6e4f9421155bbd3ed7df507c3919af5ff46b7dded0ffae3e903ecf212f450e311650000000049454e44ae426082"))
pngv_inter_pal = img::png_decode(hex_decode_bytes("89504e470d0a1a0a0000000d4948445200000004000000020403000001fa8150c6000000206348524d00007a26000080840000fa00000080e8000075300000ea6000003a98000017709cba513c0000000f504c544532b446c864320a141ef0f0f0ffffff5cadaf8a0000000274524e5300809b2b4e1800000001624b4744048f68d9510000000774494d4507ea0c1a14291f533e510c000000114944415408d7635060606010663010020001c70076cef2ac160000000049454e44ae426082"))
pngv_exp_pal = [10, 20, 30, 255, 200, 100, 50, 128, 50, 180, 70, 0, 240, 240, 240, 255, 240, 240, 240, 255, 50, 180, 70, 0, 200, 100, 50, 128, 10, 20, 30, 255]
pngv_exp_gray2 = [0, 0, 0, 255, 85, 85, 85, 0, 170, 170, 170, 255, 255, 255, 255, 255, 255, 255, 255, 255, 170, 170, 170, 255, 85, 85, 85, 0, 0, 0, 0, 255]
pngv_exp_gray1 = [255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255]
pngv_exp_gray16 = [0, 0, 0, 255, 64, 64, 64, 255, 128, 128, 128, 255, 192, 192, 192, 255, 255, 255, 255, 255, 32, 32, 32, 255]
pngv_exp_rgba16 = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160]
pngv_ok = verify(
  pngv_pal8["pix"] == pngv_exp_pal and pngv_pal2["pix"] == pngv_exp_pal
  and pngv_gray2["pix"] == pngv_exp_gray2 and pngv_gray1["pix"] == pngv_exp_gray1
  and pngv_gray16["pix"] == pngv_exp_gray16 and pngv_rgba16["pix"] == pngv_exp_rgba16
  and img::image_diff(pngv_inter_pal, pngv_pal8) == 0
  and pngv_inter_rgba["w"] == 11 and pngv_inter_rgba["h"] == 9 and len(pngv_inter_rgba["pix"]) == 396
  and attempt(fn() => img::png_decode(bytes_from_text("bad")), e => e["code"]) == "E_IMAGE",
  "png variants"
)
jpg_enc = img::image_encode(jpg_orig, "jpeg")
jpg_rt = img::image_decode(jpg_enc)
jpg422 = img::jpeg_encode422(jpg_orig)
jpg420 = img::jpeg_encode420(jpg_orig)
jpg422_rt = img::image_decode(jpg422)
jpg420_rt = img::image_decode(jpg420)
jpg_grad = {w: 32, h: 24, pix: flat_map(range(32 * 24), fn(i) => (
  let x = i % 32 in
  let y = floor(i / 32) in
  [floor(x * 255 / 31), floor(y * 255 / 23), floor((x + y) * 255 / 54), 255]
))}
g444 = img::jpeg_encode(jpg_grad)
g422 = img::jpeg_encode422(jpg_grad)
g420 = img::jpeg_encode420(jpg_grad)
jpg_enc_ok = verify(
  bytes_to_ints(bytes_slice(jpg_enc, 0, 3)) == [255, 216, 255]
  and jpg_rt["w"] == 16 and jpg_rt["h"] == 16 and img::image_diff(jpg_rt, jpg_orig) <= 3
  and img::image_diff(img::jpeg_decode(jpg_enc), jpg_rt) == 0
  and bytes_to_ints(bytes_slice(img::image_encode(jpg_orig, "jpg"), 0, 2)) == [255, 216]
  and jpg422_rt["w"] == 16 and jpg422_rt["h"] == 16 and img::image_diff(jpg422_rt, jpg_orig) <= 120
  and jpg420_rt["w"] == 16 and jpg420_rt["h"] == 16 and img::image_diff(jpg420_rt, jpg_orig) <= 130
  and len(g420) < len(g422) and len(g422) < len(g444)
  and img::image_diff(img::jpeg_decode(g444), jpg_grad) <= 4
  and img::image_diff(img::jpeg_decode(g422), jpg_grad) <= 8
  and img::image_diff(img::jpeg_decode(g420), jpg_grad) <= 10
  and bytes_to_ints(bytes_slice(img::image_encode(jpg_orig, "jpeg420"), 0, 2)) == [255, 216]
  and bytes_to_ints(bytes_slice(img::image_encode(jpg_orig, "jpg422"), 0, 2)) == [255, 216],
  "jpeg encode"
)
bmp1 = img::image_decode(read_bytes("__B1__"))
bmp4 = img::image_decode(read_bytes("__B4__"))
bmp8 = img::image_decode(read_bytes("__B8__"))
bmp16 = img::image_decode(read_bytes("__B16__"))
bmpr8 = img::image_decode(read_bytes("__BR8__"))
bmpr4 = img::image_decode(read_bytes("__BR4__"))
bmp_pil8 = img::image_decode(read_bytes("__BP8__"))
bmp_pil1 = img::image_decode(read_bytes("__BP1__"))
bmp_exp8 = [0, 0, 0, 255, 30, 70, 110, 255, 60, 140, 220, 255, 90, 210, 74, 255, 90, 210, 74, 255, 60, 140, 220, 255, 30, 70, 110, 255, 0, 0, 0, 255]
bmp_ok = verify(
  bmp1["w"] == 8 and bmp1["h"] == 2 and bmp1["pix"][0] == 0 and bmp1["pix"][4] == 255 and len(bmp1["pix"]) == 64
  and bmp4["w"] == 4 and bmp4["h"] == 2 and bmp4["pix"][0] == 255 and bmp4["pix"][2] == 0 and len(bmp4["pix"]) == 32
  and bmp8["w"] == 4 and bmp8["h"] == 2 and len(bmp8["pix"]) == 32
  and slice(bmp_pil8["pix"], 0, 16) == [10, 20, 30, 255, 200, 100, 50, 255, 50, 180, 70, 255, 240, 240, 240, 255]
  and bmp_pil1["w"] == 7 and bmp_pil1["h"] == 2 and bmp_pil1["pix"][0] == 255 and bmp_pil1["pix"][4] == 0
  and bmp16["w"] == 2 and bmp16["h"] == 2 and bmp16["pix"] == [0, 0, 255, 255, 255, 255, 255, 255, 255, 0, 0, 255, 0, 255, 0, 255]
  and bmpr8["w"] == 4 and bmpr8["h"] == 3 and len(bmpr8["pix"]) == 48
  and bmpr8["pix"][0] == 60 and bmpr8["pix"][4] == 90 and bmpr8["pix"][16] == 30 and bmpr8["pix"][32] == 0 and bmpr8["pix"][40] == 30
  and bmpr4["w"] == 4 and bmpr4["h"] == 3 and bmpr4["pix"] == [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255]
  and attempt(fn() => img::bmp_decode(bytes_from_text("BM")), e => e["code"]) == "E_IMAGE",
  "bmp variants"
)
bmp_im = {w: 5, h: 3, pix: [10, 20, 30, 255, 10, 20, 30, 255, 10, 20, 30, 255, 200, 100, 50, 255, 200, 100, 50, 255, 240, 240, 240, 255, 10, 20, 30, 255, 10, 20, 30, 255, 200, 100, 50, 255, 200, 100, 50, 255, 10, 20, 30, 255, 200, 100, 50, 255, 240, 240, 240, 255, 10, 20, 30, 255, 200, 100, 50, 255]}
bmp8_b = img::bmp_encode8(bmp_im)
bmp8_r = img::bmp_encode_rle8(bmp_im)
bmp4_r = img::bmp_encode_rle4(bmp_im)
bmp8_ok = verify(
  img::image_diff(img::image_decode(bmp8_b), bmp_im) == 0
  and img::image_diff(img::image_decode(bmp8_r), bmp_im) == 0
  and img::image_diff(img::image_decode(bmp4_r), bmp_im) == 0
  and bytes_to_ints(bytes_slice(bmp8_b, 28, 32)) == [8, 0, 0, 0]
  and bytes_to_ints(bytes_slice(bmp8_r, 28, 32)) == [8, 0, 1, 0]
  and bytes_to_ints(bytes_slice(bmp4_r, 28, 32)) == [4, 0, 2, 0]
  and bytes_to_ints(bytes_slice(img::image_encode(bmp_im, "bmp8"), 0, 2)) == [66, 77]
  and bytes_to_ints(bytes_slice(img::image_encode(bmp_im, "bmp_rle8"), 0, 2)) == [66, 77]
  and bytes_to_ints(bytes_slice(img::image_encode(bmp_im, "bmp_rle4"), 0, 2)) == [66, 77],
  "bmp palette encode"
)
pngc2 = {w: 2, h: 1, pix: [10, 20, 30, 255, 200, 100, 50, 255]}
pngc4 = {w: 4, h: 1, pix: [10, 20, 30, 255, 200, 100, 50, 255, 50, 180, 70, 128, 240, 240, 240, 255]}
pngc4o = {w: 4, h: 1, pix: [10, 20, 30, 255, 200, 100, 50, 255, 50, 180, 70, 255, 240, 240, 240, 255]}
png_g = {w: 4, h: 2, pix: [0, 0, 0, 255, 64, 64, 64, 255, 128, 128, 128, 255, 200, 200, 200, 255, 255, 255, 255, 255, 32, 32, 32, 255, 10, 10, 10, 255, 220, 220, 220, 255]}
pngenc_ok = verify(
  img::image_diff(img::image_decode(img::png_encode_palette_bits(pngc2, 1)), pngc2) == 0
  and img::image_diff(img::image_decode(img::png_encode_palette_bits(pngc4, 2)), pngc4) == 0
  and img::image_diff(img::image_decode(img::png_encode_palette_bits(pngc4, 4)), pngc4) == 0
  and img::image_diff(img::image_decode(img::png_encode_palette(pngc4)), pngc4) == 0
  and img::image_diff(img::image_decode(img::png_encode_rgb(pngc4o)), pngc4o) == 0
  and img::image_diff(img::image_decode(img::png_encode_gray(png_g)), png_g) == 0
  and img::image_diff(img::image_decode(img::png_encode_rgba16(pngc4)), pngc4) == 0
  and bytes_to_ints(bytes_slice(img::png_encode_rgba16(pngc4), 24, 26)) == [16, 6]
  and bytes_to_ints(bytes_slice(img::image_encode(pngc4, "png_rgba16"), 0, 4)) == [137, 80, 78, 71]
  and attempt(fn() => img::png_encode_palette_bits(pngc4, 1), e => e["code"]) == "E_IMAGE"
  and attempt(fn() => img::png_encode_palette_bits(pngc4, 3), e => e["code"]) == "E_IMAGE"
  and bytes_to_ints(bytes_slice(img::image_encode(pngc4, "png_palette"), 0, 4)) == [137, 80, 78, 71]
  and bytes_to_ints(bytes_slice(img::image_encode(pngc4o, "png_rgb"), 0, 4)) == [137, 80, 78, 71]
  and bytes_to_ints(bytes_slice(img::image_encode(png_g, "png_gray"), 0, 4)) == [137, 80, 78, 71],
  "png encoders"
)
wp_ok = verify(
  bytes_to_ints(bytes_slice(img::image_encode(jpg_orig, "webp"), 0, 4)) == [82, 73, 70, 70]
  and img::image_diff(img::image_decode(img::image_encode(jpg_orig, "webp")), jpg_orig) == 0
  and img::image_decode(read_bytes("__WP1__"))["w"] == 12 and img::image_decode(read_bytes("__WP1__"))["h"] == 10
  and slice(img::image_decode(read_bytes("__WP1__"))["pix"], 0, 8) == [0, 0, 0, 255, 20, 0, 11, 255]
  and img::image_decode(read_bytes("__WP2__"))["w"] == 12 and img::image_decode(read_bytes("__WP2__"))["h"] == 10
  and attempt(fn() => img::webp_decode(bytes_from_text("bad")), e => e["code"]) == "E_IMAGE",
  "webp"
)
prog_ok = verify(
  img::image_diff(img::image_decode(read_bytes("__PJPG0__")), img::image_decode(read_bytes("__JPGB0__"))) == 0
  and img::image_diff(img::image_decode(read_bytes("__PJPG1__")), img::image_decode(read_bytes("__JPGB1__"))) == 0
  and img::image_diff(img::image_decode(read_bytes("__PJPG2__")), img::image_decode(read_bytes("__JPGB2__"))) == 0
  and img::image_diff(img::image_decode(read_bytes("__PJPG3__")), img::image_decode(read_bytes("__JPGB3__"))) == 0
  and img::image_decode(read_bytes("__PJPG0__"))["w"] == 27 and img::image_decode(read_bytes("__PJPG1__"))["h"] == 26,
  "progressive jpeg"
)
print("dsml-ok", img_ok, pf_ok, gif_ok, jpg_ok, jpg_enc_ok, wp_ok, pngv_ok, bmp_ok, bmp8_ok, pngenc_ok, prog_ok, lin_ok, st_ok, ml_ok)
"##;
    let fixdir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let src = src
        .replace("__JG__", fixdir.join("jpeg_gray.jpg").to_str().unwrap())
        .replace("__JC__", fixdir.join("jpeg_color444.jpg").to_str().unwrap())
        .replace("__J420__", fixdir.join("jpeg_color420.jpg").to_str().unwrap())
        .replace("__JR__", fixdir.join("jpeg_restart.jpg").to_str().unwrap())
        .replace("__JP__", fixdir.join("jpeg_progressive.jpg").to_str().unwrap())
        .replace("__B1__", fixdir.join("bmp_1bit.bmp").to_str().unwrap())
        .replace("__B4__", fixdir.join("bmp_4bit.bmp").to_str().unwrap())
        .replace("__B8__", fixdir.join("bmp_8bit.bmp").to_str().unwrap())
        .replace("__B16__", fixdir.join("bmp_16bit.bmp").to_str().unwrap())
        .replace("__BR8__", fixdir.join("bmp_rle8.bmp").to_str().unwrap())
        .replace("__BR4__", fixdir.join("bmp_rle4.bmp").to_str().unwrap())
        .replace("__BP8__", fixdir.join("bmp_pil8.bmp").to_str().unwrap())
        .replace("__BP1__", fixdir.join("bmp_pil1.bmp").to_str().unwrap())
        .replace("__PJPG0__", fixdir.join("jpeg_prog_gray.jpg").to_str().unwrap())
        .replace("__PJPG1__", fixdir.join("jpeg_prog_422.jpg").to_str().unwrap())
        .replace("__PJPG2__", fixdir.join("jpeg_prog_420.jpg").to_str().unwrap())
        .replace("__PJPG3__", fixdir.join("jpeg_prog_rgb33.jpg").to_str().unwrap())
        .replace("__JPGB0__", fixdir.join("jpeg_base_gray.jpg").to_str().unwrap())
        .replace("__JPGB1__", fixdir.join("jpeg_base_422.jpg").to_str().unwrap())
        .replace("__JPGB2__", fixdir.join("jpeg_base_420.jpg").to_str().unwrap())
        .replace("__JPGB3__", fixdir.join("jpeg_base_rgb33.jpg").to_str().unwrap())
        .replace("__WP1__", fixdir.join("webp_lossless.webp").to_str().unwrap())
        .replace("__WP2__", fixdir.join("webp_lossy.webp").to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "dsml interp failed: {ierr}");
    assert!(iout.contains("dsml-oktrue") && iout.matches("true").count() >= 14, "dsml stdout: {iout}");
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "dsml AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "dsml AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "dsml interp/AOT mismatch");
}

#[test]
fn gui_app_renders_html_text_dispatches_events_and_serves() {
    fn raw_http(port: u16, req: &str, retry: bool) -> String {
        use std::io::{Read, Write};
        for attempt in 0..100 {
            match std::net::TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut s) => {
                    s.write_all(req.as_bytes()).unwrap();
                    let mut out = String::new();
                    s.read_to_string(&mut out).unwrap();
                    return out;
                }
                Err(e) => {
                    if !retry || attempt == 99 { panic!("http connect {port}: {e}"); }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
        unreachable!()
    }
    let dir = tmp_dir("gui");
    let src = r##"use "std/gui" as gui
initial = {count: 0, name: "world", checked: false, level: 2}
view = st => gui::gui_window("Demo", [
  gui::gui_heading("Counter", {}),
  gui::gui_label("Count: " + str(st["count"]) + " / " + st["name"], {}),
  gui::gui_hbox([
    gui::gui_button("+1", "inc", {}),
    gui::gui_button("-1", "dec", {disabled: st["count"] == 0}),
    gui::gui_input("name", st["name"], "set_name", {placeholder: "name"}),
    gui::gui_checkbox("flag", st["checked"], "toggle", {text: "Enabled"}),
    gui::gui_slider("level", st["level"], 0, 10, 1, "set_level", {})
  ], {}),
  gui::gui_progress(st["count"], 10, {}),
  gui::gui_table(["key", "value"], [["count", st["count"]], ["name", st["name"]]], {}),
  gui::gui_canvas([{kind: "rect", x: 1, y: 2, w: 20, h: 10, fill: "#f00"}, {kind: "circle", cx: 30, cy: 20, r: 5}, {kind: "line", x1: 0, y1: 0, x2: 10, y2: 10, stroke: "#0f0"}, {kind: "text", x: 5, y: 40, text: "hi"}], 60, 50, {}),
  gui::gui_image("data:image/png;base64,AAAA", {alt: "pic"}),
  gui::gui_spacer({}),
  gui::gui_divider({})
], {})
update = (st, ev) => when ev["action"] {
  "inc" => merge(st, {count: st["count"] + 1}),
  "dec" => merge(st, {count: st["count"] - 1}),
  "set_name" => merge(st, {name: str(ev["payload"])}),
  "toggle" => merge(st, {checked: ev["payload"]}),
  "set_level" => merge(st, {level: ev["payload"]}),
  _ => st
}
app = gui::gui_app("Demo App", initial, view, update)
a1 = gui::gui_dispatch(app, "inc", nil)
a2 = gui::gui_dispatch(a1, "inc", nil)
a3 = gui::gui_dispatch(a2, "set_name", "<script>alert(1)</script>")
a4 = gui::gui_dispatch(a3, "toggle", true)
a5 = gui::gui_dispatch(a4, "set_level", 7)
a6 = gui::gui_click(a5, "inc")
html = gui::gui_render_html(a5)
frag = gui::gui_render(a5)
txt = gui::gui_render_text(a5)
ok = verify(
  gui::gui_state(a5) == {count: 2, name: "<script>alert(1)</script>", checked: true, level: 7} and gui::gui_state(a6)["count"] == 3
  and contains(frag, "Count: 2 / &lt;script&gt;alert(1)&lt;/script&gt;")
  and not contains(frag, "<script>alert")
  and contains(frag, "data-action=\"inc\"")
  and contains(frag, "<td>count</td><td>2</td>")
  and contains(frag, "<svg") and contains(frag, "<circle") and contains(frag, "<rect")
  and contains(frag, "src=\"data:image/png;base64,AAAA\"")
  and contains(html, "<!doctype html>") and contains(html, "guiSend") and contains(html, "Demo App")
  and contains(txt, "[window] Demo") and contains(txt, "Count: 2") and contains(txt, "[+1] -> inc")
  and contains(gui::gui_render(app), "disabled")
  and contains(gui::gui_render_text(gui::gui_dispatch(a5, "toggle", false)), "check flag = false")
  and attempt(fn() => gui::gui_state({}), e => e["code"]) == "E_GUI"
  and attempt(fn() => gui::gui_app("x", {}, view, nil), e => e["code"]) == "E_GUI",
  "gui headless")
ax = gui::gui_accessibility(a5)
ax_ok = verify(
  len(ax) > 8 and ax[0]["role"] == "window" and ax[0]["name"] == "Demo"
  and any(ax, fn(n) => n["role"] == "heading" and n["name"] == "Counter")
  and any(ax, fn(n) => n["role"] == "button" and n["name"] == "+1" and n["action"] == "inc")
  and any(ax, fn(n) => n["role"] == "button" and n["name"] == "-1" and n["disabled"] == false)
  and any(ax, fn(n) => n["role"] == "textbox" and n["name"] == "name" and n["value"] == "<script>alert(1)</script>")
  and any(ax, fn(n) => n["role"] == "checkbox" and n["checked"] == true and n["action"] == "toggle")
  and any(ax, fn(n) => n["role"] == "slider" and n["value"] == 7 and n["min"] == 0 and n["max"] == 10)
  and any(ax, fn(n) => n["role"] == "progressbar" and n["value"] == 2 and n["max"] == 10)
  and any(ax, fn(n) => n["role"] == "table" and n["rows"] == 2 and n["headers"] == 2)
  and any(ax, fn(n) => n["role"] == "img" and n["shape" + "s"] == 4)
  and any(ax, fn(n) => n["role"] == "img" and n["name"] == "pic"),
  "gui accessibility"
)
print("gui-ok", ok, ax_ok)
"##;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "gui interp failed: {ierr}");
    assert!(iout.contains("gui-oktruetrue"), "gui interp stdout: {iout} {ierr}");
    let (bc, aot_bin, be) = build_aot(&dir, src, &[]);
    assert_eq!(bc, 0, "gui AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "gui AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "gui interp/AOT mismatch");

    // Server mode: full HTML, event POST updates state, bad JSON -> ok:false, /state fragment.
    let port = alloc_ports(1)[0];
    let srv_src = r##"use "std/gui" as gui
initial = {count: 0, name: "world"}
view = st => gui::gui_window("Counter", [
  gui::gui_label("Count: " + str(st["count"]) + " / " + st["name"], {}),
  gui::gui_button("+1", "inc", {}),
  gui::gui_input("name", st["name"], "set_name", {})
], {})
update = (st, ev) => when ev["action"] {
  "inc" => merge(st, {count: st["count"] + 1}),
  "set_name" => merge(st, {name: str(ev["payload"])}),
  _ => st
}
app = gui::gui_app("Counter App", initial, view, update)
r = (let s = seq([fn() => print("ready"), fn() => gui::gui_serve(app, {port: __PORT__, max_requests: 4, timeout_ms: 8000})]) in print(json(s[1])))
"##.replace("__PORT__", &port.to_string());
    let srv_plan = dir.join("gui_srv.ail");
    fs::write(&srv_plan, srv_src).unwrap();
    let child = Command::new(bin()).args(["run", srv_plan.to_str().unwrap()]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let get_req = "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    let r1 = raw_http(port, get_req, true);
    assert!(r1.contains("<!doctype html>") && r1.contains("data-action=\"inc\""), "GET / response: {r1}");
    let body1 = "{\"action\":\"inc\",\"payload\":null}";
    let post1 = format!("POST /event HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body1.len(), body1);
    let r2 = raw_http(port, &post1, false);
    assert!(r2.contains("\"ok\":true") && r2.contains("Count: 1 / world"), "POST inc response: {r2}");
    let body2 = "not-json";
    let post2 = format!("POST /event HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body2.len(), body2);
    let r3 = raw_http(port, &post2, false);
    assert!(r3.contains("\"ok\":false") && r3.contains("\"error\""), "POST bad response: {r3}");
    let state_req = "GET /state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    let r4 = raw_http(port, state_req, false);
    assert!(r4.contains("Count: 1 / world") && r4.contains("gui-window"), "GET /state response: {r4}");
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "gui server failed: {}", String::from_utf8_lossy(&out.stderr));
    let sout = String::from_utf8_lossy(&out.stdout);
    assert!(sout.contains("\"served\":4") && sout.contains(&format!("\"port\":{port}")), "gui server stdout: {sout}");
}

#[test]
fn poly1305_avx2_and_sha512_vectors_match_interp_and_aot() {
    let dir = tmp_dir("crypto512");
    let src = r#"msg = n => fold(range(n), "", fn(acc, i) => acc + "a")
key = hex_decode_bytes("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
plens = [0, 16, 63, 64, 65, 127, 128, 129, 255, 256, 1000, 5000]
pexp = ["101112131415161718191a1b1c1d1e1f", "1dc91a14b5fded85c5ac3b7250d603d9", "fd18387fde1184449e3f43cd4fecc70a", "b58a63647d6a9610247f3c80bc12a824", "13567747e3b2129bb33f7b37392a07da", "222f18966adcbfeaf59c41757cda978e", "daa0437b0935d2b67bdc3a28e90078a8", "3cfaca4a6835c7a146976b80536cd22c", "1998f3adb35bb197dfa99cc37e94373c", "d1091f9352b4c36365e99576ebba1756", "8116afcbbf8d52e520cca2a794781f5e", "848c25f6e37a83d0d4172d61d1e97151"]
p_ok = verify(all(range(len(plens)), i => hex_encode(poly1305(key, msg(plens[i]))) == pexp[i]), "poly1305 vectors")
slens = [111, 112, 113, 127, 128, 129, 239, 240, 241, 5000]
sexp = ["fa9121c7b32b9e01733d034cfc78cbf67f926c7ed83e82200ef86818196921760b4beff48404df811b953828274461673c68d04e297b0eb7b2b4d60fc6b566a2", "c01d080efd492776a1c43bd23dd99d0a2e626d481e16782e75d54c2503b5dc32bd05f0f1ba33e568b88fd2d970929b719ecbb152f58f130a407c8830604b70ca", "55ddd8ac210a6e18ba1ee055af84c966e0dbff091c43580ae1be703bdb85da31acf6948cf5bd90c55a20e5450f22fb89bd8d0085e39f85a86cc46abbca75e24d", "828613968b501dc00a97e08c73b118aa8876c26b8aac93df128502ab360f91bab50a51e088769a5c1eff4782ace147dce3642554199876374291f5d921629502", "b73d1929aa615934e61a871596b3f3b33359f42b8175602e89f7e06e5f658a243667807ed300314b95cacdd579f3e33abdfbe351909519a846d465c59582f321", "4f681e0bd53cda4b5a2041cc8a06f2eabde44fb16c951fbd5b87702f07aeab611565b19c47fde30587177ebb852e3971bbd8d3fd30da18d71037dfbd98420429", "52c853cb8d907f3d4d6b889beb027985d7c273486d75f8baf26f80d24e90c74c6c3de3e22131582380a7d14d43f2941a31385439cd6ddc469f628015e50bf286", "4c296d90c61052a62ffb1dd196f1b7b09373b1f93e71836baebf89690546b7595684dbe9467a8e484fa0d1094272b4344a7c24f5fee8daedeb0bf549c985ab5f", "81bd43dcdb4d9a7bae6f4f3ebd771d5988481613097aa5de5774f9fdfc1d4230a608fa1a9dfe3147dc88545df63513f93d13d92d27963926e5a3632aaed4c8bb", "0a76c190740222c4ae52b525ff4055e06543c22cd1617f342113742befe4a8ea3e50e1e5491e9bcfcb25baf041734ff1f5675207b6d7fc7f9c334db07e8e48c0"]
s_ok = verify(all(range(len(slens)), i => sha512(msg(slens[i])) == sexp[i]), "sha512 padding vectors")
big = msg(70000)
a = chacha20_poly1305_encrypt(key, big, {nonce: bytes_from_ints([0,0,0,0,0,0,0,0,0,0,0,0])})
d = chacha20_poly1305_decrypt(key, bytes_from_ints([0,0,0,0,0,0,0,0,0,0,0,0]), a["ciphertext"], a["tag"])
round = verify(bytes_to_text(d) == big, "aead large roundtrip")
print("crypto-ok", p_ok, s_ok, round, sha512(big), hex_encode(poly1305(key, big)), sha256(a["tag"]))
"#;
    let plan = write_plan(&dir, src);
    let run_plan = |env: &[(&str, &str)]| -> String {
        let mut c = Command::new(bin());
        c.args(["run", plan.to_str().unwrap()]);
        for (k, v) in env { c.env(k, v); }
        let o = c.output().unwrap();
        assert_eq!(o.status.code(), Some(0), "crypto interp stderr: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let iout = run_plan(&[]);
    assert!(iout.starts_with("crypto-oktruetruetrue"), "crypto stdout: {iout}");
    let iout_scalar = run_plan(&[("AIL_NO_CHACHA_AVX2", "1")]);
    assert_eq!(iout_scalar, iout, "poly1305 avx2/scalar interp parity");
    let (bcode, aot_bin, berr) = build_aot(&dir, src, &[]);
    assert_eq!(bcode, 0, "crypto AOT build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "crypto AOT stderr: {}", String::from_utf8_lossy(&aout.stderr));
    let astr = String::from_utf8_lossy(&aout.stdout).trim().to_string();
    assert_eq!(astr, iout, "crypto interp/AOT parity");
    let asw = Command::new(&aot_bin).env("AIL_NO_CHACHA_AVX2", "1").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&asw.stdout).trim(), iout, "crypto AOT avx2/scalar parity");
}

#[test]
fn p521_certificates_curves_and_builtin_verify() {
    let dir = tmp_dir("p521");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |n: &str| manifest.join("tests/fixtures").join(n).to_str().unwrap().to_string();
    let have_openssl = Command::new("openssl").arg("version").output().map(|o| o.status.success()).unwrap_or(false);
    let pp = alloc_ports(7);
    let (p1, p2, p3, p4, p5, p6, _p7) = (pp[0], pp[1], pp[2], pp[3], pp[4], pp[5], pp[6]);
    let mut children = ChildGuard::new();
    // P-521 ECDSA certificate servers: TLS 1.3 and TLS 1.2, plain and mTLS.
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server".into(), p1.to_string(), fx("p521_srv.pem"), fx("p521_srv.key")]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server".into(), p2.to_string(), fx("p521_srv.pem"), fx("p521_srv.key"), "tls12".into()]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server_mtls".into(), p3.to_string(), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"), fx("p521_ca.pem")]);
    children.spawn_py(vec![fx("pure_tls_peer.py"), "server_mtls".into(), p4.to_string(), fx("pure_tls_srv.pem"), fx("pure_tls_srv.key"), fx("p521_ca.pem"), "tls12".into()]);
    // OpenSSL server forcing P-521 key exchange (TLS 1.3) for the client curve option.
    if have_openssl {
        let mut c = Command::new("openssl");
        c.args([
            "s_server".into(), "-accept".into(), format!("127.0.0.1:{p5}"),
            "-cert".into(), fx("p521_srv.pem"), "-key".into(), fx("p521_srv.key"),
            "-tls1_3".into(), "-groups".into(), "P-521".into(), "-www".into(), "-quiet".into(),
        ]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        children.0.push(c.spawn().unwrap());
    }
    let mut wait_list = vec![p1, p2, p3, p4];
    if have_openssl { wait_list.push(p5); }
    wait_ports(&wait_list, "p521");

    // AIL TLS server using the P-521 certificate/private key; OpenSSL clients force ECDHE P-521.
    let n_conn = if have_openssl { 4 } else { 2 };
    let srv_src = r#"l = net_tcp_listen("127.0.0.1", __PORT__)
ready = net_local(l)
listening = print("ready-p521:", ready["port"])
handled = when ready { rp => loop_while(0, fn(i) => i < __N__, fn(i) => when net_accept(l, {timeout_ms: 15000}) {
  nil => stop(i),
  c => when attempt(fn() => net_tls_accept(c, "__CERT__", "__KEY__"), err => {err: true}) {
    {err: _} => i + 1,
    t => when seq([
      fn() => net_read(t, 4096, {timeout_ms: 4000}),
      fn() => net_write(t, "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nok:" + str(i), {timeout_ms: 4000}),
      fn() => net_close(t)
    ]) { _ => i + 1 }
  }
}) }
verify(handled == __N__, "p521 server handled all connections")
print("p521srv-ok", handled)
"#.replace("__PORT__", &p6.to_string()).replace("__N__", &n_conn.to_string())
   .replace("__CERT__", &fx("p521_srv.pem")).replace("__KEY__", &fx("p521_srv.key"));
    let srv_plan = dir.join("p521_srv.ail");
    fs::write(&srv_plan, &srv_src).unwrap();
    let mut srv_child = Command::new(bin()).args(["run", srv_plan.to_str().unwrap()])
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    wait_ready_line(&mut srv_child, "ready-p521:");

    // Python clients (TLS 1.3 and TLS 1.2) against our P-521 server.
    for (port, version, cert, key) in [(p6, "", "", ""), (p6, "tls12", "", "")] {
        let mut args = vec![fx("pure_tls_peer.py"), "client".into(), "localhost".into(), port.to_string(), fx("p521_ca.pem")];
        if !version.is_empty() { args.push(version.into()); }
        let _ = (cert, key);
        let o = Command::new("python3").args(&args).output().unwrap();
        assert!(o.status.success(), "python p521 client {version}: {}", String::from_utf8_lossy(&o.stderr));
        let body = String::from_utf8_lossy(&o.stdout);
        assert!(body.contains("ok:"), "python p521 client body: {body}");
    }
    if have_openssl {
        for ver in ["-tls1_3", "-tls1_2"] {
            let out = Command::new("openssl").args(["s_client", "-connect", &format!("127.0.0.1:{p6}"), "-CAfile", &fx("p521_ca.pem"), "-verify_return_error", "-servername", "localhost", "-groups", "P-521", ver])
                .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
                .spawn().and_then(|mut c| { use std::io::Write; let _ = c.stdin.as_mut().unwrap().write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"); c.wait_with_output() }).unwrap();
            let out_s = String::from_utf8_lossy(&out.stdout);
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && out_s.contains("Verify return code: 0 (ok)"), "openssl p521 {ver} client failed: {err}\n{out_s}");
        }
    }
    let sout = srv_child.wait_with_output().unwrap();
    assert!(sout.status.success(), "p521 server failed: {}", String::from_utf8_lossy(&sout.stderr));

    let src = r#"read_all_soft = t => loop_while(bytes_from_ints([]), fn(acc) => true, fn(acc) => when attempt(fn() => net_read(t, 4096, {timeout_ms: 2000}), e => nil) {
  nil => stop(acc),
  b => when len(b) { 0 => stop(acc), _ => bytes_concat(acc, b) }
})
fetch = (port, host, opts) => let h = net_tcp_connect("127.0.0.1", port, {timeout_ms: 8000}) in let t = net_tls_connect(h, host, opts) in seq([
  fn() => net_write(t, "GET /hello HTTP/1.1\r\nHost: " + host + "\r\nConnection: close\r\n\r\n"),
  fn() => read_all_soft(t),
  fn() => net_close(t)
])
x = hex_decode_bytes("011cac82c4d2c40ffd6559a6c737eeba4cad8db46492d570a6d127dae561808c41ee20cb9df1b0db83418f33fabd3cec956a0e1fdc55abf7cfe475d34b95d39d047b")
y = hex_decode_bytes("01e6dd61361534b68951c28ac7bba3e25da1790b79b1ac5800e0e7739e7491349f9d0e41a2f7592fc0a03cc48a593c80741bda31c4d7204fd1c67cd7d35a0aa38c08")
r = hex_decode_bytes("013f77ac924879b59c023b1689a7b26e4ff747527ca5439aaceb13d1fb86dc1bf2efdb00bda2983d2280ff2f307ce46c1478deb3ec467c70958d64712da5d6335b62")
s = hex_decode_bytes("4c120e2f12d9332fdd659272891be4c3bff65b27acdcd4f46c9dc806cd510d14f0e56437e062f960b31b921c4d2aaafedc01117730f34d7b010f4a404878817771")
v_ok = verify(ecdsa_p521_verify(x, y, "hello p521", r, s), "P-521 ECDSA builtin verifies OpenSSL signature")
v_no = verify(not ecdsa_p521_verify(x, y, "hello p521!", r, s), "P-521 ECDSA builtin rejects altered message")
v_arg = verify(attempt(fn() => ecdsa_p521_verify(hex_decode_bytes("00"), y, "hello p521", r, s), e => e["code"]) == "E_ARGS", "P-521 ECDSA builtin checks coordinate sizes")
r1 = fetch(__P1__, "localhost", {ca_file: "__CA__"})
r2 = fetch(__P2__, "localhost", {ca_file: "__CA__"})
r3 = fetch(__P3__, "localhost", {ca_file: "__PURECA__", cert_file: "__CLI__", key_file: "__CLIKEY__"})
r4 = fetch(__P4__, "localhost", {ca_file: "__PURECA__", cert_file: "__CLI__", key_file: "__CLIKEY__"})
bad = attempt(fn() => fetch(__P1__, "localhost", {ca_file: "__PURECA__"}), e => e["code"])
v1 = verify(contains(bytes_to_text(r1[1]), "hello ") && contains(bytes_to_text(r2[1]), "hello "), "TLS 1.3 and 1.2 with P-521 server certificates")
v2 = verify(contains(bytes_to_text(r3[1]), "peer=ail") && contains(bytes_to_text(r3[1]), "p521 client") && contains(bytes_to_text(r4[1]), "peer=ail") && contains(bytes_to_text(r4[1]), "p521 client"), "TLS 1.3 and 1.2 P-521 client certificates (mTLS)")
v3 = verify(bad == "E_TLS", "P-521 certificate rejects a mismatched CA")
extra = "__EXTRA__"
v4 = when extra { "" => true, _ => when fetch(__P5__, "localhost", {ca_file: "__CA__", curve: "p521"}) { rr => verify(contains(bytes_to_text(rr[1]), "200 ok") or contains(bytes_to_text(rr[1]), "AIL"), "TLS 1.3 client curve p521 key share") } }
print("p521-ok", v_ok, v_no, v_arg, v1, v2, v3, v4)
"#.replace("__P1__", &p1.to_string()).replace("__P2__", &p2.to_string())
   .replace("__P3__", &p3.to_string()).replace("__P4__", &p4.to_string())
   .replace("__CA__", &fx("p521_ca.pem")).replace("__PURECA__", &fx("pure_tls_ca.pem"))
   .replace("__CLI__", &fx("p521_cli.pem")).replace("__CLIKEY__", &fx("p521_cli.key"))
   .replace("__P5__", &p5.to_string()).replace("__EXTRA__", if have_openssl { "p521" } else { "" });
    let plan = dir.join("p521.ail");
    fs::write(&plan, &src).unwrap();
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "p521 interp stderr: {err}");
    assert!(out.contains("p521-oktruetruetruetruetruetruetrue"), "p521 stdout: {out}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "p521 AOT build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "p521 AOT stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout), out, "p521 interp/AOT parity");
}

#[test]
fn portable_polling_watch_fallback_works() {
    let dir = tmp_dir("pollwatch");
    let wdir = dir.join("w");
    fs::create_dir_all(&wdir).unwrap();
    let w = wdir.to_str().unwrap().to_string();
    let src = r#"wh = watch_dir("__DIR__", {recursive: true})
hits = dict_new()
writer = task(fn() => seq([
  fn() => sleep_ms(60),
  fn() => write_file("__DIR__/a.txt", "one"),
  fn() => sleep_ms(200),
  fn() => write_file("__DIR__/a.txt", "one two"),
  fn() => sleep_ms(200),
  fn() => write_file("__DIR__/b.txt", "bee"),
  fn() => sleep_ms(200),
  fn() => rename("__DIR__/b.txt", "__DIR__/b2.txt"),
  fn() => sleep_ms(200),
  fn() => exec("chmod", ["600", "__DIR__/a.txt"]),
  fn() => sleep_ms(200),
  fn() => remove_file("__DIR__/a.txt"),
  fn() => sleep_ms(150),
  fn() => remove_file("__DIR__/b2.txt"),
  fn() => sleep_ms(150)
]))
loopv = when writer { _ => loop_while(0, fn(n) => n < 40, fn(n) => when watch_next(wh, 350) {
  nil => stop(n),
  ev => when fold_while(ev["events"], n, fn(acc, e) => when dict_set(hits, ev["path"] + ":" + e, true) { _ => acc + 1 }) {
    n2 => n2
  }
}) }
closed = when loopv { _ => watch_close(wh) }
d = "__DIR__/a.txt"
b = "__DIR__/b.txt"
b2 = "__DIR__/b2.txt"
ok = verify(
  closed == true
  and dict_has(hits, d + ":create") and dict_has(hits, d + ":modify") and dict_has(hits, d + ":close_write")
  and dict_has(hits, d + ":attrib") and dict_has(hits, d + ":delete")
  and dict_has(hits, b + ":create") and dict_has(hits, b + ":close_write")
  and dict_has(hits, b + ":moved_from") and dict_has(hits, b2 + ":moved_to"),
  "polling watch create/modify/close_write/attrib/delete/moved_from/moved_to"
)
print("pollwatch-ok", ok)
"#.replace("__DIR__", &w);
    let plan = write_plan(&dir, &src);
    let o1 = Command::new(bin()).env("AIL_WATCH_POLL", "1").args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert_eq!(o1.status.code(), Some(0), "pollwatch interp stderr: {}", String::from_utf8_lossy(&o1.stderr));
    let out1 = String::from_utf8_lossy(&o1.stdout).to_string();
    assert!(out1.contains("pollwatch-oktrue"), "pollwatch stdout: {out1}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "pollwatch AOT build failed: {berr}");
    let o2 = Command::new(&aot_bin).env("AIL_WATCH_POLL", "1").output().unwrap();
    assert_eq!(o2.status.code(), Some(0), "pollwatch AOT stderr: {}\nstdout: {}", String::from_utf8_lossy(&o2.stderr), String::from_utf8_lossy(&o2.stdout));
    assert_eq!(String::from_utf8_lossy(&o2.stdout), out1, "pollwatch interp/AOT parity");
}

#[test]
fn legacy_tls10_tls11_client_server_ecdsa_and_mtls() {
    let dir = tmp_dir("tlslegacy");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fx = |name: &str| manifest.join("tests/fixtures").join(name).to_string_lossy().to_string();
    let rsa_cert = fx("tls_cert.pem"); let rsa_key = fx("tls_key.pem");
    let ec_cert = fx("pure_tls_srv.pem"); let ec_key = fx("pure_tls_srv.key");
    let ca = fx("pure_tls_ca.pem"); let cli_cert = fx("pure_tls_cli.pem"); let cli_key = fx("pure_tls_cli.key");
    let ports = alloc_ports(5);
    let mut children = ChildGuard::new();
    // Each fixture handles 2 successful connections: interpreter + AOT client parity runs.
    children.spawn_py(vec![fx("legacy_tls_server.py"), ports[0].to_string(), "tls10".into(), rsa_cert.clone(), rsa_key.clone(), "2".into()]);
    children.spawn_py(vec![fx("legacy_tls_server.py"), ports[1].to_string(), "tls11".into(), rsa_cert.clone(), rsa_key.clone(), "2".into()]);
    children.spawn_py(vec![fx("legacy_tls_server.py"), ports[2].to_string(), "tls10".into(), ec_cert.clone(), ec_key.clone(), "2".into()]);
    children.spawn_py(vec![fx("legacy_tls_server.py"), ports[3].to_string(), "tls11".into(), ec_cert.clone(), ec_key.clone(), "2".into()]);
    children.spawn_py(vec![fx("legacy_tls_server.py"), ports[4].to_string(), "tls10".into(), ec_cert.clone(), ec_key.clone(), "2".into(), ca.clone()]);
    // Fixtures ignore non-TLS readiness probes, but give them a moment plus TCP readiness.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let client_tpl = r##"read_all = t => loop_while(bytes_from_ints([]), fn(acc) => true, fn(acc) => when attempt(fn() => net_read(t, 4096, {timeout_ms: 2000}), e => nil) {
  nil => stop(acc),
  b => when len(b) { 0 => stop(acc), _ => bytes_concat(acc, b) }
})
fetch = (port, host, opts) => let h = net_tcp_connect("127.0.0.1", port, {timeout_ms: 5000}) in let t = net_tls_connect(h, host, opts) in seq([
  fn() => net_write(t, "ping\n"),
  fn() => read_all(t),
  fn() => net_close(t)
])
r1 = fetch(__P0__, "127.0.0.1", {ca_file: "__RSA_CERT__"})
r2 = fetch(__P1__, "127.0.0.1", {ca_file: "__RSA_CERT__"})
r3 = fetch(__P2__, "localhost", {ca_file: "__CA__"})
r4 = fetch(__P3__, "localhost", {ca_file: "__CA__"})
r5 = fetch(__P4__, "localhost", {ca_file: "__CA__", cert_file: "__CLI_CERT__", key_file: "__CLI_KEY__"})
v = verify(
  contains(bytes_to_text(r1[1]), "ECHO:ping") and contains(bytes_to_text(r2[1]), "ECHO:ping")
  and contains(bytes_to_text(r3[1]), "ECHO:ping") and contains(bytes_to_text(r4[1]), "ECHO:ping")
  and contains(bytes_to_text(r5[1]), "ECHO:ping"), "legacy TLS 1.0/1.1 RSA/ECDSA/mTLS client")
print("legacy-client-ok", v)
"##;
    let src = client_tpl.replace("__P0__", &ports[0].to_string()).replace("__P1__", &ports[1].to_string())
        .replace("__P2__", &ports[2].to_string()).replace("__P3__", &ports[3].to_string()).replace("__P4__", &ports[4].to_string())
        .replace("__RSA_CERT__", &rsa_cert).replace("__CA__", &ca).replace("__CLI_CERT__", &cli_cert).replace("__CLI_KEY__", &cli_key);
    let plan = write_plan(&dir, &src);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "legacy client interp failed: {err}");
    assert!(out.contains("legacy-client-oktrue"), "legacy client stdout: {out} {err}");
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "legacy client AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "legacy client AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), out, "legacy client interp/AOT mismatch");
    drop(children);

    // AIL legacy TLS servers: RSA plain (TLS 1.0 + 1.1) and ECDSA mTLS (TLS 1.0).
    let srvs = alloc_ports(3);
    let srv_tpl = r##"l = net_tcp_listen("127.0.0.1", __PORT__)
ready = net_local(l)
listening = print("ready-legacy:", ready["port"])
handled = when ready { rp => loop_while(0, fn(i) => i < __N__, fn(i) => when net_accept(l, {timeout_ms: 10000}) {
  nil => stop(i),
  c => when attempt(fn() => net_tls_accept(c, "__CERT__", "__KEY__"__OPT__), err => ({err: err})) {
    {err: e} => (when print("ERR", json(e)) { _ => i + 1 }),
    t => when seq([
      fn() => net_read(t, 4096, {timeout_ms: 3000}),
      fn() => net_write(t, "PONG:ok", {timeout_ms: 3000}),
      fn() => net_close(t)
    ]) { _ => i + 1 }
  }
}) }
verify(handled == __N__, "legacy server handled all connections")
done = when handled { _ => print("srv-done") }
"##;
    let mut srv_children: Vec<std::process::Child> = Vec::new();
    let specs: [(&str, u16, &str, &str, usize, String); 2] = [
        ("rsa", srvs[0], &rsa_cert, &rsa_key, 2, String::new()),
        ("mtls", srvs[1], &ec_cert, &ec_key, 1, format!(", {{client_ca: \"{ca}\", timeout_ms: 5000}}")),
    ];
    for (name, port, cert, key, n, opt) in specs.iter() {
        let srcs = srv_tpl.replace("__PORT__", &port.to_string()).replace("__N__", &n.to_string())
            .replace("__CERT__", cert).replace("__KEY__", key).replace("__OPT__", opt);
        let p = dir.join(format!("srv_{name}.ail")); fs::write(&p, srcs).unwrap();
        let c = Command::new(bin()).args(["run", p.to_str().unwrap()]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        srv_children.push(c);
    }
    for c in srv_children.iter_mut() { wait_ready_line(c, "ready-legacy:"); }
    let run_py = |args: &[&str]| {
        let o = Command::new("python3").arg(fx("legacy_tls_client.py")).args(args).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    let (c10, o10, e10) = run_py(&[&srvs[0].to_string(), "tls10"]);
    assert_eq!(c10, 0, "Python TLS1.0 client -> AIL server failed: {o10} {e10}");
    assert!(o10.contains("\"version\": \"TLSv1\"") && o10.contains("PONG:ok"), "tls10 client out: {o10}");
    let (c11, o11, e11) = run_py(&[&srvs[0].to_string(), "tls11"]);
    assert_eq!(c11, 0, "Python TLS1.1 client -> AIL server failed: {o11} {e11}");
    assert!(o11.contains("TLSv1.1") && o11.contains("PONG:ok"), "tls11 client out: {o11}");
    let (cm, om, em) = run_py(&[&srvs[1].to_string(), "tls10", &cli_cert, &cli_key]);
    assert_eq!(cm, 0, "Python TLS1.0 mTLS client -> AIL server failed: {om} {em}");
    assert!(om.contains("PONG:ok"), "mtls client out: {om}");
    for mut c in srv_children {
        let st = c.wait().unwrap();
        assert_eq!(st.code(), Some(0), "AIL legacy server exited nonzero");
    }
}

#[test]
fn structured_user_errors_data_and_call_stack_work_in_interp_and_aot() {
    let dir = tmp_dir("errstruct");
    let src = r#"
inner = x => fail("bad input", {code: "E_VALIDATION", data: {field: "x", value: x, tags: ["a", "b"]}})
middle = x => inner(x)
caught = attempt(fn() => middle(5), e => ({code: e["code"], msg: e["msg"], data: e["data"], node: e["node"], stack: e["stack"], line: e["line"]}))
ok1 = verify(caught["code"] == "E_VALIDATION" and caught["msg"] == "bad input" and caught["data"] == {field: "x", value: 5, tags: ["a", "b"]}, "custom code+data")
ok2 = verify((len(caught["stack"]) == 0) or (contains(json(caught["stack"]), "inner") and contains(json(caught["stack"]), "middle") and contains(json(caught["stack"]), "caught")), "call stack format")
ok3 = verify(attempt(fn() => fail("explicit", "E_DOMAIN"), e => e["code"]) == "E_DOMAIN", "explicit E_ code")
ok4 = verify(attempt(fn() => fail("three", "user", {detail: 42}), e => e["data"]) == {detail: 42}, "third-arg data")
ok5 = verify(attempt(fn() => fail("x", {code: "E_MAPDATA", data: [1, 2]}), e => e["code"] + ":" + str(e["data"][1])) == "E_MAPDATA:2", "map form")
ok6 = verify(attempt(fn() => fail("x", {code: "bad code!"}), e => e["code"]) == "E_ARGS", "invalid custom code")
ok7 = verify(attempt(fn() => fail("x", {nope: 1}), e => e["code"]) == "E_ARGS", "unknown option")
ok8 = verify(attempt(fn() => fail("x", {code: 7}), e => e["code"]) == "E_TYPE", "code type")
ok9 = verify(attempt(fn() => fail("x", "io"), e => e["code"]) == "E_IO" and attempt(fn() => fail("x"), e => e["code"]) == "E_USER", "legacy categories")
ok10 = verify(caught["line"] == nil, "attempt error line field present")
print("stackdump:", json(caught["stack"]))
print("errstruct-ok", ok1, ok2, ok3, ok4, ok5, ok6, ok7, ok8, ok9, ok10)
"#;
    let plan = write_plan(&dir, src);
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "errstruct interp failed: {err}");
    assert!(out.contains("errstruct-oktrue") && !out.contains("false"), "errstruct interp stdout: {out} {err}");
    assert!(out.contains("inner @ caught") && out.contains("middle @ caught"), "interp stack names: {out}");
    let (bc, aot_bin, be) = build_aot(&dir, src, &[]);
    assert_eq!(bc, 0, "errstruct AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    let aout = String::from_utf8_lossy(&ao.stdout).to_string();
    let aerr = String::from_utf8_lossy(&ao.stderr).to_string();
    assert_eq!(ao.status.code(), Some(0), "errstruct AOT failed: {aout} {aerr}");
    // AOT native lambda closures carry the same frame names and outer-node attribution as the interpreter.
    let strip = |s: &str| s.lines().filter(|l| !l.contains("errstruct-ok")).collect::<Vec<_>>().join("\n");
    assert!(aout.contains("errstruct-oktrue") || strip(&aout).trim().is_empty(), "errstruct AOT stdout: {aout}");
    assert!(aout.contains("inner @ caught") && aout.contains("middle @ caught") && aout.contains("<lambda> @ caught"), "AOT stack names: {aout}");
    // Direct uncaught fail: JSON carries code/data/stack fields (interpreter) and line/node metadata.
    let direct = r#"f = fn() => fail("boom", {code: "E_BOOM", data: {a: 1}})
print("before")
x = f()
"#;
    let dplan = write_plan(&dir, direct);
    let (dc, _dout, derr) = run(&["run", dplan.to_str().unwrap()]);
    assert_eq!(dc, 13, "direct fail exit code");
    assert!(derr.contains("\"code\":\"E_BOOM\"") && derr.contains("\"data\":{\"a\":1}") && derr.contains("\"stack\":[\"f @ x\"]"), "direct fail stderr: {derr}");
    let (dbc, daot, dbe) = build_aot(&dir, direct, &[]);
    assert_eq!(dbc, 0, "direct fail AOT build: {dbe}");
    let dao = Command::new(&daot).output().unwrap();
    let daerr = String::from_utf8_lossy(&dao.stderr).to_string();
    assert_eq!(dao.status.code(), Some(13), "direct fail AOT exit");
    assert!(daerr.contains("\"code\":\"E_BOOM\"") && daerr.contains("\"data\":{\"a\":1}") && daerr.contains("\"stack\":[\"f @ x\"]"), "direct fail AOT stderr: {daerr}");
}

#[test]
fn wav_audio_module_works_in_interp_and_aot() {
    let dir = tmp_dir("audio");
    let src = r##"use "std/audio" as au
m16 = au::wav_decode(read_bytes("__A16__"))
st16 = au::wav_decode(read_bytes("__AST__"))
m8 = au::wav_decode(read_bytes("__A8__"))
m24 = au::wav_decode(read_bytes("__A24__"))
f32 = au::wav_decode(read_bytes("__AF__"))
close = (a, b) => abs(a - b) < 0.000001
close_l = (xs, ys) => len(xs) == len(ys) and all(range(len(xs)), fn(i) => close(xs[i], ys[i]))
dec_ok = verify(
  m16["rate"] == 8000 and m16["channels"] == 1 and m16["bits"] == 16 and len(m16["samples"]) == 8
  and close(m16["samples"][1], 0.124053955078125) and close(m16["samples"][5], 0.3616943359375)
  and st16["rate"] == 16000 and st16["channels"] == 2 and len(st16["samples"]) == 8
  and close_l(st16["samples"], [0.030517578125, -0.030517578125, 0.6103515625, -0.6103515625, 0.999969482421875, -1, 0, 0.0152587890625])
  and m8["bits"] == 8 and close_l(m8["samples"], [-1, -0.5, 0, 0.9921875])
  and m24["bits"] == 24 and close(m24["samples"][1], 100000 / 8388608) and close(m24["samples"][2], -100000 / 8388608) and close(m24["samples"][3], 8388607 / 8388608)
  and f32["format"] == "f32" and close_l(f32["samples"], [0.25, -0.5])
  and attempt(fn() => au::wav_decode(bytes_from_text("RIFFxxxxWAVE")), e => e["code"]) == "E_AUDIO",
  "wav decode"
)
enc8 = au::wav_encode(m16, 8)
enc16 = au::wav_encode(m16, 16)
enc24 = au::wav_encode(m16, 24)
enc32 = au::wav_encode(m16, 32)
st_enc = au::wav_encode16(st16)
r16 = au::wav_decode(enc16)
r24 = au::wav_decode(enc24)
r32 = au::wav_decode(enc32)
r8 = au::wav_decode(enc8)
rst = au::wav_decode(st_enc)
max_d = (a, b) => fold(range(len(a["samples"])), 0.0, fn(m, i) => (let d = abs(a["samples"][i] - b["samples"][i]) in when d > m { true => d, false => m }))
enc_ok = verify(
  bytes_to_text(bytes_slice(enc8, 0, 4)) == "RIFF" and bytes_to_text(bytes_slice(enc8, 8, 12)) == "WAVE"
  and r8["bits"] == 8 and r16["bits"] == 16 and r24["bits"] == 24 and r32["bits"] == 32
  and r8["rate"] == 8000 and r8["channels"] == 1 and len(r16["samples"]) == 8
  and max_d(m16, r16) < 0.0001 and max_d(m16, r24) < 0.000001 and max_d(m16, r32) < 0.000001
  and max_d(m16, r8) < 0.01 and max_d(st16, rst) < 0.0001
  and attempt(fn() => au::wav_encode(m16, 12), e => e["code"]) == "E_AUDIO",
  "wav encode"
)
tone = au::audio_tone(8000, 440, 0.05, 0.5)
tone_rt = au::wav_decode(au::wav_encode16(tone))
mono1 = au::audio_channel(st16, 1)
rev = au::audio_reverse(st16)
tr = au::audio_trim(st16, 0.0, 0.000125)
mix = au::audio_mix(m16, au::audio_gain(m16, 0.5))
res = au::audio_resample(tone, 4000)
cat = au::audio_concat([st16, st16])
fade = au::audio_fade(st16, 0.000125, 0.000125)
sil = au::audio_silence(8000, 2, 0.001)
ops_ok = verify(
  au::audio_frames(tone) == 400 and abs(au::audio_duration(tone) - 0.05) < 1e-9
  and abs(au::audio_rms(tone) - 0.35355339059327373) < 0.0001 and abs(au::audio_peak(tone) - 0.5) < 0.0001
  and max_d(tone, tone_rt) < 0.0001
  and mono1["channels"] == 1 and close_l(mono1["samples"], [-0.030517578125, -0.6103515625, -1, 0.0152587890625])
  and close_l(rev["samples"], [0, 0.0152587890625, 0.999969482421875, -1, 0.6103515625, -0.6103515625, 0.030517578125, -0.030517578125])
  and len(tr["samples"]) == 4 and close(tr["samples"][2], 0.6103515625)
  and close(mix["samples"][1], 0.1860809326171875) and close(mix["samples"][7], 0.36328125)
  and res["rate"] == 4000 and len(res["samples"]) == 200 and res["channels"] == 1
  and len(cat["samples"]) == 16 and close(cat["samples"][8], 0.030517578125)
  and close(fade["samples"][0], 0.0152587890625) and close(fade["samples"][1], -0.0152587890625) and close(fade["samples"][7], 0.00762939453125)
  and sil["channels"] == 2 and len(sil["samples"]) == 16 and au::audio_peak(sil) == 0
  and attempt(fn() => au::audio_channel(st16, 5), e => e["code"]) == "E_AUDIO"
  and attempt(fn() => au::audio_trim(st16, 0.5, 0.6), e => e["code"]) == "E_AUDIO",
  "audio ops"
)
mp3_tone = au::audio_tone(8000, 440.0, 0.2, 0.5)
mp3b = au::mp3_encode(mp3_tone)
mp3d = au::mp3_decode(mp3b)
st_in = au::audio_from_samples(16000, 2, flat_map(range(3200), fn(i) => when i % 2 { 0 => sin(i * 0.05) * 0.5, _ => cos(i * 0.03) * 0.4 }))
stb = au::mp3_encode(st_in)
std = au::mp3_decode(stb)
mp3_ok = verify(
  len(mp3b) > 500 and len(stb) > 500
  and mp3d["rate"] == 8000 and mp3d["channels"] == 1 and len(mp3d["samples"]) == 1600
  and abs(au::audio_rms(mp3d) - au::audio_rms(mp3_tone)) < 0.05
  and au::audio_peak(mp3d) > 0.3
  and std["rate"] == 16000 and std["channels"] == 2 and len(std["samples"]) == 3200
  and abs(au::audio_rms(std) - 0.32) < 0.05
  and attempt(fn() => au::mp3_encode(au::audio_from_samples(8000, 3, [0.0])), e => e["code"]) == "E_AUDIO"
  and attempt(fn() => au::mp3_decode(bytes_from_ints([1, 2, 3])), e => e["code"]) == "E_AUDIO",
  "mp3 codec"
)
opus_tone = au::audio_tone(48000, 440.0, 0.2, 0.5)
opb = au::opus_encode(opus_tone)
opd = au::opus_decode(opb)
op_st_in = au::audio_from_samples(48000, 2, flat_map(range(19200), fn(i) => when i % 2 { 0 => sin(i * 0.05) * 0.5, _ => cos(i * 0.03) * 0.4 }))
op_sb = au::opus_encode(op_st_in)
op_sd = au::opus_decode(op_sb)
op_ext = au::opus_decode(read_bytes("__OPUS__"))
opus_ok = verify(
  len(opb) > 500 and len(op_sb) > 500
  and opd["rate"] == 48000 and opd["channels"] == 1 and len(opd["samples"]) == 9600
  and abs(au::audio_rms(opd) - au::audio_rms(opus_tone)) < 0.05
  and au::audio_peak(opd) > 0.3
  and op_sd["rate"] == 48000 and op_sd["channels"] == 2 and len(op_sd["samples"]) == 19200
  and abs(au::audio_rms(op_sd) - 0.32) < 0.05
  and op_ext["rate"] == 48000 and op_ext["channels"] == 2 and len(op_ext["samples"]) == 24000
  and au::audio_rms(op_ext) > 0.02
  and attempt(fn() => au::opus_decode(bytes_from_ints([1, 2, 3])), e => e["code"]) == "E_AUDIO"
  and attempt(fn() => au::opus_encode(au::audio_from_samples(48000, 3, [0.0])), e => e["code"]) == "E_AUDIO",
  "opus codec"
)
vb_tone = au::audio_tone(48000, 440.0, 0.2, 0.5)
vbb = au::vorbis_encode(vb_tone)
vbd = au::vorbis_decode(vbb)
vb_st_in = au::audio_from_samples(48000, 2, flat_map(range(19200), fn(i) => when i % 2 { 0 => sin(i * 0.05) * 0.5, _ => cos(i * 0.03) * 0.4 }))
vb_sb = au::vorbis_encode(vb_st_in)
vb_sd = au::vorbis_decode(vb_sb)
vb_ext = au::vorbis_decode(read_bytes("__VORBIS__"))
vorbis_ok = verify(
  len(vbb) > 500 and len(vb_sb) > 500
  and vbd["rate"] == 48000 and vbd["channels"] == 1 and len(vbd["samples"]) == 9600
  and abs(au::audio_rms(vbd) - au::audio_rms(vb_tone)) < 0.05
  and au::audio_peak(vbd) > 0.3
  and vb_sd["rate"] == 48000 and vb_sd["channels"] == 2 and len(vb_sd["samples"]) == 19200
  and abs(au::audio_rms(vb_sd) - 0.32) < 0.05
  and vb_ext["rate"] == 44100 and vb_ext["channels"] == 2 and len(vb_ext["samples"]) == 22050
  and au::audio_rms(vb_ext) > 0.05
  and attempt(fn() => au::vorbis_decode(bytes_from_ints([1, 2, 3])), e => e["code"]) == "E_AUDIO"
  and attempt(fn() => au::vorbis_encode(au::audio_from_samples(48000, 3, [0.0])), e => e["code"]) == "E_AUDIO",
  "vorbis codec"
)
print("audio-ok", dec_ok, enc_ok, ops_ok, mp3_ok, opus_ok, vorbis_ok)
"##;
    let fixdir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let src = src
        .replace("__A16__", fixdir.join("audio_mono16.wav").to_str().unwrap())
        .replace("__AST__", fixdir.join("audio_stereo16.wav").to_str().unwrap())
        .replace("__A8__", fixdir.join("audio_mono8.wav").to_str().unwrap())
        .replace("__A24__", fixdir.join("audio_mono24.wav").to_str().unwrap())
        .replace("__AF__", fixdir.join("audio_f32.wav").to_str().unwrap())
        .replace("__OPUS__", fixdir.join("audio_opus.opus").to_str().unwrap())
        .replace("__VORBIS__", fixdir.join("audio_vorbis.ogg").to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "audio interp failed: {ierr}");
    assert!(iout.contains("audio-oktrue") && iout.matches("true").count() >= 6, "audio stdout: {iout}");
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "audio AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "audio AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "audio interp/AOT mismatch");
}

#[test]
fn dataframe_module_works_in_interp_and_aot() {
    let dir = tmp_dir("dataframe");
    let src = r##"use "std/dataframe" as df
d = df::df_from_rows(["name", "dept", "salary"], [["alice", "eng", 100], ["bob", "eng", 120], ["carol", "sales", 90], ["dave", "eng", 110]])
recs = df::df_from_records([{a: 1, b: "x"}, {a: 2, c: true}], nil)
r = df::df_from_records([{a: 1, b: 2}], ["b", "a"])
csv = df::df_to_csv(df::df_select(d, ["name", "salary"]))
back = df::df_from_csv("a,b\n1,x\n2,y\n")
esc_df = df::df_from_rows(["x", "y"], [["a,b", "q\"z"], ["line\nbreak", "ok"]])
esc_csv = df::df_to_csv(esc_df)
esc_back = df::df_from_csv(esc_csv)
sel = df::df_select(d, ["name", "salary"])
filt = df::df_filter(d, fn(r) => r["dept"] == "eng")
mapped = df::df_map_col(d, "salary", fn(v) => v + 10)
added = df::df_add_col(d, "bonus", fn(r) => r["salary"] * 0.1)
dropped = df::df_drop_col(d, "dept")
srt = df::df_sort(d, "salary", "desc")
hd = df::df_head(d, 2)
tl = df::df_tail(d, 2)
sl = df::df_slice(d, 1, 2)
grp = df::df_group_agg(d, ["dept"], [{op: "count", as: "n"}, {col: "salary", op: "sum"}, {col: "salary", op: "mean", as: "avg"}, {col: "name", op: "first", as: "first_name"}, {col: "name", op: "last", as: "last_name"}])
grp2 = df::df_group_agg(d, [], [{op: "count", as: "n"}, {col: "salary", op: "max", as: "mx"}])
jl = df::df_from_rows(["id", "dept"], [[1, "eng"], [2, "sales"], [3, "eng"]])
jr = df::df_from_rows(["id", "bonus"], [[1, 10], [2, 20], [1, 15]])
jin = df::df_join(jl, jr, "id", "id", "inner")
jlf = df::df_join(jl, jr, "id", "id", "left")
desc = df::df_describe(d, ["salary", "name"])
vc = df::df_value_counts(d, "dept")
base_ok = verify(
  df::df_columns(d) == ["name", "dept", "salary"] and df::df_len(d) == 4 and len(df::df_rows(d)) == 4
  and df::df_get(d, 1, "name") == "bob" and df::df_get(d, 2, 2) == 90 and df::df_col(d, "salary") == [100, 120, 90, 110]
  and recs["columns"] == ["a", "b", "c"] and recs["rows"] == [[1, "x", nil], [2, nil, true]]
  and r["columns"] == ["b", "a"] and r["rows"] == [[2, 1]]
  and sel["rows"] == [["alice", 100], ["bob", 120], ["carol", 90], ["dave", 110]]
  and filt["rows"] == [["alice", "eng", 100], ["bob", "eng", 120], ["dave", "eng", 110]]
  and mapped["rows"][0][2] == 110 and mapped["rows"][3][2] == 120
  and added["columns"] == ["name", "dept", "salary", "bonus"] and added["rows"][1][3] == 12
  and dropped["columns"] == ["name", "salary"] and dropped["rows"][2] == ["carol", 90]
  and srt["rows"][0][0] == "bob" and srt["rows"][3][0] == "carol"
  and hd["rows"][1][0] == "bob" and tl["rows"][0][0] == "carol" and sl["rows"][0][0] == "bob"
  and grp["columns"] == ["dept", "n", "sum_salary", "avg", "first_name", "last_name"]
  and grp["rows"] == [["eng", 3, 330, 110, "alice", "dave"], ["sales", 1, 90, 90, "carol", "carol"]]
  and grp2["rows"] == [[4, 120]]
  and jin["columns"] == ["id", "dept", "bonus"] and jin["rows"] == [[1, "eng", 10], [1, "eng", 15], [2, "sales", 20]]
  and jlf["rows"] == [[1, "eng", 10], [1, "eng", 15], [2, "sales", 20], [3, "eng", nil]]
  and desc["rows"] == [["salary", 4, 420, 105, 90, 120], ["name", 0, 0, nil, nil, nil]]
  and vc["rows"] == [["eng", 3], ["sales", 1]]
  and back["rows"] == [["1", "x"], ["2", "y"]]
  and esc_back["rows"] == [["a,b", "q\"z"], ["line\nbreak", "ok"]]
  and csv == "name,salary\nalice,100\nbob,120\ncarol,90\ndave,110\n"
  and attempt(fn() => df::df_get(d, 9, "name"), e => e["code"]) == "E_DATAFRAME"
  and attempt(fn() => df::df_select(d, ["nope"]), e => e["code"]) == "E_DATAFRAME"
  and attempt(fn() => df::df_join(jl, jr, "id", "id", "cross"), e => e["code"]) == "E_DATAFRAME"
  and attempt(fn() => df::df_from_rows(["a"], [[1, 2]]), e => e["code"]) == "E_DATAFRAME"
  and attempt(fn() => df::df_group_agg(d, ["dept"], [{op: "nope", col: "salary"}]), e => e["code"]) == "E_DATAFRAME",
  "dataframe"
)
print("df-ok", base_ok)
"##;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "dataframe interp failed: {ierr}");
    assert!(iout.contains("df-oktrue"), "dataframe stdout: {iout}");
    let (bc, aot_bin, be) = build_aot(&dir, src, &[]);
    assert_eq!(bc, 0, "dataframe AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "dataframe AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "dataframe interp/AOT mismatch");
}

#[test]
fn autodiff_module_works_in_interp_and_aot() {
    let dir = tmp_dir("autodiff");
    let src = r##"use "std/autodiff" as ad
x = ad::ad_var("x")
y = ad::ad_var("y")
poly = ad::ad_add(ad::ad_mul(x, x), ad::ad_mul(ad::ad_const(3), x))
g1 = ad::ad_eval(ad::ad_diff(poly, "x"), {x: 2})
g2 = ad::ad_eval(ad::ad_diff(ad::ad_sin(x), "x"), {x: 0})
g3 = ad::ad_eval(ad::ad_diff(ad::ad_cos(x), "x"), {x: 0})
g4 = ad::ad_eval(ad::ad_diff(ad::ad_exp(x), "x"), {x: 0})
g5 = ad::ad_eval(ad::ad_diff(ad::ad_ln(x), "x"), {x: 2})
g6 = ad::ad_eval(ad::ad_diff(ad::ad_tanh(x), "x"), {x: 0})
g7 = ad::ad_eval(ad::ad_diff(ad::ad_pow(x, 3), "x"), {x: 2})
f = ad::ad_add(ad::ad_mul(x, y), ad::ad_sin(x))
gs = ad::ad_grads(f, ["x", "y"], {x: 2, y: 3})
gv = ad::ad_grad_vector(f, ["x", "y"], {x: 2, y: 3})
r1 = ad::ad_eval(ad::ad_diff(ad::ad_relu(x), "x"), {x: 2})
r2 = ad::ad_eval(ad::ad_diff(ad::ad_relu(x), "x"), {x: -1})
sig = ad::ad_eval(ad::ad_diff(ad::ad_sigmoid(x), "x"), {x: 0})
loss = ad::ad_add(ad::ad_pow(ad::ad_sub(x, ad::ad_const(3)), 2), ad::ad_pow(ad::ad_add(y, ad::ad_const(1)), 2))
sgd = ad::ad_sgd(loss, ["x", "y"], {x: 0, y: 0}, {lr: 0.1, steps: 100})
adam = ad::ad_adam(loss, ["x", "y"], {x: 0, y: 0}, {lr: 0.1, steps: 300})
ok = verify(
  ad::ad_eval(poly, {x: 2}) == 10 and g1 == 7 and abs(g2 - 1) < 1e-9 and g3 == 0 and abs(g4 - 1) < 1e-9
  and abs(g5 - 0.5) < 1e-9 and abs(g6 - 1) < 1e-9 and abs(g7 - 12) < 1e-9
  and abs(gs["x"] - (3 + cos(2))) < 1e-9 and gs["y"] == 2 and abs(gv[0] - gs["x"]) < 1e-9 and gv[1] == 2
  and r1 == 1 and r2 == 0 and abs(sig - 0.25) < 1e-9
  and abs(sgd["params"]["x"] - 3) < 1e-4 and abs(sgd["params"]["y"] + 1) < 1e-4 and sgd["value"] < 1e-8
  and len(sgd["history"]) == 100 and sgd["history"][0] < 10
  and abs(adam["params"]["x"] - 3) < 1e-3 and abs(adam["params"]["y"] + 1) < 1e-3 and adam["value"] < 1e-8
  and len(adam["history"]) == 300
  and attempt(fn() => ad::ad_eval(ad::ad_var("z"), {}), e => e["code"]) == "E_AUTODIFF"
  and attempt(fn() => ad::ad_eval({op: "nope"}, {}), e => e["code"]) == "E_AUTODIFF"
  and attempt(fn() => ad::ad_eval(ad::ad_div(ad::ad_const(1), ad::ad_const(0)), {}), e => e["code"]) == "E_AUTODIFF",
  "autodiff"
)
print("ad-ok", ok)
"##;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "autodiff interp failed: {ierr}");
    assert!(iout.contains("ad-oktrue"), "autodiff stdout: {iout}");
    let (bc, aot_bin, be) = build_aot(&dir, src, &[]);
    assert_eq!(bc, 0, "autodiff AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "autodiff AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "autodiff interp/AOT mismatch");
}

#[test]
fn flac_decode_works_in_interp_and_aot() {
    let dir = tmp_dir("flac");
    let src = r##"use "std/audio" as au
a0 = au::flac_decode(read_bytes("__F0__"))
a1 = au::flac_decode(read_bytes("__F1__"))
a2 = au::flac_decode(read_bytes("__F2__"))
a3 = au::flac_decode(read_bytes("__F3__"))
a4 = au::flac_decode(read_bytes("__F4__"))
a5 = au::flac_decode(read_bytes("__F5__"))
a6 = au::flac_decode(read_bytes("__F6__"))
a7 = au::flac_decode(read_bytes("__F7__"))
ws = (a, sc) => round(sum(map(range(len(a["samples"])), fn(i) => (i + 1) * a["samples"][i] * sc)))
w0 = ws(a0, 32768)
w1 = ws(a1, 32768)
w2 = ws(a2, 2147483648)
w3 = ws(a3, 32768)
w4 = ws(a4, 32768)
w5 = ws(a5, 32768)
w6 = ws(a6, 32768)
w7 = ws(a7, 32768)
ok = verify(
  a0["rate"] == 8000 and a0["channels"] == 1 and a0["bits_per_sample"] == 16 and len(a0["samples"]) == 1600
  and abs(a0["samples"][1] - 5550 / 32768) < 1e-12 and abs(a0["samples"][2] - 10443 / 32768) < 1e-12
  and w0 == -75099200
  and a1["rate"] == 8000 and a1["channels"] == 1 and len(a1["samples"]) == 1600 and w1 == -100229200
  and a2["rate"] == 8000 and a2["channels"] == 1 and a2["bits_per_sample"] == 24 and len(a2["samples"]) == 800
  and abs(a2["samples"][1] - 915724032 / 2147483648) < 1e-12 and w2 == 173447106256640
  and a3["channels"] == 2 and len(a3["samples"]) == 2400 and w3 == -199280400
  and a4["channels"] == 2 and len(a4["samples"]) == 3200 and w4 == -269715200
  and a5["channels"] == 2 and len(a5["samples"]) == 3200 and w5 == -269715200
  and a6["channels"] == 2 and len(a6["samples"]) == 3200 and w6 == -269715200
  and a7["channels"] == 2 and len(a7["samples"]) == 3200 and w7 == -269715200
  and attempt(fn() => au::flac_decode(bytes_from_text("nope")), e => e["code"]) == "E_AUDIO",
  "flac decode"
)
tone = au::audio_tone(8000, 440, 0.05, 0.5)
eb = au::flac_encode(tone)
ed = au::flac_decode(eb)
maxdiff = max(map(range(len(tone["samples"])), fn(i) => abs(tone["samples"][i] - ed["samples"][i])))
ok2 = verify(
  bytes_to_text(bytes_slice(eb, 0, 4)) == "fLaC" and len(eb) > 400 and len(eb) < 850
  and ed["rate"] == 8000 and ed["channels"] == 1 and ed["bits_per_sample"] == 16 and len(ed["samples"]) == 400
  and maxdiff < 0.0001
  and attempt(fn() => au::flac_encode(au::audio_from_samples(8000, 1, [])), e => e["code"]) == "E_AUDIO",
  "flac encode"
)
print("flac-ok", ok, ok2)
"##;
    let src = src
        .replace("__F0__", dir.join("f0.flac").to_str().unwrap());
    for (i, n) in ["flac_mono_fixed.flac", "flac_mono_lpc.flac", "flac_noise24.flac", "flac_stereo_ms.flac", "flac_st_indep.flac", "flac_st_left_side.flac", "flac_st_right_side.flac", "flac_st_mid_side.flac"].iter().enumerate() {
        std::fs::copy(Path::new("tests/fixtures").join(n), dir.join(format!("f{i}.flac"))).unwrap();
    }
    let src = src
        .replace("__F1__", dir.join("f1.flac").to_str().unwrap())
        .replace("__F2__", dir.join("f2.flac").to_str().unwrap())
        .replace("__F3__", dir.join("f3.flac").to_str().unwrap())
        .replace("__F4__", dir.join("f4.flac").to_str().unwrap())
        .replace("__F5__", dir.join("f5.flac").to_str().unwrap())
        .replace("__F6__", dir.join("f6.flac").to_str().unwrap())
        .replace("__F7__", dir.join("f7.flac").to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "flac interp failed: {ierr}");
    assert!(iout.contains("flac-oktruetrue"), "flac stdout: {iout}");
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "flac AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "flac AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "flac interp/AOT mismatch");
}

#[test]
fn gui_x11_native_window_handles_clicks() {
    let have = Command::new("sh").arg("-c").arg("command -v xvfb-run >/dev/null 2>&1 && command -v xdotool >/dev/null 2>&1 && command -v timeout >/dev/null 2>&1").status().map(|s| s.success()).unwrap_or(false);
    if !have { return; }
    let dir = tmp_dir("guix11");
    let out = dir.join("state.json");
    let src = r##"use "std/gui" as gui
app = gui::gui_app("AIL Native Test", {count: 0, flag: false}, fn(s) => gui::gui_window("AIL Native Test", [
  gui::gui_heading("Counter", {}),
  gui::gui_label("count = " + str(s["count"]), {}),
  gui::gui_button("Increment", "inc", {}),
  gui::gui_checkbox("flag", s["flag"], "toggle", {})
], {}), fn(s, e) => when e["action"] {
  "inc" => put(s, "count", s["count"] + 1),
  "toggle" => put(s, "flag", true),
  _ => s
})
final = gui::gui_native_run(app, {timeout_ms: 1500})
st = gui::gui_state(final)
wr = write_json("__OUT__", st)
print("DONE", json(st))
"##.replace("__OUT__", out.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let script = r##"BIN="$1"; PLAN="$2"; OUT="$3"
if [ -n "$PLAN" ]; then timeout 8 "$BIN" run "$PLAN" 2>&1 & else timeout 8 "$BIN" 2>&1 & fi
pid=$!
wid=""
i=0
while [ $i -lt 120 ]; do
  wid=$(xdotool search --name "AIL Native Test" 2>/dev/null | head -1)
  [ -n "$wid" ] && break
  sleep 0.05
  i=$((i+1))
done
if [ -z "$wid" ]; then
  kill $pid 2>/dev/null
  echo "NO_WINDOW"
  exit 42
fi
sleep 0.25
xdotool mousemove --window "$wid" 50 110 click 1
sleep 0.15
xdotool mousemove --window "$wid" 30 140 click 1
sleep 0.1
wait $pid
"##;
    let run_under_x = |bin: &str, plan_arg: &str| -> (Option<i32>, String) {
        let o = Command::new("xvfb-run").arg("-a").arg("sh").arg("-c").arg(script).arg("sh")
            .arg(bin).arg(plan_arg).arg(out.to_str().unwrap()).output().unwrap();
        (o.status.code(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    let (code, text) = run_under_x(bin(), plan.to_str().unwrap());
    assert_eq!(code, Some(0), "x11 interp xvfb-run failed: {text}");
    let st = std::fs::read_to_string(&out).unwrap();
    assert!(st.contains("\"count\":1") && st.contains("\"flag\":true"), "x11 interp state: {st} / {text}");
    let _ = std::fs::remove_file(&out);
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "x11 AOT build failed: {be}");
    let (code2, text2) = run_under_x(aot_bin.to_str().unwrap(), "");
    assert_eq!(code2, Some(0), "x11 AOT xvfb-run failed: {text2}");
    let st2 = std::fs::read_to_string(&out).unwrap();
    assert!(st2.contains("\"count\":1") && st2.contains("\"flag\":true"), "x11 AOT state: {st2} / {text2}");
}

#[test]
fn gui_wayland_native_window_handles_clicks_interp_and_aot() {
    let have = Command::new("sh").arg("-c").arg("command -v xvfb-run >/dev/null 2>&1 && command -v xdotool >/dev/null 2>&1 && command -v weston >/dev/null 2>&1 && ldconfig -p 2>/dev/null | grep -q libwayland-client").status().map(|s| s.success()).unwrap_or(false);
    if !have { return; }
    let dir = tmp_dir("guiwl");
    let out = dir.join("state.json");
    let marker = dir.join("ready.txt");
    let src = r##"use "std/gui" as gui
app = gui::gui_app("AIL Wayland Test", {count: 0, flag: false}, fn(s) => gui::gui_window("AIL Wayland Test", [
  gui::gui_heading("Counter", {}),
  gui::gui_label("count = " + str(s["count"]), {}),
  gui::gui_button("Increment", "inc", {}),
  gui::gui_checkbox("flag", s["flag"], "toggle", {})
], {}), fn(s, e) => when e["action"] {
  "inc" => put(s, "count", s["count"] + 1),
  "toggle" => put(s, "flag", true),
  _ => s
})
mk = write_file("__MARK__", "ready")
final = gui::gui_native_run(app, {backend: "wayland", width: 480, height: 360, timeout_ms: 3500})
st = gui::gui_state(final)
wr = write_json("__OUT__", st)
print("DONE", json(st))
"##.replace("__OUT__", out.to_str().unwrap()).replace("__MARK__", marker.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let script = r##"BIN="$1"; PLAN="$2"; OUT="$3"; MARK="$4"; RT="$5"
mkdir -p "$RT" && chmod 700 "$RT"
XDG_RUNTIME_DIR="$RT" weston --backend=x11 --shell=kiosk --socket=wayland-wl-test --width=480 --height=360 --renderer=pixman --no-config >/dev/null 2>&1 &
wpid=$!
i=0
while [ $i -lt 120 ]; do
  [ -S "$RT/wayland-wl-test" ] && break
  sleep 0.05
  i=$((i+1))
done
rm -f "$MARK" "$OUT"
if [ -n "$PLAN" ]; then XDG_RUNTIME_DIR="$RT" WAYLAND_DISPLAY=wayland-wl-test timeout 10 "$BIN" run "$PLAN" 2>&1 & else XDG_RUNTIME_DIR="$RT" WAYLAND_DISPLAY=wayland-wl-test timeout 10 "$BIN" 2>&1 & fi
pid=$!
i=0
while [ $i -lt 120 ]; do
  [ -f "$MARK" ] && break
  sleep 0.05
  i=$((i+1))
done
sleep 0.5
xdotool mousemove 60 112 click 1
sleep 0.25
xdotool mousemove 30 140 click 1
sleep 0.25
xdotool key Escape
wait $pid
rc=$?
kill $wpid 2>/dev/null
wait $wpid 2>/dev/null
exit $rc
"##;
    let run_under_wl = |bin: &str, plan_arg: &str| -> (Option<i32>, String) {
        let o = Command::new("xvfb-run").arg("-a").arg("-s").arg("-screen 0 480x360x24").arg("sh").arg("-c").arg(script).arg("sh")
            .arg(bin).arg(plan_arg).arg(out.to_str().unwrap()).arg(marker.to_str().unwrap()).arg(dir.join("rt").to_str().unwrap()).output().unwrap();
        (o.status.code(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    let (code, text) = run_under_wl(bin(), plan.to_str().unwrap());
    assert_eq!(code, Some(0), "wayland interp failed: {text}");
    let st = std::fs::read_to_string(&out).unwrap();
    assert!(st.contains("\"count\":1") && st.contains("\"flag\":true"), "wayland interp state: {st} / {text}");
    let _ = std::fs::remove_file(&out);
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "wayland AOT build failed: {be}");
    let (code2, text2) = run_under_wl(aot_bin.to_str().unwrap(), "");
    assert_eq!(code2, Some(0), "wayland AOT failed: {text2}");
    let st2 = std::fs::read_to_string(&out).unwrap();
    assert!(st2.contains("\"count\":1") && st2.contains("\"flag\":true"), "wayland AOT state: {st2} / {text2}");
}

#[test]
fn gui_extended_widgets_local_state_and_cocoa_wiring() {
    let dir = tmp_dir("gui_ext");
    let src = r##"use "std/gui" as gui
initial = {page: "home", note: "hi", color: "red", mode: "fast", tab: "a", modal: true}
view = st => gui::gui_window("Ext", [
  gui::gui_select("color", st["color"], ["red", {value: "blue", label: "Blue"}], "set_color", {}),
  gui::gui_textarea("note", st["note"], "set_note", {rows: 4}),
  gui::gui_radio("mode", "fast", st["mode"] == "fast", "set_mode", {text: "Fast mode"}),
  gui::gui_tabs([
    {id: "a", label: "A", children: [gui::gui_label("panel A", {})]},
    {id: "b", label: "B", children: [gui::gui_label("panel B", {})]}
  ], st["tab"], "set_tab", {}),
  gui::gui_modal("Edit", st["modal"], [gui::gui_label("modal body", {})], "close_modal", {}),
  gui::gui_tooltip("helpful text", {})
], {})
update = (st, ev) => when ev["action"] {
  "set_color" => merge(st, {color: str(ev["payload"])}),
  "set_note" => merge(st, {note: str(ev["payload"])}),
  "set_mode" => merge(st, {mode: str(ev["payload"])}),
  "set_tab" => merge(st, {tab: str(ev["payload"])}),
  "close_modal" => merge(st, {modal: false}),
  _ => st
}
app = gui::gui_app("Ext App", initial, view, update)
a1 = gui::gui_click(app, "close_modal")
a2 = gui::gui_dispatch(a1, "set_tab", "b")
a3 = gui::gui_dispatch(a2, "set_color", "blue")
html = gui::gui_render_html(a3)
frag = gui::gui_render(a3)
txt = gui::gui_render_text(a3)
ax = gui::gui_accessibility(a3)
ok = verify(
  contains(frag, "gui-select") and contains(frag, "<option value=\"red\"") and contains(frag, "<option value=\"blue\" selected>Blue</option>")
  and contains(frag, "gui-textarea") and contains(frag, "data-gui-key=\"note\"") and contains(frag, "rows=\"4\"")
  and contains(frag, "type=\"radio\"") and contains(frag, "Fast mode") and contains(frag, "data-gui-key=\"mode:fast\"")
  and contains(frag, "gui-tabbar") and contains(frag, "data-value=\"b\"") and contains(frag, "gui-tab-panel active\" data-tab=\"b\"")
  and not contains(frag, "modal body") and not contains(frag, "gui-modal-backdrop")
  and contains(frag, "role=\"tooltip\"") and contains(frag, "helpful text")
  and contains(html, "guiSnap") and contains(html, "guiRestore") and contains(html, "local:snap") and contains(html, "window.guiState")
  and contains(txt, "select color = blue [red|blue]") and contains(txt, "textarea note = hi") and contains(txt, "radio mode = fast (true)")
  and contains(txt, "tabs[b]") and contains(txt, "tab B") and not contains(txt, "[modal]")
  and contains(txt, "[tooltip] helpful text")
  and any(ax, fn(n) => n["role"] == "combobox" and n["value"] == "blue" and n["options"] == 2)
  and any(ax, fn(n) => n["role"] == "textbox" and n["name"] == "note" and n["multiline"] == true)
  and any(ax, fn(n) => n["role"] == "radio" and n["name"] == "Fast mode" and n["value"] == "fast")
  and any(ax, fn(n) => n["role"] == "tablist" and n["name"] == "b")
  and any(ax, fn(n) => n["role"] == "tooltip" and n["name"] == "helpful text")
  and any(ax, fn(n) => n["role"] == "presentation" and n["name"] == "modal closed"),
  "extended widgets")
open_html = gui::gui_render_html(app)
open_ok = verify(contains(open_html, "gui-modal-backdrop") and contains(open_html, "modal body") and contains(open_html, "role=\"dialog\"") and contains(open_html, "data-action=\"close_modal\""), "modal open")
print("ext-ok", ok, open_ok)
"##;
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "gui extended interp failed: {ierr}");
    assert!(iout.contains("ext-oktruetrue"), "gui extended stdout: {iout} {ierr}");
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "gui extended AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "gui extended AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "gui extended interp/AOT mismatch");

    let gui_src = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("std/gui.ail")).unwrap();
    for needle in [
        "_g_cocoa_run", "objc_msgSend", "objc_allocateClassPair", "class_addMethod",
        "NSApplication", "NSWindow", "NSView", "NSRectFill", "nextEventMatchingMask:untilDate:inMode:dequeue:",
        "drawRect:", "mouseDown:", "keyDown:", "backend == \"cocoa\"",
    ] {
        assert!(gui_src.contains(needle), "Cocoa backend missing {needle}");
    }
    let (cc, cout, cerr) = run(&["check", Path::new(env!("CARGO_MANIFEST_DIR")).join("std/gui.ail").to_str().unwrap()]);
    assert_eq!(cc, 0, "std/gui check failed: {cerr}");
    assert!(cout.contains("\"ok\":true"), "std/gui check output: {cout}");
    if !cfg!(target_os = "macos") {
        let probe = "use \"std/gui\" as gui\napp = gui::gui_app(\"x\", {}, fn(s) => gui::gui_window(\"x\", [], {}), fn(s, e) => s)\nprint(\"probe\")\n";
        let pdir = tmp_dir("gui_cocoa_probe");
        let p = write_plan(&pdir, probe);
        let (pc, pout, perr) = run(&["run", p.to_str().unwrap()]);
        assert_eq!(pc, 0, "probe failed: {perr}");
        assert!(pout.contains("probe"));
    }
}

#[test]
fn tensor_graph_autograd_optimizers_and_opencl_probe_interp_and_aot() {
    let dir = tmp_dir("tensor");
    let src = r##"use "std/tensor" as t
z = t::tensor_zeros([2, 2])
o = t::tensor_ones([2])
f = t::tensor_full([2], 3.5)
ar = t::tensor_arange(4)
rd = t::tensor_rand([2, 2], 7)
ok_ctor = verify(z["data"] == [0.0, 0.0, 0.0, 0.0] and o["data"] == [1.0, 1.0] and f["data"] == [3.5, 3.5] and ar["data"] == [0, 1, 2, 3] and len(rd["data"]) == 4 and all(rd["data"], x => x >= -1.0 and x <= 1.0), "constructors")
chk = (mk, shape, vals) => (
  let bd = t::tensor_backward(mk(t::tensor_var("p", shape, vals))) in
  let g = bd["grads"]["p"]["data"] in
  let eps = 1e-5 in
  let n = len(vals) in
  let errs = map(range(n), fn(i) => (
    let vp = map(range(n), fn(j) => when j == i { true => vals[j] + eps, false => vals[j] }) in
    let vm = map(range(n), fn(j) => when j == i { true => vals[j] - eps, false => vals[j] }) in
    let lp = t::tensor_backward(mk(t::tensor_var("p", shape, vp)))["loss"] in
    let lm = t::tensor_backward(mk(t::tensor_var("p", shape, vm)))["loss"] in
    abs(g[i] - (lp - lm) / (2 * eps))
  )) in
  fold(errs, 0.0, fn(a, e) => when e > a { true => e, false => a }) < 0.002
)
g1 = chk(p => t::tensor_sum(t::tensor_mul(t::tensor_tanh(t::tensor_add(p, t::tensor([2], [0.5, -1.0]))), t::tensor_div(t::tensor_softmax(p), t::tensor_sigmoid(p)))), [2, 2], [0.3, -0.4, 1.1, 0.7])
g2 = chk(p => t::tensor_mean(t::tensor_matmul(t::tensor_transpose(p), t::tensor([3, 2], [0.2, -0.7, 1.0, 0.5, 0.3, -0.2]))), [3, 2], [0.5, -0.2, 0.1, 0.7, -0.6, 0.4])
g3 = chk(p => t::tensor_sum(t::tensor_relu(t::tensor_layernorm(t::tensor_reshape(p, [3, 2]), 1e-5))), [6], [0.5, -0.2, 0.1, 0.7, -0.6, 0.4])
g4 = chk(p => t::tensor_cross_entropy(t::tensor_matmul(p, t::tensor([2, 3], [0.2, -0.7, 1.0, 0.5, 0.3, -0.2])), [1, 0, 2]), [3, 2], [0.5, -0.2, 0.1, 0.7, -0.6, 0.4])
g5 = chk(p => t::tensor_mse(t::tensor_sigmoid(t::tensor_add(p, t::tensor([2], [0.2, -0.4]))), t::tensor([2, 2], [1.0, 0.0, 0.0, 1.0])), [2, 2], [0.5, -0.2, 0.1, 0.7])
ok_grad = verify(g1 and g2 and g3 and g4 and g5, "numeric gradients")
sm = t::tensor_softmax(t::tensor([2, 2], [1.0, 2.0, 3.0, 4.0]))
ok_sm = verify(abs(sm["data"][0] + sm["data"][1] - 1.0) < 1e-9 and abs(sm["data"][2] + sm["data"][3] - 1.0) < 1e-9 and sm["data"][1] > sm["data"][0] and sm["data"][3] > sm["data"][2], "softmax")
lnn = t::tensor_layernorm(t::tensor([2, 2], [1.0, 3.0, 2.0, 6.0]), 1e-5)
lnmean = fold(map(range(2), fn(r) => (lnn["data"][r * 2] + lnn["data"][r * 2 + 1]) / 2), 0.0, fn(a, x) => a + x)
ok_ln = verify(abs(lnmean) < 1e-6 and abs(lnn["data"][0] + lnn["data"][1]) < 1e-6, "layernorm")

x = t::tensor([4, 2], [0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0])
y = [0, 1, 1, 0]
init = {
  w1: t::tensor_var("w1", [4, 2], [0.3, -0.2, -0.4, 0.5, 0.6, 0.1, -0.3, 0.2]),
  b1: t::tensor_var("b1", [4], [0.1, -0.1, 0.05, 0.2]),
  w2: t::tensor_var("w2", [2, 4], [0.2, -0.3, 0.4, -0.1, -0.2, 0.3, -0.4, 0.25]),
  b2: t::tensor_var("b2", [2], [0.0, 0.0])
}
s0 = {i: 0, params: init, adam: t::tensor_adam_init(init), loss: 9.0}
s1 = loop_while(s0, fn(s) => s["i"] < 250, fn(s) => (
  let h = t::tensor_tanh(t::tensor_add(t::tensor_matmul(x, t::tensor_transpose(s["params"]["w1"])), s["params"]["b1"])) in
  let logits = t::tensor_add(t::tensor_matmul(h, t::tensor_transpose(s["params"]["w2"])), s["params"]["b2"]) in
  let loss = t::tensor_cross_entropy(logits, y) in
  let bd = t::tensor_backward(loss) in
  let st = t::tensor_adam_step(s["params"], bd["grads"], s["adam"], {lr: 0.08}) in
  {i: s["i"] + 1, params: st["params"], adam: st["state"], loss: bd["loss"]}
))
pf = s1["params"]
hf = t::tensor_tanh(t::tensor_add(t::tensor_matmul(x, t::tensor_transpose(pf["w1"])), pf["b1"]))
lg = t::tensor_add(t::tensor_matmul(hf, t::tensor_transpose(pf["w2"])), pf["b2"])
ld = lg["data"]
ok_xor = verify(s1["loss"] < 0.002 and s1["adam"]["t"] == 250 and ld[0] > ld[1] and ld[3] > ld[2] and ld[5] > ld[4] and ld[6] > ld[7], "xor")
lin_x = t::tensor([4, 1], [0.0, 1.0, 2.0, 3.0])
lin_y = t::tensor([4, 1], [1.0, 3.0, 5.0, 7.0])
lin0 = {w: t::tensor_var("w", [1, 1], [0.0]), b: t::tensor_var("b", [1], [0.0])}
lin = loop_while({i: 0, p: lin0, loss: 0.0}, fn(s) => s["i"] < 200, fn(s) => (
  let pred = t::tensor_add(t::tensor_matmul(lin_x, s["p"]["w"]), s["p"]["b"]) in
  let loss = t::tensor_mse(pred, lin_y) in
  let bd = t::tensor_backward(loss) in
  {i: s["i"] + 1, p: t::tensor_sgd(s["p"], bd["grads"], {lr: 0.05}), loss: bd["loss"]}
))
ok_lin = verify(abs(lin["p"]["w"]["data"][0] - 2.0) < 0.01 and abs(lin["p"]["b"]["data"][0] - 1.0) < 0.01 and lin["loss"] < 0.001, "regression")
ocl = t::tensor_opencl_probe()
ok_ocl = verify(type(ocl) == "map" and has(ocl, "available") and has(ocl, "backend") and has(ocl, "reason") and ((ocl["available"] == true and ocl["backend"] == "opencl" and ocl["devices"] > 0) or (ocl["available"] == false and ocl["backend"] == "cpu" and ocl["reason"] != "")), "opencl probe")
ok_err = verify(
  attempt(fn() => t::tensor_add(t::tensor([2], [1, 2]), t::tensor([3], [1, 2, 3])), e => e["code"]) == "E_ML"
  and attempt(fn() => t::tensor([2, 2], [1, 2]), e => e["code"]) == "E_ML"
  and attempt(fn() => t::tensor_transpose(t::tensor([2], [1, 2])), e => e["code"]) == "E_ML"
  and attempt(fn() => t::tensor_div(t::tensor([1], [2.0]), t::tensor([1], [0.0])), e => e["code"]) == "E_ML"
  and attempt(fn() => t::tensor_cross_entropy(t::tensor([1, 2], [1.0, 2.0]), [5]), e => e["code"]) == "E_ML"
  and attempt(fn() => t::tensor_layernorm(t::tensor([1], [1.0]), 0.0), e => e["code"]) == "E_ML",
  "error paths")
print("tensor-ok", ok_ctor and ok_grad and ok_sm and ok_ln and ok_xor and ok_lin and ok_ocl and ok_err)
"##;
    let plan = write_plan(&dir, src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "tensor interp failed: {ierr}");
    assert!(iout.contains("tensor-oktrue"), "tensor stdout: {iout} {ierr}");
    let (bc, aot_bin, be) = build_aot(&dir, src, &[]);
    assert_eq!(bc, 0, "tensor AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "tensor AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "tensor interp/AOT mismatch");
}

#[test]
fn large_parallel_plan_codegen_split_matches_interp() {
    let dir = tmp_dir("largesplit");
    let mut src = String::from("seed = 3\n");
    for i in 0..16 {
        src.push_str(&format!("h{i} = fn(x) => (x * 3 + {i}) % 97\n"));
    }
    let calls: Vec<String> = (0..16).map(|i| format!("h{i}({})", i + 1)).collect();
    src.push_str(&format!("vals = [{}]\n", calls.join(", ")));
    let keys: Vec<String> = (0..12).map(|i| format!("k{i}: vals[{i}]")).collect();
    src.push_str(&format!("mp = {{{}}}\n", keys.join(", ")));
    src.push_str("total: number = fold(vals, 0, fn(a, v) => a + v) + mp[\"k0\"] + mp[\"k11\"]\n");
    src.push_str("even = fn(n) => when n { 0 => true, _ => odd(n - 1) }\n");
    src.push_str("odd = fn(n) => when n { 0 => false, _ => even(n - 1) }\n");
    src.push_str("ok = verify(total > 0 && even(12) && odd(11) && mp[\"k5\"] == vals[5], \"large plan\")\n");
    src.push_str("print(\"large-split\", total, mp[\"k5\"], even(10))\n");
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "large interp stderr: {ierr}");
    assert!(iout.contains("large-split"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "large AOT build failed: {berr}");
    let o = Command::new(&aot_bin).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "large AOT stderr: {}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "large interp/AOT parity");
}

#[test]
fn aot_build_options_opt_level_emit_rs_and_windows_packaging() {
    let dir = tmp_dir("aotopts");
    let src = "a = 1 + 2\nb = fold([1, 2, 3], 0, fn(acc, x) => acc + x * a)\nverify(b == 18, \"opt\")\nprint(\"aotopt\", b)\n";
    let plan = write_plan(&dir, src);
    let (icode, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(icode, 0, "interp stderr: {ierr}");
    for opt in ["0", "1", "3"] {
        let out = dir.join(format!("bin_opt{opt}"));
        let (code, err) = {
            let (c, _, e) = build_aot_file(&dir, &plan, &out, &["--opt-level", opt]);
            (c, e)
        };
        assert_eq!(code, 0, "--opt-level {opt} build failed: {err}");
        let o = Command::new(&out).output().unwrap();
        assert_eq!(o.status.code(), Some(0), "opt {opt} stderr: {}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim(), "opt {opt} output parity");
    }
    let out_fast = dir.join("bin_fast");
    let (code, _, err) = build_aot_file(&dir, &plan, &out_fast, &["--fast"]);
    assert_eq!(code, 0, "--fast build failed: {err}");
    let o = Command::new(&out_fast).output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), iout.trim());
    // --emit-rs keeps the generated source and it contains the split functions.
    let emit = dir.join("emitted.rs");
    let out_emit = dir.join("bin_emit");
    let (code, _, err) = build_aot_file(&dir, &plan, &out_emit, &["--opt-level", "0", "--emit-rs", emit.to_str().unwrap()]);
    assert_eq!(code, 0, "--emit-rs build failed: {err}");
    let rs = fs::read_to_string(&emit).unwrap();
    assert!(rs.contains("fn node_") && rs.contains("fn layer_") && rs.contains("fn run()"), "emitted source missing split fns");
    // invalid options are E_ARGS, not a rustc panic
    for bad in [vec!["--opt-level", "4"], vec!["--opt-level", "x"]] {
        let out = dir.join("bin_bad");
        let (code, _, err) = build_aot_file(&dir, &plan, &out, &bad);
        assert_ne!(code, 0, "bad option {bad:?} should fail");
        assert!(err.contains("E_ARGS"), "bad option {bad:?} stderr: {err}");
    }
    // Windows-only packaging flags on a non-Windows target must be E_ARGS.
    #[cfg(not(windows))]
    {
        let out = dir.join("bin_gui");
        let (code, _, err) = build_aot_file(&dir, &plan, &out, &["--windows-subsystem"]);
        assert_ne!(code, 0, "non-Windows --windows-subsystem should fail");
        assert!(err.contains("E_ARGS"), "non-Windows gui stderr: {err}");
    }
    // Cross-target Windows GUI + icon build (skipped when target/toolchain is absent).
    let have_cross = {
        let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output().ok()
            .filter(|o| o.status.success())
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_string()));
        let target_ok = sysroot.map(|s| s.join("lib/rustlib/x86_64-pc-windows-gnu").is_dir()).unwrap_or(false);
        let linker_ok = Command::new("x86_64-w64-mingw32-gcc").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
        let windres_ok = Command::new("x86_64-w64-mingw32-windres").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
        target_ok && linker_ok && windres_ok
    };
    if have_cross {
        // Minimal valid 1x1 32-bit .ico.
        let ico = dir.join("tiny.ico");
        let mut b: Vec<u8> = Vec::new();
        b.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
        b.extend_from_slice(&[1, 1, 0, 0]);
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&32u16.to_le_bytes());
        b.extend_from_slice(&48u32.to_le_bytes());
        b.extend_from_slice(&22u32.to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&2i32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&32u16.to_le_bytes());
        b.extend_from_slice(&[0u8; 24]);
        b.extend_from_slice(&[0, 0, 255, 0]);
        b.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(b.len(), 70);
        fs::write(&ico, &b).unwrap();
        let out = dir.join("gui.exe");
        let (code, _, err) = build_aot_file(&dir, &plan, &out,
            &["--target", "x86_64-pc-windows-gnu", "--gui", "--icon", ico.to_str().unwrap(), "--opt-level", "0"]);
        assert_eq!(code, 0, "windows cross build failed: {err}");
        let pe = fs::read(&out).unwrap();
        assert!(pe.len() > 0x40 && &pe[0..2] == b"MZ", "not a PE file");
        let e_lfanew = u32::from_le_bytes([pe[0x3c], pe[0x3d], pe[0x3e], pe[0x3f]]) as usize;
        assert_eq!(&pe[e_lfanew..e_lfanew + 4], b"PE\0\0");
        let subsystem = u16::from_le_bytes([pe[e_lfanew + 24 + 68], pe[e_lfanew + 24 + 69]]);
        assert_eq!(subsystem, 2, "PE subsystem should be Windows GUI (2)");
        let nsec = u16::from_le_bytes([pe[e_lfanew + 6], pe[e_lfanew + 7]]) as usize;
        let opt_size = u16::from_le_bytes([pe[e_lfanew + 20], pe[e_lfanew + 21]]) as usize;
        let sec_off = e_lfanew + 24 + opt_size;
        let mut has_rsrc = false;
        for i in 0..nsec {
            let name_off = sec_off + i * 40;
            if name_off + 5 <= pe.len() && &pe[name_off..name_off + 5] == b".rsrc" { has_rsrc = true; }
        }
        assert!(has_rsrc, "Windows GUI exe should contain a .rsrc section");
    } else {
        eprintln!("skipping Windows cross-target packaging test: target/linker/windres unavailable");
    }
}

#[test]
fn error_code_registry_covers_sources_and_matches_exit_codes() {
    use std::collections::BTreeSet;
    let (code, out, err) = run(&["errors", "--json"]);
    assert_eq!(code, 0, "errors --json stderr: {err}");
    let mut registered: BTreeSet<String> = BTreeSet::new();
    let bytes = out.as_bytes();
    let pat = b"\"code\":\"";
    let mut i = 0;
    while i + pat.len() <= bytes.len() {
        if &bytes[i..i + pat.len()] == pat {
            let start = i + pat.len();
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'"' { end += 1; }
            registered.insert(String::from_utf8_lossy(&bytes[start..end]).to_string());
            i = end;
        } else { i += 1; }
    }
    assert!(registered.contains("E_VERIFY") && registered.contains("E_TYPE") && registered.len() >= 60, "registered: {} codes", registered.len());
    assert!(out.contains("\"code\":\"E_VERIFY\",\"exit_code\":10,\"category\":\"core\""), "registry entry missing fields: {out}");
    // Every E_* literal in src/*.rs (excluding the registry itself) and std/*.ail must be registered.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found: BTreeSet<String> = BTreeSet::new();
    let mut scan_file = |path: &std::path::Path| -> bool {
        let text = fs::read_to_string(path).unwrap_or_default();
        let b = text.as_bytes();
        let mut j = 0;
        while j + 2 < b.len() {
            let prev_word = j > 0 && (b[j - 1].is_ascii_alphanumeric() || b[j - 1] == b'_');
            if !prev_word && j + 2 < b.len() && b[j] == b'E' && b[j + 1] == b'_' {
                let mut k = j + 2;
                while k < b.len() && (b[k].is_ascii_uppercase() || b[k].is_ascii_digit() || b[k] == b'_') { k += 1; }
                let next_word = k < b.len() && (b[k].is_ascii_alphanumeric() || b[k] == b'_');
                let tok = &text[j..k];
                if tok.len() > 2 && !next_word { found.insert(tok.to_string()); }
                j = k;
            } else { j += 1; }
        }
        true
    };
    for entry in fs::read_dir(root.join("src")).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().map(|x| x == "rs").unwrap_or(false) && p.file_name().map(|n| n != "errors.rs").unwrap_or(false) {
            scan_file(&p);
        }
    }
    for entry in fs::read_dir(root.join("std")).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().map(|x| x == "ail").unwrap_or(false) { scan_file(&p); }
    }
    let missing: Vec<&String> = found.difference(&registered).collect();
    assert!(missing.is_empty(), "unregistered E_* codes: {missing:?}");
    // Human output and filtering.
    let (c2, o2, _) = run(&["errors", "E_VERIFY"]);
    assert_eq!(c2, 0);
    assert!(o2.contains("E_VERIFY") && o2.contains(" 10 ") && o2.contains("verify()"), "human errors: {o2}");
    let (c3, _, e3) = run(&["errors", "E_NOPE"]);
    assert_ne!(c3, 0, "unknown filter should fail");
    assert!(e3.contains("E_ARGS") && e3.contains("E_NOPE"), "unknown filter stderr: {e3}");
    // Process exit codes match the registry (interp and AOT).
    let dir = tmp_dir("errcodes");
    let plan = write_plan(&dir, "a = 1\nb = verify(a == 2, \"bad\")\nprint(b)\n");
    let (ic, _, ie) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(ic, 10, "interp verify exit: {ie}");
    assert!(ie.contains("\"code\":\"E_VERIFY\""));
    let (bc, aot_bin, be) = build_aot(&dir, "a = 1\nb = verify(a == 2, \"bad\")\nprint(b)\n", &[]);
    assert_eq!(bc, 0, "AOT error plan build: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(10), "AOT verify exit: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stderr), ie, "interp/AOT error JSON parity");
    let static_plan = write_plan(&dir, "x: number = \"s\"\n");
    let (sc, _, se) = run(&["run", static_plan.to_str().unwrap()]);
    assert_eq!(sc, 15, "static contract exit: {se}");
    assert!(se.contains("\"code\":\"E_STATIC\""));
    let parse_plan = dir.join("parse_bad.ail");
    fs::write(&parse_plan, "a = (\n").unwrap();
    let (pc, _, pe) = run(&["run", parse_plan.to_str().unwrap()]);
    assert_eq!(pc, 13, "parse exit: {pe}");
    assert!(pe.contains("E_PARSE") || pe.contains("E_UNBOUND"), "parse stderr: {pe}");
}

#[test]
fn ffi_nested_structs_unions_and_bitfields_match_c_layout() {
    let dir = tmp_dir("ffinested");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let hdr = manifest.join("tests/fixtures/ffi_nested.h");
    let so = dir.join("libffinested.so");
    let cc_ok = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2", "-I", manifest.join("tests/fixtures").to_str().unwrap(),
               "-o", so.to_str().unwrap(), manifest.join("tests/fixtures/ffi_nested.c").to_str().unwrap()])
        .status().map(|s| s.success()).unwrap_or(false);
    if !cc_ok { eprintln!("skipping ffi nested test: cc unavailable"); return; }
    let src = r#"h = ffi_load_header("__HDR__")
names = ffi_define_structs(h)
warns = h["warnings"]
nf = h["structs"]["Nested"]["fields"]
bits_a = fold(nf, -1, fn(acc, f) => when f["name"] == "a" { true => f["bits"], _ => acc })
lib = ffi_open("__SO__")
r = seq([
  fn() => ffi_call(lib, "nested_size", "long()", []),
  fn() => ffi_call(lib, "inner_size", "long()", []),
  fn() => ffi_call(lib, "union_size", "long()", []),
  fn() => ffi_call(lib, "nested_off_in", "long()", []),
  fn() => ffi_call(lib, "nested_off_u", "long()", []),
  fn() => ffi_call(lib, "nested_off_arr", "long()", []),
  fn() => ffi_call(lib, "nested_off_ch", "long()", []),
  fn() => ffi_alloc("Nested"),
  fn() => 0
])
ptr = r[7]
fill = seq([
  fn() => ffi_call(lib, "nested_fill", "void(Nested*)", [ptr]),
  fn() => ffi_get(ptr, "Nested"),
  fn() => ffi_call(lib, "nested_checksum", "int(Nested*)", [ptr]),
  fn() => ffi_alloc("U"),
  fn() => 0
])
uptr = fill[3]
ug = seq([
  fn() => ffi_set(uptr, "U", {f: 1.5}),
  fn() => ffi_get(uptr, "U"),
  fn() => ffi_call(lib, "u_get", "int(U)", [{i: 42}]),
  fn() => ffi_call(lib, "u_make", "U(int)", [77]),
  fn() => ffi_struct("MyU", "int i; float f", true),
  fn() => ffi_alloc("MyU"),
  fn() => 0
])
myu = ug[5]
my = seq([
  fn() => ffi_set(myu, "MyU", {i: -12345}),
  fn() => ffi_get(myu, "MyU"),
  fn() => 0
])
m = fill[1]
rt = ffi_call(lib, "nested_roundtrip", "Nested(Nested)", [m])
cb = ffi_callback("int(const char*, ...:int,int)", fn(tag, xs) => when tag == "vcb" { true => xs[0] * 10 + xs[1], _ => -1 })
cbr = seq([
  fn() => ffi_call(lib, "invoke_vcb", "int(ptr)", [cb]),
  fn() => ffi_callback_free(cb),
  fn() => attempt(fn() => ffi_callback("int(const char*, ...)", fn(tag, xs) => 0), e => e["code"]),
  fn() => 0
])
badcb = cbr[2]
verify(cbr[0] == 81 and cbr[1] == true, "variadic callback fixed+varargs: " + str(cbr[0]))
verify(badcb == "E_FFI", "untyped variadic callback is E_FFI: " + str(badcb))
verify(len(warns) == 0, "nested header should parse without warnings: " + json(warns))
verify(len(names) == 7 and all(names, fn(n) => len(n) > 0), "defined names: " + json(names))
verify(bits_a == 3, "bitfield width surfaced in header: " + str(bits_a))
wp = ffi_alloc("WithAnon")
wfill = seq([
  fn() => ffi_call(lib, "with_anon_fill", "void(WithAnon*)", [wp]),
  fn() => ffi_get(wp, "WithAnon"),
  fn() => ffi_call(lib, "with_anon_size", "long()", []),
  fn() => 0
])
wm = wfill[1]
wrt = ffi_call(lib, "with_anon_round", "WithAnon(WithAnon)", [wm])
verify(wm["head"] == 10 and wm["ai"] == 42 and wm["ax"] == 3 and wm["ay"] == 4 and wm["tail"] == 5, "anonymous members promoted: " + json(wm))
verify(wfill[2] == 16, "WithAnon C size: " + str(wfill[2]))
verify(wrt["head"] == 11 and wrt["ai"] == 43 and wrt["ax"] == 4 and wrt["ay"] == 5 and wrt["tail"] == 6, "anonymous members by value: " + json(wrt))
bp = ffi_alloc("Bits64")
bfill = seq([
  fn() => ffi_call(lib, "bits64_fill", "void(Bits64*)", [bp]),
  fn() => ffi_get(bp, "Bits64"),
  fn() => ffi_call(lib, "bits64_size", "long()", [])
])
bm = bfill[1]
brt = ffi_call(lib, "bits64_round", "Bits64(Bits64)", [bm])
verify(bfill[2] == 16, "Bits64 C size: " + str(bfill[2]))
verify(bm["a"] == 78187493530 and bm["b"] == -12345678901 and bm["s"] == -3 and bm["z"] == -11, "64-bit/cross-unit bitfields: " + json(bm))
verify(brt["a"] == 78187493531 and brt["b"] == -12345678899 and brt["s"] == -2 and brt["z"] == -12, "64-bit bitfields by value: " + json(brt))
verify(r[0] == 36 and r[1] == 8 and r[2] == 4, "sizes C layout: " + str(r))
verify(r[3] == 0 and r[4] == 8 and r[5] == 12 and r[6] == 32, "offsets C layout: " + str(r))
verify(m["in"] == {a: 11, b: 22} and m["u"]["i"] == 7, "nested struct/union decode: " + json(m["in"]))
verify(m["arr"] == [{a: 1, b: 2}, {a: 3, b: 4}], "nested array of struct: " + json(m["arr"]))
verify(m["a"] == 5 and m["b"] == -7 and m["c"] == 1 and m["d"] == -123 and m["tail"] == -9 and m["ch"] == 90, "bitfields decode: " + json(m))
verify(fill[2] == -168, "C checksum after AIL decode: " + str(fill[2]))
verify(abs(ug[1]["f"] - 1.5) < 0.000001, "union set/get float: " + json(ug[1]))
verify(ug[2] == 42 and ug[3]["i"] == 77, "union by value pass/return: " + json(ug[3]))
verify(my[1]["i"] == -12345, "ffi_struct union manual set/get: " + str(my[1]["i"]))
verify(rt["in"] == {a: 12, b: 24} and rt["u"]["i"] == 10 and rt["arr"][1]["b"] == 8, "nested struct by value roundtrip: " + json(rt))
verify(rt["a"] == 6 and rt["b"] == -8 and rt["c"] == 0 and rt["d"] == -122 and rt["tail"] == -10 and rt["ch"] == 91, "bitfields roundtrip: " + json(rt))
print("ffinested-ok")
"#.replace("__HDR__", hdr.to_str().unwrap()).replace("__SO__", so.to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "ffinested interp stderr: {ierr}");
    assert!(iout.contains("ffinested-ok"), "stdout: {iout}");
    let (bcode, aot_bin, berr) = build_aot(&dir, &src, &[]);
    assert_eq!(bcode, 0, "ffinested AOT build failed: {berr}");
    let aout = Command::new(&aot_bin).output().unwrap();
    assert_eq!(aout.status.code(), Some(0), "ffinested AOT stderr: {}", String::from_utf8_lossy(&aout.stderr));
    assert_eq!(String::from_utf8_lossy(&aout.stdout).trim(), iout.trim(), "ffinested interp/AOT parity");
}

#[test]
fn aac_audio_and_video_modules_work_in_interp_and_aot() {
    if Command::new("ffmpeg").arg("-version").output().map(|o| !o.status.success()).unwrap_or(true)
        || Command::new("ffprobe").arg("-version").output().map(|o| !o.status.success()).unwrap_or(true)
    {
        eprintln!("skipping AAC/video test: ffmpeg/ffprobe not available");
        return;
    }
    let dir = tmp_dir("media");
    let src = r##"use "std/audio" as au
use "std/video" as vid
tone = au::audio_tone(8000, 440, 0.2, 0.5)
m4a = au::aac_encode(tone, nil)
adts = au::aac_encode(tone, {mux: "adts"})
m4ad = au::aac_decode(m4a)
adtsd = au::aac_decode(adts)
ext_aac = au::aac_decode(read_bytes("__M4A__"))
aac_ok = verify(
  type(m4a) == "bytes" and type(adts) == "bytes" and len(m4a) > 500 and len(adts) > 500
  and m4ad["rate"] == 8000 and m4ad["channels"] == 1 and len(m4ad["samples"]) >= 1600
  and abs(au::audio_rms(m4ad) - 0.35) < 0.15 and au::audio_peak(m4ad) > 0.2
  and adtsd["rate"] == 8000 and adtsd["channels"] == 1 and len(adtsd["samples"]) >= 1600
  and abs(au::audio_rms(adtsd) - 0.35) < 0.15
  and ext_aac["rate"] == 8000 and ext_aac["channels"] == 1 and au::audio_peak(ext_aac) > 0.1
  and attempt(fn() => au::aac_decode(bytes_from_ints([1, 2, 3, 4])), e => e["code"]) == "E_AUDIO"
  and attempt(fn() => au::aac_encode(tone, {bitrate: 10}), e => e["code"]) == "E_AUDIO"
  and attempt(fn() => au::aac_encode(tone, {mux: "wav"}), e => e["code"]) == "E_AUDIO",
  "aac codec"
)
mp4 = read_bytes("__MP4__")
p = vid::video_probe(mp4)
dec = vid::video_decode(mp4, nil)
dec2 = vid::video_decode(mp4, {max_frames: 2})
px = bytes_to_ints(bytes_slice(dec["frames"][0], 0, 4))
probe_ok = verify(
  p["width"] == 8 and p["height"] == 8 and abs(p["fps"] - 10) < 0.01 and p["codec"] == "h264"
  and p["duration_ms"] >= 250 and p["duration_ms"] <= 400 and len(p["streams"]) >= 2
  and contains(p["format"], "mp4")
  and dec["width"] == 8 and dec["height"] == 8 and len(dec["frames"]) == 3
  and all(dec["frames"], fn(fr) => type(fr) == "bytes" and len(fr) == 256)
  and px[0] > 200 and px[1] < 80 and px[2] < 80 and px[3] > 200
  and len(dec2["frames"]) == 2,
  "video probe/decode"
)
red = bytes_from_ints(flat_map(range(16), fn(_) => [255, 0, 0, 255]))
green = bytes_from_ints(flat_map(range(16), fn(_) => [0, 255, 0, 255]))
ve = vid::video_encode({width: 4, height: 4, fps: 10, frames: [red, green]}, nil)
vp = vid::video_probe(ve)
vd = vid::video_decode(ve, nil)
vpx = bytes_to_ints(bytes_slice(vd["frames"][0], 0, 4))
enc_ok = verify(
  type(ve) == "bytes" and len(ve) > 200 and vp["width"] == 4 and vp["height"] == 4
  and len(vp["streams"]) >= 1 and len(vd["frames"]) == 2
  and vpx[0] > 150 and vpx[1] < 120 and vpx[2] < 120
  and attempt(fn() => vid::video_encode({width: 4, height: 4, fps: 10, frames: []}, nil), e => e["code"]) == "E_VIDEO"
  and attempt(fn() => vid::video_encode({width: 4, height: 4, fps: 10, frames: [bytes_from_ints([1, 2])]}, nil), e => e["code"]) == "E_VIDEO"
  and attempt(fn() => vid::video_encode({width: 4, height: 4, fps: 10, frames: [red]}, {codec: "no_such_codec_xyz"}), e => e["code"]) == "E_VIDEO",
  "video encode"
)
ea = vid::video_extract_audio(mp4)
audio_ok = verify(
  ea["rate"] == 8000 and ea["channels"] == 1 and ea["bits"] == 16 and len(ea["samples"]) >= 1000
  and au::audio_rms(ea) > 0.02
  and attempt(fn() => vid::video_extract_audio(ve), e => e["code"]) == "E_VIDEO"
  and attempt(fn() => vid::video_probe(bytes_from_ints([1, 2, 3, 4])), e => e["code"]) == "E_VIDEO"
  and attempt(fn() => vid::video_decode(bytes_from_ints([1, 2, 3, 4]), nil), e => e["code"]) == "E_VIDEO"
  and attempt(fn() => vid::video_decode(mp4, {max_frames: 0}), e => e["code"]) == "E_VIDEO",
  "video extract/errors"
)
print("media-ok", aac_ok, probe_ok, enc_ok, audio_ok)
"##;
    let fixdir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let src = src
        .replace("__M4A__", fixdir.join("sample.m4a").to_str().unwrap())
        .replace("__MP4__", fixdir.join("sample.mp4").to_str().unwrap());
    let plan = write_plan(&dir, &src);
    let (code, iout, ierr) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "media interp failed: {ierr}");
    assert!(iout.contains("media-oktruetruetruetrue"), "media stdout: {iout}");
    let (bc, aot_bin, be) = build_aot(&dir, &src, &[]);
    assert_eq!(bc, 0, "media AOT build failed: {be}");
    let ao = Command::new(&aot_bin).output().unwrap();
    assert_eq!(ao.status.code(), Some(0), "media AOT stderr: {}", String::from_utf8_lossy(&ao.stderr));
    assert_eq!(String::from_utf8_lossy(&ao.stdout), iout, "media interp/AOT mismatch");
}

// ── dual-use tooling: doc/manifest schemas, std/app, MCP, GUI bridge ────────

fn new_http_req(port: u16, req: &str, retry: bool) -> String {
    use std::io::{Read, Write};
    for attempt in 0..120 {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut s) => {
                let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(3)));
                s.write_all(req.as_bytes()).unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
                return out;
            }
            Err(e) => {
                if !retry || attempt == 119 { panic!("http connect {port}: {e}"); }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
    unreachable!()
}

#[test]
fn subcommand_help_exits_zero_and_respects_option_values_and_double_dash() {
    // Every subcommand reports its own usage and exits 0, without touching files/stdin/servers.
    for cmd in ["run", "check", "build", "test", "fmt", "repl", "profile", "add", "service", "pack", "lsp", "doc", "manifest", "mcp", "errors"] {
        let out = Command::new(bin()).args([cmd, "--help"]).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{cmd} --help code: {}", String::from_utf8_lossy(&out.stderr));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(&format!("usage: ail {cmd}")), "{cmd} --help stderr: {err}");
    }
    let h = Command::new(bin()).args(["manifest", "--help"]).output().unwrap();
    assert_eq!(h.status.code(), Some(0));
    let hs = String::from_utf8_lossy(&h.stderr);
    assert!(hs.contains("usage: ail manifest") && !hs.contains("cannot read"), "manifest help: {hs}");
    let d = Command::new(bin()).args(["doc", "missing.ail", "--json", "--help"]).output().unwrap();
    assert_eq!(d.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&d.stderr).contains("usage: ail doc"));
    // `-o --help` treats --help as the option value: manifest has no file -> exit 2 (not help).
    let v = Command::new(bin()).args(["manifest", "-o", "--help"]).output().unwrap();
    assert_eq!(v.status.code(), Some(2), "manifest -o --help stderr: {}", String::from_utf8_lossy(&v.stderr));
    // Top-level --help prints the full table and exits 0.
    let top = Command::new(bin()).arg("--help").output().unwrap();
    assert_eq!(top.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&top.stderr).contains("usage: ail <command>"));
    // After `--`, --help goes to the script untouched.
    let dir = tmp_dir("help-passthrough");
    let plan = write_plan(&dir, "ok = verify(args() == [\"--help\"], \"args\")\nprint(\"PASSTHROUGH\", ok)\n");
    let run = Command::new(bin()).args(["run", plan.to_str().unwrap(), "--", "--help"]).output().unwrap();
    assert_eq!(run.status.code(), Some(0), "run stderr: {}", String::from_utf8_lossy(&run.stderr));
    assert!(String::from_utf8_lossy(&run.stdout).contains("PASSTHROUGHtrue"), "run stdout: {}", String::from_utf8_lossy(&run.stdout));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn doc_json_manifest_contract_schemas_and_static_arity_hints() {
    let dir = tmp_dir("docjson");
    let plan = dir.join("actions.ail");
    fs::write(&plan, r#"type Item = record{name: string, qty: number?}
add: fn(Item, number) => record{ok: bool, total: number} = (it, n) => {ok: true, total: it["qty"] + n}
echo: fn(record{msg: string}) => record{msg: string} = r => {msg: r["msg"]}
ping: fn() => string = fn() => "pong"
helper = x => x
"#).unwrap();
    let (code, out, err) = run(&["doc", plan.to_str().unwrap(), "--json"]);
    assert_eq!(code, 0, "doc json stderr: {err}");
    for needle in [
        "\"format\":\"ail.doc.v1\"",
        "\"actions\":[",
        "\"inputSchema\":",
        "\"outputSchema\":",
        "\"$defs\":{\"Item\":",
        "\"source\":",
        "\"deps\":[]",
        "\"action\":false",
        "\"action\":true",
    ] {
        assert!(out.contains(needle), "doc --json missing {needle}: {out}");
    }
    let (code, mout, merr) = run(&["manifest", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "manifest stderr: {merr}");
    assert!(mout.contains("\"format\":\"ail.manifest.v1\""), "manifest: {mout}");
    assert!(mout.contains("\"x-ail-bind\":\"positional\""), "manifest positional: {mout}");
    // single object-shaped parameter is flattened (MCP/tool-call friendly)
    assert!(mout.contains("\"name\":\"echo\"") && mout.contains("\"x-ail-bind\":\"shape\""), "manifest shape: {mout}");
    assert!(!mout.contains("\"name\":\"helper\""), "plain lambda must not become an action: {mout}");

    // static arity: immediate lambda + let-bound lambda + gui_dispatch hint
    let bad1 = dir.join("bad1.ail");
    fs::write(&bad1, "x = ((a, b) => a + b)(1)\n").unwrap();
    let (code, out, _) = run(&["check", bad1.to_str().unwrap()]);
    assert_eq!(code, 15, "immediate lambda check: {out}");
    assert!(out.contains("lambda expects 2 args, got 1") && out.contains("\"hint\":"), "immediate lambda: {out}");

    let bad2 = dir.join("bad2.ail");
    fs::write(&bad2, "y = (let f = (a, b) => a + b in f(1))\n").unwrap();
    let (code, out, _) = run(&["check", bad2.to_str().unwrap()]);
    assert_eq!(code, 15, "let lambda check: {out}");
    assert!(out.contains("expects 2 args, got 1"), "let lambda: {out}");

    let bad3 = dir.join("bad3.ail");
    fs::write(&bad3, "use \"std/gui\" as gui\nv = st => []\nu = (st, e) => st\na = gui::gui_app(\"x\", {}, v, u)\nb = gui::gui_dispatch(a, \"inc\")\n").unwrap();
    let (code, out, _) = run(&["check", bad3.to_str().unwrap()]);
    assert_eq!(code, 15, "gui dispatch check: {out}");
    assert!(out.contains("expects 3 args, got 2") && out.contains("gui_click"), "gui hint: {out}");
}

#[test]
fn std_app_cli_dual_mode_and_aot() {
    let dir = tmp_dir("stdapp");
    let src = r#"use "std/app" as app
spec = {name: "counter", version: "0.2.0", description: "demo", actions: [
  {name: "add", description: "add one", inputSchema: {type: "object", properties: {n: {type: "number"}}, required: ["n"]}},
  {name: "boom", description: "always fails"}
]}
dispatch = (action, payload) => when action {
  "add" => payload["n"] + 1,
  "boom" => fail("kaboom", "args"),
  _ => fail("unknown action " + str(action), "args")
}
app::app_main(spec, dispatch)
"#;
    let plan = write_plan(&dir, src);
    let p = plan.to_str().unwrap();
    let (code, out, err) = run(&["run", p, "--", "--describe"]);
    assert_eq!(code, 0, "describe stderr: {err}");
    assert!(out.contains("\"format\":\"ail.manifest.v1\"") && out.contains("\"name\":\"counter\"") && out.contains("\"add\""), "describe: {out}");
    let (code, out, err) = run(&["run", p, "--", "--json", "add", "{\"n\": 41}"]);
    assert_eq!(code, 0, "json stderr: {err}");
    assert_eq!(out.trim(), "{\"ok\":true,\"result\":42}", "json result: {out}");
    let (code, out, _) = run(&["run", p, "--", "add", "{\"n\": 4}"]);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "5", "human result: {out}");
    let (code, out, _) = run(&["run", p, "--", "--json", "boom", "{}"]);
    assert_eq!(code, 13, "boom exit: {out}");
    assert!(out.contains("\"ok\":false") && out.contains("\"error\"") && out.contains("E_ARGS"), "boom envelope: {out}");
    let (code, out, _) = run(&["run", p, "--", "--json", "add", "{bad"]);
    assert_eq!(code, 13, "bad payload exit: {out}");
    assert!(out.contains("\"ok\":false") && out.contains("E_ARGS"), "bad payload envelope: {out}");

    let (bc, aot_bin, be) = build_aot(&dir, src, &[]);
    assert_eq!(bc, 0, "std/app AOT build failed: {be}");
    let d = Command::new(&aot_bin).arg("--describe").output().unwrap();
    assert!(d.status.success() && String::from_utf8_lossy(&d.stdout).contains("\"name\":\"counter\""), "aot describe");
    let j = Command::new(&aot_bin).args(["--json", "add", "{\"n\":41}"]).output().unwrap();
    assert_eq!(j.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&j.stdout).trim(), "{\"ok\":true,\"result\":42}");
    // AOT binary itself is a stdio MCP server via --mcp
    use std::io::Write;
    let mut mcp = Command::new(&aot_bin).arg("--mcp")
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
        .spawn().unwrap();
    {
        let sin = mcp.stdin.as_mut().unwrap();
        writeln!(sin, "{}", r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#).unwrap();
        writeln!(sin, "{}", r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"add","arguments":{"n":41}}}"#).unwrap();
    }
    let mo = mcp.wait_with_output().unwrap();
    assert!(mo.status.success(), "aot mcp stderr: {}", String::from_utf8_lossy(&mo.stderr));
    let ms = String::from_utf8_lossy(&mo.stdout);
    assert!(ms.contains("\"text\":\"42\"") && ms.contains("\"isError\":false"), "aot mcp stdout: {ms}");
}

#[test]
fn mcp_stdio_server_lists_and_calls_actions() {
    use std::io::Write;
    let dir = tmp_dir("mcp");
    let plan = write_plan(&dir, r#"add: fn(record{n: number}) => number = r => r["n"] + 1
ping: fn() => string = fn() => "pong"
boom: fn() => string = fn() => fail("bad", "user")
hidden = x => x * 2
"#);
    let mut child = Command::new(bin())
        .args(["mcp", plan.to_str().unwrap()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#).unwrap();
        writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).unwrap();
        writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).unwrap();
        writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"add","arguments":{"n":41}}}"#).unwrap();
        writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"ping","arguments":{}}}"#).unwrap();
        writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"boom","arguments":{}}}"#).unwrap();
        writeln!(stdin, "{}", r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "mcp stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 6, "expected 6 responses (notification silent): {stdout}");
    assert!(lines[0].contains("\"protocolVersion\":\"2024-11-05\"") && lines[0].contains("\"tools\""), "init: {}", lines[0]);
    assert!(lines[1].contains("\"add\"") && lines[1].contains("\"ping\"") && !lines[1].contains("hidden"), "tools/list: {}", lines[1]);
    assert!(lines[2].contains("\"text\":\"42\"") && lines[2].contains("\"isError\":false"), "add call: {}", lines[2]);
    assert!(lines[3].contains("\"text\":\"pong\"") && lines[3].contains("\"isError\":false"), "ping call: {}", lines[3]);
    assert!(lines[4].contains("\"isError\":true") && lines[4].contains("E_USER"), "boom call: {}", lines[4]);
    assert!(lines[5].contains("\"isError\":true") && lines[5].contains("unknown tool"), "unknown tool: {}", lines[5]);
}

#[test]
fn gui_manifest_state_endpoints_and_native_bridge() {
    let dir = tmp_dir("guibridge");
    let headless = write_plan(&dir, r##"use "std/gui" as gui
view = st => gui::gui_window("Counter", [gui::gui_label("N=" + str(st["n"]), {}), gui::gui_button("+", "inc", {}), gui::gui_select("mode", "a", ["a", "b"], "set_mode", {})], {})
update = (st, ev) => when ev["action"] { "inc" => merge(st, {n: st["n"] + 1}), "set_mode" => merge(st, {mode: ev["payload"]}), _ => st }
app = gui::gui_app("Counter", {n: 0, mode: "a"}, view, update)
m = gui::gui_manifest(app)
ok = verify(m["format"] == "ail.gui.manifest.v1" and len(m["actions"]) == 2 and m["stateSchema"]["properties"]["n"]["type"] == "number" and any(m["actions"], a => a["name"] == "set_mode" and a["payloadSchema"]["enum"] == ["a", "b"]), "manifest shape")
print("MANIFEST", json(m))
"##);
    let (code, out, err) = run(&["run", headless.to_str().unwrap()]);
    assert_eq!(code, 0, "gui manifest stderr: {err}");
    assert!(out.contains("\"format\":\"ail.gui.manifest.v1\"") && out.contains("\"payloadSchema\"") && out.contains("\"stateSchema\""), "manifest: {out}");

    // Server bridge: manifest + state.json + event dispatch + structured errors
    let port = alloc_ports(1)[0];
    let srv_src = r##"use "std/gui" as gui
view = st => gui::gui_window("Counter", [gui::gui_label("N=" + str(st["n"]), {}), gui::gui_button("+", "inc", {})], {})
update = (st, ev) => when ev["action"] { "inc" => merge(st, {n: st["n"] + 1}), "boom" => fail("kaboom", "user"), _ => st }
app = gui::gui_app("Counter", {n: 0}, view, update)
r = gui::gui_serve(app, {port: __PORT__, max_requests: 6, timeout_ms: 8000})
print("SERVED", json(r))
"##.replace("__PORT__", &port.to_string());
    let srv = write_plan(&dir, &srv_src);
    let child = Command::new(bin()).args(["run", srv.to_str().unwrap()]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let r1 = new_http_req(port, "GET /manifest HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n", true);
    assert!(r1.contains("\"protocol\":\"ail.gui.bridge.v1\"") && r1.contains("\"inc\"") && r1.contains("\"state\":\"/state.json\""), "manifest resp: {r1}");
    let r2 = new_http_req(port, "GET /state.json HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n", false);
    assert!(r2.contains("\"ok\":true") && r2.contains("\"state\":{\"n\":0}") && r2.contains("\"accessibility\""), "state resp: {r2}");
    let body = "{\"action\":\"inc\",\"payload\":null}";
    let req = format!("POST /event HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
    let r3 = new_http_req(port, &req, false);
    assert!(r3.contains("\"ok\":true") && r3.contains("N=1"), "event resp: {r3}");
    let r4 = new_http_req(port, "GET /state.json HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n", false);
    assert!(r4.contains("\"state\":{\"n\":1}"), "state after event: {r4}");
    let b2 = "{\"action\":\"boom\",\"payload\":null}";
    let req2 = format!("POST /event HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", b2.len(), b2);
    let r5 = new_http_req(port, &req2, false);
    assert!(r5.contains("\"ok\":false") && r5.contains("\"code\":\"E_USER\"") && r5.contains("\"error\":\"kaboom\""), "boom resp: {r5}");
    let b3 = "not-json";
    let req3 = format!("POST /event HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", b3.len(), b3);
    let r6 = new_http_req(port, &req3, false);
    assert!(r6.contains("\"ok\":false") && r6.contains("\"code\":"), "bad json resp: {r6}");
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "gui server failed: {}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"served\":6"), "served: {}", String::from_utf8_lossy(&out.stdout));

    // Native window bridge under Xvfb (same state cell for window + HTTP)
    let have = Command::new("sh").arg("-c").arg("command -v xvfb-run >/dev/null 2>&1 && command -v timeout >/dev/null 2>&1").status().map(|s| s.success()).unwrap_or(false);
    if have {
        let nport = alloc_ports(1)[0];
        let nout = dir.join("native_state.json");
        let nsrc = r##"use "std/gui" as gui
view = st => gui::gui_window("Bridge", [gui::gui_label("N=" + str(st["n"]), {}), gui::gui_button("+", "inc", {})], {})
update = (st, ev) => when ev["action"] { "inc" => merge(st, {n: st["n"] + 1}), _ => st }
app = gui::gui_app("Bridge", {n: 0}, view, update)
final = gui::gui_native_run(app, {backend: "x11", timeout_ms: 2200, bridge_port: __PORT__})
write_json("__OUT__", gui::gui_state(final))
"##.replace("__PORT__", &nport.to_string()).replace("__OUT__", nout.to_str().unwrap());
        let nplan = dir.join("native_bridge.ail");
        fs::write(&nplan, nsrc).unwrap();
        let child = Command::new("xvfb-run").arg("-a").arg(bin()).args(["run", nplan.to_str().unwrap()])
            .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        let m = new_http_req(nport, "GET /manifest HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n", true);
        assert!(m.contains("\"inc\""), "native manifest: {m}");
        let body = "{\"action\":\"inc\",\"payload\":null}";
        let req = format!("POST /event HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
        let ev = new_http_req(nport, &req, false);
        assert!(ev.contains("\"ok\":true") && ev.contains("N=1"), "native event: {ev}");
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "native bridge failed: {}", String::from_utf8_lossy(&out.stderr));
        let st = fs::read_to_string(&nout).unwrap();
        assert!(st.contains("\"n\":1"), "native final state: {st}");
    }
}

#[test]
fn check_accepts_several_files_and_directories_and_reports_lint_warnings() {
    let dir = tmp_dir("checkmulti");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("good.ail"), "a = 1\nb = a + 1\n").unwrap();
    fs::write(dir.join("sub/bad.ail"), "c = unknown_thing + 1\n").unwrap();
    // single file: old shape plus a warnings array; unused binding is a warning, not an error
    let warn = dir.join("warn.ail");
    fs::write(&warn, "f = (x, y) => x + 1\ng = (let a = 1 in let b = 2 in a)\nh = when [1] { [p] => 5, _ => 0 }\n").unwrap();
    let (code, out, err) = run(&["check", warn.to_str().unwrap()]);
    assert_eq!(code, 0, "lint warnings must not fail check: {out} {err}");
    assert!(out.contains("\"ok\":true") && out.contains("\"warnings\":["), "check warnings json: {out}");
    assert!(out.contains("unused lambda parameter `y`") && out.contains("unused let binding `b`") && out.contains("unused `when` binding `p`"), "lint msgs: {out}");
    assert!(!out.contains("unused lambda parameter `x`") && !out.contains("unused let binding `a`"), "used names must not warn: {out}");
    // directory: every file reported, bad file makes ok false and exit 15
    let (code, out, _) = run(&["check", dir.to_str().unwrap()]);
    assert_eq!(code, 15, "dir check exit: {out}");
    assert!(out.contains("\"ok\":false") && out.contains("\"files\":[") && out.contains("sub/bad.ail") && out.contains("good.ail") && out.contains("unknown_thing"), "dir check json: {out}");
    // several explicit files
    let (code, out, _) = run(&["check", dir.join("good.ail").to_str().unwrap(), warn.to_str().unwrap()]);
    assert_eq!(code, 0, "multi check exit: {out}");
    assert!(out.contains("\"ok\":true") && out.contains("\"files\":["), "multi check json: {out}");
    // directory with no .ail files is an error, not a usage dump
    let empty = dir.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let (code, _out, err) = run(&["check", empty.to_str().unwrap()]);
    assert_eq!(code, 13, "empty dir exit: {err}");
    assert!(err.contains("no .ail files found"), "empty dir msg: {err}");
}

#[test]
fn build_reports_missing_rustc_with_actionable_error() {
    let dir = tmp_dir("norustc");
    let plan = dir.join("p.ail");
    fs::write(&plan, "a = 1 + 2\n").unwrap();
    let out_path = dir.join("p_bin");
    let out = Command::new(bin())
        .args(["build", plan.to_str().unwrap(), "-o", out_path.to_str().unwrap()])
        .env("AIL_RUSTC", "/nonexistent/definitely-not-rustc")
        .output()
        .expect("spawn ail");
    let code = out.status.code().unwrap_or(-1);
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert_ne!(code, 0, "missing rustc must fail the build");
    assert!(err.contains("E_AOT") && err.contains("rustup.rs") && err.contains("AIL_RUSTC") && err.contains("--emit-rs"), "missing rustc stderr: {err}");
}

#[test]
fn map_record_literal_builds_flat_table_matching_boxed_semantics() {
    let dir = tmp_dir("maprecs");
    // fast path: map over a string list producing records, consumed via len/get/fold/json
    let plan = dir.join("rows.ail");
    fs::write(&plan, r#"xs = map(range(0, 2000), i => "item-" + str(i))
rows = map(xs, s => {n: len(s), v: s})
a = len(rows)
b = get(rows, 5)["v"]
c = rows[7]["n"]
d = fold(rows, 0, (acc, r) => acc + r["n"])
e = type(rows)
j = json(get(rows, 0))
verify(a == 2000 && b == "item-5" && c == 6 && e == "list" && j == "{\"n\":6,\"v\":\"item-0\"}", "recs table")
verify(d == fold(map(xs, s => len(s)), 0, (acc, n) => acc + n), "fold column equals fold of lengths")
"#).unwrap();
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "interp: {out} {err}");
    let (code, _, err) = run(&["check", plan.to_str().unwrap()]);
    assert_eq!(code, 0, "check: {err}");
    // fallback: non-int column values still behave like boxed rows (float fold)
    let fl = dir.join("floatrows.ail");
    fs::write(&fl, "xs = [\"a\", \"bb\", \"ccc\"]\nrows = map(xs, s => {n: len(s), v: s})\nt = fold(rows, 0.5, (acc, r) => acc + r[\"n\"])\nverify(t == 6.5, \"float fold\")\n").unwrap();
    let (code, out, err) = run(&["run", fl.to_str().unwrap()]);
    assert_eq!(code, 0, "float fallback: {out} {err}");
    // fallback: key present but value non-int → same as boxed (error or arithmetic)
    let bad = dir.join("badrows.ail");
    fs::write(&bad, "xs = [1, 2]\nrows = map(xs, s => {v: s})\nt = fold(rows, 0, (acc, r) => acc + r[\"v\"])\nverify(t == 3, \"int values\")\n").unwrap();
    let (code, out, err) = run(&["run", bad.to_str().unwrap()]);
    assert_eq!(code, 0, "int column fallback: {out} {err}");
    // AOT binary agrees
    let binp = dir.join("rows_bin");
    let (code, _, err) = run(&["build", plan.to_str().unwrap(), "-o", binp.to_str().unwrap()]);
    assert_eq!(code, 0, "build: {err}");
    let o = Command::new(&binp).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "aot stderr: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn wide_parallel_layer_is_not_capped_by_cpu_count() {
    // A layer's independent nodes run concurrently even when there are more nodes than cores
    // (e.g. server + client pairs, or wide sleep layers). The shared worker pool must grow to
    // the batch size instead of parking jobs behind a core-sized worker count.
    let dir = tmp_dir("widepar");
    let n = 16usize;
    let mut src = String::new();
    for i in 0..n { src.push_str(&format!("s{i} = sleep_ms(200)\n")); }
    let sum: Vec<String> = (0..n).map(|i| format!("s{i}")).collect();
    src.push_str(&format!("done = gather([{}])\nverify(len(done) == {}, \"wide\")\n",
        sum.iter().map(|s| format!("fn() => {s}")).collect::<Vec<_>>().join(", "), n));
    let plan = dir.join("wide.ail");
    fs::write(&plan, src).unwrap();
    let t0 = Instant::now();
    let (code, out, err) = run(&["run", plan.to_str().unwrap()]);
    let ms = t0.elapsed().as_millis();
    assert_eq!(code, 0, "wide layer failed: {out} {err}");
    assert!(ms < 2000, "16 independent sleep_ms(200) nodes must run together, took {ms}ms");
}
