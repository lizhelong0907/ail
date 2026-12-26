# AIL-2 Design Notes

## Why throw away types / if / statements?

v0 proved that an S-expression interpreter with a type checker is useful but still shaped like a human language: sequential statements imply order, `if/while` imply control flow, type annotations split "static" from "runtime", and statements make the execution order a single thread.

AIL-2 starts from three things an AI-written program needs instead:

1. **Intent as a graph**: a plan is a set of named nodes; the compiler derives the order from data dependencies and executes every ready node in parallel.
2. **Constraints as executable contracts**: instead of asking the model to learn a type system, every value can carry a contract that is checked at the boundary. The contract language is tiny (primitives, `list<T>`, `map<K,V>`, `record{...}`, `T?`, `T | U`) and structural.
3. **Completion as a language primitive**: a hole `?{T}` is an explicit "I don't know yet", resolved from a verified provider and checked against `T` before any consumer runs. Providers: a JSON map via `--holes`, or `--resolve-cmd CMD` (the command receives `AIL2_NODE`/`AIL2_CONTRACT` and JSON on stdin, prints a JSON value; resolved values are contract-checked and cached back to `--holes`). An LLM resolver is just such a command. It may print either the raw JSON value or `{"value": ..., "confidence": 0..1, "source": "..."}`; confidence/source are recorded in the trace for the resolved node (cached holes store the plain value).

## Execution model

- Composition: `use "relative/or/abs.ail2"` lines are resolved at load time, recursively, relative to the importing file; imported nodes are merged (duplicate names are still `E_STATIC`). A `use` cycle is `E_IMPORT` (exit 13); a missing file is `E_IO`.
- Nodes: `name [: Contract] = expr`. A line that is just an expression becomes an anonymous sink node (`_1`, `_2`, ...) — used for `verify`, `print`, `write_file`. Static errors (`E_STATIC`, exit 15): duplicate names, unbound names (with edit-distance suggestion), wrong builtin argument counts and strict builtin argument kinds (table derived from runtime `need`/`need_args`, plus return-kind inference for common builtins), and primitive contract-kind mismatches when both the contract and the expression kind are statically known (literal, collection literal, lambda, hole contract, comparison, boolean/negation op, or a referenced node with a simple contract). Every node carries its source line; error JSON includes `"line"`.
- Edges: for each node, collect free identifiers; those that name other nodes become dependencies. No other ordering exists. A dependency cycle is `E_CYCLE` (exit 13).
- Scheduler: Kahn layering. All nodes in the current layer are spawned on scoped threads against an immutable snapshot of completed values; results are merged after the layer joins. Errors surface as JSON with the node name.
- Effects: builtins that touch the outside world (`read_file`, `write_file`, `glob`, `sh`, `exec`, `print`, ...) are not implicitly ordered. `write_file` returns the written path so downstream reads depend on it. This keeps independent effects parallel; sequencing is expressed by dataflow.
  - Effect-conflict check: write/write and write/read (or read/write) to the same structurally equal path expression (literal, node id, or same-shape call like `join_path(dir, "x")`, including calls nested inside `verify`) with no dependency path between nodes are rejected with `E_EFFECT` (exit 15). The diagnostic suggests using the path returned by the writer. Directory scans (`glob(pattern, {root: dir})`) conflict with writes structurally inside that root (e.g. `join_path(dir, "a")`) unless ordered — derive the root from the written path (`parent(f)`) or add a data dependency. Dynamic paths that cannot be compared structurally are not tracked.
- Trace (`--trace`): per node `{node, deps, ms, contract}` — enough to replay the dependency decisions and see which nodes ran in the same layer.

## Expression language

