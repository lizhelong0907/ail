#!/usr/bin/env python3
"""Microbenchmark interpreter loop_while register fast paths.

Usage:
  python3 bench/loop_bench.py --bin target/release/ail2 --runs 7 [--json out.json] [--aot]

Each workload runs as a fresh `ail2 run` process; times are process-inclusive ms (median of runs).
With --aot, each plan is also AOT-compiled with the same binary (`ail2 build`) and timed.
"""
import argparse, json, os, statistics, subprocess, tempfile, time

CASES = {
    "scalar": "r = loop_while(0, i => i < 1000000, i => i + 1)\nprint(r)\n",
    "tuple_state": "r = loop_while([0, 0], s => s[1] < 1000000, s => [s[0] + s[1] % 7, s[1] + 1])\nprint(r[0])\n",
    "nested_int": "r = loop_while([[0,0],[0,0]], s => s[0][0] < 200000, s => [[s[0][0]+1, (s[0][1]+s[0][0])%7], s[1]])\nprint(r[0][0])\n",
    "nested_mixed": "r = loop_while([[0.0,1.0],[2.0,3.0]], s => s[0][0] < 200000, s => [[s[0][0]+1.0, s[0][1]+s[1][0]*0.25], [s[1][0]+0.5, s[1][1]+1.0]])\nprint(r[0][0])\n",
    "when_bind": "r = loop_while([0,0], s => s[1] < 200000, s => [when s[1] + 1 { j => j }, s[1] + 1])\nprint(r[0])\n",
    "when_bool": "r = loop_while([0,0], s => s[1] < 200000, s => [when true { true => s[0]+1, _ => s[0] }, s[1] + 1])\nprint(r[0])\n",
    "vec_push": "v = vec_new()\nr = loop_while([0,0], s => s[1] < 200000, s => [when vec_push(v, s[0]) { _ => s[0] + 1 }, s[1] + 1])\nprint(r[0])\n",
}

def timed(cmd):
    t0 = time.perf_counter()
    p = subprocess.run(cmd, capture_output=True, text=True)
    ms = (time.perf_counter() - t0) * 1000.0
    if p.returncode != 0:
        raise RuntimeError(f"{cmd} failed: {p.stderr[:300]}")
    return ms, p.stdout.strip()

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="target/release/ail2")
    ap.add_argument("--runs", type=int, default=7)
    ap.add_argument("--json")
    ap.add_argument("--aot", action="store_true")
    args = ap.parse_args()
    rows = []
    with tempfile.TemporaryDirectory() as td:
        for name, src in CASES.items():
            plan = os.path.join(td, name + ".ail2")
            with open(plan, "w") as f:
                f.write(src)
            vals, outs = [], set()
            for _ in range(args.runs):
                ms, out = timed([args.bin, "run", plan])
                vals.append(ms); outs.add(out)
            if len(outs) != 1:
                raise RuntimeError(f"{name}: non-deterministic output {outs}")
            row = {"name": name, "interp_ms": round(statistics.median(vals), 2), "interp_min_ms": round(min(vals), 2)}
            if args.aot:
                exe = os.path.join(td, name + "_bin")
                subprocess.run([args.bin, "build", plan, "-o", exe], check=True, capture_output=True, text=True)
                avals = []
                for _ in range(args.runs):
                    ms, out = timed([exe])
                    if out != next(iter(outs)):
                        raise RuntimeError(f"{name}: AOT output mismatch {out!r}")
                    avals.append(ms)
                row["aot_ms"] = round(statistics.median(avals), 2)
                row["aot_min_ms"] = round(min(avals), 2)
            rows.append(row)
            extra = f" aot={row['aot_ms']:.2f}" if "aot_ms" in row else ""
            print(f"{name:14s} interp median={row['interp_ms']:7.2f} ms min={row['interp_min_ms']:7.2f}{extra}")
    if args.json:
        with open(args.json, "w") as f:
            json.dump(rows, f, indent=2)

if __name__ == "__main__":
    main()
