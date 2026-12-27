# AIL AI Manual — read this first when writing AIL

This is the task-oriented manual for models (and humans) writing AIL programs. It complements the
exact references rather than replacing them:

| File | Read it for |
|---|---|
| `docs/AI_MANUAL.md` (this file) | Mental model, workflow, pitfalls, tested recipes, where to look next |
| `docs/AI_PROMPT.md` | Compact, paste-as-system-prompt API cheat sheet (all builtins/modules) |
| `docs/STDLIB.md` | Exact signatures, options, return shapes, errors for every builtin and `std/*` module |
| `docs/TOOLING.md` | `ail check/run/build/test/fmt/repl/errors/lsp/doc/debug/service/profile/add/pack` |
| `docs/BNF.md` | Normative grammar |
| `docs/AI_CORE.md` | Design rationale and milestone notes |
| `docs/DESIGN.md` | Evaluator/VM/AOT internals |
| `tests/cli.rs`, `std/*.ail`, `experiment/RESULTS_V4..V7.md` | Working code and real model failure modes |

**Recommended model prompt**

System: paste `docs/AI_PROMPT.md` (or include this manual + the relevant `docs/STDLIB.md` sections).
User: task description, exact input/output contract, and "reply with one fenced ```ail block" (or the
multi-file JSON format if the project has several files).

**Coding loop (always use the compiler as the source of truth)**

1. Write the plan.
2. Run `ail check file.ail`; fix every `E_STATIC` before running.
3. Run `ail run file.ail`; inspect the JSON error (`code`, `msg`, `node`, `line`, `deps`) and fix.
4. Use `verify(cond, "message")` / `attempt` for assertions; `ail test file.ail` reports JSON.
5. Only after interp passes: `ail build file.ail -o app --fast` for an AOT binary if requested.
6. Never guess an API signature: search `docs/STDLIB.md` (`grep -n "name" docs/STDLIB.md`) or `ail errors CODE`.

---

## 1. Mental model

AIL is a **plan-graph / dataflow language**, not Python/JS:

- A plan is a list of top-level nodes: `name = expr` or `name: contract = expr`. A bare expression line
  is an anonymous node. All top-level nodes are evaluated; nodes connected by references form a DAG and
  independent nodes may run in parallel (on threads).
- Side effects follow **dataflow**, not source line order. Two independent nodes that touch the same file
  path can race or fail with `E_EFFECT`. Order them with a value dependency (`w = write_file(p, t)` then
  `read_file(w)`) or with `seq([fn() => ..., fn() => ...])`.
- There are **no statements, classes, assignments, or statement blocks**. Lambdas are expressions.
  `when` is an expression. `let x = e in body` is an expression binding. Recursion is allowed; tail
  calls are optimized.
- Values: `nil`, `bool`, `number` (exact integers + floats), `string`, `bytes`, `buffer`, `list`, `map`
  (string keys), functions, handles (ints), C pointers. Lists/maps/strings are immutable values: `put`,
  `merge`, `update` return new maps. For long loops use the mutable handles `vec_*`, `dict_*`, `buf_*`,
  `cell` instead of rebuilding immutable values every iteration.
- Lambdas have **fixed arity**. A 0-arg thunk is `fn() => expr`. Optional parameters are positional and
  accept `nil` (e.g. `aac_encode(audio, opts)`; call `aac_encode(audio, nil)`). There is no `opts?`
  parameter syntax and no partial application.
- Contracts are optional runtime/static checks: `x: number = 1`, `type Point = record{x: number, y: number}`.
  Types include `any`, `number`, `string`, `bytes`, `buffer`, `bool`, `nil`, `list<T>`, `map<K,V>`,
  `record{...}`, `interface{...}` (function-typed record fields), `fn(T1, ...) => R`, `T?`, unions
  `A | B`, and aliases. Holes `?{type, hint: "...", must: expr}` are unresolved inputs. There are no
  classes, inheritance, methods, generics, or traits: function contracts and interfaces are structural.
- Errors are values in `attempt`: `attempt(fn() => expr, fn(e) => fallback)`. `e` is a map with
  `{code, msg, node, line, stack, data}` (see §4). `fail(msg, kind_or_{code,data}, data?)` raises.

**First rule of translation from Python/JS:** do not write `if`, `for`, `while`, `return`, `try/catch`,
class definitions, or multi-statement lambda bodies. Express logic with `when`, `fold`, `fold_while`,
`loop_while`, `let ... in ...`, and `attempt`.

---

## 2. Syntax and semantics essentials

### Program shape

```ail
# comments start with #
use "mathutil.ail" as mu          # import module (relative to plan / AIL_PATH)

type Pair = record{left: number, right: number}

initial: Pair = {left: 1, right: 2} # node with contract
n = initial["left"] + 1             # node with inferred value
f = (a, b) => a + b                 # lambda node
sum = f(n, 4)
verify(sum == 6, "sum")             # bare expression node
print("DONE", json({sum: sum}))     # print concatenates args with NO spaces -> DONE{"sum":6}
```

- Newlines terminate nodes; an expression may span lines only inside brackets/braces/parentheses.
- Map literals use `{key: value}` (bare identifier keys become strings; `{"key": value}` is also valid).
- `==`, `!=`, `<`, `<=`, `>`, `>=`, `&&`, `||`, `!`; arithmetic `+ - * / %`. `+` works on numbers and
  strings; **lists do not support `+`** (`E_TYPE`) — concatenate with `flat_map([xs, ys], fn(x) => x)`,
  `vec_extend`, or build with `vec_push`.
