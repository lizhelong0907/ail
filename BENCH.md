# AIL-2 benchmark (WSL2 Linux, release build)

All numbers from `bench/` scripts + `/usr/bin/time`, Rust release build.

## Compute: sum 0..1,000,000

| runtime | time | relative to AIL-2 |
|---|---|---|
| AIL-2 `sum(range(0, 1000000))` (Int, exact) | **0.02 s** (20 ms in-node) | 1× |
| AIL-2 `fold(range(...), 0, (acc, x) => acc + x)` | 0.07 s (13 ms range + 20 ms fold + teardown) | 3.5× |
| Python 3 `sum(range(...))` | 0.009 s | 0.45× |
| Python 3 `for` loop | 0.044 s | 2.2× |
| v0 AIL (Python tree-walk, same plan) | 2.51 s | 125× |
| AIL-2 empty plan (startup) | < 0.01 s | — |

## Compute: generic lambda `fold(range(1000000), 0, (acc, x) => acc + x * x)` — exact to 1e18

| runtime | time |
|---|---|
| AIL-2 bytecode VM (1e6 iterations, i64 arithmetic exact) | **0.08 s** (88 ms in-node) |
| Python 3 generator `sum(x*x for x in range(1000000))` | 0.03 s |

Numbers are exact i64 (checked, falls back to f64 on overflow); integers above 2^53 no longer lose precision.
The VM executes generic lambdas (closures, nested calls, short-circuit `&&`/`||`, map literals,
indexing); lambdas containing `when`/holes/nested lambda literals fall back to the AST interpreter.
`fold` specializing a single binary op (`+ - * / %`) over two params runs a native loop (exact i128
for `+`, checked i64 otherwise).

## File-IO: 200 txt files × 50 lines → JSON report

| runtime | median | relative |
|---|---|---|
| AIL-2 | **2.5 ms** | 1× |
| Python 3 | 20.6 ms | 8.2× slower |
| v0 AIL (Python tree-walk) | 75.1 ms | 30× slower |

Outputs compared equal (same JSON rows).

## Other measured facts

- Parallelism: two independent `sleep_ms(250)` nodes finish in ~250 ms wall time (test `plan_graph_runs_independent_nodes_in_parallel`).
- Token count (5 equivalent tasks, tiktoken, `experiment/RESULTS.md`): AIL-2 433 vs Python 567 (0.76×), v0 581.

## AOT native build (`ail2 build plan.ail2 -o out`)

| case | interpreter (`ail2 run`) | AOT native binary |
|---|---|---|
| `sum(range(1000000))` | 32.4 ms | 33.2 ms |
| `fold(range(1000000), 0, (acc, x) => acc + x * x)` (generic lambda, exact) | 98.8 ms | **83.1 ms** |
| two independent `sleep_ms(220)` nodes (parallel layer) | ~252 ms | 252 ms |
| build time (`rustc -O --edition 2021`, generated Rust + embedded runtime, ~2.5k lines) | — | ~2.5 s |
| startup | < 10 ms (needs `ail2`) | standalone binary, no parser/interpreter at runtime |

Why the gain is modest: most compute time sits inside runtime builtins (`range`/`sum`/`fold` over `Value`), which both paths share; AOT compiles plan nodes, lambdas, `when`, contracts and control flow to native code (no bytecode VM for lambdas), and keeps parallel layers as scoped threads. Honest status: this is a working native backend, not a speed breakthrough.

## Known performance limits

- Integer overflow and non-exact division fall back to f64 silently (like JS number), exactness is guaranteed for i64-range integer arithmetic.
- Value enum is 32 bytes; strings/lists are cloned on read paths. Next: compact values, `Arc<str>`, arena/zero-copy.
- Generic lambdas run on a stack VM; no JIT/AOT yet.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 | 2.5 ms | 1× |
| Python 3 | 20.6 ms | 8.17x |
| v0 AIL (Python tree-walk) | 75.1 ms | 29.85x |

Outputs compared equal (same JSON rows).