- Literals: numbers, strings, `nil`, `true`, `false`, lists `[...]`, maps `{k: v, ...}` (bare identifier or string keys).
- Operators: `+ - * / %`, comparisons, `&& || !` (keyword aliases `and or not`), unary `-`; `+` concatenates strings.
- Indexing: `xs[0]`, `m["key"]`; `get` returns `nil` for missing keys.
- Lambdas: `x => expr`, `(a, b) => expr`, or `fn(x) => expr`; closures capture node values at creation. A node whose expression is a lambda may reference its own name (direct recursion): the self reference is excluded from scheduling dependencies, bound via `Op::SelfRef` in bytecode (`lambda.self_name`) and via an AOT `OnceLock` cell in generated code. Lambda nodes that reference each other form a mutually recursive group (SCC of the reference graph): members are evaluated together with a shared `Arc<OnceLock<Vec<(name, Lambda)>>>` cell (`Lambda.group`, `Op::Rec(i)` in bytecode; AOT emits one `OnceLock<Value>` per member in a dedicated layer). Any cycle containing a non-lambda node is still `E_CYCLE`. Lambda sugar has the lowest precedence so `when` arms/guards still own `=>`.
- Numeric model: integers are exact `i64` literals/ops (`Value::Int`); `+ - *` use checked i64 and fall back to f64 on overflow; `/` stays Int only when exact; `%` is Int for Int operands. Larger results degrade to f64. `range`, `len`, `count`, `sum` return Int when possible. JSON integers serialize without `.0`.
- Execution: lambda bodies compile to a small stack bytecode (locals, captured locals, globals, builtins, list/map construction, indexing, operators with short-circuit jumps, calls); `when` is compiled too (subject register, per-arm pattern match op, guard jumps, binding slots, `WhenNoMatch` → `E_MATCH`), as are holes; only nested lambda literals inside a compiled lambda fall back to the AST interpreter. `map`/`filter`/`fold` reuse one VM stack buffer across iterations, and `fold` specializes a single binary op over two params into a native loop.
- Value representation: 8-byte NaN-boxed word (`src/value.rs`): f64 bits inline, 48-bit signed ints inline (bigger ints boxed), heap values as tagged 48-bit `Arc` pointers, `Nil/Bool` immediate; pattern matching via `as_int/as_str/as_list/...` accessors. Compile-time assert enforces `size_of::<Value>() == 8`.
- Plan optimizer (`optimize_plan`): inlines literal ranges, inlines single-use pure `map` nodes, fuses `fold(map(src, f), init, g)` via capture-avoiding substitution, and also clones a pure `map` into `fold(name, ...)` arguments when the map node has other consumers (keeping the map node for them and dropping it only if unused), so folds over multi-use tables/records still run directly over the source. Constant list/record projections are simplified.
- Unboxed lists: `Value::Ints(Arc<Vec<i64>>)`, `Value::Strs(Arc<StrsData>)` (contiguous `String` data + `Vec<usize>` offsets) and `Value::Floats(Arc<Vec<f64>>)` are observationally identical to lists of `Int`/`Str`/`Num`. Small boxed lists (≤4) live inline in `ListData`; small maps/records (≤4) live inline in `MapData` with sorted `Arc<String>` keys (keys interned at parse/codegen time). `range` with Int bounds, numeric fast `map`/`filter`, and fused range paths return `Ints`; `len/get/has/sum/min/max/values/map/filter/fold/all/any/find/find_index` (numeric fast paths, including native shape loops for degree-≤2 polynomials and affine/`%` comparisons), `json/str/type/print`, equality, indexing, pattern matching, contracts and `validate` handle `Ints` directly; `Strs` handles `len/get/has/values/json/str/type/print` directly. Other list builtins materialize via `Value::materialize_ints()` at call entry; AOT inline templates normalize inputs with `eval::rt::ensure_list`. Generic array-ish lists stay `Value::List`.
- Unboxed record/matrix tables: `Value::Recs(Arc<RecsData>)` stores rows of a fixed record schema (`Arc<Vec<Arc<String>>>` sorted keys, `ncols`, flat `Vec<Value>`) and `Value::Matrix(Arc<MatrixData>)` stores fixed-width nested list rows (`width`, flat `Vec<Value>`). `map(range, i => {fields})` and `map(range, i => [items])` (with pure field/item expressions) produce them in the interpreter and AOT (sorted schema shared via `OnceLock`/`rt::keys_get`); `len/get/has/values/json/str/type/print`, indexing, pattern matching, equality, contracts and `validate` operate directly on tables; generic ops materialize rows lazily to `Map`/`List` values. `Matrix` occupies nonzero-payload `0xFFF0` (negative infinity keeps payload 0), so the 8-byte tag space remains complete. `bytes` is a first-class value/contract type reusing that `0xFFF0` pointer with `MatrixData.bytes = Some(Vec<u8>)`: `as_matrix_ref` excludes byte payloads and `type_name`/`is_list`/`materialize_ints` treat them as `bytes`, avoiding any extra tag. Builtins accept bytes or strings in codecs/hashes/zlib, SQLite BLOB columns are bytes, and HTTP requests/responses carry raw `body_bytes`. Roadmap: `docs/ROADMAP.md`.
- Calls: builtins or lambdas; wrong arity is `E_ARITY`.
- Holes: `?{Type}`.
- Collection helpers: `put(m, k, v)` / `merge(m1, m2, ...)` build new maps (persistent, right wins); `get_or(m, k, default)`; `update(m, k, default, fn)`; `keys`/`values`/`entries` iterate a map in sorted key order (`entries` yields `[key, value]` lists); `fold_while(xs, init, fn)` stops early via `stop(value)` (returns that value) or `continue(new_acc)`; a bare `nil` result still stops keeping the previous acc; 4-arg form `fold_while(xs, init, pred, fn)` checks `pred` before each step.
- Local bindings: `let name = expr in body` is an expression; scoped, shadowing allowed, works in the AST interpreter, VM lambdas fall back to the AST interpreter when a `let` is present, and AOT compiles it to a Rust `let` binding.
- Machine-actionable assertions and schemas: `verify_eq(actual, expected)` (optional 3rd arg string or `{hint}`) raises `E_VERIFY` with `expected <json>, got <json>`; `validate(value, schema)` returns `{ok, errors}` where schema is a type string (`string|number|bool|nil|list|map|any`) or a map (`{type: "list", items: ...}`, `{type: "map", values: ...}`, or a record `{field: schema}`), errors carry JSON-ish paths like `$[1].file`.
- Parallel gather and transactions: `gather([fn() => expr, ...], {on_error: "fail"|"collect"})` runs zero-arg thunks on scoped threads preserving input order; default `fail` returns values (first error by index wins), `collect` returns per-item `{ok, value}` / `{ok, error: {code, msg, node}}`. `transaction([fn() => ..., ...], {rollback: fn})` runs actions sequentially and calls rollback (0-arg or 1-arg receiving the error map) on the first error, then returns that error.
- Hole annotations: `?{T, hint: "...", must: expr}`; the resolver gets `AIL2_HINT` and `"hint"` in its JSON payload; `must` is checked after resolution with the node's value bound to the node name (interpreter/AOT runtime; resolver path in `main`). Holes with annotations disable VM bytecode for that lambda (AST fallback).
- Error recovery: builtin `attempt(thunk, handler)`. `thunk` must be a zero-arg function (`fn() => expr`); if evaluating it raises an `AilError` (runtime, `E_VERIFY`, `E_CONTRACT`, `E_IO`, `E_MATCH`, ...), `handler` is called with a map `{code, msg, node}` and its result is returned; otherwise the thunk's value is returned. Errors not caught by `attempt` terminate with JSON + exit code as usual.
- Pattern dispatch: `when subject { pattern [if guard] => expr, ... }`. Patterns: `_`, literal, binding (optionally typed `x: number`), list `[p, ...]`, map `{k: p, ...}`. Arms are tried in order; a guard that is false falls through to the next arm. No match is `E_MATCH` (exit 13). Guards are lazy; there is no `if` special form.

