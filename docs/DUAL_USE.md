# Dual-use apps: human + AI interfaces from one AIL artifact

AIL apps/tools should be usable by **both people and AI** without a second
hand-written API. This document is the contract for the five pieces built on
2026-12-27.

## Design principles

1. **One source of truth** — a contract/schema is declared once (AIL `fn(...) => ...`
   contracts or an app `spec`), then reused by docs, manifest, CLI, HTTP and MCP.
2. **One dispatch/state path** — humans and AI call the same action dispatcher;
   GUI apps share one `cell` state between native windows and the HTTP bridge.
3. **Pay only when used** — `gui_serve` keeps human requests (`/`, `/state`,
   `/event`) unchanged; manifest/state JSON is computed on demand; native
   backends poll a cheap revision counter instead of re-rendering every frame.
4. **Fail with structured JSON** — errors keep `{code,node,line,deps,msg,stack,data}`
   and may add a conditional `hint` field; MCP/GUI envelopes wrap but never hide
   the original error.
5. **Extensible formats** — versioned `format`/`protocol` strings and additive
   fields; unknown fields are ignored by existing consumers.

## 1. Static self-description: contracts → JSON Schema

- `ail doc <file.ail> --json` → `format: "ail.doc.v1"`, `types`, `nodes`
  (`contract`, `schema`, `deps`, `source`, `action`), `actions`, `$defs`.
- `ail manifest <file.ail> [-o out.json]` → `format: "ail.manifest.v1"`,
  `name`, `actions`, `$defs`.
- An **action** is a top-level node with a `fn(T1, ...) => R` contract.
  - Single object-shaped parameter (`record`/`interface`/`map`): `inputSchema`
    is that object schema (`x-ail-bind: "shape"`).
  - Otherwise parameters are wrapped in an object keyed by lambda parameter
    names (or `arg0`, `arg1`...) with `x-ail-bind: "positional"`.
  - `outputSchema` is the return contract schema.
- Type mapping (JSON Schema 2020-12 subset):
  `number`→number, `string`→string, `bool`→boolean, `nil`→null,
  `list<T>`→array/items, `map<K,V>`→object/additionalProperties,
  `record{...}`→object/properties/required + `additionalProperties: true`
  (AIL records allow extra fields), `interface{...}` likewise,
  `T?`→anyOf[T, null], `A | B`→anyOf, `bytes`/`buffer`→base64 string,
  `fn(...)`→`x-ail-type: "fn"` metadata (`x-ail-signature`, params, returns).
  Type aliases are resolved with a cycle guard and also emitted under `$defs`.

## 2. GUI bridge (`std/gui`)

- `gui_manifest(app)` returns `format: "ail.gui.manifest.v1"`:
  `name`, `title`, `actions` (`{name, role, label, payloadSchema}` collected
  from the current view tree, with select/tab enums and slider min/max),
  `stateSchema` (inferred from current state, depth-capped).
- `gui_serve(app, opts)` adds:
  - `GET /manifest` → app manifest + `protocol: "ail.gui.bridge.v1"`,
    `endpoints`, `event` description.
  - `GET /state.json` → `{ok: true, title, state, accessibility}`.
  - existing `GET /`, `GET /state`, `POST /event` stay compatible.
  - `POST /event` error envelope now carries `code`, `node`, `line`, `data`.
- Shared state: `gui_state`/`gui_dispatch` recognize `_state_cell`/`_rev_cell`.
  `gui_native_run(app, {bridge_port: N})` (or `bridge: true` / `port`) starts
  the same HTTP bridge in a task over the shared state cell; native backends
  (Win32/X11/Wayland/Cocoa) repaint when the revision changes.
- Human event flow stays lean: `POST /event` returns HTML only; AI reads
  `/state.json` after the event. Manifest generation never runs on human paths.

## 3. CLI dual mode (`std/app`)

```ail
use "std/app" as app
spec = {name: "tool", version: "0.1.0", description: "...", actions: [
  {name: "run", description: "do a thing", inputSchema: {type: "object", ...}}
]}
dispatch = (action, payload) => ...
app::app_main(spec, dispatch)
```

- `app --describe` / `--manifest`: print manifest JSON.
- `app --json <action> [payload-json]`: print one line
  `{ok:true,result}` or `{ok:false,error}`; exit 10/15/13 by error class.
- `app --mcp`: stdio MCP server exposing the actions.
- `app <action> [payload-json]`: human-friendly output.
- `app --help` / no args: usage + action list.
- Embedded in every binary (`std/app`), works in interpreter and AOT.

## 4. MCP server (`ail mcp`)

- `ail mcp <file.ail>` reads newline-delimited JSON-RPC 2.0 on stdin
  (also accepts LSP-style `Content-Length` framing) and exposes each local
  `fn`-contract node as an MCP tool.
- Methods: `initialize`, `ping`, `tools/list`, `tools/call`
  (`resources/list`/`prompts/list` return empty lists).
- A call runs a pruned plan containing only the action and its dependency
  closure, so unrelated top-level side effects/printing nodes do not run and
  stdout stays clean for JSON-RPC.
- Tool errors return `{content:[{type:"text",text:<error JSON>}], isError:true}`.
- For AOT binaries, use `std/app`'s `--mcp`.

## 5. Static arity + hints

- `ail check` catches immediate lambda calls `((a,b)=>...)(1)`, let-bound
  lambda calls, node lambda/contract calls, interface-field calls and
  `gui::gui_dispatch` 2-arg calls.
- Arity errors keep the existing message (`expects N args, got M`) and add a
  structured `hint` field only when useful (e.g. use `gui_click(app, action)`
  for nil payload).

## Verification

- `cargo test --release --test cli doc_json_manifest_contract_schemas_and_static_arity_hints`
- `cargo test --release --test cli std_app_cli_dual_mode_and_aot`
- `cargo test --release --test cli mcp_stdio_server_lists_and_calls_actions`
- `cargo test --release --test cli gui_manifest_state_endpoints_and_native_bridge`

## Future extensions (kept compatible)

- Optional node metadata/doc comments surfaced as `description`.
- Explicit action export lists / `@action` annotations; filters for internal
  helper functions.
- `ail build --manifest` embedding the static manifest into the binary for
  zero-runtime-cost `--describe`.
- MCP over HTTP/SSE, resources for app state, `outputSchema` in `tools/list`.
- Auth/rate-limit options on the GUI bridge (already forwarded by `http_serve`
  options when wired).
