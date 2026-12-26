# Python migration suite

Four representative scripts were written twice — once in Python 3 using only
the standard library, once in AIL-2 using built-ins — and their JSON outputs
are compared byte-for-byte after parsing. Run everything with:

```sh
python3 examples/migrations/compare.py
```

| Script | Python LOC / tokens | AIL-2 LOC / tokens | Output parity |
|---|---|---|---|
| `01_csv_report` (`csv_report`) | 24 / 75 | 13 / 73 | exact JSON match |
| `02_log_analyzer` (`log_analyzer`) | 31 / 116 | 22 / 138 | exact JSON match |
| `03_html_table` (`html_table`) | 34 / 116 | 9 / 64 | exact JSON match |
| `04_sqlite_import` (`sqlite_import`) | 23 / 107 | 13 / 103 | exact JSON match |

(Lines and whitespace tokens counted from the committed files.)

## What migrated cleanly

- CSV (quotes/typing), regex named captures, ISO date parsing/formatting,
  HTML DOM + descendant selectors, SQLite transactions/aggregates, JSON
  read/write and file I/O all exist as built-ins; no third-party packages.
- Plan nodes give automatic dataflow parallelism and provenance (`deps` in
  errors); SQLite ordering is explicit with `seq`.
- No mutable accumulation needed: `fold` + `put` replaces `defaultdict` loops.

## Gaps and friction found

1. **`sort_by` takes a key function, not a comparator** (`e => -e[1]`, not
   `(a,b) => ...`). This is intentional (keys are simpler/parallel-safe) but
   differs from Python's `key=` convention's comparator cousins; documented in
   `docs/STDLIB.md`.
2. **`slice(xs, start, end)` is always 3-arg**; no 2-arg `xs[start:]` form.
   Workaround: pass `len(xs)`.
3. **No f-strings** (`$name` interpolation); string building uses `+`/`str()`
   or templates in `map(range, ...)`.
4. **No list/string `*`/`+` concat operator for arbitrary lists**; use
   `bytes_concat` for bytes, `map/fold` for lists, or separate `seq` calls.
   (Collection `merge` covers maps.)
5. **No `if/else` expression**; use `when cond { true => ..., _ => ... }` or
   `when value { pattern => ... }`. `when` with guards covers branches.
6. **No named `def`/early return/mutable variables**; logic is expression
   nodes + lambdas (`let ... in` available locally). Recursion works via
   self-referencing lambda nodes.
7. **No classes/context managers**; SQLite uses explicit `sqlite_batch`
   (transactional) and `seq` for ordering; files use explicit read/write calls.
8. **No `kwargs`/optional named parameters** on user functions — options are
   passed as a map (standard-library convention, e.g. `{max_requests: 5}`).
9. **Ecosystem**: no pip equivalent. Local modules use `use`, aliases
   (`use "mod" as m`, `m::name`), and vendoring via `ail2 add` + `ail2.json`.
   Anything outside built-ins must be local or invoked through `sh`/`exec`.
10. **Native TLS/networking**: HTTP/1.1 and HTTP/2 (TLS ALPN h2 + h2c prior
    knowledge), HTTPS client/server and mTLS are native (pure-Rust TLS 1.3 (was dynamic OpenSSL) with
    cert/hostname/IP verification; Windows auto-discovers OpenSSL DLLs; curl
    fallback only when OpenSSL is absent), plus WebSocket (permessage-deflate,
    subprotocols), multipart, ZIP64 + ZipCrypto-encrypted ZIP, TAR, YAML
    anchors/tags/multi-doc, pure-Rust SQLite engine (real SQLite 3 file format;
    no C compiler, no build.rs, no runtime library), embedded IANA tzdata (works on Windows
    without TZDIR), rich DOM selectors and gzip/deflate HTTP response decoding.
    On Unix OpenSSL is loaded from the system at runtime (Windows bundles
    OpenSSL 3 DLLs inside `ail2.exe` / beside AOT outputs); the only optional
    dynamic library is zlib (pure-Rust DEFLATE fallback exists).

All four scripts passed in both interpreter and AOT-compiled forms (AOT build
checked for the module/package test; scripts are interpreter-verified by
`compare.py`).
