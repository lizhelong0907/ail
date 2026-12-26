#!/usr/bin/env python3
"""AI availability evaluation v4: new-capability tasks (HTTP server/client, SQLite,
std/image PNG, std/gui headless state+render) on the same provider keys as multi_model.py.
Only AIL-2 programs are generated; the validator runs the real binary and inspects
outputs / files. Keys are read from ~/.config/ail2/keys.json and never printed."""
import json, os, pathlib, re, shutil, subprocess, sys, time, urllib.request, urllib.error

ROOT = pathlib.Path(__file__).resolve().parent.parent
AIL2 = ROOT / "target" / "release" / "ail2"
KEYS = json.load(open(os.path.expanduser("~/.config/ail2/keys.json")))
OUT_JSON = ROOT / "experiment" / "eval_v4_results.json"
LOG = ROOT / "experiment" / "eval_v4.log"
BASE = pathlib.Path("/tmp/ail-eval4")

MODELS = [
    {"name": "deepseek-flash", "base": "https://api.deepseek.com/v1", "provider": "deepseek"},
    {"name": "deepseek-v4-pro", "base": "https://api.deepseek.com/v1", "provider": "deepseek"},
    {"name": "kimi-k2.7-code", "base": "https://api.moonshot.cn/v1", "provider": "kimi"},
    {"name": "MiniMax-M3.1-Flash", "base": "https://api.minimax.chat/v1", "provider": "minimax"},
]

SYSTEM = """You write AIL-2 programs. AIL-2 is a plan-graph language, not Python/JS/any other: do not expect syntax from old languages; use its plan-graph/dataflow model and idioms.
Program: lines `name = expr`; bare calls allowed. Lambdas: `x => e` or `(a, b) => e`; local binding `let x = e in body`.
No if: `when x { pat if guard => e, _ => e }`; patterns: literals, `_`, `x`, `x: number`, `[a,b]`, `{k:p}`.
Index `xs[0]`, `m["k"]`; lists `[1,2]`, maps `{k: v}`; ops `+ - * / % == != < <= > >= && || !` (`and or not`).
Builtins: len str int json parse_json range sum map filter fold all any sort min max read_file write_file read_json write_json mkdir join_path glob count_lines lines split join contains trim upper lower get keys has put merge entries values get_or update stop continue fold_while verify verify_eq validate gather transaction print sh; task(fn() => expr) -> handle, await(h); sleep_ms(ms); attempt(fn() => expr, e => default); sqlite_query(path, sql, params?) -> [row maps], sqlite_exec(path, sql, params?) -> {changes, last_id}, sqlite_batch(path, [sql or {sql, params}...]) -> [results] (all in one connection); when a node writes and another reads the same sqlite path, order them inside ONE node with `seq([fn() => sqlite_batch(...), fn() => sqlite_query(...), ...])` or you get E_EFFECT; http_get(url, opts?) -> {status, body, headers}, http_serve(port, req => {status, headers, body}, {host, max_requests, timeout_ms}) blocks. Start the server with `srv = task(fn() => http_serve(...))`; because the task may not have bound the port yet, retry the client connect with `attempt(fn() => http_get(url), e => nil)` in `loop_while(0, fn(r) => r == 0, fn(r) => when attempt(fn() => http_get(url), e => nil) { nil => when sleep_ms(50) { _ => 0 }, v => stop(v) })` (NOTE: a loop_while body returning nil STOPS the loop, so use a non-nil sentinel like 0 while retrying); await(srv) after the client nodes to keep it alive; re_test/re_find_all/re_replace; date_parse/date_format; sha256/sha512/hmac_sha256/b64_encode/b64_decode; sandbox_set/sandbox_get; shared_state_get/set/incr.
Modules: `use "std/gui" as gui` (gui_app(title, initial, view, update), gui_window(title, children, opts), gui_hbox(children, opts), gui_vbox(children, opts), gui_label(text, opts), gui_button(label, action, opts), gui_table(headers, rows, opts), gui_dispatch(app, action, payload) -> new app (ALWAYS 3 arguments — pass nil as payload when there is no payload), gui_click(app, action) -> gui_dispatch(app, action, nil), gui_state(app), gui_render(app) -> HTML fragment, gui_render_html(app) -> full document, gui_render_text(app) -> text snapshot). `use "std/image" as img` (image_new(w, h, [r,g,b,a]) -> image, image_set_pixel(im, x, y, [r,g,b,a]) -> image, image_pixel(im, x, y) -> [r,g,b,a], png_encode(im) -> bytes, png_decode(bytes) -> image, image_encode(im, "png") -> bytes). `use "std/csv" as csv` (csv_write(rows), csv_parse(text), csv_records(text)); std/linalg, std/stats, std/ml, std/tcp_server.
`verify(cond, msg)` fails if false. Dataflow orders effects: after `w = write_file(p, t)` read `w`, never the original `p` (else `E_EFFECT`).
Return ONLY the complete program inside one fenced code block. No explanation."""

