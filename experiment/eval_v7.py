#!/usr/bin/env python3
"""AI availability evaluation v7: 8 tasks covering recent AIL-2 capabilities —
FFI, media (AAC + video), system (signals + watcher), GUI widgets/local state,
CPU tensor graph autograd, TLS/network, algorithm, and multi-file projects.

Local deterministic verifier runs the real release binary and checks outputs/files.
Provider/key handling reuses eval_v4.py (keys in ~/.config/ail2/keys.json, never printed).
Use `--selftest` to verify all reference solutions and validators without API calls.
"""
import json, os, pathlib, re, shutil, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import eval_v4 as v4

ROOT = pathlib.Path(__file__).resolve().parent.parent
AIL2 = ROOT / "target" / "release" / "ail2"
OUT = ROOT / "experiment" / "eval_v7_results.json"
LOG = ROOT / "experiment" / "eval_v7.log"
BASE = pathlib.Path("/tmp/ail-eval7")
FIX = ROOT / "tests" / "fixtures"

SYSTEM = v4.SYSTEM + """

Additional AIL-2 APIs (all real, available in the release binary):
- FFI: `h = ffi_open("")` opens the current process (libc); `ffi_call(h, "strlen", "ulong(char*)", ["abc"])`, `ffi_call(h, "strcmp", "int(char*, char*)", ["a", "b"])`; result signature `ret(argtypes...)`; FFI errors are E_FFI. `ffi_alloc(n)`, `ffi_set(ptr, "int"|"long"|"ptr"|"string", v)`, `ffi_get(ptr, "int")`, `ffi_struct(name, fields)`, `ffi_callback(sig, fn)`.
- Media: `use "std/audio" as au`: `au::audio_tone(rate, freq, seconds, amp)`, `au::wav_encode16(a)`, `au::wav_decode(bytes)`, `au::audio_frames(a)`, `au::audio_duration(a)`, `au::audio_rms(a)`, `au::audio_peak(a)`, `au::audio_reverse(a)`, `au::audio_trim(a, start_s, end_s)`, `au::aac_encode(audio, {mux: "adts"|"m4a", bitrate?: int})` -> bytes, `au::aac_decode(bytes)` -> audio. `use "std/video" as vid`: `vid::video_probe(bytes)` -> {format,duration_ms,width,height,fps,codec,streams}, `vid::video_decode(bytes, {max_frames?: int})` -> {width,height,fps,duration_ms,frames:[bytes RGBA]}, `vid::video_encode({width,height,fps,frames}, opts?)` -> bytes, `vid::video_extract_audio(bytes)` -> audio. Media failures are E_AUDIO/E_VIDEO.
- System: `pid()` -> number; `pid_alive(p)` -> bool; `signal_subscribe(["usr1"])` -> handle; `signal_send("usr1", pid())` -> bool; `signal_next(handle, timeout_ms)` -> signal name like "SIGUSR1" or nil. `watch_dir(path, {recursive?: bool})` -> handle; `watch_next(handle, timeout_ms)` -> {path, events: ["create"|"modify"|"close_write"|...]} or nil; `watch_close(handle)` -> bool. `mkdir(path)`, `write_file(path, text)`, `join_path(a,b)`, `file_exists(path)`.
- GUI extended widgets: `use "std/gui" as gui`; `gui_textarea(name, value, action, opts)`, `gui_select(name, value, options, action, opts)` (options = list of strings or {value,label}), `gui_radio(name, value, checked, action, opts)`, `gui_tabs(tabs, active, action, opts)` (tabs = [{id,label,children}]), `gui_modal(title, open, children, close_action, opts)`, `gui_tooltip(text, opts)`; HTML includes JS local-state helpers `guiSnap`/`guiRestore` and `data-gui-key`. `gui_accessibility(app)` returns nodes with roles window/button/textbox/checkbox/slider/combobox/radio/tablist/dialog/tooltip/...; `gui_render_text(app)` gives a text snapshot.
- Tensor graph: `use "std/tensor" as t`; `t::tensor_var(name, shape, data)`, `t::tensor(shape, data)` (leaf, flat row-major data), `t::tensor_zeros/ones/full/arange/rand`, `t::tensor_add/sub/mul/div` (supports last-dim/scalar broadcast), `t::tensor_matmul(a,b)`, `t::tensor_transpose(a)`, `t::tensor_reshape(a, shape)`, `t::tensor_relu/sigmoid/tanh/softmax/layernorm`, `t::tensor_sum/mean`, `t::tensor_mse(pred,target)`, `t::tensor_cross_entropy(logits, labels)`, `t::tensor_backward(loss)` -> {loss, grads: {name: {shape,data}}}, `t::tensor_sgd(params, grads, {lr})` -> new params map, `t::tensor_adam_init(params)`, `t::tensor_adam_step(params, grads, state, {lr,beta1?,beta2?,eps?})` -> {params, state}, `t::tensor_opencl_probe()`.
- TLS/network: `http_serve(port, req => {status, headers, body}, {host?, max_requests?, timeout_ms?, tls_cert?, tls_key?})` blocks (wrap in `task(fn() => ...)`), `http_get(url, {ca_file?, verify_tls?, timeout_ms?})` -> {status, body, body_bytes, headers, url}. Local HTTPS uses `tls_cert: "tls_cert.pem", tls_key: "tls_key.pem"` (files are in the working directory); client verifies with `{ca_file: "tls_cert.pem"}` or `{verify_tls: false}`. Retry client connections with `loop_while(0, fn(r) => r == 0, fn(r) => when attempt(fn() => http_get(url), e => nil) { nil => when sleep_ms(50) { _ => 0 }, v => stop(v) })` (a loop_while body returning nil STOPS the loop).
- Multi-file projects: reply with ONE fenced ```json code block mapping each relative filename to its complete AIL-2 source string, e.g. {"main.ail2": "use \\"util.ail2\\"\\n...", "util.ail2": "..."}. AIL local imports: `use "util.ail2"` or `use "util.ail2" as u`.
Remember: `verify(cond, msg)` fails on false; write JSON with `write_json(path, value)`; write bytes with `write_bytes(path, bytes)`. Return ONLY the requested fenced block, no extra text."""

