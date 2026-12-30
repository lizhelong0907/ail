# CLI tooling: test, fmt, repl, errors and traces

## `ail test <file-or-dir>...`

Runs each plan (directories are searched recursively for `*.ail`, sorted)
with empty holes, continues across failures, and prints one JSON summary line:

```json
{"ok":false,"passed":1,"failed":1,"tests":[
  {"file":"tests/fail.ail","ok":false,"ms":0,"error":{"code":"E_VERIFY","node":"v","line":2,"deps":["a"],"msg":"verification failed: fail"}},
  {"file":"tests/pass.ail","ok":true,"nodes":2,"ms":0}
]}
```

Exit code is 0 when all pass, otherwise the first failing error's exit code
(`E_VERIFY`/`E_CONTRACT` -> 10, static errors -> 15, other runtime -> 13).
Plans use `verify(...)` / `attempt(...)` as assertions; the runner needs no
special test syntax.

## Error provenance (`deps`)

Every runtime/static JSON error now includes `"deps":[...]`: the transitive
plan-node dependencies of the failing node (sorted). Interpreter and AOT both
populate it. Errors also include `"stack":[...]` (lambda call frames, innermost
first, formatted `name @ call_node`; collected while unwinding in both the
interpreter and AOT — AOT native lambda closures carry their node name, and
nested frames reuse the outer plan-node context like the interpreter) and
`"data":null|<json>` from user-defined `fail(msg, {code, data})`.
Example:

```json
{"code":"E_VERIFY","node":"c","line":3,"deps":["a","b"],"msg":"verification failed: bad","stack":["inner @ c"],"data":null}
```

## Error-code registry (`ail errors`)

Every `E_*` code is registered once in `src/errors.rs` as
`ErrorInfo { code, exit_code, category, summary }`. `AilError::exit_code()` looks the code up in that
table (unknown/custom `fail` codes fall back to 13); `codegen::runtime_source()` embeds `errors.rs` into the
AOT runtime so interpreter and AOT binaries map error codes to exit statuses identically.

```
ail errors                 # aligned table: CODE EXIT CATEGORY SUMMARY
ail errors --json          # [{"code":"E_VERIFY","exit_code":10,"category":"core","summary":"..."},...]
ail errors E_VERIFY E_IO   # filter exact codes (unknown code -> JSON E_ARGS, exit 13)
```

Exit-code classes (preserved from the interpreter and now table-driven):

| exit | codes |
|---|---|
| 0 | success |
| 5 | `E_DEBUG` |
| 10 | `E_VERIFY`, `E_CONTRACT` |
| 13 | parse / type / arity / args / IO / hole / cycle / runtime / protocol / custom codes (fallback) |
| 15 | `E_STATIC`, `E_EFFECT` |

Categories are `core`, `io`, `toolchain`, `sandbox`, `ffi`, `net`, `crypto`, `data`, `protocol`,
`math`, `media`, `ui`, and `system`. The integration test
`error_code_registry_covers_sources_and_matches_exit_codes` scans every `E_[A-Z0-9_]*` literal in
`src/*.rs` (excluding `errors.rs`) and `std/*.ail`, requires it to be registered, and checks that
`E_VERIFY` exits 10 in both interpreter and AOT with byte-identical JSON stderr,
`E_STATIC` exits 15, parse errors exit 13, and unknown filters are `E_ARGS`. Human and JSON output are
documented here; `docs/STDLIB.md` and `docs/AI_PROMPT.md` point to `ail errors` as the single source.

## AOT build options (`ail build`)

```
ail build app.ail -o app [--holes holes.json] [--sandbox POLICY]
                            [--opt-level 0..3 | --fast] [--target TRIPLE]
                            [--windows-subsystem | --gui] [--icon app.ico]
                            [--emit-rs generated.rs]
```

- `--opt-level N` (0..3, default 3) sets the program crate's rustc `-C opt-level=N`; the cached runtime
  rlib is still compiled with `-O`. `--fast` is `--opt-level 1`. Invalid values are JSON `E_ARGS`.