TASKS = [
    {"id": "t8_http", "prompt": "Write an AIL-2 program that starts an HTTP server on 127.0.0.1 port 18555 with max_requests 2, serving GET /health -> {\"ok\": true} (JSON with Content-Type application/json) and GET /sum -> {\"sum\": 5050} (JSON). From the same program, use http_get to request both endpoints (retry connect failures while the server task starts), verify both returned HTTP 200 and the expected JSON values, and print the word OK and 5050. The server must be started with task(fn() => http_serve(...)) and awaited at the end."},
    {"id": "t9_sqlite", "prompt": "Write an AIL-2 program that creates an SQLite database /tmp/ail-eval4/eval.db with table items(id INTEGER PRIMARY KEY, name TEXT, qty INTEGER), inserts three rows: (1,'apple',3), (2,'banana',2), (3,'cherry',5), then queries SELECT name, qty FROM items ORDER BY qty DESC LIMIT 2. Verify the query rows contain cherry and apple and that the total quantity (SELECT SUM(qty) FROM items) is 10, and print 10 and the two rows as JSON. Order all sqlite operations in one node with seq([...]) so reads see writes."},
    {"id": "t10_image", "prompt": "Write an AIL-2 program using `use \"std/image\" as img` that creates a 4x4 red image [255,0,0,255] with img::image_new, sets pixel (1,1) to blue [0,0,255,255] with img::image_set_pixel, encodes it as PNG bytes with img::png_encode, decodes it back with img::png_decode, verifies the decoded width and height are 4 and pixel (1,1) is blue, and prints a JSON object exactly like {\"w\": 4, \"h\": 4, \"pixel\": [0, 0, 255, 255], \"png_bytes\": 100} (png_bytes must be the actual byte length > 0)."},
    {"id": "t11_gui", "prompt": "Write an AIL-2 program using `use \"std/gui\" as gui` that defines a counter app with initial state {count: 0}, view_fn returning gui::gui_window(\"Counter\", [gui::gui_label(\"Count: \" + str(st[\"count\"]), {}), gui::gui_button(\"+1\", \"inc\", {})], {}) and update_fn incrementing count on action \"inc\". Dispatch \"inc\" twice with gui::gui_dispatch(app, \"inc\", nil), verify gui::gui_state(after) has count 2, verify gui::gui_render(after) contains \"Count: 2\", verify gui::gui_render_text(after) contains \"[window] Counter\", and print a JSON object exactly like {\"count\": 2, \"has_text\": true, \"has_html\": true}."},
    {"id": "t12_regex_csv", "prompt": "Write an AIL-2 program using regex and CSV builtins: given the text 'mail a@x.com, b@y.org, bad, c@z.net', extract all valid e-mail addresses with re_find_all, verify there are 3 sorted addresses, build CSV text with csv_write from rows [{email: 'a@x.com', n: 1}, {email: 'b@y.org', n: 2}, {email: 'c@z.net', n: 3}], verify the CSV text contains a@x.com and 3, and print a JSON object exactly like {\"emails\": 3, \"has_csv\": true}."},
]

def log(msg):
    line = time.strftime("[%H:%M:%S] ") + msg
    print(line, flush=True)
    with open(LOG, "a") as f:
        f.write(line + "\n")

def setup_workspace():
    shutil.rmtree(BASE, ignore_errors=True)
    BASE.mkdir(parents=True, exist_ok=True)

def extract_code(text):
    m = re.search(r"```[a-zA-Z0-9_-]*\s*\n(.*?)```", text, re.S)
    return m.group(1).strip() if m else None

def api_chat(model, messages, max_tokens=8192):
    body = json.dumps({"model": model["name"], "messages": messages, "max_tokens": max_tokens}).encode()
    req = urllib.request.Request(model["base"] + "/chat/completions", data=body, headers={
        "Content-Type": "application/json",
        "Authorization": "Bearer " + KEYS[model["provider"]],
    })
    last_err = None
    for attempt in range(3):
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                data = json.load(r)
            msg = data["choices"][0]["message"]
            content = msg.get("content") or ""
            usage = data.get("usage", {})
            return content, int(usage.get("completion_tokens", 0)), int(usage.get("prompt_tokens", 0))
        except urllib.error.HTTPError as e:
            last_err = f"HTTP {e.code}: {e.read().decode()[:200]}"
            if e.code in (429, 500, 502, 503, 504):
                time.sleep(2 + attempt * 2); continue
            raise RuntimeError(last_err)
        except Exception as e:
            last_err = str(e); time.sleep(2)
    raise RuntimeError(last_err)

def find_json_obj(stdout):
    for line in stdout.splitlines():
        line = line.strip()
        if line.startswith("{"):
            try: return json.loads(line)
            except Exception: pass
    m = re.search(r"\{.*\}", stdout, re.S)
    if m:
        try: return json.loads(m.group(0))
        except Exception: pass
    return None

