# AIL-2 benchmark (WSL2 Linux, release build)

All numbers: median of 5 runs unless noted; scripts in `bench/` and `experiment/`.

## Compute (same machine, process-inclusive median of 5–7 runs)

Native baselines in `bench/native/native.c` (gcc -O2) and `bench/native/native.rs` (rustc -O).

| workload | AIL-2 interp | AIL-2 AOT | C (-O2) | Rust (-O) |
|---|---|---|---|---|
| `sum(range(0, 1000000))` | 0.9 ms | **0.54 ms** | 0.70 ms | 0.58 ms |
| `fold(range(1e6), 0, (acc,x) => acc + x*x)` | 14.4 ms | **1.08 ms** | 0.78 ms | 0.54 ms |
| build 1e6 int list + fold squares (`xs = range(...); fold(xs,...)`) | 14.3 ms | 13.95 ms | 3.23 ms | 3.52 ms |
| `map(filter(range(0,200000), x%3==0), x*2+1)` inline | 6.8 ms | **1.40 ms** | 0.69 ms | 0.87 ms |
| same but `xs = range(...)` in a separate node | 9.5 ms | 3.47 ms | — | — |
| 200 txt files → JSON report | 2.5 ms | **2.0 ms** | — | — |
| 2× `sleep_ms(200)` via `gather` | 0.20 s | 0.20 s | — | — |
| AOT compile (`rustc -O --edition 2021`) | — | ~2.2 s | — | — |

What this shows:
- **AOT fused numeric paths are within ~1.4–2.2× of C/Rust** (sum 0.54 vs 0.58 Rust; squares 1.08 vs 0.54–0.78; map+filter 1.40 vs 0.69–0.87).
- **Gap opens on Value lists and multi-node plans**: `Value` was shrunk 32 → 16 bytes (Arc-shared strings/lists/maps, thin `Arc<NativeFn>`, indexed builtin refs), cutting list build/scan 20.6 → 13.95 ms; still ~4× native `Vec<i64>` (3.2–3.5 ms) because each element is a 16-byte enum with drop glue + Arc payloads. Splitting `range` into its own node pays that list build.
- **Interpreter** now beats CPython on the tight lambda workloads thanks to fast numeric/bool expression loops and range-consumer fusion: fold-squares 14.4 ms vs CPython 41.9 ms (generator) / 71.2 ms (for loop); map+filter 6.8 ms vs 19.2 ms (listcomp); `sum(range)` 0.9 ms vs 20.5 ms; startup 0.6 ms vs 12.9 ms; file-IO 2.5 ms vs 20.1 ms.
- Remaining interpreter gap vs C/Rust is inherent (tree/VM dispatch per element); AOT is the path meant to compete with native code.

## Interpreted plan-graph overheads removed in this pass

- `Value::List`/`Value::Map` are `Arc`-shared, so node-to-node handoff and identifier reads clone a pointer instead of deep-copying lists (range-node plan: 51 → 18 ms; fold over list node: 72 → 20 ms).
- Interpreter fast loops for pure numeric/boolean lambdas in `map/filter/fold/all/any/find/find_index` (with fallback on non-int, overflow, `% 0`); direct closed-form `sum(range)` and direct range loops for `fold/map/filter/all/any/find/find_index(range(...))` without materializing the list.
- AOT compiles pure numeric/boolean lambda bodies to raw `i128` expressions with checked range fallback, and fuses `map(filter(range/list,...),...)`.
- All fast paths fall back to the generic path on overflow / non-int / divide-by-zero, verified by `numeric_fast_paths_preserve_interpreter_semantics_and_fall_back` (43 tests total).

## Known limits

- Integer overflow and non-exact division fall back to f64 silently (like JS number); exactness is guaranteed for i64-range integer arithmetic.
- Value enum is 16 bytes with drop glue; list construct/drop is the main remaining gap vs C/Rust (~4×). Next: tagged 8-byte values or unboxed numeric list representation.
- Non-fused generic callbacks (non-arithmetic bodies) run inlined loops but still box `Value` per operation; no LLVM-level type specialization yet.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 interpreter | 2.5 ms | 1× |
| AIL-2 AOT binary | 2.0 ms | 1.27x |
| Python 3 | 20.1 ms | 8.01x |
| v0 AIL (Python tree-walk) | 74.2 ms | 29.61x |

Outputs compared equal (same JSON rows).