- `--target TRIPLE` passes `--target TRIPLE` to both the runtime-rlib and program rustc invocations; the
  rlib cache file is keyed by target (`librt_<hash>_<triple>.rlib`). `AIL_RUSTC` still overrides the
  compiler, but when using explicit `--target`/`--gui`/`--icon`, the wrapper should not inject another
  `--target`, `-mwindows`, or icon link argument.
- `--windows-subsystem` / `--gui` links with `-mwindows` on Windows GNU targets (or
  `/SUBSYSTEM:WINDOWS` on MSVC targets), producing a console-less GUI PE. Non-Windows targets fail with
  `E_ARGS`.
- `--icon FILE.ico` validates the ICO header, writes a temporary `.rc` (`1 ICON "..."`), compiles it with
  `AIL_WINDRES` if set, otherwise probes `x86_64-w64-mingw32-windres`, `windres`, `llvm-rc` (MSVC targets
  also try `llvm-rc`, `rc.exe`, `rc`), and links the resource object with `-C link-arg=...`. Missing tools
  are `E_AOT`, bad files/non-Windows targets are `E_ARGS`; temporary files are removed after the build.
- `--emit-rs FILE` writes the generated Rust source to `FILE` before compiling (debugging and benchmark
  statistics). Errors are JSON, exit code 13 (`E_ARGS`/`E_IO`/`E_AOT`).
- Compiler discovery: `$AIL_RUSTC` if set, otherwise a bundled minimal Rust toolchain (shipped in
  release archives) at `<exe_dir>/toolchain/bin/rustc[.exe]`, `<exe_dir>/../lib/ail/toolchain/bin/rustc`
  (Unix installer) or `<exe_dir>/../toolchain/bin/rustc.exe` (Windows installer), otherwise `rustc` on
  PATH. The bundled toolchain is `rustc` + matching std/LLVM/rust-lld (~535 MB unpacked, ~180 MB
  compressed); release installs therefore run `ail build` without any Rust installation. Linking uses the
  platform C linker (`cc`) on Linux/macOS and the GNU toolchain's bundled linker on Windows. No compiler
  found → `E_AOT` naming `rustup.rs`, `AIL_RUSTC` and `--emit-rs`.

Windows one-step cross build (verified on WSL2; PE `Subsystem=2`, `.rsrc` present):

```
ail build app.ail -o app.exe --target x86_64-pc-windows-gnu --gui --icon app.ico
```

## `ail add` and `ail pack` (local + remote packages)

`ail add <alias> <source> [--sha256 HEX] [--registry URL]` vendors a module into
`./vendor/` and records it in `./ail.json` `deps`. Source forms:

- local file or directory;
- `http(s)://...` URL: archive (`.zip`, `.tar`, `.tar.gz`) or a single `.ail`;
  `--sha256` verifies the downloaded bytes;
- registry name `pkg` / `pkg@1.0.0`: fetches `<registry>/<pkg>/<latest|version>.json`
  (`{"name", "version", "url", "sha256"?, "entry"?}`; relative `url` resolves
  under `<registry>/<pkg>/`). Registry comes from `--registry`, `ail.json`
  `"registry"`, or `AIL_REGISTRY`.

`ail pack [out.zip] [dir]` builds the package archive (`ail.json` + `*.ail`,
skipping `vendor/`, `target/`, `.git/`, hidden dirs; default
`<name>-<version>.zip`). Both print one JSON line (`{"alias","path","entry",
"manifest"}` / `{"path","files"}`); failures are JSON errors (`E_IO`/`E_HTTP`,
e.g. sha256 mismatch lists expected and actual hashes).

## Sandbox / capabilities (`--sandbox`, `AIL_SANDBOX`, `sandbox_set`)

A plan can be run under an explicit capability policy that gates filesystem, network, process
execution, environment reads and FFI:

