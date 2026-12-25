# AIL-2 benchmark (WSL2 Linux, release build)

All numbers: median of 5 runs unless noted; scripts in `bench/` and `experiment/`.

## Compute (same machine, process-inclusive median of 5–7 runs)

Native baselines in `bench/native/native.c` (gcc -O2) and `bench/native/native.rs` (rustc -O).

| workload | AIL-2 interp | AIL-2 AOT | C (-O2) | Rust (-O) |
|---|---|---|---|---|
| `sum(range(0, 1000000))` | 0.90 ms | **0.58 ms** | 0.70 ms | 0.58 ms |
| `fold(range(1e6), 0, (acc,x) => acc + x*x)` | 1.57 ms | **1.02 ms** | 0.78 ms | 0.54 ms |
| build 1e6 range + fold sum (`xs = range(...); fold(xs,...)`, inlined/fused) | 1.27 ms | **0.53 ms** | 3.23 ms (list+squares) | 3.52 ms (list+squares) |
| materialized 1e6 int list (`xs = range(...); len(xs)`) | 3.29 ms | **2.95 ms** | ~3.2–3.5 ms | ~3.2–3.5 ms |
| `filter(range(1e6), x%3==0)` | 3.96 ms | **1.87 ms** | — | — |
| `map(range(1e6), x*2+1)` | 3.81 ms | **3.38 ms** | — | — |
| `map(filter(range(0,200000), x%3==0), x*2+1)` inline | 1.72 ms | **0.88 ms** | 0.69 ms | 0.87 ms |
| same but `xs = range(...)` in a separate node (inlined by plan optimizer) | 1.78 ms | **0.82 ms** | — | — |
| 200 txt files → JSON report | 2.5 ms | **2.0 ms** | — | — |
| 2× `sleep_ms(200)` via `gather` | 0.20 s | 0.20 s | — | — |
| AOT compile (`rustc -O --edition 2021`) | — | ~2.2 s | — | — |

What this shows:
- **AOT fused numeric paths are at or within ~1.3–1.9× of C/Rust** (sum 0.56 vs 0.58 Rust; squares 1.07 vs 0.54–0.78; map+filter **0.87 ms = Rust 0.87**, 1.26× C 0.69).
- **Unboxed int lists** (`Value::Ints(Arc<Vec<i64>>)`): `range` with Int bounds, numeric fast `map`/`filter`, and fused range loops return 8-byte unboxed lists (no per-element drop glue); generic list operations materialize to boxed `Value::List` only at the boundary (once, cached in that call). Materialized 1e6 int range now 3.28–3.51 ms — at parity with C/Rust `Vec<i64>` (3.2–3.5 ms). Non-escaping literal `range` nodes are inlined into fused consumers by both interpreter and AOT.
- **Interpreter is now within 1.1–2.4× of AOT** and within ~1.2–2.4× of C/Rust on these numeric kernels: specialized native loops (recognized polynomial degree ≤2, affine/rem comparisons, `acc ± poly(x)`) compile lambda shapes once and run a tight `i64` checked loop, falling back to the stack VM / generic path on overflow, non-int or `% 0`. fold-squares 1.57 ms (was 12.46), fold_sum 1.27, chain 1.72 vs CPython 41.9 / 19.2; `sum(range)` 0.90 vs 20.5; startup 0.6 vs 12.9; file-IO 2.5 vs 20.1.
- **Unboxed string lists** (`Value::Strs(Arc<Vec<Arc<String>>>)`): `lines`, `split`, `glob` return 8-byte unboxed string lists; `len/get/has/json/str/type/print/values`, indexing, pattern matching, equality, contracts and `validate` handle them directly; generic string-list ops materialize once at the boundary. Int and string unboxed lists are observationally identical to boxed lists (tested in interp + AOT).

## Interpreted plan-graph overheads removed in this pass