- `/` is numeric division: `1 / 2 == 0.5`, `4 / 2 == 2` (use `int(...)`, `floor(...)` when you need an
  integer); `%` is remainder (integer `% 0` is `E_TYPE`, no `0x` hex literals).
- `when` is pattern dispatch: `when v { 0 => "zero", n if n > 0 => "pos", _ => "neg" }`. Patterns
  support literals, `_`, bindings, typed bindings `n: number`, list `[a, b]`, map `{k: p}`. Arms are
  tried in order; a failed guard continues. No matching arm is `E_MATCH` (or `E_STATIC` when provably
  non-exhaustive). Use a `_` arm.
- `let x = e in body` is one binding; chain with `in`: `(let a = 1 in let b = 2 in a + b)`. There is no
  `let` statement and no bare `let ... in ...` line without an expression after it.
- Lambdas: `x => expr`, `(a, b) => expr`, `fn() => expr`, `fn(x) => expr`; typed params:
  `(x: number) => x + 1`. Call with `f(x, y)`. Calling with wrong arity is `E_ARITY` (runtime) or
  `E_STATIC` (statically known call).
- Strings are double-quoted; escapes `\n`, `\t`, `\r`, `\"`, `\\`. No string interpolation: use
  `"count = " + str(n)`. `print(a, b, c)` outputs the concatenation with no separator; use
  `print("DONE", json(report))` and parse after the `DONE` prefix.
- Output/serialization: `json(v)` compact JSON; `parse_json(s)`; `verify(cond, msg)`; `eprint(...)`;
  `fail(msg, kind|{code,data}, data?)`.

### Function contracts and structural interfaces

```ail
type Request = record{path: string}
type Response = record{status: number, body: string}
type Handler = interface{handle: fn(Request) => Response}
type Reader = interface{read: fn() => string}
type Writer = interface{write: fn(string) => number}
type ReadWriter = interface{Reader, Writer}      # embedding = flattened field union
type Service = interface{ReadWriter, close: fn() => bool, read: fn() => string}

make = (prefix) => {handle: fn(req: Request) => {status: 200, body: prefix + req["path"]}}
app: Handler = make("/")
resp = app["handle"]({path: "/x"})          # call fields with ["field"](args), not methods

double: fn(number) => number = fn(x) => x * 2
lenfn: fn(string) => number = len
higher: fn(fn(number) => number) => number = fn(f) => f(10)
```

- `fn(T1, ..., Tn) => R` is a fixed-arity function contract. It matches lambdas and callable builtins
  with that arity at runtime; literal lambdas/known call sites are also checked statically (arity,
  parameter annotations contravariantly, return kind covariantly). `E_STATIC`/`E_TYPE`/`E_CONTRACT`
  follow the same error model as other contracts. AOT lambdas keep their arity metadata, so interp and
  AOT behave identically.
- `interface{f1: fn(...) => ..., f2: ...}` is sugar for a `record{...}` whose fields are all function
  types; a non-function field is rejected by `ail check` (`E_STATIC`). Values are ordinary maps, extra
  fields are allowed, and `h["f"](x)` calls a field. Missing fields/wrong field function arity fail
  statically when the literal/contract is known, otherwise at runtime with `E_CONTRACT`.
- Interface composition uses Go-style embedding: a bare type name inside `interface{...}` (e.g.
  `type ReadWriter = interface{Reader, Writer}`, or mixed `interface{ReadWriter, close: fn() => bool}`)
  must resolve to another interface; its fields are flattened into the field union. Same-name fields
  with the same contract merge (and an explicit field may repeat an embedded one), conflicting contracts
  / cycles / embedding a non-interface type are `E_STATIC`. There is no method promotion, default
  implementation, or inheritance of behavior — only required fields.
- Annotate interface implementation parameters (e.g. `fn(req: Request) => ...`) when you want runtime
  `E_TYPE` enforcement for arguments; runtime function-contract checks otherwise only compare arity.
  Keep interfaces small and explicit; do not expect classes, `self`, inheritance, or generic parameters.

### `when`, `loop_while`, `fold_while`

```ail
# loops are builtins, not syntax
total = loop_while([0, 0], fn(s) => s[1] < 1000, fn(s) => [s[0] + s[1] + 1, s[1] + 1])
found = loop_while(1, fn(i) => i < 1000, fn(i) => when i * i { q if q > 500 => stop(i), _ => i + 1 })

xs = [1, 2, 3, 4]
evens = fold_while(xs, [], fn(acc, x) => when x % 2 {
  0 => continue(flat_map([acc, [x]], fn(a) => a)),
  _ => continue(acc)
})
```

Critical loop rules:
- `loop_while(init, cond_fn, body_fn)` returns the state; `stop(v)` breaks and returns `v`.
- **Returning `nil` from the body STOPS the loop and returns the current state** (it does not continue).
  For a retry loop that has not succeeded yet, return a non-nil sentinel such as `0`.
- `fold_while(xs, init, (acc, x) => ...)`: `continue(v)` keeps going, `stop(v)` returns `v`; nil stops and
  keeps the previous accumulator. A 4-argument form `fold_while(xs, init, pred, body)` checks `pred`.
- `fold(xs, init, (acc, x) => ...)` is a plain fold. `loop_while` is stack-safe for large iteration counts;
  non-tail recursion is capped at depth 1000 (`E_DEPTH`).

