# Changelog

## 0.1.0 — AIL-2 prototype

### Core language
- Plan-graph execution: `name [: contract] = expr` nodes, dependency inference, parallel layers on OS threads, pure dataflow effect ordering.
- Contracts: `number string bool nil list<T> map<K,V> record{...} T? T | U`, static primitive-kind checks at `ail2 check` time.
- Holes: `?{T}` resolved via `--holes` or `--resolve-cmd` (JSON `{value, confidence, source}` supported; provenance recorded in `--trace`).
- Pattern dispatch `when` with guards, list/map destructuring, typed bindings, nested `when`; no `if`/`while`.
- Lambdas `x => e`, `(a, b) => e`, `fn() => e`; anonymous sink nodes; `use "file.ail2"` imports.
- Exact i64 integer arithmetic with checked overflow fallback to f64; JSON ints stay exact.
- Direct recursion in lambda nodes (`fact = n => ... fact(n-1)`); `attempt(thunk, handler)` error recovery with `{code, msg, node}` maps.
- `and/or/not` aliases; structured JSON errors with line/column and did-you-mean; `E_EFFECT` static checks for write/write, read/write and glob-directory conflicts.

### Performance
- Unboxed record tables and matrices: `Value::Recs` (sorted schema + flat `Vec<Value>`, one `Arc` for the whole table) and `Value::Matrix` (fixed-width nested rows flat; matrix tag uses nonzero payload under `0xFFF0`, keeping `-inf` sentinel payload 0). Interpreter/AOT `map(range, i => {fields})` and `map(range, i => [items])` build tables directly (AOT shares schema via `OnceLock`); hot builtins (`len/get/has/values/json/str/type/print`), indexing, pattern matching, equality, contracts and `validate` handle them; generic ops materialize lazily. Unfused 100k record build 18.0→3.00 ms interp / 9.71→1.80 ms AOT (C 0.99); nested pairs 11.45→2.56 / 6.73→1.49 ms (C 1.01). 49 tests.
- Unboxed `Value::Floats(Arc<Vec<f64>>)` with interpreter/AOT float fast paths (`map`/`fold`/`sum`/`min`/`max`/indexing/JSON/display/pattern/contracts), float division/modulo zero checks preserved; 200k float map+fold 11.93→1.74 ms interp, 8.37→1.30 ms AOT (C 1.12).
- Compact inline containers: `ListData` small lists (≤4) stored inline in the `Arc`; `MapData` small records (≤4) inline with `Arc<String>` keys interned once per literal (and AOT `OnceLock` statics); `Value::record1..4`/`list1..4` avoid intermediate `Vec`; AOT caches string literals and constant-key indexing (`index_str`/`index_int`); VM `Op::Map`/`Op::List` build compact values directly.
- Plan optimizer (`optimize_plan`): inline single-use pure `map` nodes, fuse `fold(map(src,f), init, g)` via capture-avoiding substitution, simplify constant list/record projections. Rows map+fold 45.4→0.67 ms AOT (C 0.99), nested pairs 13.7→0.59 ms (C 1.01), interp 2.38/0.92 ms; unfused 100k record build 29.9→9.71 ms AOT.
- **8-byte compact Value**: NaN-boxed 64-bit representation (`size_of::<Value>() == 8`, compile-time assert). f64 inline, 48-bit signed ints inline (larger boxed as `Arc<i64>`), heap values as tagged 48-bit `Arc` pointers, `Nil/Bool` tags, NaN canonicalised. All pattern matches migrated to accessor methods (`as_int/as_str/as_list/...`); AOT templates updated; generated runtime includes the same representation. Generic boxed lists halve to 8 bytes/element and inline elements drop without tag dispatch. Generic workloads improved 1.2–2.5× (rows 57→44 ms interp / 45→38 ms AOT; floats 12→7.5 / 8.4→3.3; nested 23→15 / 13.7→11.0). 46 tests.
- Interpreter specialized native loops: `map/filter/fold/all/any/find/find_index` over `range(...)` and unboxed `Ints` recognize degree-≤2 polynomials, affine/remainder comparisons and `acc ± poly(x)` shapes and execute tight `i64` checked loops (fallback to stack VM/generic on overflow/non-int/`% 0`). Fold-squares 12.46 → 1.57 ms, fold-sum 8.02 → 1.27 ms, map 1m 13.16 → 3.81 ms, filter 1m 12.48 → 3.96 ms, chain 4.04 → 1.72 ms.
- Unboxed string lists `Value::Strs(Arc<Vec<Arc<String>>>)` returned by `lines/split/glob`, with direct `len/get/has/values/json/str/type/print`, indexing, patterns, equality, contracts and `validate`; materialized lazily for generic ops.
- Unboxed int lists: `Value::Ints(Arc<Vec<i64>>)` produced by `range` (Int bounds), numeric fast `map`/`filter`, fused range paths; handled natively by hot builtins and materialized lazily for generic list ops. Materialized 1e6 int range 3.28–3.51 ms (parity with C/Rust `Vec<i64>`); AOT map+filter chain 0.87 ms (= Rust, 1.26× C).
- Flat-stack bytecode evaluator for numeric/boolean lambda fast paths (replaces recursive AST evaluation); literal range nodes inlined into fused consumers in both interpreter and AOT (non-escaping `xs = range(0,N)` disappears); unsafe preallocated fill for `range` (1e6 list build 12.8 → 6.8–7.8 ms).
- Interpreter fold-squares 11.75 ms (CPython 41.9 ms), map+filter 4.5 ms (CPython 19.2 ms); AOT fused paths 1.3–1.9× of C/Rust.
- `Value` compacted 32 → 16 bytes: Arc-shared strings/builtins, thin `Arc<NativeFn>`; list build+scan 20.6 → 13.95 ms for 1e6 ints (still ~4× native `Vec<i64>`).
- `Value::List` / `Value::Map` are `Arc`-shared (node handoff and identifier reads are pointer clones; range-node plan 51 → 18 ms, fold over list node 72 → 20 ms).
- Interpreter fast paths for pure numeric/boolean lambdas in `map/filter/fold/all/any/find/find_index`, plus closed-form `sum(range)` and direct range loops for `map/filter/fold/all/any/find/find_index(range(...))` without building the range list; safe fallback on non-int/overflow/`% 0`.
- AOT compiles pure numeric/boolean lambda bodies to raw `i128` expressions with checked fallback and fuses `map(filter(...))`; C/Rust baseline harness in `bench/native/`.

