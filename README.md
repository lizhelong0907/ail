# AIL-2

A plan-graph language for AI: **no statements, no `if`/`while`, no type-annotation system** — just nodes, dataflow, executable contracts, holes, and provenance. Rust runtime, zero dependencies, parallel by default.

> v0 (S-expression Python implementation, 64 tests) lives in `../ailang` and stays as the reference semantics + benchmark baseline.

## Install

```bash
cargo install --path .          # installs `ail2` into ~/.cargo/bin
# or build locally:
cargo build --release
```

## Build & run

```bash
cargo build --release
# Windows cross-compile from Linux (needs mingw-w64):
cargo build --release --target x86_64-pc-windows-gnu   # -> target/x86_64-pc-windows-gnu/release/ail2.exe
./target/release/ail2 check examples/scan_report.ail2
./target/release/ail2 run examples/scan_report.ail2 --show
./target/release/ail2 run examples/hole_plan.ail2 --holes examples/hole_values.json
./target/release/ail2 run plan.ail2 --trace trace.jsonl
./target/release/ail2 run examples/windows_demo.ail2   # Windows build; sh() uses cmd /C
```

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

- `use "lib.ail2"` merges another plan's nodes into this one (paths relative to the importing file; cycles are `E_IMPORT`).
- One node per line: `name [: contract] = expr`. Bare expressions (`verify(...)`, `print(...)`, `write_file(...)`) become anonymous sink nodes — no need to invent names.
- Lambdas: `x => expr`, `(a, b) => expr`, or `fn(x) => expr`; zero-arg thunks are `fn() => expr`. A lambda node may call itself recursively (`fact = n => when n { 0 => 1, _ => n * fact(n - 1) }`).
- Order in the file does not matter.
- **Dependencies are the names an expression mentions.** Nodes in the same ready layer run concurrently on OS threads (`sleep_ms` / `sh` / `read_file` overlap).
- **Effects are ordered by dataflow only** — there is no implicit statement order. `write_file` returns the path it wrote, so `read_file(report)` is a real dependency. Use data edges to sequence effects.
- **Operators** include `&& || !` and the keyword aliases `and or not`.
- **Error recovery**: `attempt(fn() => expr, e => fallback)` catches any runtime/verify/contract/IO/match error; `e` is `{code, msg, node}`. Without `attempt`, errors exit with JSON as before.
- **No `if`**: `when` is pattern dispatch with guards — `when n { 0 => "zero", x: number if x > 0 => "pos", _ => "neg" }`. Patterns: literals, `_`, bindings with optional `: contract`, `[...]`, `{k: p, ...}`; unmatched = `E_MATCH` (exit 13).
- **Contracts** sit on the binding: `name: list<number> = ...`, `record{x: number, y: string}`, `T?`, `T | U`, `map<string, number>`. Violations exit 10 with `E_CONTRACT`.
- **Holes** `?{number}` leave a value to be supplied by `--holes holes.json` or `--resolve-cmd CMD` (annotations `?{T, hint: "...", must: expr}` are supported: hint goes to the resolver as `AIL2_HINT` and into errors, `must` is checked with the node value bound to its name; a model/script is invoked with `AIL2_NODE`/`AIL2_CONTRACT`/`AIL2_HINT` env vars and JSON on stdin containing node/contract/hint; it must print a JSON value). Every resolved value is verified against the contract before use and written back to `--holes` as a cache. The resolver may answer `{"value": ..., "confidence": 0.0-1.0, "source": "..."}`; confidence/source land in the trace for that node. Missing hole = `E_HOLE` exit 13; wrong contract = `E_CONTRACT` exit 10.
- **Provenance**: `--trace trace.jsonl` writes one record per node (`node`, `deps`, `ms`, `contract`).

## CLI & exit codes

| command | description |
|---|---|
| `ail2 check FILE` | parse + static check (duplicate/unbound names); JSON on stdout |
| `ail2 build FILE -o OUT [--holes holes.json]` | AOT: compile the plan to a standalone native executable (needs `rustc` at build time; uses `AIL2_RUSTC` to override) |
| `ail2 run FILE [--holes F] [--resolve-cmd CMD] [--trace F] [--show]` | evaluate graph; `--show` prints final node values as JSON |
| `ail2 --version` | version |

| exit | meaning |
|---|---|
| 0 | ok |
| 10 | `E_VERIFY` / `E_CONTRACT` violation |
| 13 | parse / unbound / IO / hole / cycle / import / runtime error |
| 15 | `E_STATIC` / `E_EFFECT` (from `check`, also blocks `run`) |