## Contracts

Checked immediately after a node's expression evaluates; failure reports `E_CONTRACT` with node name and the offending value. Contract matching is structural:
- `list<T>` checks every element; `map<K, V>` checks every key/value; `record{...}` requires the listed fields with matching types (extra fields allowed).
- `T?` accepts `nil` or `T`; `T | U` accepts either side.

## Errors & exit codes

| code | exit | when |
|---|---|---|
| `E_PARSE` | 13 | syntax error |
| `E_STATIC` | 15 | duplicate node, unbound name (`check` prints JSON, `run` refuses) |
| `E_EFFECT` | 15 | unordered writes to the same literal path |
| `E_UNBOUND` | 13 | runtime unbound identifier |
| `E_TYPE` | 13 | runtime type/operator error |
| `E_VERIFY` | 10 | `verify(cond, msg)` is false |
| `E_CONTRACT` | 10 | node contract or hole contract violated |
| `E_HOLE` | 13 | unresolved hole |
| `E_IO` | 13 | filesystem / process failure |
| `E_CYCLE` | 13 | dependency cycle |
| `E_MATCH` | 13 | no `when` arm matched |
| `E_INDEX` / `E_ARITY` / `E_RUNTIME` | 13 | indexing / arity / misc |
| `E_ARGS` / `E_REGEX` / `E_DATE` / `E_CSV` / `E_DB` / `E_HTTP` / `E_ZLIB` / `E_ENCODING` / `E_USER` | 13 | stdlib domain errors (all JSON, same `{code,node,line,msg}` shape) |

## Standard library and modules (`src/stdlib.rs`)

- Stdlib builtins live in `src/stdlib.rs`, dispatched from `call_builtin` before the core match, and are embedded verbatim into AOT output (`mod stdlib`) so interpreter and AOT share the same behavior and errors. No third-party crates: regex is a backtracking AST engine with a 2M-step budget; dates use civil-date arithmetic (UTC only); CSV is a hand-written state machine; HTML helpers are lightweight; SHA-256/HMAC/base64/hex/zlib are pure Rust or runtime dynamic `dlopen`/`LoadLibraryA` symbol loading (SQLite and zlib are loaded at runtime, not linked at build time).
- Structured return values (`sqlite_query` rows as maps, `re_match` `{match,start,end,groups}`, `csv_parse` `{headers,rows}`, `cli` `{positional,flags}`, HTTP req/resp maps) keep AI-written code inspectable and JSON-serializable.
- Side effects stay parallel-by-default: `seq([fn() => ...])` is the explicit ordering primitive (list of thunks, sequential, returns results list); `transaction` adds rollback; SQLite write/read calls participate in the static `E_EFFECT` check.
- Imports (`use "path"`) resolve relative to the importing file then `AIL2_PATH` (extension `.ail2` optional); canonical paths are deduplicated across diamonds and cycles remain `E_IMPORT`. No central package registry by design; a plan plus its local modules is self-contained.
- AOT binaries receive argv through `stdlib::set_script_args`; interpreter `ail2 run` forwards everything after `--` (or trailing non-option tokens) to `args()`/`cli()`.