def validate(task_id, code, exit_code, stdout, stderr):
    if exit_code != 0:
        return False, f"exit code {exit_code}: {stderr.strip()[:300]}"
    if task_id == "t8_http":
        if "5050" not in stdout or "OK" not in stdout:
            return False, f"stdout missing OK/5050: {stdout.strip()[:200]}"
        return True, ""
    if task_id == "t9_sqlite":
        if "10" not in stdout or "cherry" not in stdout or "apple" not in stdout:
            return False, f"stdout missing 10/cherry/apple: {stdout.strip()[:240]}"
        try:
            import sqlite3
            con = sqlite3.connect(str(BASE / "eval.db"))
            rows = con.execute("select name, qty from items order by id").fetchall()
            con.close()
        except Exception as e:
            return False, f"cannot open eval.db: {e}"
        if rows != [("apple", 3), ("banana", 2), ("cherry", 5)]:
            return False, f"unexpected items rows: {rows}"
        return True, ""
    if task_id == "t10_image":
        obj = find_json_obj(stdout)
        if not isinstance(obj, dict): return False, f"no JSON object in stdout: {stdout[:200]}"
        if obj.get("w") != 4 or obj.get("h") != 4: return False, f"wrong dims: {obj}"
        if obj.get("pixel") not in ([0, 0, 255, 255], [0, 0, 255]): return False, f"wrong pixel: {obj}"
        if not isinstance(obj.get("png_bytes"), int) or obj["png_bytes"] <= 0: return False, f"png_bytes: {obj}"
        return True, ""
    if task_id == "t11_gui":
        obj = find_json_obj(stdout)
        if not isinstance(obj, dict): return False, f"no JSON object in stdout: {stdout[:200]}"
        if obj.get("count") != 2 or obj.get("has_text") is not True or obj.get("has_html") is not True:
            return False, f"wrong gui result: {obj}"
        return True, ""
    if task_id == "t12_regex_csv":
        obj = find_json_obj(stdout)
        if not isinstance(obj, dict): return False, f"no JSON object in stdout: {stdout[:200]}"
        if obj.get("emails") != 3 or obj.get("has_csv") is not True:
            return False, f"wrong regex/csv result: {obj}"
        return True, ""
    return False, "unknown task"

def run_program(task_id, code, workdir):
    setup_workspace()
    workdir.mkdir(parents=True, exist_ok=True)
    path = workdir / "plan.ail2"
    path.write_text(code)
    try:
        r = subprocess.run([str(AIL2), "run", str(path)], capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired:
        return 124, "", "timeout"

def run_case(model, task, workdir):
    messages = [{"role": "system", "content": SYSTEM}, {"role": "user", "content": task["prompt"]}]
    attempts = 0; ctok = ptok = 0; errors = []
    while attempts < 3:
        attempts += 1
        try:
            content, c, p = api_chat(model, messages)
        except Exception as e:
            return {"model": model["name"], "task": task["id"], "success": False, "attempts": attempts,
                    "completion_tokens": ctok, "prompt_tokens": ptok, "failure": f"api error: {e}", "errors": errors}
        ctok += c; ptok += p
        code = extract_code(content)
        if code is None:
            errors.append("no fenced code block")
            messages.append({"role": "assistant", "content": content[:2000]})
            messages.append({"role": "user", "content": "Return ONLY the complete program inside one fenced code block."})
            continue
        ec, out, err = run_program(task["id"], code, workdir)
        ok, reason = validate(task["id"], code, ec, out, err)
        if ok:
            return {"model": model["name"], "task": task["id"], "success": True, "attempts": attempts,
                    "first_success": attempts == 1, "completion_tokens": ctok, "prompt_tokens": ptok,
                    "code": code, "errors": errors}
        errors.append(reason)
        detail = (err.strip() or out.strip())[:600]
        messages.append({"role": "assistant", "content": content[:3000]})
        messages.append({"role": "user", "content": f"Your program failed: {reason}\nOutput/error:\n{detail}\nReturn the corrected complete program inside one fenced code block."})
    return {"model": model["name"], "task": task["id"], "success": False, "attempts": attempts,
            "first_success": False, "completion_tokens": ctok, "prompt_tokens": ptok,
            "failure": errors[-1] if errors else "unknown", "errors": errors}

def main():
    models = MODELS
    tasks = TASKS
    out = OUT_JSON
    if "--models" in sys.argv:
        wanted = set(sys.argv[sys.argv.index("--models") + 1].split(","))
        models = [m for m in models if m["name"] in wanted]
    if "--tasks" in sys.argv:
        wanted_t = set(sys.argv[sys.argv.index("--tasks") + 1].split(","))
        tasks = [t for t in tasks if t["id"] in wanted_t]
    if "--out" in sys.argv:
        out = pathlib.Path(sys.argv[sys.argv.index("--out") + 1])
    results = []
    workdir = BASE / "work"
    total = len(models) * len(tasks)
    done = 0
    for model in models:
        for task in tasks:
            done += 1
            rec = run_case(model, task, workdir)
            results.append(rec)
            log(f"{done}/{total} {rec['model']:<24} {rec['task']:<14} ok={rec['success']} attempts={rec['attempts']} ctok={rec['completion_tokens']}" + (f" fail={rec.get('failure','')[:80]}" if not rec["success"] else ""))
            out.write_text(json.dumps(results, indent=2, ensure_ascii=False))
    print("done", len(results))

if __name__ == "__main__":
    main()
