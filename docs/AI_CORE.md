# AIL-2 AI CORE — "AI can solve anything in AIL"

> Task-oriented AI usage guide with tested recipes: `docs/AI_MANUAL.md`.

Goal: an AI should be able to solve any problem in AIL alone — no `sh("python3 ...")` or `sh("curl ...")`
escapes, no waiting for the author to add another builtin. Capability must come from primitives the AI
can compose itself, not from a fixed builtin list.

## Bottom line: AI-native, never a traditional language

AIL-2 is a new language built for AI authors, not a Python/C homage. It must become powerful enough
for any programming task **without** growing traditional-language anatomy:

- **No statement syntax**: no `for`/`while`/`if` blocks, no braces/returns/breaks as statements, no
  classes/objects/inheritance. Everything stays `name [: contract] = expr` nodes + expressions; loops
  are values (`loop_while`, `fold_while`), branches are `when`, error handling is `attempt`.
- **Values, not imperative rituals**: new capabilities arrive as values + function-shaped builtins
  returning structured data (`{...}` maps/lists) — never as mutating call-by-reference APIs or hidden
  global state. `buffer` is a value; `loop_while` is a function; FFI is a plain builtin call.
- **Effect order stays dataflow**: no implicit statement order; nodes connect by names, parallel by
  default, `seq`/`transaction` when order is explicit.
- **Errors serve self-repair**: JSON errors with `code`/`node`/`line`/`deps`/`stack`/`data` and a concrete fix hint;
  user-defined error types via `fail(msg, {code: "E_...", data: {...}})` (custom `code` + structured `data`);
  failures must be catchable (`attempt`) — never a process abort (stack overflow, segfault of our own
  making). A model should be able to read the error and fix its own plan.
- **Machine-checkable from day one**: every feature ships with interp + AOT tests and a worked example;
  `verify`/`verify_eq`/`ail2 test`/`--trace` are the AI's verification loop.
- **Discoverable**: the builtin list, signatures and cheat sheet are the spec; keep `docs/AI_PROMPT.md`
  short and complete so a model can write the language from it without guessing.
- **Escapes are for capability, not for style**: FFI/buffer/loops exist so the AI never has to leave
  the language (`sh("python3 ...")`), not so AIL can host C-style programs. If a feature only makes
  AIL feel like C/Python, it does not belong in the core — it can be a stdlib function.

When in doubt: does an AI author write shorter, more checkable, better-erroring plans with it? If not,
cut it or keep it out of the core.

## Two layers

- **Kernel (Rust, small)**: only what must touch the machine: memory/bytes, files, sockets, threads,
  crypto primitives, FFI, the compiler/AOT/linker, error mechanics. Target: a few dozen primitives.
- **AIL stdlib (AIL source, readable)**: everything algorithmic — JSON, CSV, TOML/YAML/INI, regex, date,
  DOM, HTTP/WebSocket, ZIP/TAR. The AI can read it, copy it, patch it. **This is the end state; the
  current `src/stdlib.rs` is the bootstrap implementation until the primitives below exist.**

Rule of thumb: if a builtin can be written in AIL on top of the kernel, it should be (eventually).

## Milestones

