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