TASKS = [
    {
        "id": "f1_ffi",
        "kind": "single",
        "prompt": """Write a single AIL-2 program main.ail2. Use FFI against the current process: `h = ffi_open("")`. Call `ffi_call(h, "strlen", "ulong(char*)", ["ail2-tensor"])` and store its integer value as n. Call `ffi_call(h, "strcmp", "int(char*, char*)", ["abc", "abc"])` -> cmp_eq, and `ffi_call(h, "strcmp", "int(char*, char*)", ["abc", "abd"])` -> cmp_ne. Verify n == 11 and cmp_eq == 0 and cmp_ne != 0. Write report.json with {"len": 11, "cmp": 0, "ne_nonzero": true} and print "DONE" followed by json(report). Reply with ONE fenced ```ail2 block containing the complete main.ail2 source and no other text.""",
    },
    {
        "id": "m1_media",
        "kind": "single",
        "prompt": """Write a single AIL-2 program main.ail2. The working directory contains sample.mp4 (a tiny 8x8 video with audio). Use `use "std/audio" as au` and `use "std/video" as vid`. Generate a 440 Hz mono 0.1s tone at 8000 Hz with au::audio_tone(8000, 440, 0.1, 0.5). Encode it as ADTS AAC bytes with au::aac_encode(tone, {mux: "adts", bitrate: 32000}), write those bytes to tone.aac with write_bytes, decode them back with au::aac_decode(aac_bytes). Probe sample.mp4 bytes with vid::video_probe(read_bytes("sample.mp4")), decode at most 1 frame with vid::video_decode(read_bytes("sample.mp4"), {max_frames: 1}), and extract its audio with vid::video_extract_audio(read_bytes("sample.mp4")). Verify decoded AAC has rate 8000 and channels 1, video width/height are positive, one frame decoded, and extracted audio has sample rate > 0. Write report.json with {"rate": 8000, "channels": 1, "aac_bytes": <len>, "dec_frames": <au::audio_frames(dec)>, "video_w": <width>, "video_h": <height>, "frames": <len(vdec["frames"])>, "audio_rate": <ea["rate"]>} and print "DONE" followed by json(report). Reply with ONE fenced ```ail2 block containing the complete main.ail2 source and no other text.""",
    },
    {
        "id": "s1_system",
        "kind": "single",
        "prompt": """Write a single AIL-2 program main.ail2 testing system facilities. In ONE node (or seq) so side effects are ordered: subscribe to SIGUSR1 with `h = signal_subscribe(["usr1"])`, check `pid_alive(pid())` is true, send it to self with `signal_send("usr1", pid())`, then call `signal_next(h, 1000)` and verify it returns "SIGUSR1". Also create directory "watchdir" with mkdir("watchdir") (ignore if exists), start `wh = watch_dir("watchdir", {recursive: false})`, write "watchdir/a.txt" with write_file(join_path("watchdir", "a.txt"), "hi"), call `ev = watch_next(wh, 2000)`, close with watch_close(wh), and verify ev is a non-nil map with an "events" list containing "create" or "close_write" or "modify". Write report.json with {"alive": true, "sent": true, "sig": "SIGUSR1", "watch": true} and print "DONE" followed by json(report). Reply with ONE fenced ```ail2 block containing the complete main.ail2 source and no other text.""",
    },
    {
        "id": "g1_gui",
        "kind": "single",
        "prompt": """Write a single AIL-2 program main.ail2 using `use "std/gui" as gui`. Define an app with initial state {color: "red", note: "", mode: "fast", tab: "a", modal: true}. Its view must render a gui::gui_window("Ext", [...], {}) containing: gui::gui_select("color", st["color"], ["red", "blue"], "set_color", {}), gui::gui_textarea("note", st["note"], "set_note", {}), gui::gui_radio("mode", "fast", st["mode"] == "fast", "set_mode", {text: "Fast"}), gui::gui_tabs([{id: "a", label: "A", children: [gui::gui_label("A body", {})]}, {id: "b", label: "B", children: [gui::gui_label("B body", {})]}], st["tab"], "set_tab", {}), gui::gui_modal("M", st["modal"], [gui::gui_label("modal body", {})], "close_modal", {}), and gui::gui_tooltip("helpful tip", {}). Update actions: set_color -> put color; set_note -> put note; set_tab -> put tab; close_modal -> put modal false; others unchanged. Apply gui::gui_click(app, "close_modal"), then gui::gui_dispatch(a1, "set_tab", "b"), then gui::gui_dispatch(a2, "set_color", "blue"), then gui::gui_dispatch(a3, "set_note", "hello"). Render html = gui::gui_render_html(a4), text = gui::gui_render_text(a4), ax = gui::gui_accessibility(a4). Verify html contains "guiSnap", "guiRestore" and "data-gui-key", text contains "select color = blue", "textarea note = hello", "tabs[b]" and "[tooltip] helpful tip", html contains "gui-modal-closed" and does NOT contain `<div class="gui-modal-backdrop"` after closing, and ax has roles combobox, radio, tablist, tooltip. Write report.json with {"color": "blue", "tab": "b", "note": "hello", "has_select": true, "has_tabs": true, "modal_closed": true, "has_local": true, "has_tooltip": true, "has_combobox": true} and print "DONE" followed by json(report). Reply with ONE fenced ```ail2 block containing the complete main.ail2 source and no other text.""",
    },
    {
        "id": "t1_tensor",
        "kind": "single",
        "prompt": """Write a single AIL-2 program main.ail2 using `use "std/tensor" as t`. Fit y = w*x + b to x=[0,1,2,3], y=[1,3,5,7] with your own autograd loop: xs = t::tensor([4, 1], [0.0, 1.0, 2.0, 3.0]), ys = t::tensor([4, 1], [1.0, 3.0, 5.0, 7.0]), initial params map {w: t::tensor_var("w", [1, 1], [0.0]), b: t::tensor_var("b", [1], [0.0])}. Run 200 SGD steps (loop_while): pred = t::tensor_add(t::tensor_matmul(xs, params["w"]), params["b"]), loss = t::tensor_mse(pred, ys), bd = t::tensor_backward(loss), params = t::tensor_sgd(params, bd["grads"], {lr: 0.05}), keep the final bd["loss"]. Verify the final w is within 0.02 of 2.0, b within 0.02 of 1.0, and loss < 0.001. Also call t::tensor_opencl_probe() and verify it returns a map with available/backend/reason keys. Write report.json with {"w": ..., "b": ..., "loss": ..., "opencl_ok": true} and print "DONE" followed by json(report). Reply with ONE fenced ```ail2 block containing the complete main.ail2 source and no other text.""",
    },
    {
        "id": "n1_tls",
        "kind": "single",
        "prompt": """Write a single AIL-2 program main.ail2. The working directory contains tls_cert.pem and tls_key.pem (certificate SAN: IP 127.0.0.1 and DNS localhost). Start an HTTPS server on 127.0.0.1 port 18557 with `srv = task(fn() => http_serve(18557, req => {status: 200, headers: {"Content-Type": "text/plain"}, body: "secure ok"}, {host: "127.0.0.1", max_requests: 1, timeout_ms: 8000, tls_cert: "tls_cert.pem", tls_key: "tls_key.pem"}))`. From the same program request `https://127.0.0.1:18557/secure` with `http_get(url, {ca_file: "tls_cert.pem"})`, retrying connect failures with a loop_while retry pattern (remember a loop_while body returning nil STOPS the loop; return 0 while retrying and stop(v) on success). Verify the response status is 200 and body contains "secure ok", await the server task, and print "DONE" followed by json({"status": 200, "secure": true}). Reply with ONE fenced ```ail2 block containing the complete main.ail2 source and no other text.""",
    },
    {
        "id": "a1_algorithm",
        "kind": "single",
        "prompt": """Write a single AIL-2 program main.ail2 (no std modules needed) implementing shortest paths from node 0 on the undirected weighted graph with edges [[0,1,4],[0,2,1],[2,1,2],[1,3,1],[2,3,5],[3,4,3]] (5 nodes 0..4). Use loop_while / fold (no recursion required) to compute shortest distances from 0 to all nodes (Dijkstra or repeated relaxation; the graph has no negative weights). Expected distances: d1=3, d2=1, d3=4, d4=7 (d0=0). Verify d1==3 and d2==1 and d3==4 and d4==7 and their sum is 15. Write report.json with {"d1": 3, "d2": 1, "d3": 4, "d4": 7, "sum": 15} and print "DONE" followed by json(report). Reply with ONE fenced ```ail2 block containing the complete main.ail2 source and no other text.""",
    },
    {
        "id": "p1_multifile",
        "kind": "files",
        "files": ["mathutil.ail2", "stats.ail2", "main.ail2"],
        "prompt": """Create a 3-file AIL-2 project (mathutil.ail2, stats.ail2, main.ail2) in the current directory; the directory contains numbers.txt with one integer per line (6, 9, 12, 15). mathutil.ail2 must define gcd(a, b) (Euclidean algorithm using loop_while) and lcm(a, b). stats.ail2 must define mean(xs) and variance(xs) (population variance, divide by len(xs)). main.ail2 must import both modules with `use "mathutil.ail2" as mu` and `use "stats.ail2" as st`, read numbers.txt as lines, convert to ints, compute g = fold(nums, nums[0], fn(a, x) => mu::gcd(a, x)), m = st::mean(nums), v = st::variance(nums), write report.json with {"gcd": g, "mean": m, "variance": v} and print "DONE" followed by json(report). Expected: gcd 3, mean 10.5, variance 11.25. Return ONLY a fenced ```json object mapping each filename to its complete AIL-2 source string."""
    },
]