### Modules and contracts

- Local module: `use "mathutil.ail" as mu`; call `mu::gcd(a, b)`. Flat import `use "mathutil.ail"`
  merges exported top-level nodes into the current namespace. `use "std/<name>"` loads an embedded std
  module; `use "std/json" as j` namespaces it (`j::json_encode`).
- Modules export top-level nodes; avoid duplicate names in flat imports; prefer `as alias` for multi-file
  projects.
- `ail check` checks: duplicate nodes, unbound names, contract mismatches, wrong lambda/builtin arity,
  wrong builtin argument kinds, non-exhaustive/dead `when`, `get`/`get_or` value kinds, and unordered
  file-effect conflicts (`E_EFFECT`). Run it before every run.

---

## 3. Side effects, ordering, and concurrency (top failure source)

**Rule: if side effects depend on each other, connect them by dataflow or `seq`.**

```ail
# Bad: two independent nodes write/read the same path -> E_EFFECT / race
# write_file("a.txt", "hi")
# read_file("a.txt")

# Good: use the returned path as a dependency
p = write_file("a.txt", "hi")        # write_file returns the path
txt = read_file(p)

# Good: explicit order; seq returns the results in order
r = seq([
  fn() => write_file("b.txt", "one"),
  fn() => append_file("b.txt", "two"),
  fn() => read_file("b.txt")
])
verify(r[2] == "onetwo", "seq order")
```

Other ordering facts:
- `mkdir`, `write_file`, `write_json`, `append_file`, `rename`, `copy_file`, `sqlite_*`, `shared_state_*`,
  `http_serve`, net handles, channels, cells: connect them or put them in `seq([...])`.
- SQLite calls on the same database path should use `seq` or `sqlite_batch` (one connection for a batch);
  data dependencies on returned values also order them.
- `seq` thunks are `fn() => expr` (zero-arg lambdas). `transaction([...], {rollback: fn(e) => ...})` runs
  sequentially and rolls back on failure.

### HTTP server + client in one plan

`http_serve` blocks; start it with `task(fn() => http_serve(...))`. The client must be in the same
dependency layer as the server (inline retries in the client node, not in a separate helper node that
can be scheduled after `await`). Keep the server alive by making `await(srv)` depend on the client result.

```ail
port = 18381
srv = task(fn() => http_serve(port, req => {status: 200, headers: {"Content-Type": "text/plain"}, body: "hello " + req["path"]}, {host: "127.0.0.1", max_requests: 1, timeout_ms: 5000}))
url = "http://127.0.0.1:" + str(port) + "/x"
resp = loop_while(0, fn(r) => r == 0, fn(r) => when attempt(fn() => http_get(url, {timeout_s: 2}), e => nil) {
  nil => when sleep_ms(50) { _ => 0 },
  v => stop(v)
})
verify(resp["status"] == 200 and contains(resp["body"], "hello /x"), "http roundtrip")
sd = when resp { _ => await(srv) }          # await server after client work
print("DONE", json({status: resp["status"], served: sd["served"]}))
```

- Use `max_requests` equal to the number of requests you will send; if you send fewer, `await(srv)` waits
  until `timeout_ms`. The retry body returns `0` (non-nil) while waiting and `stop(v)` on success.
- HTTPS/TLS: pass `tls_cert: "cert.pem", tls_key: "key.pem"` to `http_serve`; client uses
  `{ca_file: "cert.pem"}` (or `{verify_tls: false}` for self-signed testing). TLS failures are `E_TLS`.
- Raw sockets: `net_tcp_connect`, `net_tcp_listen`, `net_accept`, `net_read`, `net_write`, `net_close`;
  use `net_tls_connect` / `net_tls_accept` to upgrade. `net_*` accepts optional opts maps; errors `E_NET`.
- Ping/event loop: `poll_new/add/mod/del/wait/close`; nonblocking `net_read/net_write` return `nil` when
  not ready. Signals: `signal_subscribe`, `signal_next`, `signal_send`; file watching: `watch_dir`,
  `watch_next`, `watch_close`.

### Concurrency primitives

- `task(fn() => expr) -> handle` runs on a thread; `await(h)` returns its value (re-raises its error);
  `cancel(h)` / `cancelled()`; `gather([thunks...], {on_error: "fail"|"collect"})`.
- `channel(cap?) -> ch`; `send(ch, v)`, `recv(ch)` -> `{value: v}` or `nil` (closed), `recv(ch, {timeout_ms: N})`
  -> `{value}|{timeout:true}|nil`, `try_recv(ch)`, `close(ch)`.
- `cell(v)`, `cell_get(c)`, `cell_set(c, v)`, `cell_update(c, fn(old) => new)` for shared mutable state.
- Use `seq` or data dependencies to order operations on the same channel/cell handle.

---

## 4. Errors, assertions, debugging

- `attempt(fn() => expr, fn(e) => fallback)` catches runtime errors; `e` is a map:
  `{code, msg, node, line, deps, stack, data}`. Use `attempt(...)[...]` carefully: if the first thunk
  succeeds you get its value, not a map. For "try and inspect" use:
  `attempt(fn() => {ok: true, value: f()}, fn(e) => {ok: false, code: e["code"], msg: e["msg"]})`.
- `fail("message", "user"|"ml"|...|{code: "E_*", data: ...}, data?)` raises a structured error;
  `attempt` sees `code`, `msg`, `stack`, `data`.
