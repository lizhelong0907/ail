#!/usr/bin/env python3
"""Multi-model AIL-2 vs Python experiment on SiliconFlow-compatible provider APIs.

Measures: first-attempt success, attempts needed, completion tokens generated.
Keys are read from ~/.config/ail2/keys.json (never printed).
"""
import json, os, pathlib, re, shutil, subprocess, sys, time, urllib.request, urllib.error

ROOT = pathlib.Path(__file__).resolve().parent.parent
AIL2 = ROOT / "target" / "release" / "ail2"
KEYS = json.load(open(os.path.expanduser("~/.config/ail2/keys.json")))
OUT_JSON = ROOT / "experiment" / "multi_model_results.json"
LOG = ROOT / "experiment" / "multi_model.log"

MODELS = [
    {"name": "deepseek-flash", "base": "https://api.deepseek.com/v1", "provider": "deepseek"},
    {"name": "deepseek-v4-pro", "base": "https://api.deepseek.com/v1", "provider": "deepseek"},
    {"name": "kimi-k2.7-code", "base": "https://api.moonshot.cn/v1", "provider": "kimi"},
    {"name": "MiniMax-M3.1-Flash", "base": "https://api.minimax.chat/v1", "provider": "minimax"},
]

AIL2_SYSTEM = """You write AIL-2 programs. AIL-2 is a plan-graph language.
AIL-2 is a brand-new language, not Python/JS/any other: do not expect or demand syntax from old languages; learn its plan-graph/dataflow model and use its idioms. Ideas that would make AIL-2 genuinely stronger are welcome (mention them outside the code block).
Syntax cheat sheet:
- A program is a list of line nodes: `name = expr` or `name: contract = expr`. A bare expression line like `verify(...)` or `print(...)` is allowed.
- Lambdas: `x => expr` or `(a, b) => expr`. Local binding: `let x = expr in body`.
- Pattern dispatch (there is no if/else statement): `when x { 0 => "zero", n if n > 0 => "pos", _ => "neg" }`. Patterns: literals, `_`, bindings, `x: number`, `[a, b]`, `{k: p}`.
- Effects follow dataflow, not line order: a read of the same path written earlier is a static error (`E_EFFECT`). Always connect them by value: `w = write_file(p, t)` then `read_file(w)` (same for `write_json`/`mkdir`).
- Indexing: `xs[0]`, `m["key"]`. Lists `[1, 2]`, maps `{k: v}`. Double-quoted strings. Comments start with #.
- Builtins: print, json, parse_json, len, str, int, type, range, sum, min, max, sort, map(xs, f), filter(xs, f), fold(xs, init, (acc, x) => ...), all(xs, f), any(xs, f), count_lines(text), lines(s), split(s, sep), join(sep, xs), contains(s, sub), trim, upper, lower, get(m, k), keys(m), has(m, k), put(m, k, v), merge(m1, m2, ...), entries(m), values(m), get_or(m, k, default), update(m, k, default, (v) => ...), fold_while(xs, init, (acc, x) => ...) (return continue(acc) or stop(value)), read_file(p), write_file(p, text) returns the path, read_json(p), write_json(p, value) returns the path, mkdir(p) returns the path, join_path(a, b), glob(pattern, {root: dir}) returns sorted paths, verify(cond, "message") fails if cond is false, verify_eq(actual, expected, {hint}?) fails with expected/got, validate(value, schema) returns {ok, errors}, gather([fn() => ...], {on_error: "fail"|"collect"}), transaction([fn() => ...], {rollback: fn}), sh(cmd) returns {code, out, err}.
- Example:
```
dir = mkdir("/tmp/x")
files = glob("*.txt", {root: dir})
rows = map(files, f => {file: f, lines: count_lines(read_file(f))})
write_json(join_path(dir, "report.json"), rows)
verify(len(rows) == 2, "expected 2 files")
print(json(rows))
```
Return ONLY the complete program inside one fenced code block. No explanation."""