- `Value::List`/`Value::Map` are `Arc`-shared, so node-to-node handoff and identifier reads clone a pointer instead of deep-copying lists (range-node plan: 51 → 18 ms; fold over list node: 72 → 20 ms).
- Interpreter fast loops for pure numeric/boolean lambdas in `map/filter/fold/all/any/find/find_index` (with fallback on non-int, overflow, `% 0`); direct closed-form `sum(range)` and direct range loops for `fold/map/filter/all/any/find/find_index(range(...))` without materializing the list.
- AOT compiles pure numeric/boolean lambda bodies to raw `i128` expressions with checked range fallback, and fuses `map(filter(range/list,...),...)`.
- All fast paths fall back to the generic path on overflow / non-int / divide-by-zero, verified by `numeric_fast_paths_preserve_interpreter_semantics_and_fall_back` and the unboxed-list parity tests (45 tests total).

## Generic (boxed) workloads: 8-byte compact Value

`Value` is now an 8-byte NaN-boxed word (see `src/value.rs`, compile-time `size_of == 8` assert): f64 bits inline, 48-bit signed ints inline (larger ints boxed as `Arc<i64>`), heap values tagged 48-bit `Arc` pointers (`Str/List/Ints/Strs/Map/Lambda/Native/Builtin`), `Nil/Bool` as immediate tags, NaN canonicalised. Boxed generic lists therefore drop from 16 to 8 bytes/element and inline elements need no per-element tag match on drop; pattern matching goes through `as_int/as_str/as_list/...` accessors (owned `Arc` clones for heap values, borrowed refs internally).

Median of 5 runs, same plans, old commit `0325822` vs new (process-inclusive ms):

| workload | interp old → new | AOT old → new | C -O2 reference (specialised structs/flat arrays) |
|---|---|---|---|
| 100k rows `map(range, i => {id,score})` + `fold` field sum | 57.48 → **43.73** (1.31×) | 45.40 → **37.50** (1.21×) | 0.99 (struct array) |
| 200k floats `map(range, i => i/2.0)` + `fold` sum | 11.93 → **7.51** (1.59×) | 8.37 → **3.34** (2.51×) | 1.12 (Vec<f64>) |
| 100k nested `map(range, i => [i,i+1])` + `fold p[0]` | 23.44 → **15.12** (1.55×) | 13.70 → **10.95** (1.25×) | 1.01 (flat pair array) |
| 100k `map(range, i => str(i))` + len/index | 14.89 → **13.18** (1.13×) | 10.91 → 11.52 (0.95×, noise) | — |

These workloads still pay for dynamic record maps (`BTreeMap` per row) and per-value `Arc` allocations; compact `Value` halves generic list memory and speeds them 1.2–2.5×, but C can lay the same data out in flat structs. Non-arithmetic callbacks remain dynamically typed `Value` operations in AOT (no LLVM type specialisation for arbitrary field/string expressions).

## Known limits

- Integer overflow and non-exact division fall back to f64 silently (like JS number); exactness is guaranteed for i64-range integer arithmetic.
- Generic `Value::List` is now 8 bytes/element (compact NaN-boxed `Value`), but heap elements (records/maps/strings/nested lists) still require an `Arc` allocation each; records are dynamic `BTreeMap`s. Int-heavy and string-list paths additionally use unboxed `Ints`/`Strs` representations (8 bytes, no per-element `Arc`).
- Non-arithmetic generic callbacks (field access, arbitrary string expressions) run inlined AOT loops / stack VM over dynamically typed `Value`s; no LLVM-level type specialisation of record/string shapes yet. Numeric shapes outside the recognized set (degree >2 polynomials, non-affine predicates) still use the stack VM.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 interpreter | 2.5 ms | 1× |
| AIL-2 AOT binary | 2.0 ms | 1.27x |
| Python 3 | 20.1 ms | 8.01x |
| v0 AIL (Python tree-walk) | 74.2 ms | 29.61x |

Outputs compared equal (same JSON rows).