- `verify(cond, "message")` fails with `E_VERIFY` (exit 10); `verify_eq(actual, expected, {hint}?)` prints
  expected/got; `validate(value, schema)` returns `{ok, errors}`.
- Exit codes: `E_VERIFY`/`E_CONTRACT` -> 10, `E_STATIC`/`E_EFFECT` -> 15, `E_DEBUG` -> 5, other runtime
  errors -> 13. `ail errors [--json] [CODE...]` prints the 70-code registry (`src/errors.rs`).
- Debugging: `ail run file.ail --debug [--step] [--break a,b]` (commands `c/s/p <node>/w/v/b/d/q`);
  `AIL_TRACE=trace.jsonl` + `ail profile trace.jsonl`; `ail errors CODE` explains a code.
- Typical fixes:
  - `E_STATIC` at `ail check`: unbound name / wrong arity / wrong kind / non-exhaustive `when` /
    `E_EFFECT` file conflict. The message names the node and line.
  - `E_TYPE`: wrong value kind at runtime (e.g. `+` on lists, `get` on a string, `contains` on a list).
  - `E_ARITY`: lambda fixed arity; check the definition (`gui_dispatch` is 3 args, `gui_click` 2).
  - `E_INDEX`: list index out of range or missing map key; use `has`/`get_or`/bounds checks.
  - `E_MATCH`: add a `_` arm to `when`.
  - Module errors: `E_AUDIO`, `E_VIDEO`, `E_IMAGE`, `E_ML` (ML/tensor/autodiff), `E_GUI`, `E_TLS`,
    `E_FFI`, `E_DB` (SQLite/shared state), `E_HTTP`, `E_ENCODING`, `E_SANDBOX`, etc. Catch with `attempt`.

---

## 5. Tested recipes (copy and adapt)

All complete examples below were checked with `ail check` and run with `ail run` on the release binary.
Keep the `DONE` prefix convention if a downstream verifier expects it (`print("DONE", json(...))` outputs
`DONE{...}` because `print` concatenates without spaces).

### Recipe 1 — JSON/file report (CLI-style)

```ail
data = {name: "demo", items: [1, 2, 3]}
out = write_json("report.json", data)
loaded = read_json(out)
total = sum(loaded["items"])
verify(total == 6 and loaded["name"] == "demo", "report roundtrip")
print("DONE", json({total: total, name: loaded["name"]}))
```

### Recipe 2 — HTTP server + client with retry (same plan)

```ail
port = 18381
srv = task(fn() => http_serve(port, req => {status: 200, headers: {"Content-Type": "text/plain"}, body: "hello " + req["path"]}, {host: "127.0.0.1", max_requests: 1, timeout_ms: 5000}))
url = "http://127.0.0.1:" + str(port) + "/x"
resp = loop_while(0, fn(r) => r == 0, fn(r) => when attempt(fn() => http_get(url, {timeout_s: 2}), e => nil) {
  nil => when sleep_ms(50) { _ => 0 },
  v => stop(v)
})
verify(resp["status"] == 200 and contains(resp["body"], "hello /x"), "http roundtrip")
sd = when resp { _ => await(srv) }
print("DONE", json({status: resp["status"], served: sd["served"]}))
```

### Recipe 3 — Ordered SQLite writes and query

```ail
db = "recipes.db"
r = seq([
  fn() => sqlite_exec(db, "CREATE TABLE IF NOT EXISTS notes(id INTEGER PRIMARY KEY, body TEXT)"),
  fn() => sqlite_exec(db, "INSERT INTO notes(body) VALUES (?)", ["alpha"]),
  fn() => sqlite_exec(db, "INSERT INTO notes(body) VALUES (?)", ["beta"]),
  fn() => sqlite_query(db, "SELECT id, body FROM notes ORDER BY id")
])
rows = r[3]
verify(len(rows) == 2 and rows[0]["body"] == "alpha" and rows[1]["body"] == "beta", "sqlite order")
print("DONE", json({rows: rows}))
```

### Recipe 4 — Multi-file project

`mathutil.ail`:

```ail
gcd = (a, b) => (loop_while([a, b], fn(s) => s[1] != 0, fn(s) => [s[1], s[0] % s[1]]))[0]
lcm = (a, b) => (a / gcd(a, b)) * b
```

`main.ail`:

```ail
use "mathutil.ail" as mu
g = mu::gcd(48, 18)
verify(g == 6 and mu::lcm(4, 6) == 12, "module functions")
print("DONE", json({gcd: g}))
```

### Recipe 5 — Concurrency: task + channel + await

```ail
ch = channel()
producer = task(fn() => seq([
  fn() => send(ch, 1),
  fn() => send(ch, 2),
  fn() => close(ch)
]))
values = loop_while(vec_new(), fn(v) => true, fn(v) => when recv(ch) {
  {value: x} => vec_push(v, x),
  nil => stop(vec_to_list(v))
})
done = await(producer)
verify(values == [1, 2] and len(done) == 3, "channel values")
print("DONE", json({values: values}))
```

### Recipe 6 — FFI against libc (Linux/macOS; on Windows load a DLL with `ffi_open("path.dll")`)

```ail
h = ffi_open("")
n = ffi_call(h, "strlen", "ulong(char*)", ["AIL"])
eq = ffi_call(h, "strcmp", "int(char*, char*)", ["abc", "abc"])
verify(int(n) == 5 and eq == 0, "ffi calls")
print("DONE", json({len: int(n), cmp: eq}))
```