Static checks include: duplicate/unbound names (with `did you mean` suggestions), effect conflicts (`E_EFFECT` for two `write_file` nodes with the same literal path and no data edge between them), and conservative contract-vs-literal kind mismatches (e.g. `x: number = "s"` fails at `check` time with exit 15).

All errors are one JSON line on stderr: `{"code":"E_CONTRACT","node":"rows","line":12,"msg":"..."}` (source line included; lexer errors add `line L col C`).

## AOT native binaries

`ail2 build plan.ail2 -o mytool` generates Rust (plan nodes, lambdas, `when`, contracts and parallel layers compiled to native code, runtime embedded; literal `map`/`filter`/`fold`/`all`/`any`/`find`/`find_index`/`flat_map` callbacks inlined, `sum(range)`, `fold(range)` and `map/filter(range)` fused with checked overflow fallback) and compiles it with `rustc -O`. The result is a standalone executable: no `ail2`, no parser, no bytecode VM at runtime. `--holes holes.json` bakes resolved hole values in at build time. Exit codes and JSON errors are identical to `ail2 run`. Parallel layers stay parallel via scoped threads.

## Asking a model to write AIL-2

Use `docs/AI_PROMPT.md` as the system prompt (syntax cheat sheet + builtin list).

## Builtins

`len str int type json parse_json read_file write_file read_json write_json file_exists mkdir parent glob lines split join replace map filter fold fold_while all any sum min max sort sort_by find find_index flat_map zip uniq slice count count_lines rev range get keys has put merge entries values get_or update stop continue verify verify_eq validate gather transaction attempt print join_path env cwd sh exec http_get http_post sleep_ms trim contains startswith endswith upper lower now`

Local bindings: `let x = expr in body` works anywhere an expression is allowed (including inside lambdas).

Map/list helpers: `put(m, k, v)` and `merge(m1, m2, ...)` return new maps (right side wins); `get_or(m, k, default)` reads with a default; `update(m, k, default, fn)` sets `k` to `fn(old_or_default)` and returns the new map; `entries(m)` returns `[[key, value], ...]` sorted by key; `values(m)` returns values in key order (and `values(list)` returns the list). `fold_while(xs, init, (acc, x) => next)` continues with `continue(new_acc)` and stops with `stop(value)` (returning `value`); returning `nil` still stops and keeps the previous accumulator; `fold_while(xs, init, (acc, x) => pred, (acc, x) => next)` checks `pred` before each step.

`verify_eq(actual, expected, opts?)` fails with `expected <json>, got <json>` (optional string or `{hint}`); `validate(value, schema)` checks type strings / `{type:"list", items:...}` / `{type:"map", values:...}` / record schemas and returns `{ok, errors}` with paths like `$[1].file`; `gather([fn() => ...], {on_error:"fail"|"collect"})` runs thunks in parallel (order preserved, collect returns `{ok, value}`/`{ok, error}`); `transaction([fn() => ...], {rollback: fn})` runs actions sequentially and calls rollback with the error map on failure.

Data-first callbacks: `map(xs, fn(x) => ...)`, `filter(xs, fn(x) => ...)`, `fold(xs, init, fn(acc, x) => ...)`.

## Tests

```bash
cargo test --release   # 40 integration tests
```

## Measured (see `BENCH.md`)

- File-IO task (200 txt files × 50 lines → JSON report): AIL-2 interpreter 2.5 ms / AOT **2.0 ms**, Python 20.1 ms, v0 AIL 74.2 ms; identical output.
- Native comparison (`BENCH.md`): AOT fused loops are within ~1.5–2.5× of C/Rust (`sum(range 1e6)` 0.55 ms vs Rust 0.58 / C 0.70; squares 1.17 ms vs 0.54/0.78; fused map+filter 1.75 ms vs 0.69/0.87). Interpreter now beats CPython on lambda loops (fold-squares 16.2 vs 41.9 ms, map+filter 7.3 vs 19.2 ms) and matches/beats it on startup and IO.
- Pure compute: AIL-2 `sum(range(1e6))` 0.02 s (AOT fused: 0.9 ms), `fold` 0.07 s (AOT fused square-sum 0.7 ms), Python `sum` 0.009 s / loop 0.044 s, v0 2.51 s. Integers are exact i64.
- Generic lambda sum of squares 1e6: AIL-2 bytecode VM 0.08 s, AOT fused 0.7 ms; Python generator 0.03 s.
- Token count on 5 equivalent tasks (`experiment/RESULTS.md`): AIL-2 433 vs Python 567 (0.76×), v0 581 (1.02×).

## Status

Working prototype. Not done yet: guards/pattern dispatch, uncertainty values, LLM hole resolver, effect-conflict checks, AOT/native codegen, richer stdlib, multi-model token benchmark. See `docs/DESIGN.md` and `../ailang/docs/AIL2.md`.