| # | Milestone | What it gives | Status |
|---|---|---|---|
| M1 | **FFI (C ABI)** | call any shared library: libc, syscalls, system & third-party APIs | **Done (v1)** — `ffi_open`/`ffi_call`/`ffi_close`, interp + AOT |
| M2 | **Mutable buffer** | in-place work: parsers, state machines, hash maps, encoders | **Done (v1)** — `buffer` type + `buf_*` builtins, FFI `buffer` arg |
| M2b | **Mutable containers** | O(n) incremental build of big lists/maps (`vec_*` / `dict_*` handles, like `cell`); immutable append/`put` cost O(n) per step | **Done (v1)** — interp + AOT, `put` is copy-on-write |
| M3 | **Loops + recursion safety** | `loop_while` + `stop()`/`continue()`; depth guard turns stack overflow into `E_DEPTH`; tail calls reuse the frame | **Done (v1)** — self + mutual tail recursion, interp + AOT |
| M3b | **Mutual recursion** | lambda nodes that reference each other form a group and are evaluated together | **Done (v1)** — interp + AOT |
| M3c | **Thicker static checks** | lambda-call and builtin arity, builtin strict arg kinds, builtin return kind vs contract, `when` no-match / bool+nil exhaustiveness go into `ail2 check` (`E_STATIC`) | **Done (v7)** — typed lambda params `(x: number)`, inferred callback parameter types from call context, `get`/`get_or` value types through map/record contracts for any key, map literals, `put`/`merge` and nested `get`, `when` result kind joins, list/record/map shape compatibility; unknown sources stay runtime |
| M4 | **Concurrency primitives** | `task`/`await`/`cancel`/`cancelled`, `channel`/`send`/`recv`/`close`, `cell` shared state | **Done (v3)** — cooperative task cancellation: checkpoints in `loop_while`/`fold_while`/`fold`, `sleep_ms`, `recv`, blocking `send`, `await` (propagates to the awaited task), blocking socket ops (`net_accept`/`net_read*`/`net_write`, ~20 ms slices), `E_CANCELLED`; `std/async::timeout` now cancels on expiry |
| M5 | **User-defined types** | declarative `type Name = <type>` aliases (records, unions, containers) resolved across imports | **Done (v1)** — generics/interfaces not yet |
| M7 | **Raw sockets + DNS** | TCP/UDP/Unix/IPv6 handles, own DNS client (A/AAAA/CNAME, TCP fallback) | **Done (v1)** — `net_*` builtins, interp + AOT |
| M9 | **Protocol modules (AIL-source)** | Redis RESP2, SMTP (plain/STARTTLS/TLS, AUTH PLAIN, dot-stuffing), MQTT 3.1.1 (connect/publish/subscribe/ping), PostgreSQL v3 (MD5/SCRAM-SHA-256/TLS, simple + extended queries) on top of `net_*` + `net_tls_connect` | **Done (v1)** — `std/redis`, `std/smtp`, `std/mqtt`, `std/postgres` |
| M8 | **Pure-Rust TLS 1.3** | client + server, X25519, AES-128/256-GCM, RSA (PKCS#1/PSS) + ECDSA P-256, chain/hostname verify, ALPN, mTLS — no OpenSSL/dlopen | **Done (v6)** — client and server both negotiate TLS 1.3 and fall back to TLS 1.2 (ECDHE x25519, AES-GCM + ChaCha20-Poly1305 suites (0x1303 / 0xCCA8/0xCCA9, RFC 7905), mTLS, EMS server-side, ALPN); certificates verify AND sign with RSA, ECDSA P-256/P-384/P-521 and Ed25519 keys (any chain depth, TLS 1.2 + 1.3, server + mTLS client); ECDHE x25519/secp256r1/secp521r1 (TLS 1.2 both sides, TLS 1.3 server P-521 key share + client P-521 share via `curve: "p521"`); TLS 1.0/1.1 legacy compatibility (client + server + mTLS, ECDHE AES-128/256-CBC-SHA, RSA/ECDSA certs) |
| M6 | **Self-hosted stdlib** | migrate builtins to AIL files, shrink the kernel | **In progress** — `std/json`, `std/csv`, `std/ini`, `std/date`, `std/regex` ported; embedded module loader done; pure-AIL domain modules `std/image` (PNG/BMP/PPM/GIF/JPEG decode + PNG/GIF/JPEG encode), `std/audio` (PCM WAV codec + DSP), `std/dataframe` (column-ordered table ops), `std/autodiff` (symbolic diff + SGD/Adam), `std/linalg`, `std/stats`, `std/ml`, `std/gui` (declarative widgets + HTML/JS runtime + HTTP event server) added |

M1–M5 are the precondition for M6: you cannot write an AIL stdlib without loops, mutable state,
types and FFI.

## M1: FFI (C ABI) — implemented

```
h = ffi_open("")                                  # nil/"" = current process (libc); or a library path / soname
pid = ffi_call(h, "getpid", "int()", [])          # 0-6 int/pointer/string args, or up to 8 doubles
n = ffi_call(h, "strlen", "long(char*)", ["hello"])
ffi_close(h)
```

- Signature string: `"<ret>(<arg>, ...)"` with C types `void`, `int` (i32), `uint`, `long` (i64),
  `ulong` (size_t/u64), `double`, `string`/`char*` (NUL-terminated copy; returned `char*` is copied back,
  NULL -> `nil`), `ptr`/`void*` (address carried as `Int`).
- Handles are small integers from `ffi_open`; unknown/closed handles are `E_FFI`. Missing library or
  symbol is `E_FFI`, wrong argument count `E_ARGS`, wrong argument type `E_TYPE`.
- v1 limits: integer/pointer/string arguments (<= 6) **or** all-double arguments (<= 8) — mixed int+doubles
  are rejected (ABI); variadic functions (printf family) are not guaranteed.
- Effects still follow dataflow: `ffi_call` nodes are pure-looking, so two calls that must be ordered
  need a data dependency or `seq([...])`. A `ffi_close` in the same layer as its `ffi_call` can win the
  race — chain it (e.g. `when gate { _ => h }`) or use `seq`.
- Pointers-as-`Int` means an AI can hand result buffers to libc (`malloc`/`memcpy`) — but without a
  mutable buffer type (M2) the bytes are opaque. That is why M2 comes next.

## M2: Mutable byte buffer — implemented

A `buffer` is a shared mutable handle (`Arc<Mutex<Vec<u8>>>`, contract type `buffer`): every clone of the
value sees the same bytes. Mutating ops return the buffer so nodes chain by dataflow; snapshots copy.

```
b: buffer = buf_new(4, 1)          # size, optional fill byte
buf_copy(b, 1, bytes_from_text("Hi"), 0, 2)
g = buf_get(b, 1)                  # 72 (u8 0..255)
buf_set(b, 0, 255) | buf_push(b, 67) | buf_fill(b, 7)
bytes = buf_to_bytes(b)            # immutable snapshot (bytes)
buf_slice(b, 1, 3) | buf_len(b) | bytes_from_text -> buf_from_bytes(bytes_)
```

- Errors: `E_INDEX` for out-of-range offsets (also `buf_slice` clamps like `bytes_slice`), `E_ARGS` for
  byte values outside 0..255 or bad sizes, `E_TYPE` when an argument is not a buffer.
- Ordering: mutation is visible through all handles immediately. Two nodes that mutate the same buffer
  with no data path between them can run in the same parallel layer (last writer wins — deterministic
  only if you chain the returned value or use `seq([...])`).
- FFI interop: a `buffer` parameter in a `ffi_call` signature passes the buffer's data pointer (the lock
  is held for the duration of the call), e.g. `ffi_call(h, "memcpy", "ptr(buffer, buffer, ulong)", [dst, src, 5])`
  or libc `read(fd, buffer, n)`. `buf_to_bytes` is the snapshot boundary for passing data into pure code.