For structs: `ffi_struct("Name", "int x; double y", nil)` (or field list) **before** using it; register
parsed headers with `ffi_define_structs(ffi_parse_header(src))`. Callbacks:
`cb = ffi_callback("int(int, double)", (a, b) => int(a + b))`; variadic callbacks require an explicit
typed tail (`"int(const char*, ...:int,int)"`), otherwise `E_FFI`.

### Recipe 7 — Audio roundtrip (pure AIL WAV)

```ail
use "std/audio" as au
tone = au::audio_tone(8000, 440, 0.1, 0.5)
wav = au::wav_encode16(tone)
back = au::wav_decode(wav)
verify(back["rate"] == 8000 and back["channels"] == 1 and au::audio_frames(back) > 0, "wav roundtrip")
print("DONE", json({bytes: len(wav), frames: au::audio_frames(back)}))
```

AAC and video use system `ffmpeg`/`ffprobe` (runtime-probed; missing binaries give `E_AUDIO`/`E_VIDEO`):
`au::aac_encode(audio, {mux: "adts", bitrate: 32000})`, `au::aac_decode(bytes)`,
`vid::video_probe(bytes)`, `vid::video_decode(bytes, {max_frames: 1})`,
`vid::video_encode({width, height, fps, frames}, nil)`, `vid::video_extract_audio(bytes)`.

### Recipe 8 — GUI state, dispatch, HTML/local state, accessibility

```ail
use "std/gui" as gui
app = gui::gui_app("Demo", {count: 0}, fn(s) => gui::gui_window("Demo", [
  gui::gui_label("count = " + str(s["count"]), {}),
  gui::gui_button("Increment", "inc", {}),
  gui::gui_input("note", get_or(s, "note", ""), "note", {})
], {}), fn(s, e) => when e["action"] {
  "inc" => put(s, "count", s["count"] + 1),
  "note" => put(s, "note", str(e["payload"])),
  _ => s
})
a1 = gui::gui_dispatch(app, "inc", nil)      # gui_dispatch(app, action, payload): ALWAYS 3 args
a2 = gui::gui_dispatch(a1, "note", "hi")
st = gui::gui_state(a2)
html = gui::gui_render_html(a2)
text = gui::gui_render_text(a2)
ax = gui::gui_accessibility(a2)
verify(st["count"] == 1 and st["note"] == "hi", "gui state")
verify(contains(html, "guiSnap") and contains(html, "data-gui-key"), "html local state")
verify(contains(text, "count = 1") and len(ax) > 0, "text + a11y")
print("DONE", json({count: st["count"], note: st["note"]}))
```

Widgets: `gui_window`, `gui_vbox`, `gui_hbox`, `gui_panel`, `gui_label`, `gui_heading`, `gui_button`,
`gui_input`, `gui_textarea`, `gui_select`, `gui_checkbox`, `gui_radio`, `gui_slider`, `gui_tabs`,
`gui_modal`, `gui_tooltip`, `gui_progress`, `gui_image`, `gui_canvas`, `gui_table`, `gui_list`,
`gui_spacer`, `gui_divider`, `gui_html`. `gui_click(app, action)` is the 2-arg alias for a nil payload.
`gui_serve(app, opts)` serves HTML/events; `gui_native_run(app, {backend?, timeout_ms?})` opens a native
window (`win32`/`cocoa`/`wayland`/`x11`, auto-selected by OS/display; Cocoa requires macOS).

### Recipe 8b — Dual-use app (human + AI)

```ail
use "std/app" as app
spec = {name: "counter", version: "0.1.0", description: "demo", actions: [
  {name: "add", description: "add one", inputSchema: {type: "object", properties: {n: {type: "number"}}, required: ["n"]}}
]}
dispatch = (action, payload) => when action {
  "add" => payload["n"] + 1,
  _ => fail("unknown action " + str(action), "args")
}
app::app_main(spec, dispatch)
```

`app --describe` prints the manifest; `app --json add '{"n":41}'` prints
`{"ok":true,"result":42}`; `app --mcp` serves the same actions over stdio MCP.
For GUI apps use `gui::gui_manifest(app)` and `gui::gui_serve` (`/manifest`,
`/state.json`, `/event`); `gui::gui_native_run(app, {bridge_port: N})` opens
the same bridge alongside a native window. Static `fn`-contract actions can be
exported without writing `std/app`: `ail manifest file.ail` / `ail mcp file.ail`.

### Recipe 9 — Tensor graph autograd + SGD

```ail
use "std/tensor" as t
xs = t::tensor([4, 1], [0.0, 1.0, 2.0, 3.0])
ys = t::tensor([4, 1], [1.0, 3.0, 5.0, 7.0])
init = {w: t::tensor_var("w", [1, 1], [0.0]), b: t::tensor_var("b", [1], [0.0])}
res = loop_while({i: 0, p: init, loss: 0.0}, fn(s) => s["i"] < 200, fn(s) => (
  let pred = t::tensor_add(t::tensor_matmul(xs, s["p"]["w"]), s["p"]["b"]) in
  let loss = t::tensor_mse(pred, ys) in
  let bd = t::tensor_backward(loss) in
  {i: s["i"] + 1, p: t::tensor_sgd(s["p"], bd["grads"], {lr: 0.05}), loss: bd["loss"]}
))
w = res["p"]["w"]["data"][0]
b = res["p"]["b"]["data"][0]
verify(abs(w - 2.0) < 0.02 and abs(b - 1.0) < 0.02 and res["loss"] < 0.001, "linear fit")
print("DONE", json({w: w, b: b, loss: res["loss"]}))
```