AIL2_COMPACT_SYSTEM = """You write AIL-2 (plan-graph language). AIL-2 is a brand-new language, not Python/JS/any other: do not expect or demand syntax from old languages; learn its plan-graph/dataflow model and use its idioms. Ideas that would make AIL-2 genuinely stronger are welcome (mention them outside the code block).
Program: lines `name = expr`; bare calls allowed. Lambdas: `x => e` or `(a, b) => e`.
No if: `when x { pat if guard => e, _ => e }`; patterns: literals, `_`, `x`, `x: number`, `[a,b]`, `{k:p}`.
Index `xs[0]`, `m["k"]`; lists `[1,2]`, maps `{k: v}`; ops `+ - * / % == != < <= > >= && || !` (`and or not`).
Builtins: len str int json parse_json range sum map filter fold all any sort min max read_file write_file read_json write_json mkdir join_path glob count_lines lines split join contains trim upper lower get keys has put merge entries values get_or update stop continue fold_while verify verify_eq validate gather transaction print sh.
`verify(cond, msg)` fails if false. Dataflow orders effects: after `w = write_file(p, t)` read `w`, never the original `p` (else `E_EFFECT`).
Return ONLY the full program in one fenced code block."""

AIL2_SYSTEM_OLD = AIL2_SYSTEM.replace("put(m, k, v), merge(m1, m2, ...), entries(m), values(m), get_or(m, k, default), update(m, k, default, (v) => ...), fold_while(xs, init, (acc, x) => ...) (return continue(acc) or stop(value)), ", "")
AIL2_COMPACT_SYSTEM_OLD = AIL2_COMPACT_SYSTEM.replace(" put merge entries values get_or update stop continue fold_while", "")

PY_SYSTEM = "You write Python 3 programs using only the standard library. Return ONLY the complete program inside one fenced code block. No explanation."

TASKS = [
    {"id": "t1_primes", "prompt": "Write a program that computes all prime numbers in 1..30 (inclusive), verifies there are 10 primes and their sum is 129, and prints the primes as a JSON array."},
    {"id": "t2_file", "prompt": "Write a program that creates directory /tmp/ail-exp, writes the text sum=15 to /tmp/ail-exp/out.txt, reads it back, verifies it equals sum=15, and prints written: sum=15."},
    {"id": "t3_classify", "prompt": "Write a program with a function classifying numbers: negative -> neg, zero -> zero, 1..9 -> small, >=10 -> big. Apply it to [-5, 0, 3, 12], verify the labels equal [neg, zero, small, big], and print the labels."},
    {"id": "t4_scan", "prompt": "Write a program that lists top-level .txt files in /tmp/ail-exp/data (there are 2). For each file count non-empty lines as lines. Write JSON rows [{\"file\": path, \"lines\": n}] to /tmp/ail-exp/report.json. Verify there are 2 files, a.txt has 3 lines and b.txt has 5 lines. Print the JSON rows."},
    {"id": "t6_map_counts", "prompt": "Write a program that counts word occurrences in the list [\"apple\", \"banana\", \"apple\", \"cherry\", \"banana\", \"apple\"] using a map word -> count. Verify there are 3 distinct words, apple has 3, banana has 2 and cherry has 1. Print the counts map as a JSON object with sorted keys."},
    {"id": "t7_early_stop", "prompt": "Write a program that iterates over [10, 20, 30, 40, 50, 60] in order, accumulating a running sum, and stops as soon as the sum exceeds 100. Verify the stopped sum is 150 (the full sum would be 210), and print the number 150."},
    {"id": "t5_glob", "prompt": "Write a program that recursively finds all .txt files under /tmp/ail-exp/data (pattern **/*.txt, sorted). Count non-empty lines per file and write JSON rows [{\"file\": path, \"lines\": n}] to /tmp/ail-exp/report5.json. Verify there are 2 files and the second row has 5 lines. Print the JSON rows."},
]

def log(msg):
    line = time.strftime("[%H:%M:%S] ") + msg
    print(line, flush=True)
    with open(LOG, "a") as f:
        f.write(line + "\n")