SALES_NUMBERS = "6\n9\n12\n15\n"

def setup_workspace(task_id):
    shutil.rmtree(BASE, ignore_errors=True)
    BASE.mkdir(parents=True, exist_ok=True)
    if task_id == "m1_media":
        shutil.copy2(FIX / "sample.mp4", BASE / "sample.mp4")
    elif task_id == "n1_tls":
        shutil.copy2(FIX / "tls_cert.pem", BASE / "tls_cert.pem")
        shutil.copy2(FIX / "tls_key.pem", BASE / "tls_key.pem")
        os.chmod(BASE / "tls_key.pem", 0o600)
    elif task_id == "p1_multifile":
        (BASE / "numbers.txt").write_text(SALES_NUMBERS)

def log(msg):
    line = time.strftime("[%H:%M:%S] ") + msg
    print(line, flush=True)
    try:
        if os.path.abspath(getattr(sys.stdout, "name", "")) != os.path.abspath(LOG):
            with open(LOG, "a") as f: f.write(line + "\n")
    except OSError:
        pass

def extract_code(text):
    blocks = re.findall(r"```[a-zA-Z0-9_-]*\s*\n(.*?)```", text, re.S)
    return blocks[0].strip() if blocks else text.strip()

def extract_files(text):
    blocks = re.findall(r"```[a-zA-Z0-9_-]*\s*\n(.*?)```", text, re.S)
    for c in blocks + [text]:
        try: obj = json.loads(c.strip())
        except Exception: continue
        if isinstance(obj, dict) and obj and all(isinstance(k, str) and isinstance(v, str) for k, v in obj.items()):
            return obj
    return None

