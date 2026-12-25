# AIL-2 benchmark (WSL2 Linux, release build)

All numbers from `bench/` scripts + `/usr/bin/time`, Rust release build.

## Compute: sum 0..1,000,000

| runtime | time | relative to AIL-2 |
|---|---|---|
| AIL-2 (`fold` specialized to a native loop) | **0.06 s** (node trace: 13 ms range + 19 ms fold) | 1× |
| Python 3 `for` loop | 0.044 s | 0.73× |
| Python 3 `sum(range(...))` | 0.009 s | 0.15× |
| v0 AIL (Python tree-walk, same plan) | 2.51 s | 42× |
| AIL-2 empty plan (startup) | < 0.01 s | — |

## Compute: generic lambda `fold(range(100000), 0, (acc, x) => acc + x * x)`

| runtime | time |
|---|---|
| AIL-2 bytecode VM (reused stack, 100k iterations) | **8 ms** in-node (~0.01 s wall) |
| Python 3 generator expression `sum(x*x for x in range(100000))` | 2.8 ms |

The VM handles generic lambdas (`x => ...`, nested calls, closures, short-circuit `&&`/`||`,
map literals, indexing); lambdas containing `when`/holes/nested lambdas fall back to the AST
interpreter. `fold` still specializes the single-binary-op case to a native Rust loop.

## File-IO: 200 txt files × 50 lines → JSON report

| runtime | median | relative |
|---|---|---|
| AIL-2 | **2.7 ms** | 1× |
| Python 3 | 19.8 ms | 7.4× slower |
| v0 AIL (Python tree-walk) | 74.0 ms | 27× slower |

Outputs compared equal (same JSON rows).

## Other measured facts

- Parallelism: two independent `sleep_ms(250)` nodes finish in ~250 ms wall time (test `plan_graph_runs_independent_nodes_in_parallel`).
- Token count (5 equivalent tasks, tiktoken, `experiment/RESULTS.md`): AIL-2 433 vs Python 567 (0.76×), v0 581.

## Known performance limits

- Numbers are f64 (IEEE double): integers above 2^53 lose exactness (e.g. sum of squares to 1e6). A separate exact-int / decimal type is a design decision to revisit.
- Value enum is 32 bytes; strings/lists are cloned on read paths. Next: compact values, `Arc<str>`, arena/zero-copy.
- Generic lambdas run on a stack VM; no JIT/AOT yet.
