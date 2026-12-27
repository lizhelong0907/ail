#!/usr/bin/env python3
"""File-IO benchmark: scan 200 txt files (50 lines each), count non-empty lines, write JSON."""
import glob as g, json, os, pathlib, shutil, statistics, subprocess, time

BASE = pathlib.Path("/tmp/ail-bench")
ROOT = pathlib.Path(__file__).resolve().parent.parent
AIL = ROOT / "target" / "release" / "ail"
V0_DIR = ROOT.parent / "ailang"
N, L = 200, 50

PLAN = '''dir = "%s/data"
files = glob("**/*.txt", {root: dir})
rows = map(files, f => {file: f, lines: count_lines(read_file(f))})
write_json("%s/ail.json", rows)
verify(len(rows) == 200, "200 files")
verify(sum(map(rows, r => r["lines"])) == 10000, "10000 lines")
''' % (BASE, BASE)

PY = '''import glob as g, json, os
d = "%s/data"
files = sorted(g.glob(os.path.join(d, "**/*.txt"), recursive=True))
rows = []
for f in files:
    text = open(f, encoding="utf-8").read()
    rows.append({"file": f, "lines": sum(1 for l in text.split("\\n") if l)})
with open("%s/py.json", "w", encoding="utf-8") as fh:
    json.dump(rows, fh)
assert len(rows) == 200, "200 files"
assert sum(r["lines"] for r in rows) == 10000, "10000 lines"
''' % (BASE, BASE)

V0 = '''(let dir "%s/data")
(let files (glob "**/*.txt" {:root dir}))
(let rows (for f files true
  (let lines (for l (split (read-file f) "\\n") (> (len l) 0) l))
  {:file f :lines (len lines)}))
(write-file "%s/v0.json" (json rows))
(verify (= (len rows) 200) "200 files")
(verify (= (fold + 0 (map (fn (r) (get r "lines")) rows)) 10000) "10000 lines")
''' % (BASE, BASE)

def timeit(cmd, n=3):
    times = []
    for _ in range(n):
        t0 = time.perf_counter()
        r = subprocess.run(cmd, capture_output=True, text=True)
        times.append(time.perf_counter() - t0)
        if r.returncode != 0:
            raise SystemExit(f"FAILED {cmd}: {r.stdout}\n{r.stderr}")
    return statistics.median(times), times

def main():
    shutil.rmtree(BASE, ignore_errors=True)
    (BASE / "data").mkdir(parents=True)
    for i in range(N):
        (BASE / "data" / f"f{i:03d}.txt").write_text("\n".join(f"line {j}" for j in range(L)) + "\n")
    (BASE / "plan.ail").write_text(PLAN)
    (BASE / "task.py").write_text(PY)
    (BASE / "task.ail").write_text(V0)

    t_ail, _ = timeit([str(AIL), "run", str(BASE / "plan.ail")])
    t_py, _ = timeit(["python3", str(BASE / "task.py")])
    aot_bin = BASE / "plan_bin"
    r = subprocess.run([str(AIL), "build", str(BASE / "plan.ail"), "-o", str(aot_bin)], capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(f"AOT build failed: {r.stderr}")
    t_aot, _ = timeit([str(aot_bin)])
    try:
        t_v0, _ = timeit(["python3", str(V0_DIR / "ail.py"), "run", str(BASE / "task.ail")])
        v0_line = f"| v0 AIL (Python tree-walk) | {t_v0*1000:.1f} ms | {t_v0/t_ail:.2f}x |"
    except SystemExit as e:
        v0_line = f"| v0 AIL | FAILED: {e} | — |"
    rows_a = json.loads((BASE / "ail.json").read_text())
    rows_p = json.loads((BASE / "py.json").read_text())
    assert rows_a == rows_p, "outputs differ"
    print(f"ail   {t_ail*1000:.1f} ms")
    print(f"aot    {t_aot*1000:.1f} ms  ({t_ail/t_aot:.2f}x vs interp)")
    print(f"python {t_py*1000:.1f} ms  ({t_py/t_ail:.2f}x ail)")
    print(v0_line)
    with open(ROOT / "BENCH.md", "a") as fh:
        fh.write("\n## File-IO benchmark (200 txt files × 50 lines → JSON report)\n\n")
        fh.write("| runtime | median | relative |\n|---|---|---|\n")
        fh.write(f"| AIL interpreter | {t_ail*1000:.1f} ms | 1× |\n")
        fh.write(f"| AIL AOT binary | {t_aot*1000:.1f} ms | {t_ail/t_aot:.2f}x |\n")
        fh.write(f"| Python 3 | {t_py*1000:.1f} ms | {t_py/t_ail:.2f}x |\n")
        if "FAILED" not in v0_line:
            fh.write(v0_line + "\n")
        fh.write("\nOutputs compared equal (same JSON rows).\n")

if __name__ == "__main__":
    main()