def safe_write(obj):
    for k, v in obj.items():
        kp = pathlib.PurePosixPath(k)
        if kp.is_absolute() or ".." in kp.parts or not k.endswith(".ail2"):
            continue
        p = BASE / k
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(v)

def _close(a, b, tol=1e-6):
    return isinstance(a, (int, float)) and not isinstance(a, bool) and abs(float(a) - float(b)) <= tol

def validate(task_id, ec, out, err):
    if ec != 0:
        return False, f"exit code {ec}: {err.strip()[:400]}"
    if "DONE" not in out:
        return False, f"stdout missing DONE: {out[:200]}"
    rp = BASE / "report.json"
    if not rp.exists(): return False, "report.json was not written"
    try: rep = json.loads(rp.read_text())
    except Exception as e: return False, f"report.json invalid JSON: {e}"
    if not isinstance(rep, dict): return False, f"report must be a JSON object: {rep}"
    if task_id == "f1_ffi":
        if rep.get("len") != 11 or rep.get("cmp") != 0 or rep.get("ne_nonzero") is not True:
            return False, f"ffi report mismatch: {rep}"
        return True, ""
    if task_id == "m1_media":
        checks = [("rate", 8000, 0), ("channels", 1, 0), ("frames", 1, 0)]
        for k, want, tol in checks:
            if k not in rep or not _close(rep[k], want, tol): return False, f"{k}={rep.get(k)} want {want}"
        for k in ("aac_bytes", "dec_frames", "video_w", "video_h", "audio_rate"):
            if not isinstance(rep.get(k), (int, float)) or rep.get(k) <= 0: return False, f"{k} must be positive: {rep}"
        if (BASE / "tone.aac").stat().st_size <= 0: return False, "tone.aac empty"
        return True, ""
    if task_id == "s1_system":
        if rep.get("alive") is not True or rep.get("sent") is not True or rep.get("sig") != "SIGUSR1" or rep.get("watch") is not True:
            return False, f"system report mismatch: {rep}"
        if not (BASE / "watchdir" / "a.txt").exists(): return False, "watchdir/a.txt missing"
        return True, ""
    if task_id == "g1_gui":
        if rep.get("color") != "blue" or rep.get("tab") != "b" or rep.get("note") != "hello":
            return False, f"gui state mismatch: {rep}"
        for k in ("has_select", "has_tabs", "modal_closed", "has_local", "has_tooltip", "has_combobox"):
            if rep.get(k) is not True: return False, f"{k} must be true: {rep}"
        return True, ""
    if task_id == "t1_tensor":
        try: w, b, loss = float(rep["w"]), float(rep["b"]), float(rep["loss"])
        except Exception: return False, f"missing w/b/loss: {rep}"
        if abs(w - 2.0) > 0.02 or abs(b - 1.0) > 0.02 or loss > 0.001:
            return False, f"fit not converged: w={w} b={b} loss={loss}"
        if rep.get("opencl_ok") is not True: return False, f"opencl_ok must be true: {rep}"
        return True, ""
    if task_id == "n1_tls":
        if rep.get("status") != 200 or rep.get("secure") is not True:
            return False, f"tls report mismatch: {rep}"
        return True, ""
    if task_id == "a1_algorithm":
        want = {"d1": 3, "d2": 1, "d3": 4, "d4": 7, "sum": 15}
        if rep != want: return False, f"algorithm report mismatch: got {rep}, want {want}"
        return True, ""
    if task_id == "p1_multifile":
        if not _close(rep.get("gcd"), 3, 0) or not _close(rep.get("mean"), 10.5) or not _close(rep.get("variance"), 11.25):
            return False, f"multifile report mismatch: {rep}"
        return True, ""
    return False, "unknown task"

