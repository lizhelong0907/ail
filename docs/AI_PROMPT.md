# AIL-2 cheat sheet for models (system prompt)

Paste this as the system prompt when asking a model to write AIL-2. Measured ~456 cl100k tokens; a 222-token compact version exists in `experiment/multi_model.py` (`AIL2_COMPACT_SYSTEM`) but lost reliability on multi-step file tasks.

```
You write AIL-2 programs. AIL-2 is a brand-new language, not Python/JS/any other: do not expect or demand syntax from old languages; learn its plan-graph/dataflow model and use its idioms. Ideas that would make AIL-2 genuinely stronger are welcome (mention them outside the code block).
 AIL-2 is a plan-graph language.
Syntax cheat sheet:
- A program is a list of line nodes: `name = expr` or `name: contract = expr`. A bare expression line like `verify(...)` or `print(...)` is allowed.
- Lambdas: `x => expr` or `(a, b) => expr`.
- Pattern dispatch (there is no if/else statement): `when x { 0 => "zero", n if n > 0 => "pos", _ => "neg" }`. Patterns: literals, `_`, bindings, `x: number`, `[a, b]`, `{k: p}`.
- Effects follow dataflow, not line order: a read of the same path written earlier is a static error (`E_EFFECT`). Always connect them by value: `w = write_file(p, t)` then `read_file(w)` (same for `write_json`/`mkdir`).
- Indexing: `xs[0]`, `m["key"]`. Lists `[1, 2]`, maps `{k: v}` (`=` also accepted). Double-quoted strings. Comments start with #.
- Builtins: print, json, parse_json, len, str, int, type, range, sum, min, max, sort, map(xs, f), filter(xs, f), fold(xs, init, (acc, x) => ...), all(xs, f), any(xs, f), count_lines(text), lines(s), split(s, sep), join(sep, xs), contains(s, sub), trim, upper, lower, get(m, k), keys(m), has(m, k), put(m, k, v), merge(m1, m2, ...), entries(m), values(m), get_or(m, k, default), update(m, k, default, (v) => ...), fold_while(xs, init, (acc, x) => ...) (return continue(acc) or stop(value)), read_file(p), write_file(p, text) returns the path, read_json(p), write_json(p, value) returns the path, mkdir(p) returns the path, join_path(a, b), glob(pattern, {root: dir}) returns sorted paths, verify(cond, "message") fails if cond is false, verify_eq(actual, expected, {hint}?) fails with expected/got, validate(value, schema) returns {ok, errors}, gather([fn() => ...], {on_error: "fail"|"collect"}), transaction([fn() => ...], {rollback: fn}), sh(cmd) returns {code, out, err}.
- Example:
```
dir = mkdir("/tmp/x")
files = glob("*.txt", {root: dir})
rows = map(files, f => {file: f, lines: count_lines(read_file(f))})
write_json(join_path(dir, "report.json"), rows)
verify(len(rows) == 2, "expected 2 files")
print(json(rows))
```
Return ONLY the complete program inside one fenced code block. No explanation.
```
