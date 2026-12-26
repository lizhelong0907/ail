# CLI tooling: test, fmt, repl, errors and traces

## `ail2 test <file-or-dir>...`

Runs each plan (directories are searched recursively for `*.ail2`, sorted)
with empty holes, continues across failures, and prints one JSON summary line:

```json
{"ok":false,"passed":1,"failed":1,"tests":[
  {"file":"tests/fail.ail2","ok":false,"ms":0,"error":{"code":"E_VERIFY","node":"v","line":2,"deps":["a"],"msg":"verification failed: fail"}},
  {"file":"tests/pass.ail2","ok":true,"nodes":2,"ms":0}
]}
```

Exit code is 0 when all pass, otherwise the first failing error's exit code
(`E_VERIFY`/`E_CONTRACT` -> 10, static errors -> 15, other runtime -> 13).
Plans use `verify(...)` / `attempt(...)` as assertions; the runner needs no
special test syntax.

## Error provenance (`deps`)

Every runtime/static JSON error now includes `"deps":[...]`: the transitive
plan-node dependencies of the failing node (sorted). Interpreter and AOT both
populate it. Example:

```json
{"code":"E_VERIFY","node":"c","line":3,"deps":["a","b"],"msg":"verification failed: bad"}
```

## `ail2 add` and `ail2 pack` (local + remote packages)

`ail2 add <alias> <source> [--sha256 HEX] [--registry URL]` vendors a module into
`./vendor/` and records it in `./ail2.json` `deps`. Source forms:

- local file or directory;
- `http(s)://...` URL: archive (`.zip`, `.tar`, `.tar.gz`) or a single `.ail2`;
  `--sha256` verifies the downloaded bytes;
- registry name `pkg` / `pkg@1.0.0`: fetches `<registry>/<pkg>/<latest|version>.json`
  (`{"name", "version", "url", "sha256"?, "entry"?}`; relative `url` resolves
  under `<registry>/<pkg>/`). Registry comes from `--registry`, `ail2.json`
  `"registry"`, or `AIL2_REGISTRY`.

`ail2 pack [out.zip] [dir]` builds the package archive (`ail2.json` + `*.ail2`,
skipping `vendor/`, `target/`, `.git/`, hidden dirs; default
`<name>-<version>.zip`). Both print one JSON line (`{"alias","path","entry",
"manifest"}` / `{"path","files"}`); failures are JSON errors (`E_IO`/`E_HTTP`,
e.g. sha256 mismatch lists expected and actual hashes).

## `ail2 service` (systemd unit installation)

`ail2 service <plan.ail2|binary> [--name N] [--user|--system] [--dir DIR] [--workdir DIR]
[--env K=V]... [--restart MODE] [--print] [--reload] [--now]` generates a systemd `.service`
unit with the builtin `systemd_unit` and writes `<dir>/<name>.service` (default
`~/.config/systemd/user` / `/etc/systemd/system`). Plans become
`ExecStart="<ail2 binary>" run "<abs plan>"` with `WorkingDirectory=` set to the plan directory.
`--print` prints the unit instead of writing; `--reload` runs `systemctl daemon-reload` and
`--now` also `enable --now`, reporting failures in JSON (`reloaded`, `reload_error`,
`started`, `start_error`) without failing the command.

## `ail2 fmt [--write|-w] [--check] <file.ail2>`

Canonical AST printer. Default prints canonical source to stdout; `-w` rewrites
the file; `--check` exits 0 only if the file is already canonical (else 1 and an
`E_FMT` error on stderr). It normalizes whitespace, parenthesizes operators,
quotes tricky map keys and strings, and drops comments (the AST does not keep
them). The output parses and runs identically.

## `ail2 repl`

REPL (works interactively or from piped stdin). Input:

- `name = expr` or `name: type = expr` assigns into the session environment;
  prints `{"name":"name","value":<json>}`.
- Any other expression prints its JSON value (`functions` serialize as strings).
- Commands: `:help`, `:env` (JSON map), `:plan` (JSON string of accepted source),
  `:reset`, `:quit`.

```sh
printf 'x = 1 + 2\nx * 3\n:quit\n' | ail2 repl
```

Input with unclosed `()`, `[]`, `{}` or strings continues on following lines
(interactive prompt `...>`), so multi-line literals/lambdas can be typed.

Errors are printed as JSON error lines on stderr; the REPL continues.

## AOT trace (`AIL2_TRACE`)

Running an AOT binary with `AIL2_TRACE=/path/trace.jsonl` writes one JSON object
per executed node: `{"node":"a","deps":[],"ms":0}`. Interpreter tracing remains
`ail2 run plan --trace trace.jsonl`. Generated AOT errors carry `deps` just like
the interpreter.

## `ail2 run <file> --debug [--step] [--break a,b] [--no-break-on-error]`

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

## `ail2 lsp` — Language Server (stdio JSON-RPC 2.0)

Speaks LSP over stdin/stdout (Content-Length framing, no external crates):

- `textDocument/didOpen` / `didChange` (full sync) → `textDocument/publishDiagnostics`:
  syntax errors (`E_PARSE`, with line/column extracted from the lexer message), then a full
  resolve (imports/aliases via a sibling temp file, so `use "std/x"` and relative `use` resolve)
  plus `static_check` → `E_STATIC` errors with node/msg/line.
- `textDocument/completion`: after `alias::` completes exported node names of the imported
  `std/<name>` module (`use "std/json" as json` → `json::json_d` suggests `json_decode`, …);
  otherwise completes all 355 builtins (`detail` carries arity) and keywords.
- `textDocument/hover`: builtin → `builtin \`name\` — N arg(s)`; plan node → `node \`x\`: contract (line N)`.
- `textDocument/documentSymbol`: top-level nodes of the current buffer (kind Function, contract as `detail`).
- `shutdown` → `null`, `exit` → closes; unknown request methods return JSON-RPC `-32601`.

## `ail2 doc <file.ail2> [-o out.md]`

Generates a markdown reference from a plan: imports, `## Types` (`type Name = ...`), then
`## Nodes` with each node's contract, line, dependency list (referenced plan nodes, lambda/let-bound
names excluded) and its source snippet (up to the next declaration).

## `ail2 profile <trace.jsonl> [-n N] [--json]`

Summarizes a trace file written by `ail2 run --trace trace.jsonl` or an AOT binary with
`AIL2_TRACE=trace.jsonl`. Rows are aggregated per node (node bodies can run once or many times when
inside lambdas/loops) and sorted by total inclusive `ms`:

```
$ ail2 profile trace.jsonl
profile trace.jsonl: 3 entries, 3 nodes, 30 ms total node time
  total_ms    share    avg_ms    max_ms  calls  node
        30   100.0%      30.0        30      1  slow
         0     0.0%       0.0         0      1  fast
         0     0.0%       0.0         0      1  total
```

`--json` emits `{trace, entries, nodes, total_node_ms, top: [{node, total_ms, max_ms, calls, avg_ms,
contract_failures}]}` (`-n N` limits `top`, default 20). Lines with `"contract": false` are counted as
`contract_failures` and flagged in the text table. Bad JSON / missing file are `E_PARSE` / `E_IO` (exit 13).