```
ail run app.ail --sandbox '{"read":["/srv/app","/etc/app.conf"],"write":["/srv/app/out"],"net":["api.example.com:443"],"exec":["git"],"env":["HOME"],"ffi":false}'
ail build app.ail -o app --sandbox @policy.json   # baked into the AOT binary
ail test tests/ --sandbox strict                   # deny every side effect
AIL_SANDBOX=@policy.json ./app                     # env policy for interp / AOT binaries
```

`POLICY` is inline JSON, `@file`, a JSON file path, or `strict` (every category denied). Policy
keys (all optional; on first install an absent category means **deny**):

| key | value | gates |
|---|---|---|
| `read` / `fs_read` | `true` \| path glob/list of paths | `read_file`, `read_json`, `read_bytes*`, `read_lines`, `glob`, `list_dir`, `file_exists`, `file_size`, `file_stat`, `watch_dir`, archive/zip/tar inputs, TLS cert/key/CA files, FFI header files, sqlite read, shared-state lock/DB |
| `write` / `fs_write` | `true` \| path glob/list | `write_file`, `write_json`, `write_bytes*`, `append_*`, `mkdir`, `remove_file`, `remove_dir_all`, `rename`, `copy_file`, `copy_tree`, archive extraction/output, `http_download` target, sqlite write/batch, shared-state writes, daemonize log/pid paths |
| `exec` | `true` \| program names/paths/globs | `exec`, `exec_stream`, `sh`/`sh_stream` (requires `sh`/`cmd` or `*`), `daemonize` (requires `daemonize` or `*`), CLI `resolve-cmd` not gated |
| `env` | `true` \| variable-name globs | `env(name)` |
| `ffi` | `true` \| library names/paths/globs | `ffi_open` (`""` = current process; use `true`/`"*"` to allow) |
| `os` / `os_isolation` | boolean | optional OS-level hard isolation (Linux): `true` installs a Landlock filesystem ruleset derived from `read`/`write`/`exec` plus a seccomp-BPF filter denying privileged syscalls and (when `net` is denied) socket syscalls; blocks FFI/syscall escapes; monotonic on an active sandbox; non-Linux returns `E_SANDBOX` |
| `net` / `net_hosts` | `true` \| host patterns, optional `:port`/`:lo-hi` suffix | `net_resolve`, `net_tcp_connect`, `net_tcp_listen`, `net_udp_bind`, `net_udp_send`, `net_tls_connect`, `http_*`, `ws_serve`, `http_serve`, `raw_socket_open` (host `raw`), `net_tls_accept` + server TLS cert reads, protocol modules via their `net_*` calls; `net_unix_*` match the socket path as host |
| `net_ports` | list of ports/ranges (`443`, `8000-9000`, `"*"`) | global port allow-list applied on top of `net` |

Paths are normalized to absolute paths, `~` expands to `$HOME`, relative entries resolve against
the current working directory; existing path components are canonicalized so `..` and symlinks
cannot escape an allowed root (`write` of a not-yet-existing file resolves its nearest existing
ancestor). Patterns support `*`/`?` wildcards; plain paths match the path itself or anything under
it. Policy errors raise `E_SANDBOX` with the action and target in the message.

Inside a plan, `sandbox_get() -> {active, read, write, exec, env, ffi, net, net_ports}` reads the
state (`{active: false}` when none) and `sandbox_set(policy) -> status` installs a policy if none is
active, or **tightens** an active one. Once active, a category can only be narrowed (a new pattern
must be covered by an old one; `false`/`nil` denies the category); attempts to loosen fail with
`E_SANDBOX ... cannot loosen`. Unknown keys are `E_ARGS`, wrong value types are `E_TYPE`. CLI/env
policies are installed before the plan runs; an AOT binary baked with `--sandbox` also accepts
`AIL_SANDBOX` at runtime but the env policy can only tighten it.

