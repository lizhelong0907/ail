# AIL

**A language whose programs describe themselves — to the people who use them, and to the AI that builds them.**

[![CI](https://github.com/lizhelong0907/ail/actions/workflows/ci.yml/badge.svg)](https://github.com/lizhelong0907/ail/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/lizhelong0907/ail)](https://github.com/lizhelong0907/ail/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/rust-zero%20cargo%20deps-orange)

AIL turns a program into a **plan graph**: named values connected by dataflow, with executable contracts,
explicit holes, and provenance. Every contract doubles as JSON Schema, so **one source** can produce:

- a **human CLI or native GUI**,
- a **JSON API / MCP server** an AI can call without hand-written glue,
- a **single standalone native binary** (AOT, no runtime, no `ail`, no interpreter at run time).

No statements. No `if`/`while`. No separate type-annotation layer. Just nodes, dataflow, contracts, and a
zero-dependency Rust runtime.

[中文说明](README.zh-CN.md)

---

## Why AIL?

Most languages were designed for humans to write code, then adapted for tools. AIL was designed for the
case where **an AI writes a program and both a human and another AI operate it**:

|  | **AIL** | Python | Rust | Go |
|---|---|---|---|---|
| **Program model** | Plan graph of named values; dependencies come from names; ready nodes run in parallel | Statements, explicit control flow | Statements, explicit ownership/concurrency | Statements, explicit goroutines |
| **Describing itself** | Contracts are the interface: `ail manifest` / `ail doc --json` / `ail mcp` built in | Wire together Pydantic/FastAPI/Typer/argparse + MCP SDK | serde/OpenAPI/clap + MCP SDK | structs/OpenAPI/clap + MCP SDK |
| **Machine interface** | One `dispatch` → CLI, `--json`, stdio MCP, HTTP JSON state | Rewrite per surface | Rewrite per surface | Rewrite per surface |
| **Deployment** | `ail build` → one native binary with runtime embedded | CPython or a packager | Native binary | Native binary |
| **Best at** | AI-authored tools, automation, data plans, self-describing local apps | Glue code, ML/data, web ecosystem | Systems, performance, safety | Services, CLIs, concurrency |
| **Maturity** | 0.1.0 prototype | Huge | Huge | Large |

AIL is **not** a general-purpose replacement for Python, Rust, or Go. It is a small domain language for
programs that need to be **verifiable, parallel by construction, easy for a model to generate, and
automatically usable by both people and agents**.

## Quick start

Linux / macOS release install (one binary, core has no runtime dependencies):

```bash
curl -fsSL https://raw.githubusercontent.com/lizhelong0907/ail/master/install.sh | sh -s -- --version 0.1.1
ail --version
```

Windows PowerShell: download [install.ps1](https://raw.githubusercontent.com/lizhelong0907/ail/master/install.ps1) and run
`powershell -ExecutionPolicy Bypass -File .\install.ps1 -Version 0.1.1`
(installs `%LOCALAPPDATA%\ail\bin\ail.exe` plus a bundled minimal Rust toolchain under
`%LOCALAPPDATA%\ail\toolchain`, and updates user PATH; `ail build` then needs no Rust install).

Or build from source (Rust toolchain only; zero Cargo dependencies):

```bash
git clone https://github.com/lizhelong0907/ail.git
cd ail
cargo build --release
./target/release/ail --version
```

Run something real:

```bash
# Scan text files, write+verify a JSON report
ail run examples/scan_report.ail --show

# One spec, two audiences: human CLI, AI JSON, machine manifest, MCP server
ail run examples/dual_use.ail -- stats '{"text":"one two\nthree"}'
ail run examples/dual_use.ail -- --json stats '{"text":"one two\nthree"}'
ail run examples/dual_use.ail -- --describe
ail run examples/dual_use.ail -- --mcp

# AOT: standalone native binary (release installs bundle a minimal Rust toolchain, so this works
# without installing Rust; a source build uses the local toolchain)
ail build examples/dual_use.ail -o textkit
./textkit --json slug '{"text":"Hello AIL"}'
```

## Dual-use by default: human + AI from one source

An AIL app declares its contract once. The same contract drives the human interface and the machine
interface — no second hand-written API to drift out of sync.

```ail
use "std/app" as app

spec = {
  name: "textkit",
  version: "0.1.0",
  description: "Tiny text toolkit",
  actions: [
    {name: "stats", description: "Count lines, words and characters",
     inputSchema: {type: "object", properties: {text: {type: "string"}}, required: ["text"]}}
  ]
}

dispatch = (action, payload) => when action {
  "stats" => {lines: len(split(payload["text"], "\n")), chars: len(payload["text"])},
  _ => fail("unknown action: " + str(action), "args")
}

app::app_main(spec, dispatch)
```

From one binary:

```bash
textkit stats '{"text":"hello"}'                  # human-friendly CLI
textkit --json stats '{"text":"hello"}'           # one-line JSON envelope {ok,result}
textkit --describe                                # manifest (JSON Schema per action)
textkit --mcp                                     # stdio MCP server: every action is a tool
```

For plain AIL files (no `std/app`), the contract itself is the interface:

```bash
ail manifest tool.ail                             # top-level fn(...) => ... nodes become actions
ail doc tool.ail --json                           # types, nodes, deps, sources, schemas
ail mcp tool.ail                                  # stdio MCP (JSON-RPC 2.0) server
```

- **`ail manifest`** (`ail.manifest.v1`): action `inputSchema`/`outputSchema` generated from contracts.
  Single object parameters are flattened; positional parameters are wrapped by name (`x-ail-bind`).
- **`ail doc --json`** (`ail.doc.v1`): full reference with types, node contracts, deps, source lines,
  schemas and `$defs`.
- **`ail mcp`**: `initialize`, `ping`, `tools/list`, `tools/call`. Calls execute only the action's pruned
  dependency closure; failures return structured `isError` results. Compiled binaries use `std/app --mcp`.
- **`std/gui`**: `gui_manifest(app)` summarizes actions and inferred state schema; `gui_serve` exposes
  `GET /manifest`, `GET /state.json`, `POST /event` alongside the human HTML UI; `gui_native_run(app,
  {bridge_port: 8080})` runs the same HTTP bridge over a native window's shared state (Win32/X11/Wayland/Cocoa).
- **Errors are structured**: one JSON line `{code,node,line,msg,deps?,hint?}` with stable exit classes
  (10 verify/contract, 13 runtime/parse/IO, 15 static/effect). `ail errors --json` prints the 70-code registry.
- **Holes**: `?{Type, hint?, must?}` is an explicit "not known yet"; a model or script can be the resolver via
  `--resolve-cmd`, and every resolved value is contract-checked and traced.

See [`docs/DUAL_USE.md`](docs/DUAL_USE.md) for protocols, schema mapping, and the extension roadmap.

## The language in one plan

```ail
dir = "/tmp/demo"
files: list<string> = glob("**/*.txt", {root: dir})
rows = map(files, fn(f) => {file: f, lines: len(lines(read_file(f)))})
report = write_file(join_path(dir, "report.json"), json(rows))
back = parse_json(read_file(report))
total: number = fold(map(back, fn(r) => r["lines"]), 0, fn(acc, x) => acc + x)
ok = verify(total == 3, "expected 3 lines")
```

- **Nodes, not statements**: `name [: Contract] = expr`. Order in the file doesn't matter; dependencies are
  the names an expression mentions. All ready nodes run in parallel on OS threads.
- **Effects follow dataflow**: `write_file` returns the path it wrote, so a downstream `read_file` is a real
  dependency. Use `seq([fn() => ..., ...])` for explicit ordering and `transaction([...], {rollback: fn})`
  for rollback. The static checker rejects unordered writes to the same path (`E_EFFECT`).
- **No `if`, no `while`**: `when` is pattern dispatch with guards and typed bindings; `loop_while` covers
  loops when needed; recursion works via self-referencing lambdas.
- **Contracts**: structural `record{...}`, `interface{...}` (with embedding/composition), `list<T>`,
  `map<K,V>`, `T?`, `T | U`, and function types `fn(...) => ...`. Violations raise `E_CONTRACT` (exit 10);
  statically known mismatches fail `ail check` (`E_STATIC`, exit 15).
- **Errors are values**: `attempt(fn() => expr, e => fallback)` catches runtime/verify/contract/IO/match
  errors; `gather` runs thunks in parallel and can collect per-item errors.
- **Holes & provenance**: leave a value as `?{number}`; supply it with `--holes file.json` or
  `--resolve-cmd CMD` (the resolver receives node/contract/hint metadata); cache resolved values and verify
  them against the contract. `--trace trace.jsonl` records `{node, deps, ms, contract}` per node.
- **Modules**: `use "lib"` resolves relative to the importing file, then `AIL_PATH`, with diamond dedup and
  cycle detection (`E_IMPORT`). No central registry required; `ail add` / `ail pack` handle vendoring if you
  want it.
- **Static checks**: duplicates, unbound names with suggestions, effect conflicts, contract-kind mismatches,
  builtin arity/kinds, immediate and `let`-bound lambda arity, interface-field calls, and `gui_dispatch`
  arity — all with JSON diagnostics and optional `hint`.

## For AI agents and model authors

AIL is designed to be learned from a small system prompt and a task manual, not from a 500-page spec:

- [`docs/AI_PROMPT.md`](docs/AI_PROMPT.md) — compact system prompt / cheat sheet for models.
- [`docs/AI_MANUAL.md`](docs/AI_MANUAL.md) — task-oriented recipes with verified examples.
- [`docs/STDLIB.md`](docs/STDLIB.md) — exact signatures and errors for builtins and self-hosted `std/*` modules.
- [`docs/TOOLING.md`](docs/TOOLING.md) — CLI, JSON errors, tests, tracing, GUI, MCP and dual-use tooling.
- [`llms.txt`](llms.txt) — machine-friendly index for agents and crawlers.

Workflow that works well for models: write a plan → `ail check` (JSON errors, non-zero exit on failure) →
`ail run` / `ail test` → `ail manifest` or `ail mcp` to expose it. `ail errors CODE` explains any `E_*`
code. `ail fmt --write` canonicalizes formatting; `ail lsp` gives diagnostics/completion/hover to editors.

Early evaluation (v7, 8 tasks × 2 models, `experiment/RESULTS_V7.md`): **12/16 passed**, **6/16 first
attempt**. Those runs predate the latest static-arity/hint checks; we report both numbers deliberately and
will publish fresh numbers rather than cherry-pick.

## Performance

Measured on the development machine; see [`BENCH.md`](BENCH.md) for methodology and full tables.

- **Startup**: AIL interpreter ~0.6 ms vs CPython ~12.9 ms; file-IO task ~8× faster than Python.
- **AOT numeric kernels** are close to C/Rust: `sum(range(0, 1_000_000))` **0.58 ms** vs C 0.70 ms / Rust
  0.58 ms / Python 26.9 ms (equivalent); `fold(range, x*x)` **1.02 ms** vs C 0.78 / Rust 0.54.
- **Interpreter**: beats CPython on lambda loops (`fold` squares 16.2 vs 41.9 ms; `map+filter` 7.3 vs
  19.2 ms) and matches/beats it on startup and IO.
- **AOT compile time**: warm build ~0.7 s for small plans; a 120-node dependent plan builds in ~44.6 s cold
  / ~14.3 s warm (per-node/per-layer codegen; see `BENCH.md`). Build-time only: the output binary runs without
  rustc or AIL.
- **Output**: a standalone native binary (~12 MB for a representative AOT plan); zero Cargo dependencies in
  the compiler/runtime.

## Tooling

```bash
ail check plan.ail              # parse + static checks, JSON diagnostics
ail run plan.ail --show         # evaluate the graph, print final values as JSON
ail build plan.ail -o mytool    # AOT to a standalone native executable
ail test tests/                 # run plans as a suite, JSON summary
ail fmt [--write|--check] ...   # canonical formatter
ail repl                        # interactive expression/assignment REPL
ail profile trace.jsonl --json  # summarize --trace timings
ail manifest / doc --json / mcp # machine-readable interfaces
ail errors --json               # 70-code error registry
ail lsp                         # Language Server (stdio JSON-RPC)
ail add / pack / service        # vendoring/packages, systemd unit generation
```

Native GUI backends: X11, Win32, Wayland, Cocoa; `ail build --gui --icon app.ico` produces a Windows
GUI-subsystem PE. Optional capabilities dynamically probe external tools only if used: ffmpeg/ffprobe,
libwebp, libffi, libX11/libwayland-client, Chrome/Edge, OpenSSL-compatible TLS libraries.

## Install details

- `install.sh` installs `~/.local/bin/ail` (or `/usr/local/bin/ail` as root); supports `--prefix DIR`,
  `--version X.Y.Z`, `--sha256 HEX`, `--release-url URL`, `--local [BINARY]`, `--source`; verifies
  `SHA256SUMS` and uses atomic replace.
- `install.ps1` supports `-Version`, `-Prefix`/`-InstallDir`, `-Sha256`, `-ReleaseUrl`, `-Local`, `-Source`,
  `-NoPath`; verifies `SHA256SUMS` with .NET SHA256/ZipFile.
- Release assets are produced by [`.github/workflows/release.yml`](.github/workflows/release.yml) on `v*`
  tags: Linux x86_64, Windows x86_64, macOS, `SHA256SUMS`, `install.sh`, `install.ps1`.

## Status, limits, and roadmap

AIL 0.1.0 is a **working prototype**, not a polished 1.0:

- Broad stdlib (`std/*` modules + builtins): regex, dates/tz, CSV/TOML/YAML/INI, pure-Rust SQLite,
  HTTP/1.1 + HTTP/2 client/server, TLS/mTLS, WebSocket, zlib/gzip/ZIP/TAR, hashing/crypto, DOM/selectors,
  SSH/SFTP, SMTP/IMAP/POP3, AMQP/Kafka/Redis/Postgres/MySQL/Mongo, protobuf/gRPC, image/audio/video,
  dataframe/linalg/stats/ml/tensor, GUI, and more — see [`docs/STDLIB.md`](docs/STDLIB.md).
- Known limits: native GUI has automated coverage on Linux/X11 (Xvfb); Win32/Wayland/Cocoa are implemented
  but not runtime-verified in CI on this machine. AOT compile times grow with plan size. There is no
  third-party security audit. The ecosystem and package registry are tiny by design. Early AI evaluation
  numbers are small-sample.
- Roadmap and deferred items: [`docs/ROADMAP.md`](docs/ROADMAP.md), design notes in
  [`docs/DESIGN.md`](docs/DESIGN.md), change history in [`CHANGELOG.md`](CHANGELOG.md).

## Development

```bash
cargo build --release
cargo test --release              # unit + integration + portable tests
./install.sh --local              # install target/release/ail
```

No Cargo dependencies, no `build.rs`, no C sources in the compiler. CI runs the full suite on Ubuntu and
builds/tests portable runtime paths on Windows and macOS; pushing a `v*` tag triggers the release workflow.

## License

MIT — see [`LICENSE`](LICENSE).
