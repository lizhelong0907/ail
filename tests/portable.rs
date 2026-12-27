use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn ail2() -> String {
    std::env::var("AIL2_TEST_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_ail2").to_string())
}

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
hits = dict_new()
t = when wh {{ _ => task(fn() => seq([
  fn() => sleep_ms(150),
  fn() => write_file("{d}/watched.txt", "hi"),
  fn() => sleep_ms(300),
  fn() => rename("{d}/watched.txt", "{d}/moved.txt"),
  fn() => sleep_ms(300),
  fn() => remove_file("{d}/moved.txt"),
  fn() => sleep_ms(200)
])) }}
loopv = when t {{ _ => loop_while(0, fn(n) => n < 40, fn(n) => when watch_next(wh, 1500) {{
  nil => stop(n),
  ev => fold_while(ev["events"], n, fn(acc, e) => (let _ = dict_set(hits, ev["path"] + ":" + e, true) in acc + 1))
}}) }}
closed = when loopv {{ _ => watch_close(wh) }}
mkeys = when closed {{ _ => keys(dict_to_map(hits)) }}
has = suffix => any(mkeys, fn(k) => endswith(k, suffix))
ok = verify(
  closed == true and has("watched.txt:create") and has("watched.txt:close_write")
  and has("watched.txt:moved_from") and has("moved.txt:moved_to") and has("moved.txt:delete"),
  "portable polling watch close_write + rename events"
)
print("WATCH_OK", ok)
"##, d = slash(&dir));
    let plan = dir.join("watch.ail2");
    fs::write(&plan, &src).unwrap();
    let out = Command::new(ail2()).env("AIL2_WATCH_POLL", "1").args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "watch stderr: {}", String::from_utf8_lossy(&out.stderr));
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(so.contains("WATCH_OKtrue"), "watch stdout: {so}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn portable_poller_tcp_ready_works_on_this_os() {
    let dir = tmp_dir("poll");
    let src = r##"l = net_tcp_listen("127.0.0.1", 0)
lp = net_local(l)
p = poll_new()
reg = poll_add(p, l, ["in"])
empty = when reg { _ => poll_wait(p, 0) }
cli = when empty { _ => net_tcp_connect("127.0.0.1", lp["port"], {timeout_ms: 2000}) }
ev = when cli { _ => poll_wait(p, 2000) }
c = when ev { _ => net_accept(l, {timeout_ms: 2000}) }
w = when c { _ => net_write(cli, "hi", {timeout_ms: 2000}) }
reg2 = when w { _ => poll_add(p, c, ["in"]) }
ev2 = when reg2 { _ => poll_wait(p, 2000) }
rd = when ev2 { _ => net_read(c, 10, {timeout_ms: 2000}) }
mod = when rd { _ => poll_mod(p, c, ["out"]) }
ev3 = when mod { _ => poll_wait(p, 2000) }
dl = when ev3 { _ => poll_del(p, c) }
cl = when dl { _ => net_close(c) }
cl2 = when cl { _ => net_close(cli) }
cl3 = when cl2 { _ => net_close(l) }
pc = when cl3 { _ => poll_close(p) }
has_ev = (evs, h, name) => len(evs) == 1 and evs[0]["handle"] == h and any(evs[0]["events"], fn(x) => x == name)
ok = verify(empty == [] and has_ev(ev, l, "in") and has_ev(ev2, c, "in") and has_ev(ev3, c, "out") and bytes_to_text(rd) == "hi" and dl == p and cl and cl2 and cl3 and pc, "poller ready in/out")
print("POLL_OK", ok)
"##;
    let plan = dir.join("poll.ail2");
    fs::write(&plan, &src).unwrap();
    let out = Command::new(ail2()).args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "poll stderr: {}", String::from_utf8_lossy(&out.stderr));
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(so.contains("POLL_OKtrue"), "poll stdout: {so}");
    let _ = fs::remove_dir_all(&dir);
}


