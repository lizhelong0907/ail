# AIL-2 benchmark (WSL2 Linux, release build)

All numbers: median of 5 runs unless noted; scripts in `bench/` and `experiment/`.

## Compute (same machine, process-inclusive median of 5–7 runs)

Native baselines in `bench/native/native.c` (gcc -O2) and `bench/native/native.rs` (rustc -O).

| workload | AIL-2 interp | AIL-2 AOT | C (-O2) | Rust (-O) |
|---|---|---|---|---|
| `sum(range(0, 1000000))` | 0.91 ms | **0.56 ms** | 0.70 ms | 0.58 ms |
| `fold(range(1e6), 0, (acc,x) => acc + x*x)` | 12.46 ms | **1.07 ms** | 0.78 ms | 0.54 ms |
| build 1e6 range + fold sum (`xs = range(...); fold(xs,...)`, inlined/fused) | 8.02 ms | **0.65 ms** | 3.23 ms (list+squares) | 3.52 ms (list+squares) |
| materialized 1e6 int list (`xs = range(...); len(xs)`) | 3.51 ms | **3.28 ms** | ~3.2–3.5 ms | ~3.2–3.5 ms |
| `filter(range(1e6), x%3==0)` | 12.48 ms | **1.99 ms** | — | — |
| `map(range(1e6), x*2+1)` | 13.16 ms | **3.68 ms** | — | — |
| `map(filter(range(0,200000), x%3==0), x*2+1)` inline | 4.29 ms | **0.87 ms** | 0.69 ms | 0.87 ms |
| same but `xs = range(...)` in a separate node (inlined by plan optimizer) | 4.04 ms | **0.87 ms** | — | — |
| 200 txt files → JSON report | 2.5 ms | **2.0 ms** | — | — |
| 2× `sleep_ms(200)` via `gather` | 0.20 s | 0.20 s | — | — |
| AOT compile (`rustc -O --edition 2021`) | — | ~2.2 s | — | — |

What this shows:
- **AOT fused numeric paths are at or within ~1.3–1.9× of C/Rust** (sum 0.56 vs 0.58 Rust; squares 1.07 vs 0.54–0.78; map+filter **0.87 ms = Rust 0.87**, 1.26× C 0.69).
- **Unboxed int lists** (`Value::Ints(Arc<Vec<i64>>)`): `range` with Int bounds, numeric fast `map`/`filter`, and fused range loops return 8-byte unboxed lists (no per-element drop glue); generic list operations materialize to boxed `Value::List` only at the boundary (once, cached in that call). Materialized 1e6 int range now 3.28–3.51 ms — at parity with C/Rust `Vec<i64>` (3.2–3.5 ms). Non-escaping literal `range` nodes are inlined into fused consumers by both interpreter and AOT.
- **Interpreter** beats CPython on tight lambda workloads thanks to flat-stack numeric/bool expression bytecode, unboxed int ranges and range-consumer fusion: fold-squares 12.46 ms vs CPython 41.9 ms (generator) / 71.2 ms (for loop); map+filter 4.04 ms vs 19.2 ms (listcomp); `sum(range)` 0.91 ms vs 20.5 ms; startup 0.6 ms vs 12.9 ms; file-IO 2.5 ms vs 20.1 ms.
- Remaining interpreter gap vs C/Rust is inherent (tree/VM dispatch per element); AOT is the path meant to compete with native code.

## Interpreted plan-graph overheads removed in this pass

- `Value::List`/`Value::Map` are `Arc`-shared, so node-to-node handoff and identifier reads clone a pointer instead of deep-copying lists (range-node plan: 51 → 18 ms; fold over list node: 72 → 20 ms).
- Interpreter fast loops for pure numeric/boolean lambdas in `map/filter/fold/all/any/find/find_index` (with fallback on non-int, overflow, `% 0`); direct closed-form `sum(range)` and direct range loops for `fold/map/filter/all/any/find/find_index(range(...))` without materializing the list.
- AOT compiles pure numeric/boolean lambda bodies to raw `i128` expressions with checked range fallback, and fuses `map(filter(range/list,...),...)`.
- All fast paths fall back to the generic path on overflow / non-int / divide-by-zero, verified by `numeric_fast_paths_preserve_interpreter_semantics_and_fall_back` (43 tests total).

## Known limits

- Integer overflow and non-exact division fall back to f64 silently (like JS number); exactness is guaranteed for i64-range integer arithmetic.
- Boxed `Value::List` is still 16 bytes/element with drop glue; generic (non-int) lists and non-arithmetic callbacks still pay that cost. Int-heavy paths now use 8-byte unboxed lists.
- Non-fused generic callbacks (non-arithmetic bodies) run inlined loops but still box `Value` per operation; no LLVM-level type specialization yet.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 interpreter | 2.5 ms | 1× |
| AIL-2 AOT binary | 2.0 ms | 1.27x |
| Python 3 | 20.1 ms | 8.01x |
| v0 AIL (Python tree-walk) | 74.2 ms | 29.61x |

Outputs compared equal (same JSON rows).