## M3: Loops + recursion safety — implemented (v1)

```
total = loop_while([0, 0], fn(s) => s[1] < 100000, fn(s) => [s[0] + s[1] + 1, s[1] + 1])
found = loop_while(1, fn(i) => i < 1000, fn(i) => when i * i { q if q > 500 => stop(i), _ => i + 1 })
```

- `loop_while(init, cond_fn, body_fn)`: while `cond_fn(state)` is truthy, `state = body_fn(state)`; returns
  the final state. State can be any value (list/record/map/Int/buffer) — e.g. `[acc, i]`, or mutate a
  `buffer` in the body. `body_fn` may return `stop(v)` to exit with `v` immediately, `continue(v)` (same as
  returning `v`), or `nil` to stop and return the current state (same convention as `fold_while`).
- Implemented as a runtime loop (no recursion), so iteration count is unbounded by the stack.
- **Depth guard**: nested calls are limited to `MAX_CALL_DEPTH = 1000` (interpreter and AOT); beyond that
  the error is `E_DEPTH` (catchable with `attempt`) instead of a process abort (previously `s(3000)`
  stack-overflowed with exit 134). Tail-call optimization is NOT implemented — long loops should use
  `loop_while`, recursion is for trees/parsers.
- Raw `while`/`break` syntax was deliberately not added: dataflow + `loop_while` keeps the language
  expression-only and parallel-layer friendly.
- Performance: AOT inlines literal-lambda `loop_while` into a native loop; pure-int cond/body run as an
  i128 register loop (1e6 iterations: 1.09 ms vs 158 ms before; `BENCH.md`). Scalar affine int loops
  (`i < B`, `i ± K`) run a direct predicate + checked-affine tight loop in both interpreter and AOT
  (1e6 iterations: interp ~3 ms → AOT 1–2 ms). Fixed-shape nested int list states (`[[a,b],[c,d]]`,
  up to 4×4/12 slots, row aliases `s[k]`) are flattened into flat i128 registers in the interpreter
  tight loop and AOT `NcCtx` (200k iterations: interp 77 ms → 5–6 ms, AOT 36 ms → 2–4 ms; no per-iteration
  nested list allocation). Scalar float state and fixed float-list state run as f64 register loops in
  both the interpreter and AOT (50M-iteration float-tuple loop: interp 18.05 s → 1.38 s, AOT 8.41 s →
  0.28 s); mixed int/float/bool tuple state is unboxed into per-slot i128 / f64 / bool registers (50M
  mixed loop: interp 17.55 s → 2.29 s, AOT 6.47 s → 0.38 s). Dynamic/mixed nested state, overflow or
  division by zero fall back to the generic inlined loop — identical semantics (numbers are truthy,
  as in the generic evaluator). Crypto hot paths: SHA-256 uses runtime-detected SHA-NI; ChaCha20 and
  Poly1305 use runtime-detected AVX2 (Poly1305: 8-block 26-bit limbs, r^1..r^8, ~3.5 GB/s);
  SHA-512 uses an optimized scalar core (16-word ring schedule, 80 unrolled rounds, direct chunk
  processing); curve25519 arithmetic uses 5×51-bit limbs (`BENCH.md`).