Tensor rules: shapes are integer lists; `data` is flat row-major; `tensor_var(name, shape, data)` leaves
track gradients by name; `tensor_backward(loss)` returns `{loss, grads: {name: {shape, data}}}`;
`tensor_sgd(params, grads, {lr})` returns new params; Adam uses `tensor_adam_init(params)` then
`tensor_adam_step(params, grads, state, {lr}) -> {params, state}`. Errors are `E_ML`; OpenCL is
probe-only (`tensor_opencl_probe()`) and execution is CPU.

### Recipe 10 — Local HTTPS server/client pattern

Requires `tls_cert.pem` and `tls_key.pem` in the planning directory (self-signed cert with SAN matching
the client URL, e.g. `127.0.0.1`). This is the same shape as Recipe 2 with TLS options:

```ail
srv = task(fn() => http_serve(18557, req => {status: 200, headers: {"Content-Type": "text/plain"}, body: "secure ok"}, {host: "127.0.0.1", max_requests: 1, timeout_ms: 8000, tls_cert: "tls_cert.pem", tls_key: "tls_key.pem"}))
url = "https://127.0.0.1:18557/secure"
resp = loop_while(0, fn(r) => r == 0, fn(r) => when attempt(fn() => http_get(url, {ca_file: "tls_cert.pem"}), e => nil) {
  nil => when sleep_ms(50) { _ => 0 },
  v => stop(v)
})
verify(resp["status"] == 200 and contains(resp["body"], "secure ok"), "tls roundtrip")
sd = when resp { _ => await(srv) }
print("DONE", json({status: resp["status"], served: sd["served"]}))
```

Use `verify_tls: false` only for local/self-signed tests; production clients should use `ca_file` or the
system CA store. TLS errors are `E_TLS`.

---

## 6. API index by task

This is the quick lookup; `docs/STDLIB.md` has full options/return maps. Search it with
`grep -n "keyword" docs/STDLIB.md` (sections: Files, Numbers, Text/regex, Dates, CSV/TOML/YAML/INI,
SQLite, systemd, shared state, packet/raw sockets, DOM, HTTP, WebSocket, bytes, compression/crypto,
buffer, vec/dict, net/DNS, FFI, sandbox, loops, concurrency, system integration, testing, browser).

### Core builtins (most-used signatures)

- Output/JSON/types: `print(...)` (no separator), `json(v)`, `parse_json(s)`, `len(x)`, `str(v)`,
  `int(v)`, `type(v)`; `fail(msg, kind_or_{code,data}, data?)`; `exit(code)`.
- Collections: `range(n)` or `range(a, b)`; `map(xs, fn(x) => ...)`, `filter(xs, fn(x) => bool)`,
  `fold(xs, init, fn(acc, x) => ...)`, `fold_while(...)`, `all(xs, fn(x) => bool)`, `any(xs, fn(x) => bool)`
  (**always 2 args**; for list membership write `any(xs, fn(x) => x == v)`); `sum(xs)`, `min(xs)`,
  `max(xs)`, `sort(xs)`, `sort_by(xs, fn)`, `find(xs, fn)`, `find_index(xs, fn)`,
  `flat_map(xs, fn(x) => list)`, `zip(xs, ys)`, `uniq(xs)`, `slice(xs, start, end)`, `count(xs)`,
  `rev(xs)`.
- Maps: `get(m, k)`, `get_or(m, k, default)` (string keys), `has(m, k)`, `put(m, k, v)`,
  `merge(m1, m2, ...)`, `update(m, k, default, fn(old) => new)`, `keys(m)`, `entries(m)`, `values(m)`
  (maps return values in key order; `values(list)` returns the list).
- Text: `lines(s)`, `split(s, sep)`, `join(sep, xs)`, `trim(s)`, `contains(s, sub)` (**string only**),
  `startswith(s, p)`, `endswith(s, p)`, `upper(s)`, `lower(s)`, `replace(s, old, new)`.
- Files: `read_file(p)`, `write_file(p, text)` -> path, `append_file(p, text)` -> path,
  `read_json(p)`, `write_json(p, v)` -> path, `read_lines(p)`, `read_bytes(p)`, `write_bytes(p, b)`,
  `file_exists`, `file_size`, `list_dir`, `glob(pattern, {root: dir})`, `mkdir(p)` -> path,
  `join_path(a, b)`, `parent(p)`, `basename(p)`, `extension(p)`, `temp_dir()`, `remove_file`, `rename`,
  `copy_file`, `cwd()`, `env(name, default?)`.
- CLI: `args()`, `cli(spec?)`, `arg(name, default?)`, `read_line()`, `read_stdin()`,
  `read_stdin_bytes()`, `eprint(...)`, `log(level, msg, fields?)`, `debug(label, value)`,
  `sh(cmd) -> {code, out, err}`, `exec(prog, args) -> {code, out, err}`.
- Ordering/concurrency/testing: `seq([fn() => ...])`, `transaction([...], {rollback: fn})`,
  `gather([...], {on_error})`, `verify`, `verify_eq`, `validate`, `attempt`, `task(fn() => ...)`,
  `await(h)`, `cancel(h)`, `cancelled()`, `channel(cap?)`, `send`, `recv`, `close`, `cell`,
  `cell_get`, `cell_set`, `cell_update`, `sleep_ms(ms)`.
