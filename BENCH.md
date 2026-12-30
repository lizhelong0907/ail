
## Large-plan AOT compile baseline (`bench/compile_bench.py`)

Reproducible synthetic large plan (deterministic): `python3 bench/compile_bench.py --helpers 120 --width 12 --runs 3 --keep /tmp/bench_step1 --json /tmp/bench_step1/result.json`.
Plan has 120 dependent helper lambdas in 12-wide layers plus one aggregate entry (128 lines / 29.7 KB AIL source);
the generated Rust is **1,186,999 bytes / 823 lines / 242 `.spawn(` closures / only 2 `fn` names (`run`, `main`) /
longest single line 23,581 chars** — everything is inlined into one giant `run()`.

Baseline (2026-12-27, WSL2 Linux, native x86_64, release `ail`, median of 3 runs; cold = fresh `AIL_CACHE_DIR` incl. 28 MB runtime rlib):

| metric | baseline |
|---|---|
| AOT build, cold cache | **81.49 s** |
| AOT build, warm runtime rlib cache | **36.66 s** |
| generated Rust | 1,186,999 B, 823 lines, 242 spawns, 2 fn, max line 23,581 |
| AOT binary size | 12,240,248 B |
| interpreter run | 17.1 ms |
| AOT run | 4.9 ms |
| Python equivalent run | 26.9 ms |
| output cross-check | `725656` (interp == AOT == Python) |

Real-project reference: the 3,000+-line Win32 GUI `auto.ail` (1.25 MB generated Rust, 178 spawn closures) took
**47–68 s** warm / **76+ s** cold cross-compiling to Windows via `rustc --target x86_64-pc-windows-gnu`.
The gap vs the small-program numbers in the table above is dominated by the monolithic `run()` function:
LLVM cannot split/codegen it in parallel.

### After Step 2 — per-node/per-layer function split (same command, same machine)