def setup_workspace():
    base = pathlib.Path("/tmp/ail-exp")
    shutil.rmtree(base, ignore_errors=True)
    (base / "data").mkdir(parents=True)
    (base / "data" / "a.txt").write_text("a1\na2\na3\n")
    (base / "data" / "b.txt").write_text("b1\nb2\nb3\nb4\nb5\n")

def extract_code(text):
    m = re.search(r"```[a-zA-Z0-9_-]*\s*\n(.*?)```", text, re.S)
    if m:
        return m.group(1).strip()
    return None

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
                time.sleep(2 + attempt * 2)
                continue
            raise RuntimeError(last_err)
        except Exception as e:
            last_err = str(e)
            time.sleep(2)
    raise RuntimeError(last_err)

def validate(task_id, code, lang, exit_code, stdout, stderr):
    if exit_code != 0:
        return False, f"exit code {exit_code}: {stderr.strip()[:300]}"
    base = pathlib.Path("/tmp/ail-exp")
    if task_id == "t1_primes":
        m = re.search(r"\[[^\]]*\]", stdout)
        if not m:
            return False, "no JSON array in stdout"
        try:
            vals = json.loads(m.group(0))
        except Exception:
            return False, "stdout array is not valid JSON"
        if vals != [2, 3, 5, 7, 11, 13, 17, 19, 23, 29]:
            return False, f"wrong primes: {vals}"
        return True, ""
    if task_id == "t2_file":
        p = base / "out.txt"
        if not p.exists() or p.read_text() != "sum=15":
            return False, "out.txt missing or wrong content"
        if "written: sum=15" not in stdout:
            return False, "stdout missing 'written: sum=15'"
        return True, ""
    if task_id == "t3_classify":
        for w in ("neg", "zero", "small", "big"):
            if w not in stdout:
                return False, f"stdout missing label {w}"
        return True, ""
    if task_id in ("t4_scan", "t5_glob"):
        rp = base / ("report.json" if task_id == "t4_scan" else "report5.json")
        if not rp.exists():
            return False, f"{rp.name} not written"
        try:
            rows = json.loads(rp.read_text())
        except Exception as e:
            return False, f"invalid JSON report: {e}"
        if not isinstance(rows, list) or len(rows) != 2:
            return False, f"expected 2 rows, got {rows}"
        by_name = {}
        for row in rows:
            if not isinstance(row, dict) or "file" not in row or "lines" not in row:
                return False, f"bad row: {row}"
            by_name[pathlib.Path(str(row["file"])).name] = row["lines"]
        if by_name.get("a.txt") != 3 or by_name.get("b.txt") != 5:
            return False, f"wrong line counts: {by_name}"
        return True, ""
    if task_id == "t6_map_counts":
        m = re.search(r"\{[^{}]*\}", stdout)
        if not m:
            return False, "no JSON object in stdout"
        try:
            vals = json.loads(m.group(0))
        except Exception:
            return False, "stdout object is not valid JSON"
        if vals != {"apple": 3, "banana": 2, "cherry": 1}:
            return False, f"wrong counts: {vals}"
        return True, ""
    if task_id == "t7_early_stop":
        if "150" not in stdout or "210" in stdout:
            return False, f"expected 150 (stopped sum) in stdout, got: {stdout.strip()[:120]}"
        return True, ""
    return False, "unknown task"

def run_program(task_id, lang, code, workdir):
    setup_workspace()
    workdir.mkdir(parents=True, exist_ok=True)
    if lang == "ail2":
        path = workdir / "plan.ail2"
        path.write_text(code)
        cmd = [str(AIL2), "run", str(path)]
    else:
        path = workdir / "task.py"
        path.write_text(code)
        cmd = ["python3", str(path)]
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired:
        return 124, "", "timeout"