- HTTP: `http_get(url, opts?)`, `http_post(url, body, opts?)`,
  `http_request(url, {method?, headers?, body?, timeout_s?, follow_redirects?, verify_tls?, ca_file?,
  cert_file?, key_file?, decompress?, http2?, proxy?})` -> `{status, body, body_bytes, headers, url}`;
  `http_download(url, path, opts?)`; `http_serve(port, req => response, {host?, max_requests?,
  timeout_ms?, tls_cert?, tls_key?, tls_client_ca?, rate_limit?, bearer_token?, auth?})` -> server summary;
  `ws_exchange(url, [messages], opts?)`; `ws_serve(port, msg => reply, opts?)`.
- SQLite/shared state: `sqlite_query(path, sql, params?) -> rows`,
  `sqlite_exec(path, sql, params?) -> {changes, last_id}`,
  `sqlite_batch(path, [sql|{sql, params}], {transaction?})`; `shared_state_get/set/delete/update/incr/
  list/tx/wait(path, ...)` (all cap checks apply).
- Bytes/encoding/crypto: `bytes_from_text`, `bytes_to_text`, `bytes_to_text_lossy`, `bytes_from_ints`,
  `bytes_to_ints`, `bytes_slice`, `bytes_concat`, `b64_encode/decode`, `hex_encode/decode`,
  `sha256`, `sha512`, `hmac_sha256`, `random_bytes(n)`, `zlib_compress/decompress`,
  `gzip_compress/decompress`, `aes_gcm_encrypt/decrypt`, `aes_cbc_encrypt/decrypt`,
  `chacha20_poly1305_encrypt/decrypt`, `x25519`, `ed25519_sign/verify/ed25519_public`, `poly1305`,
  `rsa_verify_sha256`, `ecdsa_p256_verify`, `ecdsa_p521_verify`; see STDLIB for exact argument/byte
  sizes and errors (`E_ENCODING`/`E_CRYPTO`/`E_ARGS`).
- FFI: `ffi_open(lib?|"")`, `ffi_call(h, "sym", "ret(types...)", [args])`, `ffi_close(h)`,
  `ffi_alloc/ffi_free/ffi_get/ffi_set`, `ffi_struct(name, fields, is_union?)`,
  `ffi_callback(sig, fn)`, `ffi_callback_error(cb)`, `ffi_parse_header(src)`, `ffi_load_header(path)`,
  `ffi_define_structs(parsed)`; errors `E_FFI` (register structs before use).
- System: `pid`, `pid_alive`, `signal_subscribe/next/send`, `watch_dir/watch_next/watch_close`,
  `daemonize(opts?)`, `systemd_unit(opts)`, `poll_new/add/mod/del/wait/close`, `net_resolve`,
  `net_tcp_connect/listen/accept/read/read_exact/read_all/write/close`, `net_udp_bind/send/recv`,
  `net_unix_listen/connect`, `net_tls_connect/accept`, `raw_socket_open/send_to/recv_from/close`,
  `ipv4_packet_build/parse`, `udp_packet_build/parse`, `icmp_echo_build/parse`.

### Embedded std modules (`use "std/<name>" as alias`)

| Module | Use for / key exports |
|---|---|
| `std/json` | `json_encode(v)`, `json_decode(s)` (AIL-written; bad input `E_USER`) |
| `std/csv`, `std/ini` | CSV/INI codecs (`csv_parse/csv_records/csv_write`, `ini_parse/ini_write`); flat import shadows builtins |
| `std/regex` | AIL regex engine (`re_test`, `re_find`, `re_match`, `re_find_all`, `re_replace`, `re_split`); backtracking subset, **no lookaround** — use the builtin `re_*` functions for lookahead/lookbehind |
| `std/date` | UTC / fixed-offset dates (`date_parse`, `date_format`, `date_parts`, `date_add`, `date_diff`) |
| `std/image` | RGBA images + PNG/BMP/PPM/GIF/JPEG/WebP codecs and pixel ops (`image_new`, `image_crop`, `image_resize_nearest`, `image_diff`, `png_encode`, `jpeg_decode`, `gif_decode_frames`, ...) |
| `std/audio` | WAV/FLAC/MP3/Opus/Vorbis/AAC audio (`audio_tone`, `wav_encode16`, `wav_decode`, `audio_frames`, `audio_rms`, `audio_trim`, `aac_encode`, `aac_decode`, ...) |
| `std/video` | `video_probe(bytes)`, `video_decode(bytes, opts)`, `video_encode(video, opts)`, `video_extract_audio(bytes)` via `ffprobe`/`ffmpeg`; errors `E_VIDEO` |
| `std/dataframe` | Tables `{columns, rows}`: `df_from_csv`, `df_filter`, `df_map_col`, `df_group_agg`, `df_join`, `df_to_records`, ... (`E_DATAFRAME`) |
| `std/linalg` | Matrices/vectors: `zeros`, `identity`, `matmul`, `dot`, `det`, `solve`, `inverse`, ... |
| `std/stats` | `mean`, `median`, `quantile`, `variance`, `correlation`, `linreg`, `histogram`, `normal_cdf`, ... |
| `std/ml` | `sigmoid`, `relu`, `softmax`, `layer_forward`, `mlp_forward`, `knn`, `logistic_fit`, `kmeans`, `confusion_matrix` |
| `std/tensor` | CPU tensor graph/autograd: `tensor`, `tensor_var`, `tensor_matmul`, `tensor_mse`, `tensor_backward`, `tensor_sgd`, `tensor_adam_init`, `tensor_adam_step`, `tensor_opencl_probe`; CPU execution, `E_ML` |
| `std/autodiff` | Symbolic expressions + `ad_diff`, `ad_grads`, `ad_sgd`, `ad_adam` (`E_AUTODIFF`) |
| `std/gui` | Declarative GUI (see Recipe 8): `gui_app`, widgets, `gui_dispatch`, `gui_click`, `gui_render_html`, `gui_render_text`, `gui_accessibility`, `gui_serve`, `gui_native_run`; `E_GUI` |
| `std/async` | `after(ms, fn)`, `timeout(ms, fn)`, `select(channels, timeout_ms)` |
| `std/tcp_server` | `tcp_serve(port, handler, opts?)` concurrent TCP server on `task` + `net_*` |
| `std/browser` | Headless Edge/Chrome/Chromium DOM bridge + screenshots + WebGL `gl.readPixels` (optional external browser) |
| `std/redis`, `std/smtp`, `std/mqtt`, `std/pop3`, `std/ftp`, `std/imap`, `std/postgres`, `std/mysql`, `std/mongo`, `std/protobuf`, `std/grpc`, `std/ssh`, `std/amqp`, `std/kafka` | Protocol clients/servers; see STDLIB module table and tests; each has `E_*` errors and client functions return structured maps |