def run_code(task_id, code, workdir):
    setup_workspace(task_id)
    workdir.mkdir(parents=True, exist_ok=True)
    main = workdir / "main.ail2"
    main.write_text(code)
    try:
        r = subprocess.run([str(AIL2), "run", str(main)], capture_output=True, text=True, cwd=str(BASE), timeout=90)
        return r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired:
        return 124, "", "timeout"

def run_files(task_id, files, workdir):
    setup_workspace(task_id)
    workdir.mkdir(parents=True, exist_ok=True)
    safe_write(files)
    main = BASE / "main.ail2"
    try:
        r = subprocess.run([str(AIL2), "run", str(main)], capture_output=True, text=True, cwd=str(BASE), timeout=90)
        return r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired:
        return 124, "", "timeout"

def run_case(model, task, workdir):
    messages = [{"role": "system", "content": SYSTEM}, {"role": "user", "content": task["prompt"]}]
    attempts = 0; ctok = ptok = 0; errors = []
    while attempts < 3:
        attempts += 1
        try:
            content, c, p = v4.api_chat(model, messages)
        except Exception as e:
            return {"model": model["name"], "task": task["id"], "success": False, "attempts": attempts,
                    "completion_tokens": ctok, "prompt_tokens": ptok, "failure": f"api error: {e}", "errors": errors}
        ctok += c; ptok += p
        if task["kind"] == "files":
            files = extract_files(content)
            if files is None or not all(f in files for f in task["files"]):
                reason = f"missing/unparseable files JSON (need {task['files']}; got {list(files) if files else None})"
                errors.append(reason)
                messages.append({"role": "assistant", "content": content[:4000]})
                messages.append({"role": "user", "content": f"Your reply failed: {reason}. Return ONLY the fenced ```json object mapping each required filename to its complete AIL-2 source."})
                continue
            ec, out, err = run_files(task["id"], files, workdir)
            ok, reason = validate(task["id"], ec, out, err)
            if ok:
                return {"model": model["name"], "task": task["id"], "success": True, "attempts": attempts,
                        "first_success": attempts == 1, "completion_tokens": ctok, "prompt_tokens": ptok,
                        "files": files, "errors": errors}
            errors.append(reason)
            detail = (err.strip() or out.strip())[:700]
            messages.append({"role": "assistant", "content": content[:4000]})
            messages.append({"role": "user", "content": f"Your project failed: {reason}\nOutput/error:\n{detail}\nReturn the corrected complete JSON mapping all files to full AIL-2 source."})
        else:
            code = extract_code(content)
            ec, out, err = run_code(task["id"], code, workdir)
            ok, reason = validate(task["id"], ec, out, err)
            if ok:
                return {"model": model["name"], "task": task["id"], "success": True, "attempts": attempts,
                        "first_success": attempts == 1, "completion_tokens": ctok, "prompt_tokens": ptok,
                        "code": code, "errors": errors}
            errors.append(reason)
            detail = (err.strip() or out.strip())[:700]
            messages.append({"role": "assistant", "content": content[:4000]})
            messages.append({"role": "user", "content": f"Your program failed: {reason}\nOutput/error:\n{detail}\nReturn the corrected complete AIL-2 program in ONE fenced ```ail2 block."})
    return {"model": model["name"], "task": task["id"], "success": False, "attempts": attempts,
            "first_success": False, "completion_tokens": ctok, "prompt_tokens": ptok,
            "failure": errors[-1] if errors else "unknown", "errors": errors}