def run_case(model, task, lang, workdir, compact_prompt=False, old_builtins=False):
    system = ((AIL2_COMPACT_SYSTEM_OLD if old_builtins else AIL2_COMPACT_SYSTEM) if compact_prompt else (AIL2_SYSTEM_OLD if old_builtins else AIL2_SYSTEM)) if lang == "ail2" else PY_SYSTEM
    messages = [{"role": "system", "content": system}, {"role": "user", "content": task["prompt"]}]
    attempts = 0
    completion_tokens = 0
    prompt_tokens = 0
    first_success = False
    last_reason = ""
    last_code = ""
    errors = []
    while attempts < 3:
        attempts += 1
        try:
            content, ctok, ptok = api_chat(model, messages)
        except Exception as e:
            last_reason = f"api error: {e}"
            break
        completion_tokens += ctok
        prompt_tokens += ptok
        code = extract_code(content)
        if code is None:
            last_reason = "no fenced code block in response"
            messages.append({"role": "assistant", "content": content[:2000]})
            errors.append(last_reason)
            messages.append({"role": "user", "content": "Return ONLY the complete program inside one fenced code block."})
            continue
        last_code = code
        exit_code, stdout, stderr = run_program(task["id"], lang, code, workdir)
        ok, reason = validate(task["id"], code, lang, exit_code, stdout, stderr)
        if ok:
            if attempts == 1:
                first_success = True
            last_reason = ""
            return {"model": model["name"], "task": task["id"], "lang": lang, "success": True,
                    "attempts": attempts, "first_success": first_success,
                    "completion_tokens": completion_tokens, "prompt_tokens": prompt_tokens,
                    "code": last_code, "errors": errors}
        last_reason = reason
        errors.append(reason)
        detail = (stderr.strip() or stdout.strip())[:600]
        messages.append({"role": "assistant", "content": content[:3000]})
        messages.append({"role": "user", "content": f"Your program failed: {reason}\nOutput/error:\n{detail}\nReturn the corrected complete program inside one fenced code block."})
    return {"model": model["name"], "task": task["id"], "lang": lang, "success": False,
            "attempts": attempts, "first_success": False,
            "completion_tokens": completion_tokens, "prompt_tokens": prompt_tokens,
            "code": last_code, "failure": last_reason, "errors": errors}

def main():
    limit = None
    langs = ("ail2", "python")
    out_path = OUT_JSON
    models = MODELS
    if "--limit" in sys.argv:
        limit = int(sys.argv[sys.argv.index("--limit") + 1])
    prompt_mode = sys.argv[sys.argv.index("--prompt") + 1] if "--prompt" in sys.argv else "full"
    compact_prompt = prompt_mode == "compact"
    if "--lang" in sys.argv:
        langs = (sys.argv[sys.argv.index("--lang") + 1],)
    if "--out" in sys.argv:
        out_path = pathlib.Path(sys.argv[sys.argv.index("--out") + 1])
    if "--models" in sys.argv:
        wanted = set(sys.argv[sys.argv.index("--models") + 1].split(","))
        models = [m for m in MODELS if m["name"] in wanted]
    tasks = TASKS
    if "--tasks" in sys.argv:
        wanted_t = set(sys.argv[sys.argv.index("--tasks") + 1].split(","))
        tasks = [t for t in TASKS if t["id"] in wanted_t]
    results = []
    workdir = pathlib.Path("/tmp/ail-exp/work")
    total_cases = len(models) * len(tasks) * len(langs)
    done = 0
    for model in models:
        for task in tasks:
            for lang in langs:
                done += 1
                rec = run_case(model, task, lang, workdir, compact_prompt, prompt_mode == "oldbuiltins")
                results.append(rec)
                log(f"{done}/{total_cases} {rec['model']:<24} {rec['task']:<12} {rec['lang']:<6} ok={rec['success']} attempts={rec['attempts']} ctok={rec['completion_tokens']}" + (f" fail={rec.get('failure','')[:80]}" if not rec["success"] else ""))
                out_path.write_text(json.dumps(results, indent=2, ensure_ascii=False))
                if limit and done >= limit:
                    print("limit reached")
                    return
    print("done", len(results))

if __name__ == "__main__":
    main()