`ail build` now emits each expression node as a top-level `fn node_<i>(holes, deps...)`, each topological
layer as `fn layer_<i>(..., &mut __trace)` (parallel layers spawn closures calling `node_<i>`), mutual-recursion
groups as `group_<i>`. Redundant `Ok(...)?` wrappers around pure subexpressions are elided, and list/map
literals with >8 elements are built by sequential `Vec::push` instead of one huge `vec![...]` expression
(both avoid quadrature in LLVM's unwind-cleanup/ThinLTO work). The scheduler now also orders
`ffi_define_structs` before later FFI struct users in both interpreter and AOT (it is process-global state
that AIL dataflow does not model).

Reproduce: `python3 bench/compile_bench.py --helpers 120 --width 12 --runs 3 --keep /tmp/bench_step2 --json /tmp/bench_step2/result.json`.

| metric | before | after | change |
|---|---|---|---|
| AOT build, cold cache | 81.49 s | **44.60 s** | -45.3% |
| AOT build, warm runtime rlib cache (median of 3) | 36.66 s | **14.31 s** | **-61.0%** |
| generated Rust | 1,186,999 B / 823 lines / 242 spawns / 2 fn / max 23,581 | **617,012 B / 1,144 lines / 122 spawns / 141 fn / max 10,489** | — |
| AOT binary size | 12,240,248 B | 12,081,160 B | -1.3% |
| interpreter run | 17.1 ms | 18.4 ms | noise |
| AOT run (bench tool, 3-run median) | 4.9 ms | 6.7 ms | noise; 15-run direct median old 5.13 ms vs new 4.97 ms |
| Python equivalent run | 26.9 ms | 23.3 ms | noise |
| output cross-check | `725656` | `725656` | identical |

Warm AOT compile now scales linearly with plan size (measured with the same cached runtime rlib):
helpers=20 → 2.4 s, 40 → 4.6 s, 80 → 9.2 s, 120 → 14.4 s (was 3.2 / 6.3 / 13.7 s before the split for
20/40/80, i.e. the split removes the super-linear tail at 80+ helpers).

All numbers: median of 5 runs unless noted; scripts in `bench/` and `experiment/`.

## Compute (same machine, process-inclusive median of 5–7 runs)

Native baselines in `bench/native/native.c` (gcc -O2) and `bench/native/native.rs` (rustc -O).

| workload | AIL interp | AIL AOT | C (-O2) | Rust (-O) |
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
| AOT compile (`rustc -O --edition 2021`, cached runtime rlib) | — | ~0.7 s warm / ~21 s once (cold cache) | — | — |

What this shows:
- **AOT fused numeric paths are at or within ~1.3–1.9× of C/Rust** (sum 0.56 vs 0.58 Rust; squares 1.07 vs 0.54–0.78; map+filter **0.87 ms = Rust 0.87**, 1.26× C 0.69).
- **Unboxed int lists** (`Value::Ints(Arc<Vec<i64>>)`): `range` with Int bounds, numeric fast `map`/`filter`, and fused range loops return 8-byte unboxed lists (no per-element drop glue); generic list operations materialize to boxed `Value::List` only at the boundary (once, cached in that call). Materialized 1e6 int range now 3.28–3.51 ms — at parity with C/Rust `Vec<i64>` (3.2–3.5 ms). Non-escaping literal `range` nodes are inlined into fused consumers by both interpreter and AOT.
- **Interpreter is now within 1.1–2.4× of AOT** and within ~1.2–2.4× of C/Rust on these numeric kernels: specialized native loops (recognized polynomial degree ≤2, affine/rem comparisons, `acc ± poly(x)`) compile lambda shapes once and run a tight `i64` checked loop, falling back to the stack VM / generic path on overflow, non-int or `% 0`. fold-squares 1.57 ms (was 12.46), fold_sum 1.27, chain 1.72 vs CPython 41.9 / 19.2; `sum(range)` 0.90 vs 20.5; startup 0.6 vs 12.9; file-IO 2.5 vs 20.1.
- **Compact string tables** (`Value::Strs(Arc<StrsData>)`, contiguous data + offsets): `lines`, `split`, `glob` return 8-byte unboxed string lists; `len/get/has/json/str/type/print/values`, indexing, pattern matching, equality, contracts and `validate` handle them directly; generic string-list ops materialize once at the boundary. Int and string unboxed lists are observationally identical to boxed lists (tested in interp + AOT).

## Interpreted plan-graph overheads removed in this pass

- `Value::List`/`Value::Map` are `Arc`-shared, so node-to-node handoff and identifier reads clone a pointer instead of deep-copying lists (range-node plan: 51 → 18 ms; fold over list node: 72 → 20 ms).
- Interpreter fast loops for pure numeric/boolean lambdas in `map/filter/fold/all/any/find/find_index` (with fallback on non-int, overflow, `% 0`); direct closed-form `sum(range)` and direct range loops for `fold/map/filter/all/any/find/find_index(range(...))` without materializing the list.
- **AOT runtime is a cached rlib** (`~/.cache/ail/librt_<hash>.rlib`, override dir with `AIL_CACHE_DIR`): the 24k-line embedded runtime is compiled once per runtime hash, then each `ail build` only compiles the generated program (~0.7 s vs ~21 s cold). Full 83-test suite time dropped 350 s → 120 s with no runtime difference.
- **Hot builtins in AOT** (`vec_*`/`dict_*`/`buf_*`/`net_read*`/`net_write`) emit `eval::rt::hot1/2/3(name, args…)` — direct stdlib dispatch over a stack array, no `Vec<Value>` allocation.
- AOT compiles pure numeric/boolean lambda bodies to raw `i128` expressions with checked range fallback, and fuses `map(filter(range/list,...),...)`.
- All fast paths fall back to the generic path on overflow / non-int / divide-by-zero, verified by `numeric_fast_paths_preserve_interpreter_semantics_and_fall_back` and the unboxed-list and table parity tests (51 tests total).

## Generic workloads: compact Value + inline small containers + map/fold fusion

`Value` is an 8-byte NaN-boxed word (`size_of == 8` assert): f64 bits inline, 48-bit signed ints inline (bigger boxed), heap values as tagged 48-bit `Arc` pointers, `Nil/Bool` immediate tags, NaN canonicalised. Generic containers: `Value::List` uses `ListData` (small lists ≤4 stored inline in the `Arc`, no separate `Vec` allocation); `Value::Map` uses `MapData` (≤4 fields inline, keys are `Arc<String>` interned once per plan literal / AOT `OnceLock` static, no per-record `String`/`BTreeMap` allocation); `Value::Floats(Arc<Vec<f64>>)` is an unboxed float list, `Value::Strs` is a contiguous `String` buffer + offset table, and `Value::Recs` stores fixed-schema record rows as a sorted schema + one flat `Vec<Value>` and `Value::Matrix` stores fixed-width nested list rows flat (one `Arc` per whole table; matrix tag uses nonzero payload under `0xFFF0`, leaving `-inf` payload 0). VM `Op::Map/Op::List` construct these directly without intermediate `BTreeMap`/`Vec`; AOT caches string literals and constant-key indexing, and `map(range, i => {...})` / `map(range, i => [...])` build `Recs`/`Matrix` tables directly with a shared `OnceLock` schema.

Plan optimizer now also inlines single-use pure `map` nodes, fuses `fold(map(src, f), init, g)` into `fold(src, init, (acc,x) => g[p := f(x)])`, and simplifies constant projections (`[a,b][0] → a`, `{k:v}["k"] → v`). For map→fold pipelines the intermediate list is never built.

Median of 5–7 runs, process-inclusive ms (C -O2 reference builds flat arrays/structs and folds):

| workload | interp old → new | AOT old → new | C -O2 reference |
|---|---|---|---|
| 100k rows `map(range, i => {id,score})` + `fold` field sum | 57.48 → **2.38** | 45.40 → **0.67** | 0.99 (struct array) |
| 200k floats `map(range, i => i/2.0)` + `fold` sum | 11.93 → **1.74** | 8.37 → **1.30** | 1.12 (Vec<f64>) |
| 100k nested `map(range, i => [i,i+1])` + `fold p[0]` | 23.44 → **0.92** | 13.70 → **0.59** | 1.01 (flat pair array) |
| 100k `map(range, i => str(i))` + len/index | 14.89 → **2.67** | 10.91 → **2.07** | 5.06 (malloc + snprintf per item) |
| 100k rows used by fold + len/index (multi-use map) | 22.30 → **3.09** | 16.16 → **2.18** | 0.99 |
| 100k nested used by fold + len/index (multi-use map) | 14.49 → **2.83** | 10.93 → **2.11** | 1.01 |
| build only 100k records (no fusion) | 34.98 → **3.00** | 29.87 → **1.80** | 0.99 |
| build only 100k nested pairs (no fusion) | 10.18 → **2.56** | 7.92 → **1.49** | 1.01 |

Map→fold rows/nested/floats now match or beat the C flat-array reference because fusion eliminates the intermediate list and projection simplification reduces field/index access to arithmetic. When a pure `map` node is also consumed elsewhere (`fold(rows, ...)` + `len`/indexing), the optimizer fuses a cloned map into the fold while keeping the map node for the other consumers, so the fold never materializes rows: 16.2→2.2 ms AOT / 22.3→3.1 ms interp. Unfused `map(range, record literal)` / `map(range, list literal)` builds are now single flat table allocations (`Recs`/`Matrix`) at 1.5–1.8× C's flat array instead of one `Arc` per row. String lists (`lines`/`split`/`glob`/`map(range, str)`) now use a contiguous `StrsData` table (one string buffer + offsets `Vec`, instead of one `Arc` per string); `map(range, i => str(expr))` and concatenation templates (`"item-" + str(i)`) are built directly in both interpreter and AOT: 2.07/2.60 ms AOT for 100k (vs 11.0 ms before), faster than the malloc/snprintf C reference. Arbitrary shapes outside the literal-record/list/str range builders still allocate per element. Compact `Value` alone (before the fusion pass) already sped these workloads 1.2–2.5×.

## `map(list, x => {field: ...})` flat-table path + Recs column fold (2026-12-30)

`map(xs, x => {k: expr, ...})` with a literal record body now compiles each field once and fills
one flat `Recs` table (sorted keys, no per-element map allocation); `fold(rows, init, (acc, r) =>
acc <op> r["field"])` over a `Recs` table folds the column directly instead of materialising rows.
Other `fold`/list consumers fall back to the existing materialised path.

Workload (`/tmp/perf1.ail`, WSL2 Linux release build; `xs = map(range(0, 1000000), i => str(i))`,
`rows = map(xs, s => {v: s, n: len(s)})`, `total = fold(rows, 0, (acc, r) => acc + r["n"])`, answer 5888890):

| | before | after |
|---|---:|---:|
| interpreter, whole plan (`ail run`) | 0.44 s | **0.24 s** |
| AOT binary, whole plan | 0.26 s | **0.24 s** |
| node `rows` (interpreter trace) | 292 ms | 222 ms |
| node `total` (interpreter trace) | 90 ms | **2 ms** |

## Event loop (`poll_*` + non-blocking sockets)

Single AIL thread, non-blocking listener + `poll_wait` + `net_accept`/`net_read`/`net_write`, Python
`asyncio` client opening 1000 concurrent connections echoing 512 bytes each: interpreter 1272 ms
(785 conn/s), AOT 1475 ms (677 conn/s — client/TCP setup dominates). 50 concurrent clients: 24 ms.
2M+ `poll_wait` events/s capacity is syscall-bound; per event cost is one record + list allocation.

## Control-flow loop (`loop_while`)

Cooperative cancellation adds one `wrapping_add` + mask test per iteration in the fast loops and a
thread-local token check every 256 iterations: 20M-iteration scalar AOT loop = 30 ms wall including
process start (~1.3 ns/iter, was ~1.1 ns/iter).

Median of 7 runs, process-inclusive ms, 1e6 iterations.

| loop | AOT before | AOT now | interpreter |
|---|---|---|---|
| scalar `loop_while(0, i => i < 1e6, i => i + 1)` | 16.5 ms (inlined) / 158 ms (builtin) | **1–2 ms** (i128 register / affine fast path) | **~2–3 ms** (affine register loop; was 27 ms in the int stack path, 76 ms generic) |
| tuple state `loop_while([a, i], s => s[1] < 1e6, s => [s[0] + s[1] % 7, s[1] + 1])` | 158 ms (builtin) / 110 ms (1 list per iteration) | **5–7 ms** (state unboxed into i128 registers `__lwv0..`; outer node bounds snapshotted into registers before the loop, non-int values fall back) | **~23 ms** (i128 register-program loop; was 270 ms generic) |
| nested fixed-shape list state `loop_while([[0,0],[0,0]], s => s[0][0] < 2e5, s => [[s[0][0]+1, (s[0][1]+s[0][0])%7], s[1]])` | 36 ms AOT / 77 ms interp | **2–4 ms** (flattened into flat i128 registers; row alias `s[k]` copied slot-wise) | **5–6 ms** (same flattened register tight loop; was 77 ms with per-iteration nested list allocation) |
| nested fixed-shape mixed state `loop_while([[0.0,1.0],[2.0,3.0]], s => s[0][0] < 2e5, s => [[s[0][0]+1.0, s[0][1]+s[1][0]*0.25], [s[1][0]+0.5, s[1][1]+1.0]])` (+ bool/int row-alias loop) | 53 ms AOT / 104 ms interp (generic, one nested list per iteration) | **~1 ms** (flattened registers with typed i128/f64/bool slots; row aliases kind-checked) | **~9 ms** (same flattened typed-register program; was 104 ms) |
| list state with non-int / nested fields | 158 ms (builtin) | 110–210 ms (Value-bound: one list per iteration) | 207 ms |
| `when` in loop body: bind `when s[1] + 1 { j => j }` (200k) | 18–20 ms (VM) | **<1 ms** (arm compiled into the i128 register loop, no per-iteration `BTreeMap`) | 57–62 ms |
| `when` in loop body: bool literal `when true { true => …, _ => … }` (200k) | 16–18 ms (VM) | **<1 ms** | 50–57 ms |
| `when` with `vec_push` side effect (200k) | 59 ms (VM) | **9–10 ms** (single hot builtin call compiled into the register loop; pure parts pre-evaluated, fallback resumes from current state so side effects never replay) | **19–21 ms** (was 66–74 ms; same side-call fast path in the interpreter, generic continuation from the current state on bailout) |
| interpreter `loop_while` pure-int/mini-`when` loops (200k) | — | — | **4–11 ms** (was 50–74 ms; same register-program fast path as AOT, generic fallback on overflow/`% 0`/unsupported shapes) |
| string-accumulator loop `loop_while("", s => len(s) < 5e6, s => s + "x")` | O(n²) generic path: 545 ms for just 100k appends (extrapolates to >25 s at 5M) | **13 ms** for 5M appends (~380 MB/s; interp and AOT identical, iteration count computed from the length bound into one growing buffer) | **13 ms** (was 723 ms for 100k appends) |
| `loop_while("", s => len(s) < 100k, s => s + str(len(s) * 0 + 1))` (generic path, state-dependent chunk) | — | — | 545 ms (interp) / 723 ms (AOT) — still O(n²), use `buf_new`/`buf_push` handles or an outer-only chunk for linear time |
| `when dict_set(d, "k" + str(i), v)` (100k) | — | **35–38 ms** vs 58 ms VM (string-expr + pure-int arg compiled into the call; arg failures bail to the state at iteration start) | **36 ms** vs 79 ms VM (same fast path in the interpreter: `LfArg::Str` pieces) |

AOT inlines literal-lambda `loop_while` into a native Rust `loop`; pure-int cond/body shapes run as an i128
register loop with checked overflow → fallback. Fixed-length int list states (`[a, b, ...]`, 1..=8 elements,
indexing `s[k]` only) are unboxed into `__lwv0..` i128 registers, so two/three-variable accumulator loops
never allocate a list per iteration. Fixed-shape nested scalar list states (`[[a, b], [c, d]]`, up to 4×4/12
slots, int/float/bool or mixed, including unchanged-row aliases `s[1]`) are flattened the same way in both
AOT (`NcCtx` nested indexing with typed i128/f64/bool slots) and the interpreter typed register loop
(flattened int shapes use `try_lw_fast_tight`, mixed/float shapes use the typed `NVal` path); scalar affine loops (`i < B`, `i + K`)
compile to a direct predicate + checked-affine tight loop. Overflow, `% 0`, non-scalar elements, dynamic
shapes and unsupported bodies fall back to the generic path with identical results. `when` expressions made of wildcard / untyped bind / literal arms
(plus guards and nested `when`) are compiled directly into the i128 register loop; list/map/typed-bind
patterns fall back to the generic path. A loop body containing exactly one `when <hot builtin>(args) { _ => expr }`
(`vec_push`/`dict_set`/`vec_set`/…) with state/outer/literal args keeps the whole loop in registers: pure
expressions (including the arm body) are evaluated before the call, and any bailout (overflow, `% 0`, call
error) hands the generic loop the state at the start of the failed iteration — completed iterations' side
effects are never replayed. Other list/record states, non-int inits, `stop()`/`continue()` bodies
and index shapes the compiler cannot see statically fall back to the generic loop. Large loops that call
builtins (`vec_push`/`dict_set`) run through the VM in AOT (~90–200 ns/iter) but build containers in O(n)
(see `vec_*`/`dict_*` handles in `docs/STDLIB.md`); scalar dataflow loops stay in registers.

## Map-state loop_while register fast path

Fixed-shape scalar-int map state `loop_while({i: 0, a: 1, b: 2}, ...)` is unboxed into i128 registers in
both the interpreter (`try_lw_fast_map`) and AOT inline loop (map keys sorted into `__lwv0..`), with
top-level `let` chains in the body compiled to extra per-iteration registers (`__lwlN`). Any non-int field,
key mismatch, overflow or unsupported expression falls back to the generic loop, so semantics are identical.

| loop | before (interp / AOT) | after (interp / AOT) |
|---|---|---|
| 2M iters, 5 map fields `{i,a,b,c,d}`, direct map literal | 1.05 s / 0.37 s | **0.10 s / 0.027 s** |
| 2M iters, 3 map fields with two top-level `let`s | 1.05 s / 0.37 s | **0.074 s / 0.014 s** |

## Known limits

- Integer overflow and non-exact division fall back to f64 silently (like JS number); exactness is guaranteed for i64-range integer arithmetic.
- Generic list elements are now 8 bytes (compact NaN-boxed `Value`), and small lists/records stay inline in their `Arc` (no `Vec`/`BTreeMap` heap object). Large maps use a sorted `Vec` entries fallback; arbitrary unfused list/record construction still allocates one `Arc` per value, while `map(range, i => record literal)` / `map(range, i => list literal)` produces flat `Recs`/`Matrix` tables (one allocation for the whole table). Int/string/float hot paths additionally use unboxed `Ints`/`Strs`/`Floats` (8 bytes/element, no per-element `Arc`).
- Non-arithmetic generic callbacks outside fused map→fold shapes (arbitrary field/string expressions over materialised lists) run inlined AOT loops / stack VM over dynamic `Value`s; no LLVM-level type specialisation of record/string shapes yet. Numeric shapes outside the recognised set (degree >2 polynomials, non-affine predicates) still use the stack VM.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL interpreter | 2.5 ms | 1× |
| AIL AOT binary | 2.0 ms | 1.27x |
| Python 3 | 20.1 ms | 8.01x |
| v0 AIL (Python tree-walk) | 74.2 ms | 29.61x |

Outputs compared equal (same JSON rows).

## AES-GCM / AES-CBC (x86_64 AES-NI + PCLMULQDQ)

Pure-Rust software AES (byte-oriented SBOX/MixColumns) + GHASH (128-iteration bitwise multiply) vs
the runtime-detected AES-NI/PCLMULQDQ path (`src/aesni.rs`: 4-way interleaved AES-CTR, CLMUL GHASH
with bit-reversed phi-domain chaining, equivalent-inverse-cipher AES-CBC decrypt). Same binary,
switched with `AIL_NO_AESNI=1`. 1 MiB payload, 16× AES-128-GCM (AAD `"hdr"`, 12-byte nonce) or
8× AES-CBC, measured in AIL with `now_ms()` around a `seq([...])` chain:

| operation | software | AES-NI + PCLMULQDQ | speedup |
|---|---|---|---|
| AES-128-GCM encrypt (16 MiB total) | 284 ms (~56 MB/s) | **10 ms (~1.6 GB/s)** | 28× |
| AES-128-GCM decrypt (16 MiB total) | 285 ms (~56 MB/s) | **10 ms (~1.6 GB/s)** | 28× |
| AES-CBC encrypt (8 MiB total) | 63 ms (~127 MB/s) | **5 ms (~1.6 GB/s)** | 12× |
| AES-CBC decrypt (8 MiB total) | 140 ms (~57 MB/s) | **1 ms (>1.6 GB/s, timer floor)** | >100× |

Numbers include the builtin call + `Vec` copy of the result. The TLS 1.3/1.2 record layer
(`aes_gcm_encrypt_raw` / `aes_gcm_decrypt_raw`) and the `aes_gcm_*` / `aes_cbc_*` builtins all go
through these fast paths, so bulk TLS throughput improves by the same factor. Correctness:
`aesni_matches_software_aes_gcm_cbc` cross-checks CTR/GHASH/CBC against the software reference for
16/24/32-byte keys and lengths 0..1000 plus NIST GCM test vectors 1 & 3. `AIL_NO_AESNI=1`
forces the software path (used by the benchmark and available as a diagnostic escape hatch).

## Float loop state (scalar float / float-tuple registers)

`loop_while` state that is a float scalar or a fixed list of floats is unboxed into f64 registers
in both the interpreter (`try_lw_fast_float`: `FfOp` stack program, pure arithmetic + comparisons +
`&&`/`||`/`!`) and AOT (`FcCtx` templates emitting an f64 register loop). The comparison is a
50M-iteration float-tuple loop `loop_while([1.5, 0.0], p => p[1] < 50000000, p => [p[0] + p[1] / 7,
p[1] + 1])` against a body that cannot take the fast path (`sqrt(p[1])` instead of `p[1] / 7`, same
iteration count, generic inlined loop):

| runtime | generic loop | float register loop | speedup |
|---|---|---|---|
| interpreter | 18.05 s | **1.38 s** | 13× |
| AOT binary | 8.41 s | **0.28 s** | 30× |

AOT is now ~180M iterations/s for a two-register float state.

Mixed int/float/bool tuple state (`[1.5, 0]`) is also unboxed into per-slot i128 / f64 / bool
registers (interpreter typed slot compiler + AOT `NcCtx` mixed template, 50M-iteration
`loop_while([1.5, 0], p => p[1] < 50000000, p => [p[0] + p[1] % 7 * 0.1, p[1] + 1])`):

| runtime | generic loop (`sqrt(p[1] % 7)` body) | mixed register loop | speedup |
|---|---|---|---|
| interpreter | 17.55 s | **2.29 s** | 7.7× |
| AOT binary | 6.47 s | **0.38 s** | 17× |

Semantics match the generic loop: int slots stay exact i128 counters (checked i64 range; overflow
bails to generic which promotes to float), int/int `%` stays int, mixed arithmetic converts ints
to f64, int/int `==`/`!=` are exact, relational comparisons use f64 like `eval_binary`, and
numbers are always truthy (`!0` is false, `loop_while(0.0, x => x, ...)` loops until cancelled).
Outer captures in mixed AOT loops, non-literal init lists, `when` in the body, int/int `/`, and
division/modulo by zero fall back to the generic loop with identical results. Interpreter and AOT
return identical values (parity checked in `float_loop_fast_path_matches_generic`).

## SHA-256 (x86 SHA-NI)

Portable SHA-256 (byte-oriented schedule/compression in `stdlib.rs`) vs the runtime-detected
SHA-NI path (`src/sha256ni.rs`: `sha256rnds2` + `sha256msg1`/`sha256msg2` message schedule, state
held in reversed-lane X=[F,E,B,A]/Y=[H,G,D,C] registers, padding added without copying the whole
message). Same binary, switched with `AIL_NO_SHANI=1`. 1 MiB payload hashed 1024 times (1 GiB
total) via `map(range(1024), i => sha256(big))`:

| runtime | portable | SHA-NI | speedup |
|---|---|---|---|
| interpreter | 3.51 s (~290 MB/s) | **0.57 s (~1.8 GB/s)** | 6.2× |
| AOT binary | 5.98 s (~170 MB/s) | **0.61 s (~1.7 GB/s)** | 9.8× |

Numbers include the 1 MiB file read once and building the 1024-element result list. The builtin
`sha256`, `hmac_sha256`, `pbkdf2_hmac("sha256", ...)` and TLS 1.2/1.3 transcript hashing all go
through `sha256_bytes`, so TLS handshake throughput improves too. Correctness:
`sha256ni_matches_software_sha256` cross-checks 33 lengths (0..200 000 bytes) plus NIST CAVS
vectors; `sha256_ni_hardware_path_matches_software_vectors` checks builtin/HMAC outputs in
interpreter and AOT with and without `AIL_NO_SHANI=1`.

## X25519 / Ed25519 field arithmetic (5×51-bit limbs)

The curve25519 field element `XGf` was rewritten from TweetNaCl-style 16×16-bit `i64` limbs to five
little-endian 51-bit `u64` limbs (`XMASK51`, loose reduction, `u128` products) and all field helpers
(`x_sel25519`, `x_pack25519`, `x_unpack25519`, `x_add`, `x_sub`, `x_mul`, `x_sq`, `x_inv`) plus every
X25519/Ed25519 caller were updated. Constants: `a24 = 121665`, `2p` sub limbs
`0x000f_ffff_ffff_ffda` / `0x000f_ffff_ffff_fffe`, subtraction/conditional-swap masks widened to `u64`.
Correctness: RFC 7748 X25519 vectors and RFC 8032 Ed25519 sign/verify vectors in
`self_hosted_ssh_and_sftp_module_works` still match exactly (interp + AOT).

| benchmark (interpreter) | 16-bit limbs | 5×51-bit limbs | speedup |
|---|---|---|---|
| `x25519` 500 calls | 138.5 s (277 ms/call) | **18.5 s (37 ms/call)** | 7.5× |
| `ed25519_verify` 100 calls | 105.1 s (1.05 s/call) | **18.1 s (181 ms/call)** | 5.8× |

Remaining gaps: X25519/Ed25519 are still portable Rust field arithmetic (no AVX2/BMI2 assembly);
SHA-512 is optimized scalar (no x86 SHA-512 instruction exists; single-stream rounds are latency-bound).

## ChaCha20 / Poly1305 (x86 AVX2)

Portable scalar ChaCha20/Poly1305 vs the AVX2 paths (`src/chacha.rs`), switched with
`AIL_NO_CHACHA_AVX2=1`. 1 MiB payload (`read_bytes`), same binary:

- ChaCha20: 8 blocks in parallel, 16 ymm state vectors, byte-shuffle rot16/rot8, scalar lane scatter.
- Poly1305: 8-block AVX2 path using 26-bit limbs (`vpmuludq` on 4×u64 lanes), precomputed powers
  r^1..r^8, two 4-lane groups per 128-byte iteration (`h` folded into lane 0 of the first group)
  with one horizontal sum + carry reduction per 128 bytes; 4-block groups for the remaining
  64..127 bytes; the 44-bit donna64 scalar path handles the final <64-byte tail and finalization.
- SHA-512: optimized scalar `sha512_compress` (direct chunk processing without copying the message,
  16-word ring message schedule interleaved into 8-round unrolled groups, all 80 rounds unrolled,
  stack padding for the 0x80 + 128-bit length suffix); SHA-384 shares the same core. No x86
  SHA-512 instruction exists, so single-stream speed is limited by the round dependency chain.

| benchmark (64 × 1 MiB, interpreter) | scalar | optimized | speedup |
|---|---|---|---|
| raw `chacha20_xor`, 256 × 1 MiB (interp & AOT) | 0.46 s (~570 MB/s) | **0.11 s (~3.1 GB/s)** | ~5× (net of ~30 ms startup: 5.4×) |
| Poly1305 (`poly1305(key, d)`), 64 × 1 MiB | 29–31 ms (~2.2 GB/s) | **17–20 ms (~3.6 GB/s)** | ~1.6× |
| AEAD encrypt, 64 × 1 MiB | 153–157 ms | **51–54 ms** | ~3× |
| AEAD decrypt, 64 × 1 MiB | 153–159 ms | **50–52 ms** | ~3× |
| SHA-512 (`sha512(d)`), 64 × 1 MiB | 141–148 ms (~450 MB/s) | **98–109 ms (~620–680 MB/s)** | ~1.4–1.5× |

Correctness: RFC 8439 §2.3.2 block, §2.4.2 encryption, §2.5.2 Poly1305 and §2.8.2 AEAD vectors in
`chacha::tests::rfc8439_vectors`; `chacha20_avx2_matches_scalar` (lengths 0..20 000, counter wrap);
`chacha::tests::poly1305_avx2_matches_scalar` (lengths 0..8999 crossing 16/64/128-byte boundaries
and RFC vector); integration `poly1305_avx2_and_sha512_vectors_match_interp_and_aot` pins external
Poly1305 tags for lengths 0..5000 and SHA-512 digests across the 111/112/127/128/239/240-byte
padding boundaries in interpreter + AOT, with and without `AIL_NO_CHACHA_AVX2=1`, plus a 70 KB
AEAD roundtrip.

## Interpreter register-loop optimization + tensor graph (Step 5)

Reproduce: `python3 bench/loop_bench.py --bin target/release/ail --runs 7 --aot --json out.json`
(each case is a fresh process; process-inclusive ms, median of 7 interp runs / 5 AOT runs on the same
host; baseline is commit `90c5d67` built with the same toolchain).

| loop workload | interp before (90c5d67) | interp after | AOT after |
|---|---:|---:|---:|
| scalar `loop_while(0, i => i < 1e6, i => i + 1)` | 3.34 ms | **3.31 ms** | 2.66 ms |
| tuple state `[a, i]` 1e6 | 27.84 ms | **20.07 ms** (-28%) | 8.32 ms |
| nested fixed-shape int `[[a,b],[c,d]]` 200k | 7.63 ms | **6.06 ms** (-21%) | 3.73 ms |
| nested fixed-shape mixed float/int 200k | 9.47 ms | 9.38 ms | 1.18 ms |
| `when` bind body 200k | 8.19 ms | **6.71 ms** (-18%) | 1.36 ms |
| `when` bool literal body 200k | 7.53 ms | **6.75 ms** (-10%) | 1.37 ms |
| `vec_push` half of tuple body 200k | 24.45 ms | **20.81 ms** (-15%) | 11.49 ms |

Changes: operand stacks in the interpreter register program (`lexec`), numeric expression evaluator
(`eval_num_expr`), and tight-loop next-state buffer use `MaybeUninit` write-before-read instead of
zeroing 16/32 slots per condition/body call; `eval_num_expr` switched its checked arithmetic to i64
(overflow, `% 0` and `i64::MIN % -1` still bail to the generic path with identical AIL semantics).
Nested mixed AOT remains much faster (flattened typed native registers); interpreter int loops are now
within ~1.4–2.4× of AOT on the tuple/nested-int workloads.

Tensor graph (pure AIL, `std/tensor.ail`): XOR MLP 2-4-2 (4 samples, 250 Adam steps, tanh + softmax CE)
= **275.6 ms** interpreter / **57.7 ms** AOT (warm cached runtime build; identical loss 0.0001276);
gradient checks vs finite differences max error ≤ 2e-8; OpenCL probe reports CPU fallback (no device).


## Step 6 robustness verification (no performance change)
- `crypto_malformed_inputs_and_tls_garbage_return_structured_errors` exercises ~2000 deterministic
  malformed crypto inputs (AES-GCM/CBC, ChaCha20/Poly1305, X25519 low-order peer, Ed25519, ECDSA
  P-256/P-521, RSA, hex/base64) plus a local malformed-TLS-record TCP server; every call yields a
  structured `E_*` / boolean failure with no panic, interp and AOT outputs match. The test takes ~32.5 s
  wall clock including one AOT build (not a hot-path benchmark).
- `experiment/eval_v7.py` real run (2 models × 8 tasks, up to 3 attempts): 12/16 passed, completion
  tokens 49,233 (deepseek-flash) + 30,241 (kimi-k2.7-code); see `experiment/RESULTS_V7.md`.