REFERENCES = {
    "f1_ffi": r'''h = ffi_open("")
n = ffi_call(h, "strlen", "ulong(char*)", ["ail2-tensor"])
ce = ffi_call(h, "strcmp", "int(char*, char*)", ["abc", "abc"])
cn = ffi_call(h, "strcmp", "int(char*, char*)", ["abc", "abd"])
ok = verify(int(n) == 11 and ce == 0 and cn != 0, "ffi")
write_json("report.json", {len: 11, cmp: 0, ne_nonzero: true})
print("DONE", json({len: 11, cmp: 0, ne_nonzero: true}))
''',
    "m1_media": r'''use "std/audio" as au
use "std/video" as vid
tone = au::audio_tone(8000, 440, 0.1, 0.5)
aac = au::aac_encode(tone, {mux: "adts", bitrate: 32000})
w = write_bytes("tone.aac", aac)
dec = au::aac_decode(aac)
vb = vid::video_probe(read_bytes("sample.mp4"))
vd = vid::video_decode(read_bytes("sample.mp4"), {max_frames: 1})
ea = vid::video_extract_audio(read_bytes("sample.mp4"))
ok = verify(dec["rate"] == 8000 and dec["channels"] == 1 and len(aac) > 0 and au::audio_frames(dec) > 0 and vb["width"] > 0 and vb["height"] > 0 and len(vd["frames"]) == 1 and ea["rate"] > 0, "media")
rep = {rate: 8000, channels: 1, aac_bytes: len(aac), dec_frames: au::audio_frames(dec), video_w: vb["width"], video_h: vb["height"], frames: len(vd["frames"]), audio_rate: ea["rate"]}
write_json("report.json", rep)
print("DONE", json(rep))
''',
    "s1_system": r'''r = (
  let h = signal_subscribe(["usr1"]) in
  let alive = pid_alive(pid()) in
  let sent = signal_send("usr1", pid()) in
  let got = signal_next(h, 1000) in
  let _ = mkdir("watchdir") in
  let wh = watch_dir("watchdir", {recursive: false}) in
  let _ = write_file(join_path("watchdir", "a.txt"), "hi") in
  let ev = watch_next(wh, 2000) in
  let _ = watch_close(wh) in
  let evs = when ev { m: map => get_or(m, "events", []), _ => [] } in
  let hasw = any(evs, fn(e) => e == "create" or e == "close_write" or e == "modify") in
  let _ = verify(alive and sent and got == "SIGUSR1" and hasw, "system") in
  {alive: alive, sent: sent, sig: got, watch: hasw}
)
write_json("report.json", r)
print("DONE", json(r))
''',
    "g1_gui": r'''use "std/gui" as gui
initial = {color: "red", note: "", mode: "fast", tab: "a", modal: true}
view = s => gui::gui_window("Ext", [
  gui::gui_select("color", s["color"], ["red", "blue"], "set_color", {}),
  gui::gui_textarea("note", s["note"], "set_note", {}),
  gui::gui_radio("mode", "fast", s["mode"] == "fast", "set_mode", {text: "Fast"}),
  gui::gui_tabs([{id: "a", label: "A", children: [gui::gui_label("A body", {})]}, {id: "b", label: "B", children: [gui::gui_label("B body", {})]}], s["tab"], "set_tab", {}),
  gui::gui_modal("M", s["modal"], [gui::gui_label("modal body", {})], "close_modal", {}),
  gui::gui_tooltip("helpful tip", {})
], {})
upd = (s, e) => when e["action"] {
  "set_color" => put(s, "color", str(e["payload"])),
  "set_note" => put(s, "note", str(e["payload"])),
  "set_tab" => put(s, "tab", str(e["payload"])),
  "close_modal" => put(s, "modal", false),
  _ => s
}
app = gui::gui_app("Ext", initial, view, upd)
a1 = gui::gui_click(app, "close_modal")
a2 = gui::gui_dispatch(a1, "set_tab", "b")
a3 = gui::gui_dispatch(a2, "set_color", "blue")
a4 = gui::gui_dispatch(a3, "set_note", "hello")
html = gui::gui_render_html(a4)
text = gui::gui_render_text(a4)
ax = gui::gui_accessibility(a4)
st = gui::gui_state(a4)
rep = {
  color: st["color"], tab: st["tab"], note: st["note"],
  has_select: contains(text, "select color = blue"),
  has_tabs: contains(text, "tabs[b]"),
  modal_closed: contains(html, "gui-modal-closed") and not contains(html, "<div class=\"gui-modal-backdrop\""),
  has_local: contains(html, "guiSnap") and contains(html, "guiRestore") and contains(html, "data-gui-key"),
  has_tooltip: any(ax, fn(n) => n["role"] == "tooltip"),
  has_combobox: any(ax, fn(n) => n["role"] == "combobox")
}
verify(rep["has_select"] and rep["has_tabs"] and rep["modal_closed"] and rep["has_local"] and rep["has_tooltip"] and rep["has_combobox"], "gui")
write_json("report.json", rep)
print("DONE", json(rep))
''',
    "t1_tensor": r'''use "std/tensor" as t
xs = t::tensor([4, 1], [0.0, 1.0, 2.0, 3.0])
ys = t::tensor([4, 1], [1.0, 3.0, 5.0, 7.0])
init = {w: t::tensor_var("w", [1, 1], [0.0]), b: t::tensor_var("b", [1], [0.0])}
res = loop_while({i: 0, p: init, loss: 0.0}, fn(s) => s["i"] < 200, fn(s) => (
  let pred = t::tensor_add(t::tensor_matmul(xs, s["p"]["w"]), s["p"]["b"]) in
  let loss = t::tensor_mse(pred, ys) in
  let bd = t::tensor_backward(loss) in
  {i: s["i"] + 1, p: t::tensor_sgd(s["p"], bd["grads"], {lr: 0.05}), loss: bd["loss"]}
))
p = res["p"]
ocl = t::tensor_opencl_probe()
ok = verify(abs(p["w"]["data"][0] - 2.0) < 0.02 and abs(p["b"]["data"][0] - 1.0) < 0.02 and res["loss"] < 0.001 and has(ocl, "available") and has(ocl, "backend") and has(ocl, "reason"), "tensor")
rep = {w: p["w"]["data"][0], b: p["b"]["data"][0], loss: res["loss"], opencl_ok: true}
write_json("report.json", rep)
print("DONE", json(rep))
''',
    "n1_tls": r'''url = "https://127.0.0.1:18557/secure"
srv = task(fn() => http_serve(18557, req => {status: 200, headers: {"Content-Type": "text/plain"}, body: "secure ok"}, {host: "127.0.0.1", max_requests: 1, timeout_ms: 8000, tls_cert: "tls_cert.pem", tls_key: "tls_key.pem"}))
resp = loop_while(0, fn(r) => r == 0, fn(r) => when attempt(fn() => http_get(url, {ca_file: "tls_cert.pem"}), e => nil) {
  nil => when sleep_ms(50) { _ => 0 },
  v => stop(v)
})
ok = verify(resp["status"] == 200 and contains(resp["body"], "secure ok"), "tls")
sd = when resp { _ => await(srv) }
rep = {status: 200, secure: true}
write_json("report.json", rep)
print("DONE", json(rep))
''',
    "a1_algorithm": r'''edges = [[0, 1, 4], [0, 2, 1], [2, 1, 2], [1, 3, 1], [2, 3, 5], [3, 4, 3]]
inf = 1000000
d0 = [0, inf, inf, inf, inf]
final = loop_while({i: 0, d: d0}, fn(s) => s["i"] < 4, fn(s) => (
  let d = fold(edges, s["d"], fn(acc, e) => (
    let u = e[0] in
    let v = e[1] in
    let w = e[2] in
    let a1 = when acc[u] + w < acc[v] { true => map(range(len(acc)), fn(j) => when j == v { true => acc[u] + w, false => acc[j] }), false => acc } in
    when a1[v] + w < a1[u] { true => map(range(len(a1)), fn(j) => when j == u { true => a1[v] + w, false => a1[j] }), false => a1 }
  )) in
  {i: s["i"] + 1, d: d}
))
d = final["d"]
rep = {d1: d[1], d2: d[2], d3: d[3], d4: d[4], sum: d[1] + d[2] + d[3] + d[4]}
verify(rep["d1"] == 3 and rep["d2"] == 1 and rep["d3"] == 4 and rep["d4"] == 7 and rep["sum"] == 15, "dijkstra")
write_json("report.json", rep)
print("DONE", json(rep))
''',
    "p1_multifile": {
        "mathutil.ail2": '''gcd = (a, b) => (
  let s = loop_while([a, b], fn(x) => x[1] != 0, fn(x) => [x[1], x[0] % x[1]]) in
  s[0]
)
lcm = (a, b) => (a / gcd(a, b)) * b
''',
        "stats.ail2": '''mean = xs => fold(xs, 0.0, fn(a, x) => a + x) / len(xs)
variance = xs => (
  let m = mean(xs) in
  fold(xs, 0.0, fn(a, x) => a + (x - m) * (x - m)) / len(xs)
)
''',
        "main.ail2": '''use "mathutil.ail2" as mu
use "stats.ail2" as st
nums = map(lines(read_file("numbers.txt")), s => int(trim(s)))
g = fold(nums, nums[0], fn(a, x) => mu::gcd(a, x))
rep = {gcd: g, mean: st::mean(nums), variance: st::variance(nums)}
write_json("report.json", rep)
print("DONE", json(rep))
'''
    },
}

