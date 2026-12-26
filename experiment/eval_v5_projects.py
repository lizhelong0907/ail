#!/usr/bin/env python3
"""AI availability evaluation v5: multi-file AIL-2 projects (model returns a JSON object
mapping filename -> source, validator writes all files and runs `ail2 run main.ail2`).
Reuses provider/key handling from eval_v4.py."""
import json, os, pathlib, re, shutil, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import eval_v4 as v4

ROOT = pathlib.Path(__file__).resolve().parent.parent
AIL2 = ROOT / "target" / "release" / "ail2"
OUT = ROOT / "experiment" / "eval_v5_results.json"
LOG = ROOT / "experiment" / "eval_v5.log"
BASE = pathlib.Path("/tmp/ail-eval5")

SYSTEM = v4.SYSTEM + """

Multi-file projects: the user asks for several files. Reply with ONE fenced ```json code block containing a JSON object mapping each relative filename to its complete AIL-2 source string, e.g. {"main.ail2": "use \\"util.ail2\\"\\n...", "util.ail2": "..."}. Do not use markdown fences inside the source strings. AIL local imports use `use "util.ail2"` (flat) or `use "util.ail2" as u` (namespace u::name). No other text outside the JSON block."""

TASKS = [
    {"id": "p1_project_stats", "files": ["mathutil.ail2", "stats.ail2", "main.ail2"], "prompt": "Create a 3-file AIL-2 project (mathutil.ail2, stats.ail2, main.ail2) in the current directory. mathutil.ail2 must define is_prime(n) and sum_primes_below(limit) (sum of primes < limit). stats.ail2 must define mean(xs) and median(xs) (median of sorted numeric list; for even length average the two middle values). main.ail2 must import both modules (use \"mathutil.ail2\" and use \"stats.ail2\"), read the file numbers.txt (one integer per line, it will be present in the working directory), parse the ints, compute prime_sum = sum_primes_below(100), mean(nums), median(nums), count = len(nums), write report.json with exactly {prime_sum, mean, median, count}, and print \"DONE\" followed by the same JSON. numbers.txt will contain 1..10 (so expected prime_sum=1060, mean=5.5, median=5.5, count=10). Return the files as a JSON object mapping filename to source."},
    {"id": "p2_project_http", "files": ["handlers.ail2", "main.ail2"], "prompt": "Create a 2-file AIL-2 project (handlers.ail2, main.ail2). handlers.ail2 must define route(req) that returns JSON responses for req[\"path\"] == \"/health\" -> {status: 200, headers: {\"Content-Type\": \"application/json\"}, body: json({ok: true})} and \"/calc\" -> {status: 200, headers: {\"Content-Type\": \"application/json\"}, body: json({result: 42})}, else 404. main.ail2 must import handlers with `use \"handlers.ail2\" as h`, start an HTTP server on 127.0.0.1 port 18556 with http_serve(18556, req => h::route(req), {host: \"127.0.0.1\", max_requests: 2, timeout_ms: 8000}) inside task(fn() => ...), request both endpoints with http_get (retry connect failures using loop_while(0, r => r == 0, r => when attempt(fn() => http_get(url), e => nil) { nil => when sleep_ms(50) { _ => 0 }, v => stop(v) }) — remember a loop_while body returning nil STOPS the loop), verify both HTTP 200 and response JSON values, await the server task, and print \"OK\" and 42. Return both files as a JSON object mapping filename to source."},
]

def setup_workspace():
    shutil.rmtree(BASE, ignore_errors=True)
    BASE.mkdir(parents=True, exist_ok=True)
    (BASE / "numbers.txt").write_text("\n".join(str(i) for i in range(1, 11)) + "\n")

def log(msg):
    line = time.strftime("[%H:%M:%S] ") + msg
    print(line, flush=True)
    with open(LOG, "a") as f: f.write(line + "\n")

