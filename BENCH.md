# AIL-2 benchmark (WSL2 Linux, release build)

All numbers: median of 5 runs unless noted; scripts in `bench/` and `experiment/`.

## Compute (same machine, process-inclusive median of 5–7 runs)

Native baselines in `bench/native/native.c` (gcc -O2) and `bench/native/native.rs` (rustc -O).

| workload | AIL-2 interp | AIL-2 AOT | C (-O2) | Rust (-O) |
|---|---|---|---|---|
| `sum(range(0, 1000000))` | 0.85 ms | **0.54 ms** | 0.70 ms | 0.58 ms |
| `fold(range(1e6), 0, (acc,x) => acc + x*x)` | 11.75 ms | **1.04 ms** | 0.78 ms | 0.54 ms |
| build 1e6 int list + fold sum (`xs = range(...); fold(xs,...)`) | 7.73 ms | **0.60 ms** (range inlined/fused) | 3.23 ms (list+squares) | 3.52 ms (list+squares) |
| materialized 1e6 list (`xs = range(...); len(xs)`) | 6.83 ms | 7.84 ms | — | — |
| `map(filter(range(0,200000), x%3==0), x*2+1)` inline | 4.55 ms | **1.33 ms** | 0.69 ms | 0.87 ms |
| same but `xs = range(...)` in a separate node (inlined by plan optimizer) | 4.52 ms | **1.26 ms** | — | — |
| 200 txt files → JSON report | 2.5 ms | **2.0 ms** | — | — |
| 2× `sleep_ms(200)` via `gather` | 0.20 s | 0.20 s | — | — |
| AOT compile (`rustc -O --edition 2021`) | — | ~2.2 s | — | — |

What this shows:
- **AOT fused numeric paths are within ~1.3–1.9× of C/Rust** (sum 0.54 vs 0.58 Rust; squares 1.04 vs 0.54–0.78; map+filter 1.26–1.33 vs 0.69–0.87).
- **Materialized Value lists**: `Value` is 16 bytes (Arc-shared strings/lists/maps, thin `Arc<NativeFn>`); unsafe preallocated fill for `range` and flat-stack bytecode for numeric lambda bodies cut materialized 1e6 list to 6.8–7.8 ms vs C/Rust `Vec<i64>` ~3.2–3.5 ms (~2×). Non-escaping literal `range` nodes are inlined into fused consumers by both interpreter and AOT, so many list builds disappear entirely (fold_sum 0.60 ms AOT).
- **Interpreter** beats CPython on tight lambda workloads thanks to flat-stack numeric/bool expression bytecode and range-consumer fusion: fold-squares 11.75 ms vs CPython 41.9 ms (generator) / 71.2 ms (for loop); map+filter 4.5 ms vs 19.2 ms (listcomp); `sum(range)` 0.85 ms vs 20.5 ms; startup 0.6 ms vs 12.9 ms; file-IO 2.5 ms vs 20.1 ms.
- Remaining interpreter gap vs C/Rust is inherent (tree/VM dispatch per element); AOT is the path meant to compete with native code.

## Interpreted plan-graph overheads removed in this pass

- `Value::List`/`Value::Map` are `Arc`-shared, so node-to-node handoff and identifier reads clone a pointer instead of deep-copying lists (range-node plan: 51 → 18 ms; fold over list node: 72 → 20 ms).
- Interpreter fast loops for pure numeric/boolean lambdas in `map/filter/fold/all/any/find/find_index` (with fallback on non-int, overflow, `% 0`); direct closed-form `sum(range)` and direct range loops for `fold/map/filter/all/any/find/find_index(range(...))` without materializing the list.
- AOT compiles pure numeric/boolean lambda bodies to raw `i128` expressions with checked range fallback, and fuses `map(filter(range/list,...),...)`.
- All fast paths fall back to the generic path on overflow / non-int / divide-by-zero, verified by `numeric_fast_paths_preserve_interpreter_semantics_and_fall_back` (43 tests total).

## Known limits

- Integer overflow and non-exact division fall back to f64 silently (like JS number); exactness is guaranteed for i64-range integer arithmetic.
- Value enum is 16 bytes with drop glue; materialized list construct/drop is the remaining gap vs C/Rust (~2×). Next: tagged 8-byte values or unboxed numeric list representation if it matters.
- Non-fused generic callbacks (non-arithmetic bodies) run inlined loops but still box `Value` per operation; no LLVM-level type specialization yet.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 interpreter | 2.5 ms | 1× |
| AIL-2 AOT binary | 2.0 ms | 1.27x |
| Python 3 | 20.1 ms | 8.01x |
| v0 AIL (Python tree-walk) | 74.2 ms | 29.61x |

Outputs compared equal (same JSON rows).