For any module not listed above, search `docs/STDLIB.md` module table; unknown `std/<name>` is `E_IMPORT`.

---

## 7. Common mistakes from real model runs (v4–v7)

| Mistake | Symptom | Correct form |
|---|---|---|
| `gui_dispatch(app, action)` with 2 args | `E_ARITY: lambda expects 3 args, got 2` | `gui_dispatch(app, action, nil)` or `gui_click(app, action)` |
| `any(xs)` with 1 arg | `E_STATIC: builtin 'any' expects 2 args, got 1` | `any(xs, fn(x) => x == v)` |
| `contains(xs, v)` on a list | `E_TYPE: contains: string expected, got list` | `any(xs, fn(x) => x == v)` |
| `loop_while` retry body returns `nil` | Loop exits immediately `E_VERIFY` / missing result | return `0` while retrying; `stop(v)` on success |
| `let` without `in`, or two `let`s on one line without nested `in` | `E_PARSE` | `let a = ... in let b = ... in body` inside `(...)` |
| expecting `+` to concatenate lists | `E_TYPE` | `flat_map([xs, ys], fn(x) => x)` or `vec_extend` |
| independent file nodes write then read same path | `E_EFFECT` or flaky `E_IO` | data dependency (`w = write_file(...)`, `read_file(w)`) or `seq([...])` |
| `http_serve` in a normal node | plan hangs/blocks | `srv = task(fn() => http_serve(...))`, client retry, `await(srv)` after client result |
| waiting for `http_serve` with `max_requests` > requests sent | `await(srv)` waits until timeout | set `max_requests` to exact request count (or add timeout) |
| FFI struct used before registration | `E_FFI` / wrong layout | `ffi_struct(...)` / `ffi_define_structs(...)` before `ffi_get/ffi_call` |
| optional argument omitted instead of `nil` | `E_ARITY` | pass `nil` as the final positional opts argument (e.g. `aac_encode(audio, nil)`) |
| `x + 1` on a map/list or `get_or(m, 1, ...)` | `E_TYPE` / key kind error | inspect `type(x)`, use string map keys |
| Python-style `if/for/while/return/def` | `E_PARSE` | `when`, `loop_while`, `fold`, lambdas, `let ... in` |
| `print("DONE", result)` expected space | verifier sees `DONE{...}` not `DONE {...}` | parse `DONE` prefix, or print separately: `print("DONE"); print(json(...))` |
| `tensor_backward` result indexed like a tensor | `E_INDEX` / `E_TYPE` | `bd = tensor_backward(loss); grads = bd["grads"]; g = grads["w"]["data"]` |
| `std/tensor` `matmul` on vectors | `E_ML` | 2-D shapes `[m,n]` × `[n,p]`; reshape first with `tensor_reshape` |

---

## 8. Verification checklist before returning code

- [ ] `ail check file.ail` passes (no `E_STATIC` / `E_EFFECT`).
- [ ] `ail run file.ail` exits 0 and prints the requested output/files.
- [ ] Inputs/outputs match the task contract exactly (keys, JSON types, filenames, `DONE` prefix).
- [ ] Side effects are ordered (`seq`/data dependency); no two independent nodes touch the same file/handle.
- [ ] Every lambda call uses the exact arity; optional opts are positional (`nil` if unused).
- [ ] `when` has a catch-all `_` arm unless the subject is statically exhaustive.
- [ ] Loops terminate; `loop_while` bodies never accidentally return `nil`.
- [ ] Module errors are caught with `attempt` only where a fallback is intended; unexpected errors remain visible.
- [ ] For multi-file tasks, reply with the exact requested format (single fenced ```json mapping filenames to
      full source, or separate fenced ```ail blocks as requested) — no extra prose inside code blocks.
- [ ] If asked for AOT: `ail build file.ail -o out` succeeds and running `out` matches `ail run file.ail`.