### Runtime & stdlib
- **Stdlib expansion (`src/stdlib.rs`, embedded in AOT, shared by interpreter and AOT)**: pure-Rust regex engine (`re_test/re_find/re_find_all/re_match/re_replace/re_split`, groups/backrefs/lazy quantifiers/2M-step budget); UTC dates (`date_parse/date_format/date_parts/date_from_parts/date_add/date_diff/now_ms`); CSV (`csv_parse/csv_records/csv_write`, quoted/multiline/typed fields); SQLite via runtime dynamic loading (`sqlite_query/sqlite_exec/sqlite_batch`, positional/named params, JSON binding, BLOB base64, transactions/rollback); HTTP server (`http_serve`, request maps, JSON responses, 404/500 handling, `max_requests`) and configurable client `http_request`; zlib compression via runtime dynamic loading; SHA-256/HMAC-SHA256/base64/hex; URL/query parsing; HTML text/escape/links helpers; CLI (`args/cli/arg`, `read_stdin/read_line`), structured `log/debug/fail/exit`, file utilities (`append_file/list_dir/remove_file/rename/copy_file/temp_dir/file_size`); explicit sequencing `seq([fn() => ...])`. `ail2 run` forwards script args after `--`; AOT binaries receive argv. `use` resolves relative + `AIL2_PATH` with `.ail2` auto-extension and diamond dedup; SQLite effects join `E_EFFECT` checks. 51 integration tests.
- AI-proposed features: `verify_eq(actual, expected, opts?)` with expected/got JSON in errors; `validate(value, schema)` returning `{ok, errors}` with JSON-ish paths; parallel `gather([fn() => ...], {on_error: "fail"|"collect"})`; sequential `transaction([fn() => ...], {rollback: fn})`; hole annotations `?{T, hint: "...", must: expr}` (hint via `AIL2_HINT`, must checked at runtime/AOT/resolution).
- Collection builtins: `put(m, k, v)`, `merge(m1, m2, ...)`, `entries(m)` (sorted `[k, v]` pairs), `values(m)` (values in key order, also accepts lists), `get_or(m, k, default)`, `update(m, k, default, fn)`, `stop(value)` / `continue(value)` markers for `fold_while` (bare `nil` still stops keeping previous acc), and 4-arg predicate form `fold_while(xs, init, pred, fn)`.
- Local expression bindings: `let x = expr in body`.
- Rust implementation, zero third-party deps, bytecode VM for lambdas/`when`/holes, persistent `fold` numeric specialization.
- Builtins: strings/lists/maps/JSON/files/glob/mkdir/parent/env/cwd/sh/exec/http_get/http_post/sort/sort_by/find/find_index/flat_map/zip/uniq/slice/contains/... .
- Cross-platform shell (cmd /C on Windows), Windows cross-build (`x86_64-pc-windows-gnu`), verified on Windows 11.

### AOT
- `ail2 build plan.ail2 -o out [--holes h.json]` compiles plans to standalone native binaries via rustc backend with embedded runtime.
- Inline loops for literal callbacks (`map/filter/fold/all/any/find/find_index/flat_map`), integer fast paths, fused `sum(range)` / `fold(range)` / `map(range)` / `filter(range)` with checked overflow fallback, parallel layers via scoped threads.

### Verification
- 39 integration tests (`cargo test --release`).
- Benchmarks in `BENCH.md`; token comparison in `experiment/RESULTS.md`; multi-model experiment in `experiment/RESULTS_MULTIMODEL.md` and `experiment/multi_model*.json`.