#[cfg(windows)]
#[test]
fn portable_windows_signals_and_notimpl_paths() {
    let dir = tmp_dir("winsig");
    let src = r##"h = signal_subscribe(["int", "break"])
s1 = signal_send("int")
n1 = when s1 { _ => signal_next(h, 1000) }
s2 = when n1 { _ => signal_send("break") }
n2 = when s2 { _ => signal_next(h, 1000) }
bad = attempt(fn() => signal_subscribe("term"), e => e["code"])
bad2 = attempt(fn() => signal_send("term"), e => e["code"])
u1 = attempt(fn() => net_unix_listen("x.sock"), e => e["code"])
u2 = attempt(fn() => net_unix_connect("x.sock"), e => e["code"])
r1 = attempt(fn() => raw_socket_open("icmp"), e => e["code"])
ok = verify(s1 == true and n1 == "SIGINT" and s2 == true and n2 == "SIGBREAK" and bad == "E_NOTIMPL" and bad2 == "E_NOTIMPL" and u1 == "E_NOTIMPL" and u2 == "E_NOTIMPL" and r1 == "E_NOTIMPL", "windows signal + E_NOTIMPL paths")
print("WINSIG_OK", ok)
"##;
    let plan = dir.join("winsig.ail2");
    fs::write(&plan, &src).unwrap();
    let out = Command::new(ail2()).args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "winsig stderr: {}", String::from_utf8_lossy(&out.stderr));
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(so.contains("WINSIG_OKtrue"), "winsig stdout: {so}");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn portable_windows_daemonize_respawn_and_fork_false() {
    use std::time::{Duration, Instant};
    let dir = tmp_dir("windmn");
    let marker = dir.join("marker.txt");
    let pidf = dir.join("child.pid");
    let outp = dir.join("child.out");
    let errp = dir.join("child.err");
    let src = format!(r##"d = daemonize({{pid_file: "{pidf}", stdout: "{outp}", stderr: "{errp}", fork: true}})
w = when d {{ _ => write_file("{marker}", json(d) + "|" + str(pid())) }}
print("DAEMON_CHILD", json(d))
"##, pidf = slash(&pidf), outp = slash(&outp), errp = slash(&errp), marker = slash(&marker));
    let plan = dir.join("daemon.ail2");
    fs::write(&plan, &src).unwrap();
    let out = Command::new(ail2()).args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "daemonize parent stderr: {}", String::from_utf8_lossy(&out.stderr));
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(10) && !marker.exists() {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(marker.exists(), "daemon child did not write marker (stderr: {})", fs::read_to_string(&errp).unwrap_or_default());
    let m = fs::read_to_string(&marker).unwrap();
    assert!(m.contains("\"forked\":true") && m.contains("\"respawned\":true") && m.contains("\"setsid\":false"), "marker: {m}");
    let pid = fs::read_to_string(&pidf).unwrap().trim().to_string();
    assert!(pid.parse::<u32>().is_ok(), "pid file: {pid}");
    assert!(m.ends_with(&format!("|{pid}")), "marker pid vs pid_file: marker={m} pid={pid}");
    let t1 = Instant::now();
    while t1.elapsed() < Duration::from_secs(3) {
        if fs::read_to_string(&outp).map(|x| x.contains("DAEMON_CHILD")).unwrap_or(false) { break; }
        std::thread::sleep(Duration::from_millis(50));
    }
    let child_out = fs::read_to_string(&outp).unwrap_or_default();
    assert!(child_out.contains("DAEMON_CHILD"), "child stdout: {child_out}");

    let sub = dir.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let pidf2 = dir.join("nf.pid");
    let src2 = format!(r##"d = daemonize({{fork: false, chdir: "{sub}", pid_file: "{pidf2}"}})
w = when d {{ _ => write_file("rel.txt", "ok") }}
v = when w {{ _ => verify(d["forked"] == false and d["respawned"] == false and d["setsid"] == false and d["pid"] == pid(), "fork:false semantics") }}
print("NOFORK", v)
"##, sub = slash(&sub), pidf2 = slash(&pidf2));
    let plan2 = dir.join("nofork.ail2");
    fs::write(&plan2, &src2).unwrap();
    let out2 = Command::new(ail2()).args(["run", plan2.to_str().unwrap()]).output().unwrap();
    assert!(out2.status.success(), "nofork stderr: {}", String::from_utf8_lossy(&out2.stderr));
    assert!(String::from_utf8_lossy(&out2.stdout).contains("NOFORKtrue"), "nofork stdout: {}", String::from_utf8_lossy(&out2.stdout));
    assert_eq!(fs::read_to_string(sub.join("rel.txt")).unwrap(), "ok");
    assert_eq!(fs::read_to_string(&pidf2).unwrap().trim().parse::<u32>().is_ok(), true);
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(windows)]
mod win32_gui_test {
    use super::*;
    use std::ffi::c_void;
    use std::time::{Duration, Instant};

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowA(class: *const i8, title: *const i8) -> *mut c_void;
        fn PostMessageA(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[test]
    fn portable_gui_win32_native_window_handles_clicks() {
        let dir = tmp_dir("win32gui");
        let out = dir.join("state.json");
        let src = format!(r##"use "std/gui" as gui
app = gui::gui_app("AIL Win32 Native Test", {{count: 0, flag: false}}, fn(s) => gui::gui_window("AIL Win32 Native Test", [
  gui::gui_heading("Counter", {{}}),
  gui::gui_label("count = " + str(s["count"]), {{}}),
  gui::gui_button("Increment", "inc", {{}}),
  gui::gui_checkbox("flag", s["flag"], "toggle", {{}})
], {{}}), fn(s, e) => when e["action"] {{
  "inc" => put(s, "count", s["count"] + 1),
  "toggle" => put(s, "flag", true),
  _ => s
}})
final = gui::gui_native_run(app, {{timeout_ms: 8000}})
st = gui::gui_state(final)
wr = write_json("{out}", st)
print("WIN32_GUI_OK", json(st))
"##, out = slash(&out));
        let plan = dir.join("win32gui.ail2");
        fs::write(&plan, &src).unwrap();
        let mut child = Command::new(ail2()).args(["run", plan.to_str().unwrap()])
            .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
            .spawn().unwrap();
        let class = b"Ail2Native\0";
        let title = b"AIL Win32 Native Test\0";
        let t0 = Instant::now();
        let mut hwnd: *mut c_void = std::ptr::null_mut();
        while t0.elapsed() < Duration::from_secs(5) {
            hwnd = unsafe { FindWindowA(class.as_ptr() as *const i8, title.as_ptr() as *const i8) };
            if !hwnd.is_null() { break; }
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(!hwnd.is_null(), "Win32 window not found");
        std::thread::sleep(Duration::from_millis(200));
        let lp1 = ((110isize) << 16) | 50isize;
        unsafe {
            PostMessageA(hwnd, 0x0201, 1, lp1);
            PostMessageA(hwnd, 0x0202, 0, lp1);
        }
        std::thread::sleep(Duration::from_millis(150));
        let lp2 = ((140isize) << 16) | 30isize;
        unsafe {
            PostMessageA(hwnd, 0x0201, 1, lp2);
            PostMessageA(hwnd, 0x0202, 0, lp2);
        }
        std::thread::sleep(Duration::from_millis(150));
        unsafe { PostMessageA(hwnd, 0x0100, 0x1B, 0); }
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success(), "win32 gui stderr: {}", String::from_utf8_lossy(&o.stderr));
        let so = String::from_utf8_lossy(&o.stdout);
        assert!(so.contains("WIN32_GUI_OK"), "win32 gui stdout: {so}");
        let st = fs::read_to_string(&out).unwrap();
        assert!(st.contains("\"count\":1") && st.contains("\"flag\":true"), "win32 gui state: {st}");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(windows)]
#[test]
fn portable_browser_html_and_webgl_work() {
    let dir = tmp_dir("browser");
    let src = r##"use "std/browser" as br
use "std/image" as img
html = "<!doctype html><html><head><title>Browser Test</title><style>#box{width:120px;height:60px;background:#ff0000}</style></head><body style='margin:0;background:#00ff00'><div id='box'></div><h1 id='t'>hi</h1><script>document.getElementById('t').textContent='JS ' + document.getElementById('box').clientWidth + 'x' + document.getElementById('box').clientHeight; window.__ail_result = {w: document.getElementById('box').clientWidth, h: document.getElementById('box').clientHeight};</script></body></html>"
d = br::browser_dom(html, {width: 240, height: 160})
shot = br::browser_screenshot(html, {width: 240, height: 160})
im = img::png_decode(shot)
pix = im["pix"]
defb = im["w"]
had = im["h"]
red_i = (10 * defb + 10) * 4
grn_i = (150 * defb + 200) * 4
gl = br::browser_webgl_info({})
bad = attempt(fn() => br::browser_path({browser: "Z:\\no_such_browser.exe"}), e => e["code"])
ok = verify(
  d["title"] == "Browser Test" and d["result"]["w"] == 120 and d["result"]["h"] == 60 and contains(d["text"], "JS 120x60")
  and had == 160 and defb == 240
  and [pix[red_i], pix[red_i + 1], pix[red_i + 2], pix[red_i + 3]] == [255, 0, 0, 255]
  and [pix[grn_i], pix[grn_i + 1], pix[grn_i + 2], pix[grn_i + 3]] == [0, 255, 0, 255]
  and gl["ok"] == true and gl["pixel"] == [0, 128, 255, 255] and contains(str(gl["version"]), "WebGL")
  and bad == "E_BROWSER",
  "browser html + screenshot + webgl"
)
print("BROWSER_OK", ok)
"##;
    let plan = dir.join("browser.ail2");
    fs::write(&plan, src).unwrap();
    let o = Command::new(ail2()).args(["run", plan.to_str().unwrap()]).output().unwrap();
    assert!(o.status.success(), "browser stderr: {}", String::from_utf8_lossy(&o.stderr));
    let so = String::from_utf8_lossy(&o.stdout);
    assert!(so.contains("BROWSER_OK") && so.contains("true"), "browser stdout: {so}");
    let _ = fs::remove_dir_all(&dir);
}