def extract_files(text):
    blocks = re.findall(r"```[a-zA-Z0-9_-]*\s*\n(.*?)```", text, re.S)
    candidates = blocks + [text]
    for c in candidates:
        c = c.strip()
        try: obj = json.loads(c)
        except Exception: continue
        if isinstance(obj, dict) and obj and all(isinstance(k, str) and isinstance(v, str) for k, v in obj.items()):
            return obj
    return None

def safe_write(obj, want_files):
    for k, v in obj.items():
        kp = pathlib.PurePosixPath(k)
        if kp.is_absolute() or ".." in kp.parts or not k.endswith(".ail2"):
            continue
        p = BASE / k
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(v)

def validate(task_id, files, ec, out, err):
    if ec != 0:
        return False, f"exit code {ec}: {err.strip()[:400]}"
    if task_id == "p1_project_stats":
        rp = BASE / "report.json"
        if not rp.exists(): return False, "report.json was not written"
        try: rep = json.loads(rp.read_text())
        except Exception as e: return False, f"report.json invalid JSON: {e}"
        want = {"prime_sum": 1060, "mean": 5.5, "median": 5.5, "count": 10}
        if rep != want: return False, f"report.json mismatch: got {rep}, want {want}"
        if "DONE" not in out or "1060" not in out: return False, f"stdout missing DONE/1060: {out[:200]}"
        return True, ""
    if task_id == "p2_project_http":
        if "OK" not in out or "42" not in out: return False, f"stdout missing OK/42: {out[:200]}"
        return True, ""
    return False, "unknown task"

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
        files = extract_files(content)
        if files is None or not all(f in files for f in task["files"]):
            reason = f"missing/unparseable files JSON (need {task['files']}; got {list(files) if files else None})"
            errors.append(reason)
            messages.append({"role": "assistant", "content": content[:4000]})
            messages.append({"role": "user", "content": f"Your reply failed: {reason}. Return ONLY the fenced ```json object mapping each required filename to its complete AIL-2 source."})
            continue
        setup_workspace()
        safe_write(files, task["files"])
        try:
            r = subprocess.run([str(AIL2), "run", str(BASE / "main.ail2")], capture_output=True, text=True, cwd=str(BASE), timeout=60)
            ec, out, err = r.returncode, r.stdout, r.stderr
        except subprocess.TimeoutExpired:
            ec, out, err = 124, "", "timeout"
        ok, reason = validate(task["id"], files, ec, out, err)
        if ok:
            return {"model": model["name"], "task": task["id"], "success": True, "attempts": attempts,
                    "first_success": attempts == 1, "completion_tokens": ctok, "prompt_tokens": ptok,
                    "files": files, "errors": errors}
        errors.append(reason)
        detail = (err.strip() or out.strip())[:700]
        messages.append({"role": "assistant", "content": content[:4000]})
        messages.append({"role": "user", "content": f"Your project failed: {reason}\nOutput/error:\n{detail}\nReturn the corrected complete JSON mapping all files to full AIL-2 source."})
    return {"model": model["name"], "task": task["id"], "success": False, "attempts": attempts,
            "first_success": False, "completion_tokens": ctok, "prompt_tokens": ptok,
            "failure": errors[-1] if errors else "unknown", "errors": errors}

def main():
    models = v4.MODELS
    tasks = TASKS
    out = OUT
    if "--models" in sys.argv:
        wanted = set(sys.argv[sys.argv.index("--models") + 1].split(","))
        models = [m for m in models if m["name"] in wanted]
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
            log(f"{done}/{total} {rec['model']:<24} {rec['task']:<20} ok={rec['success']} attempts={rec['attempts']} ctok={rec['completion_tokens']}" + (f" fail={rec.get('failure','')[:100]}" if not rec["success"] else ""))
            out.write_text(json.dumps(results, indent=2, ensure_ascii=False))
    print("done", len(results))

if __name__ == "__main__":
    main()