## AOT backend (`ail2 build`)

- `src/codegen.rs` walks the dependency layers of a plan and emits a single Rust source file: `mod ast/value/eval` runtime embedded verbatim (via `include_str!`), plus `fn run()` with one `let v_i: Value = ...;` per node.
- Expressions compile to direct calls into `eval::rt` (specialized `add/sub/mul/...` with Int fast paths, `builtin`, `call`, `match_pattern`, `check_contract`, `hole`); `&&`/`||` become native short-circuit branches; `when` compiles to `if let Some(binds) = match_pattern(...)` chains with guard jumps.
- Lambdas compile to Rust closures stored as `Value::Native(Arc<dyn Fn(&[Value]) -> Result<Value, AilError> + Send + Sync>)`; captured names are cloned into the closure environment before the `move` closure. Builtins like `map/filter/fold` call `Native` closures directly (no VM).
- Loop inlining: a literal lambda callback passed to `map`/`filter`/`fold`/`all`/`any`/`find`/`find_index`/`flat_map` is compiled directly into a native `for` loop instead of being allocated as a closure and called per element (params become loop-local Rust variables; captured names resolve from the enclosing native scope).
- Numeric fusion: `sum(range(a, b))` compiles to a checked closed-form arithmetic series; `fold(range(a, b), init, (acc, x) => body)` with an Int init and a pure `+ - *` integer body compiles to a direct range loop using `i128` intermediates; `map(range(...), f)` / `filter(range(...), f)` loop the range directly. Non-Int args or other bodies fall back to the generic runtime call. Inline `fold` over an existing list also gets an Integer fast path. In all fused paths, an intermediate outside i64 range (or checked-arithmetic overflow in the closed form) aborts the fast path and replays the generic runtime path, so results match the interpreter (tested).
- Parallelism is preserved: each dependency layer with 2+ nodes becomes a `std::thread::scope` block spawning one thread per node; single-node layers are plain statements.
- Holes: `--holes` values are embedded as Rust `Value` constructors; unresolved holes fail at runtime with `E_HOLE` (exit 13).
- Compilation invokes `rustc -O --edition 2021` on a temp program file and deletes it afterwards; `AIL2_RUSTC` overrides the binary. The embedded runtime (`ast`/`value`/`eval`/`stdlib`) is compiled once per runtime hash into a cached rlib (`$XDG_CACHE_HOME/ail2` or `~/.cache/ail2`, override `AIL2_CACHE_DIR`) and linked into every AOT binary, so per-build time is ~0.7 s instead of ~21 s. Front-end (lexer/parser/static checks/graph scheduling/codegen) is ours; rustc/LLVM is used only as the codegen/linking backend (decision: hand-written x86-64/C backend judged not worth it yet — see docs/AIL2.md discussion in the v0 repo).
- Exit codes/errors are identical to the interpreter (`E_STATIC` 15 at build time, `E_VERIFY`/`E_CONTRACT` 10, others 13). Node evaluation and contract checks in generated code attach `node.line` to errors (`with_line`), so AOT JSON errors include the source line just like `ail2 run`.

## Platforms

- Linux/macOS: built directly with `cargo build --release`.
- Windows: cross-compiled with `--target x86_64-pc-windows-gnu` (mingw-w64), tested on Windows 11 via PowerShell (`examples/windows_demo.ail2`). `sh(cmd)` uses `cmd /C` on Windows; paths/glob use native joins; HTTP builtins use `curl`.

## Roadmap

- Uncertainty values (provenance + confidence) and policy-driven retry/fallback.
- LLM-backed hole resolver with caching keyed by (node, contract).
- Native TLS HTTP client/server streaming (currently HTTP server is Content-Length only; HTTPS client uses curl).
- Full XML parser / HTML DOM and a symmetric encryption suite (only hashing/HMAC/base64 today).
- Uncertainty values and LLM hole resolver; token-efficiency benchmark vs Python / v0 across multiple tasks.
- Further AOT specialization for arbitrary dynamic callbacks/strings.
