#!/usr/bin/env python3
"""Run every Python and AIL-2 migration pair and compare their JSON outputs."""
import json, os, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
AIL2 = os.environ.get("AIL2") or str(ROOT.parent.parent / "target/release/ail2")
OUT = ROOT / "out"
NAMES = ["01_csv_report", "02_log_analyzer", "03_html_table", "04_sqlite_import"]
def run_all(suffix):
    shutil.rmtree(OUT, ignore_errors=True)
    (OUT).mkdir()
    results = {}
    for name in NAMES:
        if suffix == "python":
            cmd = [sys.executable, str(ROOT / "python" / f"{name}.py")]
        else:
            cmd = [AIL2, "run", str(ROOT / "ail2" / f"{name}.ail2")]
        p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
        if p.returncode != 0:
            raise SystemExit(f"{name} ({suffix}) failed ({p.returncode}): {p.stderr or p.stdout}")
        results[name] = json.loads((OUT / f"{name}.json").read_text())
    return results

py = run_all("python")
ail = run_all("ail2")
ok = True
for name in NAMES:
    same = py[name] == ail[name]
    print(f"{name}: {'MATCH' if same else 'DIFF'}")
    if not same:
        ok = False
        print("  python:", py[name]); print("  ail2:  ", ail[name])
shutil.rmtree(OUT, ignore_errors=True)
raise SystemExit(0 if ok else 1)