## M4: Concurrency primitives — implemented (v2, cooperative cancellation)

All values + function builtins (no thread/mutex objects exposed, no statement syntax):

```
ch = channel()                      # unbounded; channel(n) makes a bounded queue (send blocks when full)
t = task(fn() => loop_while(0, fn(i) => i < 5, fn(i) => when i { k => when send(ch, k * k) { _ => k + 1 } }))
total = loop_while(0, fn(s) => true, fn(s) => when recv(ch) { {value: v} => s + v, nil => stop(s) })
r = await(t)                        # joins the task; errors raised inside a task are re-raised here
```

- `task(fn) -> handle` runs a zero-arg thunk on an OS thread (8 MiB stack); `await(h)` joins and returns its
  value (a task error propagates with its original code; awaiting twice/unknown handle is `E_CHANNEL`).
  A task never awaited is simply detached. `cancel(h) -> bool` requests cooperative cancellation and
  `cancelled() -> bool` queries the current task; cancel checkpoints (in `loop_while`, `fold_while`,
  `fold`, `sleep_ms`, blocking `recv`/`send`, `await`, and blocking socket calls `net_accept`/`net_read`/
  `net_read_exact`/`net_read_all`/`net_write`, which wait in ~20 ms slices) raise the catchable `E_CANCELLED`. Cancelling a
  task blocked in `await` forwards the request to the awaited task and returns its handle to the table. `fn` must be zero-arg (`fn() => ...`); closures capture values
  at creation, so pass handles (channel/cell/buffer ids) rather than expecting mutation of outer nodes.
- `channel([capacity])`: `send(ch, v)` (blocks when a bounded channel is full; `E_CHANNEL` after close),
  `recv(ch) -> {value: v} | nil` (`nil` = closed and drained), `try_recv(ch) -> {value: v} | nil` (never blocks),
  `close(ch)`. Receiving `{value: v}` instead of a bare value keeps `nil` usable as a real sent value.
- `cell(init) -> handle`: shared mutable slot for any value — `cell_get(c)`, `cell_set(c, v)` (returns `v`),
  `cell_update(c, fn)` (runs `fn(old)` under the lock and returns the new value). For byte buffers the
  `buffer` type (M2) is the cheaper shared store; for `cell_update` the lock is held across the callback.
- Ordering remains dataflow: spawn/channel/cell nodes are ordinary nodes; chain them or use `seq` when two
  nodes touch the same handle without a value link. A thread inside the runtime (e.g. `http_serve` handler
  threads) can use the same handles — `Value` is `Send + Sync`.
- Performance: task spawn is an OS thread (reuse threads via your own worker loop over a channel); channel
  is `std::sync::mpsc` (no extra copying; `Value` is 8 bytes). Numeric hot paths are unchanged — the depth
  guard adds one thread-local increment per lambda call only on non-inlined paths.

## M5: Named types — implemented (v1)

Declarative type aliases — no classes, no inheritance, no methods:

```
type Point = record{x: number, y: number}
type Points = list<Point>
type MaybePoint = Point?
type Shape = record{kind: string, at: Point} | record{kind: string, r: number}

p: Point = {x: 1, y: 2}                    # contract on a node
o: MaybePoint = nil
sq = map(ps, fn(q) => when q { q: Point => q["x"], _ => -1 })   # typed pattern binding
```

- Top-level `type Name = <type>` lines; names may be used in node contracts, `when` pattern bindings and
  hole contracts (`?{Point}`), nested inside `list<...>`/`map<K,V>`/`record{...}`/unions/`T?`.
