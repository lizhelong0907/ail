# AIL-2 benchmark (WSL2 Linux, release build)

Machine: same container as development (Kylin/WSL2). Measure with `/usr/bin/time -f %e`.
Task: sum 0..1,000,000.

| runtime | time | relative |
|---|---|---|
| AIL-2 (Rust, `fold` over `range`) | **0.07 s** | 1× |
| Python 3 loop (`for x in range: s += x`) | 0.044 s | 0.63× |
| Python 3 `sum(range(...))` | 0.009 s | 0.13× |
| v0 AIL (Python tree-walk, same plan) | 2.51 s | 36× |
| AIL-2 empty plan (startup) | < 0.01 s | — |

Notes:
- AIL-2 is ~36× faster than the v0 reference interpreter and ~1.6× slower than a Python `for` loop on this tight numeric loop; Python's C-level `sum()` is faster still.
- The `fold` interpreter specializes `fn(acc, x) => acc <op> x` into a native Rust loop (verified for `+ - * / %` order semantics by tests); generic lambdas still walk the AST.
- Parallelism: two independent `sleep_ms(250)` nodes finish in ~250 ms wall time (test `plan_graph_runs_independent_nodes_in_parallel`).

Next performance steps: bytecode/AOT for generic lambdas, compact value representation (32-byte enum today), zero-copy strings, arena for large lists.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 | 2.7 ms | 1× |
| Python 3 | 19.8 ms | 7.37x |
| v0 AIL (Python tree-walk) | 74.0 ms | 27.48x |

Outputs compared equal (same JSON rows).
