# AIL

Tooling: `ail test <files-or-dirs>`, `ail fmt [--write|--check] <file>`, `ail repl`, JSON errors with `deps` provenance, and AOT traces via `AIL_TRACE=out.jsonl` (see `docs/TOOLING.md`).

A plan-graph language for AI: **no statements, no `if`/`while`, no type-annotation system** — just nodes, dataflow, executable contracts, holes, and provenance. Rust runtime, zero dependencies, parallel by default.

> v0 (S-expression Python implementation, 64 tests) lives in `../ailang` and stays as the reference semantics + benchmark baseline.

## Install

One binary, no runtime dependencies for the core language (no SQLite/OpenSSL/Python needed):

```bash
# from a checkout: installs target/release/ail (builds with cargo if needed)
./install.sh --local

# release install (needs a GitHub origin or AIL_RELEASE_BASE_URL; Linux/macOS)
./install.sh --version 0.1.0
```

`install.sh` defaults to `~/.local/bin/ail` (or `/usr/local/bin/ail` as root), downloads the release archive,
verifies `SHA256SUMS`, installs atomically and checks `ail --version`; use `--prefix DIR` or
`AIL_INSTALL_DIR` to change location, `--help` for all options.

Windows (PowerShell 5.1+ / 7+; installs `%LOCALAPPDATA%\ail\bin\ail.exe` and updates user PATH):

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -Local
powershell -ExecutionPolicy Bypass -File .\install.ps1 -Version 0.1.0
```

`install.ps1` supports `-Help`, `-Local [BINARY]`, `-Binary PATH`, `-Source`, `-InstallDir`/`-Prefix`,
`-Sha256`, `-ReleaseUrl` and `-NoPath`; it verifies `SHA256SUMS` and uses .NET SHA256/ZipFile for
compatibility with stock Windows PowerShell.

Optional capabilities dynamically probe their external tools at runtime (only install them if you use them):
ffmpeg/ffprobe (AAC/video), libwebp (WebP), libffi (FFI/native GUI), libX11 or libwayland-client (native GUI),
Chrome/Edge (browser module). Build/test-from-source only needs the Rust toolchain (and its platform linker):
`cargo install --path .` or `cargo build --release`; `ail build` native AOT also calls `rustc` (the produced binary
does not need Rust). There are zero Cargo dependencies, no `build.rs` and no C sources in the project.

## Build & run

```bash
cargo build --release
# Windows cross-compile from Linux (needs mingw-w64):
cargo build --release --target x86_64-pc-windows-gnu   # -> target/x86_64-pc-windows-gnu/release/ail.exe
./target/release/ail check examples/scan_report.ail
./target/release/ail run examples/scan_report.ail --show
./target/release/ail run examples/hole_plan.ail --holes examples/hole_values.json
./target/release/ail run plan.ail --trace trace.jsonl
./target/release/ail run plan.ail -- --port=8080 input.json   # script args
./target/release/ail run examples/windows_demo.ail   # Windows build; sh() uses cmd /C
./target/release/ail build examples/hole_plan.ail -o plan --emit-rs plan.rs   # AOT standalone binary
./target/release/ail build app.ail -o app.exe --target x86_64-pc-windows-gnu --gui --icon app.ico
./target/release/ail errors --json            # machine-readable E_* registry
```

Release builds: pushing a `v*` tag runs `.github/workflows/release.yml` (Ubuntu / Windows / macOS
release binary; archives `ail-<tag>-<platform>.tar.gz` or `.zip` plus `SHA256SUMS`, attached to a GitHub
Release). No signing/notarization is done. `ail build` is self-contained: `--opt-level 0..3`/`--fast`,
`--target TRIPLE`, `--gui`/`--windows-subsystem`, `--icon FILE.ico`, and `--emit-rs FILE`; runtime rlibs are
cached per target under `~/.cache/ail` (override `AIL_CACHE_DIR`).

## The language in one plan

```
dir = "/tmp/demo"
files: list<string> = glob("**/*.txt", {root: dir})
rows = map(files, fn(f) => {file: f, lines: len(lines(read_file(f)))})
report = write_file(join_path(dir, "report.json"), json(rows))
back = parse_json(read_file(report))
total: number = fold(map(back, fn(r) => r["lines"]), 0, fn(acc, x) => acc + x)
ok = verify(total == 3, "expected 3 lines")
```

- `use "lib"` merges another plan's nodes into this one: relative to the importing file (`.ail` added when no extension), then `AIL_PATH` directories; diamond imports load once, cycles are `E_IMPORT`.
- One node per line: `name [: contract] = expr`. Bare expressions (`verify(...)`, `print(...)`, `write_file(...)`) become anonymous sink nodes — no need to invent names.
- Lambdas: `x => expr`, `(a, b) => expr`, or `fn(x) => expr`; zero-arg thunks are `fn() => expr`. A lambda node may call itself recursively (`fact = n => when n { 0 => 1, _ => n * fact(n - 1) }`).
- Order in the file does not matter.
- **Dependencies are the names an expression mentions.** Nodes in the same ready layer run concurrently on OS threads (`sleep_ms` / `sh` / `read_file` overlap).
- **Effects are ordered by dataflow only** — there is no implicit statement order. `write_file` returns the path it wrote, so `read_file(report)` is a real dependency. Use data edges to sequence effects.
- **Operators** include `&& || !` and the keyword aliases `and or not`.
- **Error recovery**: `attempt(fn() => expr, e => fallback)` catches any runtime/verify/contract/IO/match error; `e` is `{code, msg, node}`. Without `attempt`, errors exit with JSON as before.
- **No `if`**: `when` is pattern dispatch with guards — `when n { 0 => "zero", x: number if x > 0 => "pos", _ => "neg" }`. Patterns: literals, `_`, bindings with optional `: contract`, `[...]`, `{k: p, ...}`; unmatched = `E_MATCH` (exit 13).
- **Contracts** sit on the binding: `name: list<number> = ...`, `record{x: number, y: string}`, `T?`, `T | U`, `map<string, number>`, function types `fn(number) => string`, and structural interfaces `interface{handle: fn(Request) => Response}` (function-typed record fields; plain map values, extra fields allowed, call with `h["handle"](req)`). Interfaces compose by embedding: `interface{Reader, Writer, close: fn() => bool}` flattens fields (same-name same-contract merges; conflict/cycle/non-interface `E_STATIC`). Violations exit 10 with `E_CONTRACT`; statically known mismatches exit 15 with `E_STATIC`.
- **Holes** `?{number}` leave a value to be supplied by `--holes holes.json` or `--resolve-cmd CMD` (annotations `?{T, hint: "...", must: expr}` are supported: hint goes to the resolver as `AIL_HINT` and into errors, `must` is checked with the node value bound to its name; a model/script is invoked with `AIL_NODE`/`AIL_CONTRACT`/`AIL_HINT` env vars and JSON on stdin containing node/contract/hint; it must print a JSON value). Every resolved value is verified against the contract before use and written back to `--holes` as a cache. The resolver may answer `{"value": ..., "confidence": 0.0-1.0, "source": "..."}`; confidence/source land in the trace for that node. Missing hole = `E_HOLE` exit 13; wrong contract = `E_CONTRACT` exit 10.
- **Provenance**: `--trace trace.jsonl` writes one record per node (`node`, `deps`, `ms`, `contract`).

## CLI & exit codes

| command | description |
|---|---|
| `ail check FILE` | parse + static check (duplicate/unbound names); JSON on stdout |
| `ail build FILE -o OUT [--holes holes.json] [--sandbox POLICY] [--opt-level 0..3\|--fast] [--target TRIPLE] [--windows-subsystem\|--gui] [--icon FILE.ico] [--emit-rs FILE]` | AOT: compile the plan to a standalone native executable (needs `rustc` at build time; uses `AIL_RUSTC` to override). `--opt-level` defaults to 3 (`--fast` = 1); `--target` cross-compiles (runtime rlib cached per target); `--gui`/`--windows-subsystem` sets the Windows GUI subsystem; `--icon` embeds an `.ico` via windres/llvm-rc; `--emit-rs` saves generated Rust |
| `ail run FILE [--holes F] [--resolve-cmd CMD] [--trace F] [--show] [-- script-args...]` | evaluate graph; `--show` prints final node values as JSON; arguments after `--` go to `args()`/`cli()` |
| `ail --version` | version |

| exit | meaning |
|---|---|
| 0 | ok |
| 10 | `E_VERIFY` / `E_CONTRACT` violation |
| 13 | parse / unbound / IO / hole / cycle / import / runtime error |
| 15 | `E_STATIC` / `E_EFFECT` (from `check`, also blocks `run`) |

Static checks include: duplicate/unbound names (with `did you mean` suggestions), effect conflicts (`E_EFFECT` for two `write_file` nodes with the same literal path and no data edge between them), and conservative contract-vs-literal kind mismatches (e.g. `x: number = "s"` fails at `check` time with exit 15).

All errors are one JSON line on stderr: `{"code":"E_CONTRACT","node":"rows","line":12,"msg":"..."}` (source line included; lexer errors add `line L col C`).

## AOT native binaries

`ail build plan.ail -o mytool` generates Rust (plan nodes, lambdas, `when`, contracts and parallel layers compiled to native code, runtime embedded; literal `map`/`filter`/`fold`/`all`/`any`/`find`/`find_index`/`flat_map` callbacks inlined, `sum(range)`, `fold(range)` and `map/filter(range)` fused with checked overflow fallback) and compiles it with `rustc -C opt-level=3` (override with `--opt-level 0..3` or `--fast` = opt-level 1). Generated output is split into per-node `fn node_<i>` and per-layer `fn layer_<i>` functions so large plans compile linearly (see `BENCH.md`). The result is a standalone executable: no `ail`, no parser, no bytecode VM at runtime. `--holes holes.json` bakes resolved hole values in at build time. Exit codes and JSON errors are identical to `ail run`. Parallel layers stay parallel via scoped threads.

Windows packaging: on a Linux host cross-compile with
`ail build app.ail -o app.exe --target x86_64-pc-windows-gnu --gui --icon app.ico`
(adds `-mwindows` and embeds the icon resource, producing a GUI-subsystem PE with a `.rsrc` section; needs the
Rust `x86_64-pc-windows-gnu` target, `x86_64-w64-mingw32-gcc` and `x86_64-w64-mingw32-windres`/`windres`/
`llvm-rc`, override the resource compiler with `AIL_WINDRES`). On a non-Windows target `--gui`/`--icon` are
`E_ARGS`. `--emit-rs FILE` keeps the generated Rust source for inspection/benchmarking. `--target TRIPLE` also
cross-compiles the runtime rlib (cached separately per target in `AIL_CACHE_DIR`); if you use `AIL_RUSTC`
wrapper, it should not add `--target`/`-mwindows`/icon link args when you pass these options explicitly.

`ail errors [--json] [CODE...]` prints the complete 70-code registry (`src/errors.rs`: code, exit code, category, summary; unknown filter is `E_ARGS`); interpreter and AOT binaries map every registered code to the same exit status (5/10/13/15).

## Asking a model to write AIL

Start with `docs/AI_MANUAL.md` (task-oriented guide: mental model, workflow, tested recipes and common
mistakes), then use `docs/AI_PROMPT.md` as the system prompt and `docs/STDLIB.md` for exact signatures.

## Builtins

Capabilities: built-in `bytes`, DOM/selectors + serialization, regex, CSV/TOML/YAML/INI, built-in pure-Rust SQLite engine (real SQLite 3 file format), math, HTTPS/mTLS + HTTP/2 client/server, WebSocket client+server (permessage-deflate/subprotocols), gzip/zlib (pure-Rust fallback), ZIP64 + encrypted ZIP + TAR archives, embedded IANA tzdata (works on Windows), multipart, PBKDF2/UUID.

Core: `len str int type json parse_json read_file write_file read_json write_json append_file list_dir remove_file rename copy_file temp_dir file_size file_exists mkdir parent glob lines split join replace map filter fold fold_while all any sum min max sort sort_by find find_index flat_map zip uniq slice count count_lines rev range get keys has put merge entries values get_or update stop continue verify verify_eq validate gather transaction attempt print join_path env cwd sh exec sleep_ms trim contains startswith endswith upper lower now`

Stdlib (full reference with signatures/errors in `docs/STDLIB.md`): `args cli arg read_stdin read_line read_stdin_bytes eprint debug log fail exit seq` · `re_test re_find re_find_all re_match re_replace re_split` · `date_parse date_format date_parts date_from_parts date_add date_diff now_ms` · `csv_parse csv_records csv_write` · `sqlite_query sqlite_exec sqlite_batch` · `http_get http_post http_request http_download http_serve` (native http + built-in TLS https/mTLS via dynamic OpenSSL, HTTP decompress) · `bytes_from_text bytes_to_text bytes_to_text_lossy bytes_from_ints bytes_to_ints bytes_slice bytes_concat read_bytes write_bytes append_bytes zlib_compress zlib_decompress zlib_compress_bytes zlib_decompress_bytes sha256 hmac_sha256 b64_encode b64_decode b64_decode_bytes hex_encode hex_decode hex_decode_bytes` · `url_encode url_decode parse_query parse_url html_escape html_unescape html_text html_links html_parse xml_parse html_select xml_find node_text node_attr`

Local bindings: `let x = expr in body` works anywhere an expression is allowed (including inside lambdas).

Map/list helpers: `put(m, k, v)` and `merge(m1, m2, ...)` return new maps (right side wins); `get_or(m, k, default)` reads with a default; `update(m, k, default, fn)` sets `k` to `fn(old_or_default)` and returns the new map; `entries(m)` returns `[[key, value], ...]` sorted by key; `values(m)` returns values in key order (and `values(list)` returns the list). `fold_while(xs, init, (acc, x) => next)` continues with `continue(new_acc)` and stops with `stop(value)` (returning `value`); returning `nil` still stops and keeps the previous accumulator; `fold_while(xs, init, (acc, x) => pred, (acc, x) => next)` checks `pred` before each step.

Side effects run in parallel unless connected by dataflow; use `seq([fn() => a, fn() => b])` for explicit order (returns results in order), or `transaction([...], {rollback: fn})` for rollback-on-error semantics. `cli(spec?)` parses arguments into `{positional, flags}`; `http_serve(port, handler, {max_requests})` serves requests until stopped; SQLite (`sqlite_query`/`sqlite_exec`/`sqlite_batch`) is a built-in pure-Rust engine that reads and writes real SQLite 3 database files (rowid tables, autoindexes for UNIQUE/PK, overflow pages, AUTOINCREMENT/`sqlite_sequence`, multi-page B-trees) with transactions/parameters/BLOB — no C compiler, no amalgamation, no runtime library.

`verify_eq(actual, expected, opts?)` fails with `expected <json>, got <json>` (optional string or `{hint}`); `validate(value, schema)` checks type strings / `{type:"list", items:...}` / `{type:"map", values:...}` / record schemas and returns `{ok, errors}` with paths like `$[1].file`; `gather([fn() => ...], {on_error:"fail"|"collect"})` runs thunks in parallel (order preserved, collect returns `{ok, value}`/`{ok, error}`); `transaction([fn() => ...], {rollback: fn})` runs actions sequentially and calls rollback with the error map on failure.

Data-first callbacks: `map(xs, fn(x) => ...)`, `filter(xs, fn(x) => ...)`, `fold(xs, init, fn(acc, x) => ...)`.

## Tests

```bash
cargo test --release   # full suite: 16 bin unit + 161 integration + 3 portable on Linux (7 on Windows)
```

Typical check/build loop: `ail check plan.ail` (static diagnostics), `ail run plan.ail` (interpreter),
`ail build plan.ail -o app --fast` during iteration, then `ail build plan.ail -o app` (-C opt-level=3)
for release; `ail errors CODE` explains any `E_*` error's exit class and category.

## Measured (see `BENCH.md`)

- File-IO task (200 txt files × 50 lines → JSON report): AIL interpreter 2.5 ms / AOT **2.0 ms**, Python 20.1 ms, v0 AIL 74.2 ms; identical output.
- Native comparison (`BENCH.md`): AOT fused loops are within ~1.5–2.5× of C/Rust (`sum(range 1e6)` 0.55 ms vs Rust 0.58 / C 0.70; squares 1.17 ms vs 0.54/0.78; fused map+filter 1.75 ms vs 0.69/0.87). Interpreter now beats CPython on lambda loops (fold-squares 16.2 vs 41.9 ms, map+filter 7.3 vs 19.2 ms) and matches/beats it on startup and IO.
- Pure compute: AIL `sum(range(1e6))` 0.02 s (AOT fused: 0.9 ms), `fold` 0.07 s (AOT fused square-sum 0.7 ms), Python `sum` 0.009 s / loop 0.044 s, v0 2.51 s. Integers are exact i64.
- Generic lambda sum of squares 1e6: AIL bytecode VM 0.08 s, AOT fused 0.7 ms; Python generator 0.03 s.
- Token count on 5 equivalent tasks (`experiment/RESULTS.md`): AIL 433 vs Python 567 (0.76×), v0 581 (1.02×).
- Large-plan AOT compile (`BENCH.md`, 120 dependent helpers): warm runtime-rlib build **36.66 s → 14.31 s** (-61.0%)
  and cold **81.49 s → 44.60 s** after splitting generated code into per-node/per-layer functions; AOT runtime
  unchanged within noise (15-run median 5.13 → 4.97 ms), output `725656` identical.

## Status

Working prototype with AOT backend, compact NaN-boxed values, fused numeric paths, per-node/per-layer AOT codegen, a CPU tensor graph + autograd (`std/tensor`), a broad stdlib (`docs/STDLIB.md`: regex, dates, CSV/TOML/YAML/INI, pure-Rust SQLite, HTTP/1.1 + HTTP/2 client/server, TLS/mTLS, WebSocket, zlib, hashing, DOM/selectors, CLI/stdin/logging, local module search/dedup, vendored/remote packages via `ail add`/`ail pack`), native Windows packaging options (`--target`/`--gui`/`--icon`), hole resolvers (`--resolve-cmd`), the centralized `E_*` registry (`ail errors`), and a tag-driven release workflow (Linux/Windows/macOS). AI availability evaluation v7 (`experiment/RESULTS_V7.md`, 8 tasks × 2 models, 12/16 passed) and internal crypto malformed-input/TLS fuzz hardening are included; remaining non-goals/external items are tracked in `/home/lizhe/ail-gap-checklist.md` (mobile out of scope, no third-party crypto audit yet, Cocoa/macOS runtime verification via CI, no full `cargo test` on Windows/macOS locally). See `docs/DESIGN.md` and `../ailang/docs/AIL.md`.