- Aliases resolve after all `use` imports are merged (a module's `type` is visible to importers); an
  unknown name or a cyclic alias (`type A = list<B>; type B = list<A>`) is `E_STATIC` (exit 15) with the
  offending node/line; conflicting duplicate declarations are `E_STATIC`.
- A value that fails an aliased contract is still `E_CONTRACT` (exit 10). `ail2 fmt` round-trips type lines.
- v1 limits (deliberately not OOP): aliases only — no generic type parameters (`Pair<A, B>`), no nominal
  distinct types (an alias is structural: a bare `{x: 1, y: 2}` map matches `Point`), no methods.

Function contracts and structural interfaces (Go-like, deliberately small):

```
type Request = record{path: string}
type Handler = interface{handle: fn(Request) => string}
type Reader = interface{read: fn() => string}
type Writer = interface{write: fn(string) => number}
type ReadWriter = interface{Reader, Writer}           # embedding
type Service = interface{ReadWriter, close: fn() => bool, read: fn() => string}
h: Handler = {handle: fn(req: Request) => req["path"]}
s = h["handle"]({path: "x"})
double: fn(number) => number = fn(x) => x * 2
```

- `TypeExpr::Fn(Vec<TypeExpr>, Box<TypeExpr>)` and `TypeExpr::Interface(Vec<InterfaceMember>)` in
  the AST/parser (`fn(T1, ...) => R`, `interface{...}`, where `InterfaceMember::{Field, Embed}` allows
  bare embedded interface names); interface fields must resolve to `Fn` types, else
  `E_STATIC` (checked for every type alias even if unused).
- Embedding is flattened in `resolve_type_expr` (main): an embedded name resolves to another
  `TypeExpr::Interface` (non-interface -> `E_STATIC`), fields are merged in order, duplicate names with
  equal contracts are deduped, and conflicting contracts/cyclic embeds are `E_STATIC`. There is no
  method promotion, default implementation, or inheritance of behavior; values remain plain maps and
  runtime/AOT see the same flat interface.
- Structural only: an `interface{...}` value is any map containing fields matching those function
  contracts; extra fields are allowed; there is no class/inheritance/method/generics support.
- Static: `contract_compat` supports `Fn` (arity equal, contravariant parameter compatibility, covariant
  return compatibility) and `Interface`↔`Record`/`Map` like records; `contract_shape_check` validates
  literal lambdas against `Fn` (arity, annotated params, body kind vs return), literal maps against
  interfaces (missing field / field contract), and function calls (`f(args)`, `h["field"](args)`,
  `g["field"]` lookups) with known `Fn` contracts check arity and argument kinds.
- Runtime: `TypeExpr::matches` checks lambdas by `params.len()`, builtins by `builtin_arity`, and
  AOT/native lambdas by the arity metadata recorded on `NativeFn` (`native_lambda`; interpreter lambdas
  use `Value::Lambda`). Node contracts raise `E_CONTRACT`; typed lambda params raise `E_TYPE`.
- AOT codegen emits `TypeExpr::Fn`/`Interface` (including `InterfaceMember::Field`/`Embed`) via
  `type_code` and `Value::native_lambda`, so interp/AOT contract behavior is identical; tests cover
  both, including embedded-interface flattening and conflict/cycle/runtime error paths.

## M3c: Static checks — what `ail2 check` catches before running

`static_check` (eval.rs) now reports these as `E_STATIC` (exit 15) at check/run/build time:

| check | example | message |
|---|---|---|
| duplicate node name | two `x = …` | `duplicate node: x` |
| unbound name | `y = foo + 1` | `unbound name: foo (did you mean `fold`?)` |
| contract vs inferred primitive kind | `x: string = 1 + 2` | `contract string wants string, expression is number` |
| lambda-call arity | `f = (a, b) => a + b; bad = f(1)` | `call to lambda `f` expects 2 args, got 1` (shadowing by params/`let`/pattern binds is respected) |
| `when` on a literal with no matching arm | `when 7 { 0 => 1 }` | `when on literal 7 has no matching arm (would be E_MATCH at runtime)` |
| `when` over bool not exhaustive | `b: bool = …; when b { true => 1 }` | `when over bool is not exhaustive: missing false arm` |
| `when` over nil without `nil =>`/catch-all | `when nil { 1 => 2 }` | `when over nil needs a nil => or catch-all arm` |
| file effect conflict | write then read same literal path, unordered | `effect conflict: …` |
| builtin argument count | `len()`, `get(m)`, `vec_push(v)`, `merge({a: 1})` | `builtin `len` expects 1 arg, got 0` / `builtin `merge` expects at least 2 args, got 1` (table derived from runtime `need`/`need_args`, 358 names, variadic `print`/`merge` handled) |
| lambda parameter type | `f = fn(x: number) => x; f("s")`; `map(["a"], (x: number) => x)`; `loop_while("x", (v: number) => true, ...)` | `lambda `f` parameter 1 expects number, got string` / `lambda parameter `x` expects number, but `map` yields list elements of string` / `loop_while state is string` — annotations become local contracts for the body (`when x { "a" => ... }` dead-arm check fires) and are re-checked at runtime (`E_TYPE`) |
| builtin argument kind (strict builtins) | `upper(5)`, `keys([1,2])`, `map(fn(y) => y, xs)`, `join("-", "ab")`, `range("a")`, `int(true)` | `builtin `upper` argument 1 expects string, got number` (`map` swapped-args gives `argument 1 expects list, got fn`) |
| contract vs builtin return kind | `x: number = upper("a")`, `y: string = len("a")` | `contract number wants number, expression is string` (`str/json/upper/...` → string, `len/sum/int/...` → number, `split/keys/map/...` → list, `put/merge` → map) |
| contract vs literal list/map/record shape | `p: record{x: number, y: string} = {x: 1, y: 2}` | `contract record{x: number, y: string} at field `y`: contract string wants string, expression is number` (`missing field`, `at item 2`, `at key `b``, `map keys must be strings`, `matches none of the union alternatives`, recursive through aliases) |
| contract vs node reference with a declared contract | `a: list<number> = [1]; b: list<string> = a`; `p: record{x: number} = {x: 1}; q: record{x: number, y: string} = p`; `m: map<string, number> = p` | `contract list<string> element: …` / `at field `x`: …` / `missing field `y`` / `at key `x`: …` — structural compatibility (list element, map key/value, record fields, optional, union: compatible when any alternative matches; optional/unknown stay conservative) |
| function/interface contract mismatch | `f: fn(number) => string = fn(x) => x + 1`; `type H = interface{handle: fn(number) => number}; h: H = {handle: fn() => 1}`; `h["handle"](1, 2)` | `contract fn(number) => string return: …` / `interface field `handle` must be a function type fn(...) => ...` / `call to `handle` expects 1 args, got 2` (also missing field, parameter kind, and non-fn values; dynamic values fail at runtime with `E_CONTRACT`) |

Lambda parameters may carry type annotations: `(x: number, y: string) => ...`, `x: number => ...` or
`fn(x: number) => ...` (type expressions include records, lists, maps, unions). Annotations are checked at
every call site the checker can see (direct lambda calls, node lambda calls, `map`/`filter`/`flat_map`/
`any`/`all`/`find`/`find_index`/`sort_by`/`count` element kinds, `fold`/`fold_while` element and
`loop_while` state kinds) and enforced at runtime in `call_lambda` / generated AOT closures (`E_TYPE`).
Annotated parameters act as local contracts inside the body, so `when` dead arms and `map` result kinds
inside the lambda are inferred.

v7 propagates types to **unannotated** callback parameters from the call context:
`map`/`filter`/`flat_map`/`any`/`all`/`find`/`find_index`/`sort_by`/`count` give the lambda's first
parameter the source list's element type; `fold`/`fold_while` give the accumulator the init value's
type and the element parameter the list element type; `loop_while` gives both lambdas the state type.
Parameter annotations override hints. Inside those bodies `when` dead-arm checks, `get` lookups and
builtin return kinds now fire, and `map` result element types are inferred from the body.

`get(m, k)` / `get_or(m, k, default)` value types are inferred from: `map<string, V>` contracts for
**any** key expression (non-literal keys included), `record{...}` contracts and map literals resolved
by literal key, `put(m, k, v)` (key override or base value type) and `merge`, and nested
`get(get(m, k1), k2)` through a nested map contract; `get_or` falls back to the default's type when
the map type is unknown. `when` expressions join the kinds of all arm bodies when they agree.

Deliberately still runtime (not inferred statically): `when` over values whose kind cannot be inferred
(dynamic subjects still raise catchable `E_MATCH` via `attempt`), argument kinds of builtins called
with unknown-kind values or lexically shadowed names, and contracts whose shape depends on runtime
data (FFI/`sh` results, values iterated through unknown-kind maps).

## M3d: Tail-call elimination (interp + AOT)

Tail calls to the same lambda or to a member of its mutual-recursion group reuse the frame:

```
cnt = n => when n { 0 => 0, _ => cnt(n - 1) }                       # 500k deep, O(1) stack
sum = (n, acc) => when n { 0 => acc, _ => sum(n - 1, acc + n) }     # accumulator style
is_even = n => when n { 0 => true, _ => is_odd(n - 1) }             # mutual tail recursion
is_odd  = n => when n { 0 => false, _ => is_even(n - 1) }
```

- Bytecode VM: the proto compiler tracks tail position (lambda body + `when` arm bodies); a tail call to
  `self_name` compiles to `Op::TailSelf(argc)`, to a group member to `Op::TailRec(group_idx, argc)`.
  `run_proto_stack` is a restart loop — a tail op drains the args from the stack, swaps `cur_l` /
  `cur_proto` (group member) and jumps back to `ip = 0` without growing the Rust stack.
- AOT: recursive lambda nodes and lambda groups are no longer native closures; the generated code calls
  `eval::rt::make_rec_lambda` / `make_lambda_group` with the AST literal, so AOT recursive calls run the
  same VM lambda (identical TCO and depth guard). Non-recursive lambdas stay native closures (fast paths).
- Non-tail recursion still uses the depth guard: depth > 1000 is a catchable `E_DEPTH` (in AOT too — before,
  native closure recursion in AOT had no guard).

## M3b: Mutual recursion — lambda groups

Nodes whose expressions are lambdas and that reference each other now work:

```
is_even = n => when n { 0 => true, _ => is_odd(n - 1) }
is_odd  = n => when n { 0 => false, _ => is_even(n - 1) }
```

- The compiler groups lambda nodes by strongly connected component of their references
  (`eval::lambda_groups`); a group is scheduled/evaluated as **one unit** once its external deps are done.
- Interp: every member is built with a shared `Arc<OnceLock<Vec<(name, Lambda)>>>` (`Lambda.group`);
  sibling references compile to `Op::Rec(i)` (bytecode) or resolve through the call frame (AST fallback, so
  nested lambdas inside a group member capture siblings as locals).
- AOT: the group is emitted in its own layer with one `Arc<OnceLock<Value>>` cell per member; the closure
  bodies read siblings from those cells. Groups run sequentially (they can still run in parallel with
  unrelated nodes in other layers).
- Direct self-recursion still uses the `SelfRef` path; a group member may mix both.
- Limits: every node in a cycle must be a lambda — `x = y; y = x` is still `E_CYCLE` (exit 13) with a
  clearer message. Group members are top-level nodes (not arbitrary `let`-bound lambdas — those are still
  interpreted closures, which may reference group members freely).

## M6: Self-hosted stdlib — first module (`std/json`)

`use "std/json"` (or `use "std/json" as j`) loads `std/json.ail2` — a JSON encoder/decoder written in
AIL only, embedded into the binary with `include_str!` so it needs no files on disk and works from any
directory (a local `std/json.ail2` next to the plan still wins if present). Unknown `std/<name>` is
`E_IMPORT`. AOT builds compile the module exactly like user code (no builtin fast path).

- `json_encode(v)` — matches the builtin `json(x)` on the corpus (sorted map keys, `str(n)` numbers,
  base64 for `bytes`, `\"` `\\` `\n` `\r` `\t` `\b` `\f` `\u00XX` escaping, UTF-8 passed through);
  unsupported types (fn/buffer) `fail(..., "json")`.
- `json_decode(s)` — recursive-descent over `bytes_from_text(s)` bytes: nested arrays/objects, whitespace,
  `true/false/null`, Int vs Num (fraction/exponent → Num), `\uXXXX` incl. surrogate pairs → UTF-8;
  clean `fail(..., "json")` (E_USER, catchable) for bad input: `expected string at N`, `unterminated
  string`, `unexpected end of input`, `trailing characters at N`, `bad escape at N`, `expected , or ] at N`.
- Only kernel primitives used: `bytes_from_text`, `bytes_slice`, `bytes_to_text`, `buf_new`/`buf_push`/
  `buf_to_bytes`, `loop_while` + `stop`, `flat_map` (list append), `put`, `floor`, `pow`, `split`, `int`.
- The decoder is three mutually recursive lambda nodes — `json_value` / `json_arr` / `json_obj` (plus the
  non-recursive helpers `json_dstr`, `json_skip`, `json_num`, …) — exercising the mutual-recursion groups
  added in M3b.
- Also fixed while porting: numeric literals now accept exponents (`1.5e3`, `2e-3`), lexer.rs.
- `std/csv.ail2` (M6 v2): `csv_parse(text)` / `csv_parse_opts(text, opts)` / `csv_records(text)` /
  `csv_records_opts` / `csv_write(rows)` / `csv_write_opts` — byte-level state machine over `buffer` +
  `loop_while` with quoted fields, doubled quotes, embedded newlines, CRLF, BOM, blank-line skipping,
  typed cells (`types: true`), trim, custom delimiter, header/no-header, maps/lists writer. Verified
  equal to the builtins across 9 texts × 6 option sets (incl. error positions) and both writer shapes.
  `fail(..., "csv")` maps to `E_CSV`. Flat `use "std/csv"` shadows the builtin names with the AIL ones.
  While porting, fixed a builtin bug: `csv_write(rows_of_maps, {header: false})` emitted an empty line
  instead of the keyed values (docs say header:false only *omits the header*).
  Note: AIL lambdas are fixed-arity, so optional arguments are exposed as `_opts` variants taking a map.
- `std/ini.ail2` (M6 v3): `ini_parse(text)` / `ini_write(map)` — line-oriented parser over `lines()` +
  `loop_while` with sections as nested maps, top-level keys at root, `;`/`#` comments, indented
  continuation lines joined with `\n`, `=`/`:` separators, duplicate key/section/empty-name/malformed-line
  errors (`fail(..., "ini")` → `E_INI`); writer emits scalars first then `[section]` blocks separated by a
  blank line, string newlines re-indented by two spaces. Verified equal to the builtins over a 17-text
  parse corpus (values + error codes) and 6 writer shapes.
- `std/date.ail2` (M6 v4): `date_parse` (ISO 8601 incl. fractions/offsets/space separator + RFC 2822 with
  zones), `date_parts` / `date_parts_tz`, `date_from_parts` (incl. `tz` for `UTC`/`Z`/`GMT`/`UTC±N`),
  `date_format` / `date_format_fmt` / `date_format_tz` (all `%Y %y %C %m %d %e %H %I %M %S %.3f %p %a %A
  %b %B %F %T %R %s %j %u %w %z %:z %n %t %%`, unknown `%c` passes through), `date_add`, `date_diff`.
  Built on the Hinnant civil-day algorithms in pure AIL (`dt_days_from_civil` / `dt_civil_from_days`),
  with `floor`-based integer division for negative timestamps. Verified equal to the builtin `date_*`
  over 30 ISO/RFC strings, 8 timestamps × 4 offsets, 10 format strings, 9 `from_parts` maps, add/diff.
  Limit: **IANA zone names need the builtin** (tzdata lives in Rust); `tz_offset_min` covers fixed offsets.
- `std/regex.ail2` (M6 v5): full regex engine in pure AIL (~350 lines): UTF-8 decoder to code points +
  byte offset table; recursive-descent parser for the pattern (mutually recursive group: `rx_p_alt` /
  `rx_p_seq` / `rx_p_atom` / `rx_p_group` / `rx_p_named` / `rx_p_class` / `rx_p_escape` / `rx_p_quant`);
  backtracking VM (`rx_step` / `rx_run`) with task stack + choice stack + 2M-step budget; public API
  `re_test` / `re_find` / `re_match` (groups + named, byte offsets) / `re_find_all` / `re_replace`
  (`$0..$99`, `${N}`, `${name}`, `$$`) / `re_split`. Verified equal to the builtin `re_*` across a 29-case
  corpus for match/find_all/replace/find/split (incl. unicode, lazy quantifiers, backrefs, named groups,
  `(?i)`, `{m,n}`). Limits (documented, builtin still covers them): no lookahead/lookbehind, ASCII-only
  `\w`/case folding, `re_split` on zero-width patterns uses standard semantics (builtin drops the
  unmatched tails).
- Next for M6: have the `json`/`csv`/`ini`/`date`/`regex` builtins delegate to (or be removed in favour
  of) the AIL modules once they are the single source of truth — the AIL sources are now complete enough
  to be that source.

## Acceptance for the program

An AI, given only this repo's docs, should be able to write in AIL without leaving the language:

1. a sorting/parsing algorithm with in-place buffers, a hash map, a state machine (M2, M3, M5);
2. a raw-socket HTTP client, a small service with in-memory state (M1, M4);
3. a call into any system library / platform API (M1);
4. a library written in AIL and reused via `use` — the standard library itself is the existence proof (M6).

Eval target: a cross-domain task suite where **every task is solved in AIL with zero `sh`/python
fallbacks**, first-try pass rate >= Python, output tokens <= Python.


## Sandbox OS-level isolation

Policy key `os: true` (alias `os_isolation`) hardens the in-process capability policy with OS-level
isolation on Linux: a Landlock filesystem ruleset derived from the read/write/exec allowlists plus a
seccomp-BPF filter refusing privileged syscalls (and socket syscalls when networking is denied).
`os` is monotonic on an active sandbox (cannot be turned off) and is reported by `sandbox_get()`.