Not gated: reading the plan/import sources by the loader, process startup/stdout/stderr, `cwd()`,
`args()`/`cli()`, math/crypto/encoding helpers, and `time`/`sleep`. The sandbox does not change OS
uid/capabilities or seccomp — it is an in-process capability policy for AIL side effects.

## `ail service` (systemd unit installation)

`ail service <plan.ail|binary> [--name N] [--user|--system] [--dir DIR] [--workdir DIR]
[--env K=V]... [--restart MODE] [--print] [--reload] [--now]` generates a systemd `.service`
unit with the builtin `systemd_unit` and writes `<dir>/<name>.service` (default
`~/.config/systemd/user` / `/etc/systemd/system`). Plans become
`ExecStart="<ail binary>" run "<abs plan>"` with `WorkingDirectory=` set to the plan directory.
`--print` prints the unit instead of writing; `--reload` runs `systemctl daemon-reload` and
`--now` also `enable --now`, reporting failures in JSON (`reloaded`, `reload_error`,
`started`, `start_error`) without failing the command.

## `ail check <file-or-dir>...`

Parses and runs the static checks; several files and directories (recursively
matching `*.ail`) are accepted. One file prints
`{"ok":bool,"diagnostics":[...],"warnings":[...]}`; several print
`{"ok":bool,"files":[{"file":...,"ok":...,"diagnostics":[...],"warnings":[...]}, ...]}`.
Errors exit with the error's code (e.g. `E_STATIC` = 15, `E_IO` = 13); warnings
never fail the check. Warnings are advisory lint (`W_UNUSED`): an unused lambda
parameter, `let` binding or `when` pattern binding (names starting with `_` are
ignored).

## `ail fmt [--write|-w] [--check] <file-or-dir>...`

Canonical printer. Default prints canonical source to stdout (exactly one file);
`-w` rewrites every file; `--check` exits 0 only if every file is already
canonical (else 1 and one `E_FMT` error per file on stderr). Directories are
walked recursively for `*.ail`.

Formatting is a deterministic function of the source: one statement per line,
minimal parentheses (operators keep their precedence, `&&`/`||`/`!` for
`and`/`or`/`not`), canonical `{key: value}` quoting. Unlike the old AST dump it
keeps the source's comments: full-line comments stay above the statement they
precede, a trailing comment stays inline on its statement's line, and blank
lines between statements collapse to at most one; comments after the last
statement stay at the end. The output parses and runs identically and is
idempotent. CI gates `std/` and `examples/` with `ail fmt --check std examples`.

## `ail repl`

REPL (works interactively or from piped stdin). Input:

- `name = expr` or `name: type = expr` assigns into the session environment;
  prints `{"name":"name","value":<json>}`.
- Any other expression prints its JSON value (`functions` serialize as strings).
- Commands: `:help`, `:env` (JSON map), `:plan` (JSON string of accepted source),
  `:reset`, `:quit`.

```sh
printf 'x = 1 + 2\nx * 3\n:quit\n' | ail repl
```

Input with unclosed `()`, `[]`, `{}` or strings continues on following lines
(interactive prompt `...>`), so multi-line literals/lambdas can be typed.

Errors are printed as JSON error lines on stderr; the REPL continues.

## AOT trace (`AIL_TRACE`)

Running an AOT binary with `AIL_TRACE=/path/trace.jsonl` writes one JSON object
per executed node: `{"node":"a","deps":[],"ms":0}`. Interpreter tracing remains
`ail run plan --trace trace.jsonl`. Generated AOT errors carry `deps` just like
the interpreter.

## `ail run <file> --debug [--step] [--break a,b] [--no-break-on-error]`

Interactive plan-graph debugger (interpreter only; user input from stdin, prompts/debug output on
stderr so program stdout stays clean). The graph is executed layer by layer (layers are the maximal
sets of independent nodes); the debugger stops **after** a whole layer finishes, so parallel nodes in
the same layer are all available when it pauses.

