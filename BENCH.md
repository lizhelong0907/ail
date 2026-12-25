# AIL-2 benchmark (WSL2 Linux, release build)

All numbers: median of 5 runs unless noted; scripts in `bench/` and `experiment/`.

## Compute (interpreter vs v0 vs Python)

| case | AIL-2 interpreter | Python 3 | v0 AIL |
|---|---|---|---|
| `sum(range(0, 1000000))` | 28–32 ms | 9 ms (`sum`), 44 ms (`for`) | 2.51 s (fold) |
| `fold(range(1e6), 0, (acc, x) => acc + x * x)` (exact) | 95–99 ms | 29 ms (generator) | — |
| empty plan startup (`--version`) | 0.6 ms | ~10 ms | — |
| two independent `sleep_ms(250)` nodes | ~252 ms | — | — |

## AOT native build (`ail2 build plan.ail2 -o out`)

| case | interpreter (`ail2 run`) | AOT native binary | speedup |
|---|---|---|---|
| `sum(range(0, 1000000))` | 21.2 ms | **0.66 ms** (fused closed-form series) | ~32× |
| `fold(range(1e6), 0, (acc, x) => acc + x * x)` | 86.4 ms | **1.19 ms** (fused i128 loop) | ~72× |
| `map`/`filter`/`fold` with literal lambda over a list (generic inline loop) | 72.5 ms | 34.0 ms | ~2.1× |
| `map(filter(range(0,200000), x % 3 == 0), x * 2 + 1)` | 35.3 ms | 19.7 ms | ~1.8× |
| File-IO: 200 txt files × 50 lines → JSON report | 2.5 ms | **2.0 ms** | 1.27× |
| two independent `sleep_ms(220)` nodes | ~252 ms | 252 ms | — |
| build time (`rustc -O --edition 2021`, generated Rust + embedded runtime) | — | ~2.2 s | — |

AOT optimizations:
- plan nodes / lambdas / `when` / contracts / parallel layers compiled to native Rust code; lambdas become `Value::Native` closures;
- literal lambda callbacks for `map`, `filter`, `fold`, `all`, `any`, `find`, `find_index`, `flat_map` are inlined into native `for` loops (no closure call per element);
- integer fast paths: inline `fold` over an Int list accumulates in `i128` and falls back to the generic loop on non-Int items **or on i64 overflow** (keeps interpreter semantics);
- fusion: `sum(range(a,b))` → checked closed-form arithmetic series; `fold(range(a,b), init, pure-int lambda)` → direct range loop; `map(range(...), f)` / `filter(range(...), f)` → direct range loops;
- parallel layers become `std::thread::scope` blocks.

Notes:
- Fusion requires Int range args at runtime; non-Int args (e.g. `range(0.5, 3)`) fall back to the generic runtime path with identical results (`sum(range(0.5,3)) == 4.5` is tested both interpreter and AOT).
- Very large fused range sums/maps with args near i64 limits fall back when checked arithmetic overflows.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 AOT binary | 2.0 ms | 1× |
| AIL-2 interpreter | 2.5 ms | 1.25× slower |
| Python 3 | 20.1 ms | 10× slower |
| v0 AIL (Python tree-walk) | 74.2 ms | 37× slower |

Outputs compared equal (same JSON rows).

## Interpreter vs CPython (same machine, process end-to-end, median of 5)

| workload | AIL-2 interpreter | CPython 3 |
|---|---|---|
| `sum(range(1000000))` | 20.2 ms | 20.5 ms |
| sum of squares over 1e6 (`fold` lambda vs generator) | 86.2 ms | 41.9 ms (generator), 71.2 ms (for-loop) |
| `map`/`filter` chain over 200k ints | 35.9 ms | 19.2 ms (list comprehension) |
| 200 txt files → JSON (IO bench) | 2.5 ms | 20.1 ms |
| process startup (`--version` vs `python3 -c pass`) | 0.6 ms | 12.9 ms |

So the interpreter is not uniformly slow: startup (~20× faster), Rust builtins/IO (~8× faster) and `sum(range)` are at or above CPython; tight lambda loops are 1.2–2× slower than idiomatic CPython. AOT closes that gap (0.66 ms / 1.19 ms).

## Known limits

- Integer overflow and non-exact division fall back to f64 silently (like JS number); exactness is guaranteed for i64-range integer arithmetic.
- Value enum is 32 bytes; strings/lists are cloned on read paths. Next: compact values / `Arc<str>` / zero-copy.
- Non-fused generic callbacks run inlined loops but still box values per operation; no LLVM-level type specialization yet.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 interpreter | 2.5 ms | 1× |
| AIL-2 AOT binary | 2.0 ms | 1.27x |
| Python 3 | 20.1 ms | 8.01x |
| v0 AIL (Python tree-walk) | 74.2 ms | 29.61x |

Outputs compared equal (same JSON rows).
