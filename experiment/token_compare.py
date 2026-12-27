#!/usr/bin/env python3
"""Token-count comparison: AIL vs v0 AIL vs Python on equivalent tasks."""
import pathlib
import tiktoken

ROOT = pathlib.Path(__file__).resolve().parent
V0 = ROOT.parent.parent / "ailang" / "experiment"
TASKS = ["t1_primes", "t2_file", "t3_classify", "t4_scan", "t5_glob"]
def _resolve(ext):
    def pick(t):
        local = ROOT / f"{t}.{ext}"
        return local if local.exists() else V0 / f"{t}.{ext}"
    return pick

LANGS = [
    ("ail", lambda t: ROOT / f"{t}.ail"),
    ("v0", _resolve("ail")),
    ("python", _resolve("py")),
]

def main():
    encs = {name: tiktoken.get_encoding(name) for name in ("cl100k_base", "o200k_base")}
    lines = ["# AIL vs v0 vs Python — token comparison", "",
             "Five tasks: t1/t2/t4/t5 from the v0 experiment plus t3_classify, written in all three languages.",
             "Token counts via tiktoken; source files are the ground truth.", ""]
    for enc_name, enc in encs.items():
        lines += [f"## {enc_name}", "", "| task | AIL | v0 AIL | Python | AIL vs Python |", "|---|---|---|---|---|"]
        totals = {k: 0 for k, _ in LANGS}
        for t in TASKS:
            row = {}
            for lang, pathfn in LANGS:
                src = pathfn(t).read_text()
                row[lang] = len(enc.encode(src))
                totals[lang] += row[lang]
            ratio = row["ail"] / row["python"]
            lines.append(f"| {t} | {row['ail']} | {row['v0']} | {row['python']} | {ratio:.2f}x |")
        ratio = totals["ail"] / totals["python"]
        v0ratio = totals["v0"] / totals["python"]
        lines.append(f"| **total** | **{totals['ail']}** | **{totals['v0']}** | **{totals['python']}** | **{ratio:.2f}x** |")
        lines += ["", f"AIL total / Python total = **{ratio:.2f}x**; v0 / Python = {v0ratio:.2f}x.", ""]
        print(f"{enc_name}: ail={totals['ail']} v0={totals['v0']} python={totals['python']} ratio={ratio:.2f}")
    lines += [
        "## Reading", "",
        "- Five small tasks; sanity check, not a multi-model study.",
        "- AIL's win comes from dataflow: no imports, no loops, no intermediate `let`, no output-formatting boilerplate, and `write_file` returning the path removes re-computation.",
        "- `t1_primes` improved after adding `sum()`, bare expression nodes and `all()`; pure compute stays near parity because Python comprehension syntax is already tight.",
        "- `t3_classify` shows `when` + guards beating nested `if` in both Python and v0.",
        "- Next: measure actual model output (multiple models, repair rounds), not just human-written reference solutions.",
        "",
    ]
    (ROOT / "RESULTS.md").write_text("\n".join(lines))
    print((ROOT / "RESULTS.md").read_text())

if __name__ == "__main__":
    main()