- stops when: a layer contains a breakpoint (`--break a,b`), or step mode is on (`--debug` / `--step`
  stop after every layer), or a runtime error occurs (break-on-error, default on; disable with `--no-break-on-error`).
- pause output: `[debug] layer N: name = value`, prefix `* ` for nodes matching a breakpoint.
- commands: empty/`c`/`continue` resume (clears step, keeps breaks), `s`/`step`/`n` stop after the next
  layer, `p <node>` print a computed node value (`name = value` on stdout), `w`/`where` print the
  current layer, `v`/`values` print all values, `b <node>` add breakpoint (no arg: list), `d <node>`
  delete breakpoint, `q` quit (raises `E_DEBUG`, exit code 5), `h` help.
- if stdin is closed (`< /dev/null`) the debugger auto-continues; an unknown node prints
  `[debug] unknown node ...` and stays at the prompt.
- `E_DEBUG` exit code is 5.

## `ail lsp` — Language Server (stdio JSON-RPC 2.0)

Speaks LSP over stdin/stdout (Content-Length framing, no external crates):

- `textDocument/didOpen` / `didChange` (full sync) → `textDocument/publishDiagnostics`:
  syntax errors (`E_PARSE`, with line/column extracted from the lexer message), then a full
  resolve (imports/aliases via a sibling temp file, so `use "std/x"` and relative `use` resolve)
  plus `static_check` → `E_STATIC` errors with node/msg/line.
- `textDocument/completion`: after `alias::` completes exported node names of the imported
  `std/<name>` module (`use "std/json" as json` → `json::json_d` suggests `json_decode`, …);
  otherwise completes all 358 builtins (`detail` carries arity) and keywords.
- `textDocument/hover`: builtin → `builtin \`name\` — N arg(s)`; plan node → `node \`x\`: contract (line N)`.
- `textDocument/documentSymbol`: top-level nodes of the current buffer (kind Function, contract as `detail`).
- `shutdown` → `null`, `exit` → closes; unknown request methods return JSON-RPC `-32601`.

## `ail doc <file.ail> [--json] [-o out.md]`

- Default: Markdown reference (types, node contracts, deps, source snippets).
- `--json`: machine reference (`format: "ail.doc.v1"`) with `types`, `nodes`
  (contract, JSON Schema, deps, source, action flag), `actions` and `$defs`.
  Contracts map to JSON Schema 2020-12: records/interfaces allow extra fields,
  `T?`→`anyOf(T,null)`, unions→`anyOf`, bytes→base64 string, `fn`→`x-ail-*`
  metadata. Action `inputSchema` flattens a single object parameter, otherwise
  wraps positional arguments in an object keyed by lambda parameter names
  (`x-ail-bind: "shape"|"positional"`).

## `ail manifest <file.ail> [-o out.json]`

Emits `format: "ail.manifest.v1"` with `{name, file, actions, $defs}`.
Top-level nodes whose contract is `fn(...) => ...` become actions with
`inputSchema`/`outputSchema`; plain lambdas are not exported. This is the
static source of truth for CLI/MCP/tooling discovery.

## `ail mcp <file.ail>` — stdio MCP server

Reads newline-delimited JSON-RPC 2.0 (also accepts `Content-Length` framing)
and exposes each local `fn`-contract node as an MCP tool:
`initialize`, `ping`, `tools/list`, `tools/call`. Calls build a pruned plan
(action + its dependency closure) and run it in-process, so unrelated nodes and
their stdout side effects do not run; tool failures return
`{content:[{type:"text",text:<error JSON>}], isError:true}`. For a compiled
binary, use `std/app`'s `--mcp` mode.

## `std/app` — dual-mode CLI convention

`use "std/app" as app` + `app::app_main(spec, dispatch)`:
`--describe` prints the manifest; `--json <action> [payload-json]` prints
`{ok:true,result}` or `{ok:false,error}` (exit 10/15/13 by error class);
`--mcp` serves the same actions over stdio MCP; `<action> [payload]` is the
human mode; `--help` prints usage. `dispatch(action, payload)` is the single
handler shared by all modes. See `docs/DUAL_USE.md`.