def selftest():
    workdir = BASE / "work"
    ok_all = True
    for task in TASKS:
        tid = task["id"]
        ref = REFERENCES[tid]
        if task["kind"] == "files":
            ec, out, err = run_files(tid, ref, workdir)
        else:
            ec, out, err = run_code(tid, ref, workdir)
        ok, reason = validate(tid, ec, out, err)
        print(f"selftest {tid:14s} ok={ok}" + ("" if ok else f" reason={reason} err={err[:200]}"))
        ok_all = ok_all and ok
    return ok_all

def main():
    if "--selftest" in sys.argv:
        sys.exit(0 if selftest() else 1)
    models = [m for m in v4.MODELS if m["name"] in ("deepseek-flash", "kimi-k2.7-code")]
    tasks = TASKS
    out = OUT
    if "--models" in sys.argv:
        wanted = set(sys.argv[sys.argv.index("--models") + 1].split(","))
        models = [m for m in v4.MODELS if m["name"] in wanted]
    if "--tasks" in sys.argv:
        wanted_t = set(sys.argv[sys.argv.index("--tasks") + 1].split(","))
        tasks = [t for t in tasks if t["id"] in wanted_t]
    if "--out" in sys.argv:
        out = pathlib.Path(sys.argv[sys.argv.index("--out") + 1])
    results = []; workdir = BASE / "work"; done = 0; total = len(models) * len(tasks)
    for model in models:
        for task in tasks:
            done += 1
            rec = run_case(model, task, workdir)
            results.append(rec)
            log(f"{done}/{total} {rec['model']:<24} {rec['task']:<14} ok={rec['success']} attempts={rec['attempts']} ctok={rec['completion_tokens']}" + (f" fail={rec.get('failure','')[:100]}" if not rec["success"] else ""))
            out.write_text(json.dumps(results, indent=2, ensure_ascii=False))
    print("done", len(results))

if __name__ == "__main__":
    main()
