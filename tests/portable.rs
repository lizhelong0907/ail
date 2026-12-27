use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn ail2() -> &'static str { env!("CARGO_BIN_EXE_ail2") }

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ail2-portable-{}-{}", std::process::id(), tag));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn slash(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[test]
fn portable_cli_core_features_work_on_this_os() {
    let dir = tmp_dir("core");
    let inp = dir.join("in.json");
    let out = dir.join("out.json");
    fs::write(&inp, "{\"a\": 19, \"b\": 23}").unwrap();
    let src = format!(r##"raw = parse_json(read_file("{in}"))
res = {{sum: raw["a"] + raw["b"], text: upper(trim("  ail  ")), hash: sha256("portable"), b64: b64_encode(bytes_from_text("ok"))}}
wr = write_file("{out}", json(res))
tbl = sqlite_query("{db}", "SELECT 6 * 7 AS answer")
print("PORTABLE_OK", res["sum"], tbl[0]["answer"], res["hash"] == "01e782826ae5182220bd6158f883d01ceb1bce659dc020e7c511f802a9aa7737", res["b64"])
"##,
        in = slash(&inp), out = slash(&out), db = slash(&dir.join("p.db")));
    let plan = dir.join("portable.ail2");
    fs::write(&plan, &src).unwrap();
    let chk = Command::new(ail2()).args(["check", plan.to_str().unwrap()]).output().unwrap();
    assert!(chk.status.success(), "check stderr: {}", String::from_utf8_lossy(&chk.stderr));
    let run = Command::new(ail2()).args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert!(run.status.success(), "run stderr: {}", String::from_utf8_lossy(&run.stderr));
    let so = String::from_utf8_lossy(&run.stdout);
    assert!(so.contains("PORTABLE_OK") && so.contains("42") && so.contains("true"), "stdout: {so}");
    let got = fs::read_to_string(&out).unwrap();
    assert!(got.contains("\"sum\":42") && got.contains("\"text\":\"AIL\""), "out: {got}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn portable_polling_watch_fallback_works_on_this_os() {
    let dir = tmp_dir("watch");
    let src = format!(r##"wh = watch_dir("{d}", {{}})
t = task(fn() => (
  let _ = sleep_ms(60) in
  write_file("{d}/watched.txt", "hi")
))
ev = watch_next(wh, 1500)
done = await(t)
w = when ev {{ _ => watch_close(wh) }}
print("WATCH_OK", json(ev), done, w)
"##, d = slash(&dir));
    let plan = dir.join("watch.ail2");
    fs::write(&plan, &src).unwrap();
    let out = Command::new(ail2()).env("AIL2_WATCH_POLL", "1").args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "watch stderr: {}", String::from_utf8_lossy(&out.stderr));
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(so.contains("WATCH_OK") && so.contains("watched.txt"), "watch stdout: {so}");
    let _ = fs::remove_dir_all(&dir);
}