## `ail doc <file.ail> [-o out.md]` (legacy heading, same command)

Generates a markdown reference from a plan: imports, `## Types` (`type Name = ...`), then
`## Nodes` with each node's contract, line, dependency list (referenced plan nodes, lambda/let-bound
names excluded) and its source snippet (up to the next declaration).

## `ail profile <trace.jsonl> [-n N] [--json]`

Summarizes a trace file written by `ail run --trace trace.jsonl` or an AOT binary with
`AIL_TRACE=trace.jsonl`. Rows are aggregated per node (node bodies can run once or many times when
inside lambdas/loops) and sorted by total inclusive `ms`:

```
$ ail profile trace.jsonl
profile trace.jsonl: 3 entries, 3 nodes, 30 ms total node time
  total_ms    share    avg_ms    max_ms  calls  node
        30   100.0%      30.0        30      1  slow
         0     0.0%       0.0         0      1  fast
         0     0.0%       0.0         0      1  total
```

`--json` emits `{trace, entries, nodes, total_node_ms, top: [{node, total_ms, max_ms, calls, avg_ms,
contract_failures}]}` (`-n N` limits `top`, default 20). Lines with `"contract": false` are counted as
`contract_failures` and flagged in the text table. Bad JSON / missing file are `E_PARSE` / `E_IO` (exit 13).

## Native OS CI

`.github/workflows/ci.yml` has a `native-portable` matrix job on `windows-latest` and `macos-latest` that builds release and runs `cargo test --release --bin ail` and `cargo test --release --test portable` (portable CLI core + polling watcher runtime tests on those OSes; cross-check job still runs compile-only checks for three targets).


## Native GUI backends

`gui_native_run(app, opts)` accepts `bridge_port` / `bridge: true` to start the
HTTP bridge (`/manifest`, `/state.json`, `/event`) over the same state cell as
the native window; Win32/X11/Wayland/Cocoa loops repaint on a revision change.

x11 uses libX11 directly (Xvfb/xdotool tested). Windows uses user32/gdi32 on Windows and requires libffi-8.dll for FFI/callbacks (Git for Windows ships it; set AIL_LIBFFI if installed elsewhere; the loader also checks Program Files Git/MSYS2 paths). `gui_native_run(app, opts)` auto-selects Win32 on Windows and X11 elsewhere; opts `backend: "win32" | "x11"` overrides. Windows GUI test is in `tests/portable.rs` (Win32 message loop, real clicks, Esc close).

Headless browser rendering/WebGL: `std/browser.ail` drives installed Edge/Chrome/Chromium via headless mode (DOM bridge + PNG screenshot + WebGL readPixels); tested on Windows with Edge (HTML layout screenshot pixel check and WebGL clear/readPixels), Windows-only test `portable_browser_html_and_webgl_work`.


## AI availability evaluation harnesses

`experiment/eval_v4.py` is the shared provider/model/key layer (`~/.config/ail/keys.json`; keys are
never printed) and the original single-file evaluation. Later harnesses reuse its `api_chat`:

- `experiment/eval_v5_projects.py` — multi-file projects (`filename -> source` JSON replies).
- `experiment/eval_v6_modules.py` — domain modules (`std/dataframe`, `std/autodiff`, `std/audio`, `std/image`).
- `experiment/eval_v7.py` — new capabilities (`std/ffi`, AAC/`std/video`, system signals/watcher, extended
  `std/gui`, `std/tensor`, local HTTPS/TLS, algorithm, multi-file). `python3 experiment/eval_v7.py --selftest`
  runs the 8 reference solutions through the same local validator without API calls; a real run uses
  `python3 experiment/eval_v7.py --models deepseek-flash,kimi-k2.7-code --out experiment/eval_v7_results.json`.
  Results and friction notes are in `experiment/RESULTS_V7.md` (12/16 passed in the recorded run).
