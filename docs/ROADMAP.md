# AIL-2 roadmap: closing the Python gap (AI-first)

Goal: make AIL-2 a real replacement for AI-authored automation/data scripts,
without turning it into Python. Keep the plan-graph model, structured JSON
errors, explicit dataflow/`seq`, deterministic single-file modules, and AOT
deployment. Work is ordered by how often real scripts hit the missing piece.

| # | Step | Concrete deliverables | Acceptance | Status |
|---|---|---|---|---|
| 1 | Binary data + binary I/O | `bytes` value/contract type; binary-safe file/stdin I/O (`read_bytes`, `write_bytes`, `append_bytes`, `read_stdin_bytes`); `bytes_*` helpers; base64/hex/raw zlib/hash input; SQLite BLOB as bytes; HTTP `body`/`body_bytes` | interp + AOT tests for equality/index/len/validate, codecs, file round-trip, SQLite BLOB, HTTP binary response | **Done** (`docs/STDLIB.md` §bytes) |
| 2 | HTML/XML DOM parsing | `html_parse`/`xml_parse` structured node tree (`tag`, `attrs`, `children`); `html_select`/`xml_find` comma/descendant selectors (`tag`, `*`, `#id`, `.class`, `[attr]`, `[attr=value]`); `node_text`/`node_attr`; entity decoding; lenient HTML vs strict `E_XML` | parse nested HTML/XML, select nodes, text/attr extraction; interp + AOT tests | **Done** |
| 3 | Production HTTP/networking | pure-std HTTP/1.1 plain client (no curl for `http://`, redirects/timeouts/headers/binary); server chunked request bodies, keep-alive, pipelining, concurrent connections; TLS strategy: https delegated to curl | local client/server tests: chunked, parallel requests, binary, connection errors; no curl dependency for plain HTTP | **Done** (native `http://`, keep-alive/chunked/pipelined concurrent server; `https://` via curl) |
| 4 | Regex + time depth | regex lookahead/lookbehind, named captures/backrefs (`(?P<name>...)`, `(?<name>...)`, `\k<name>`, `named` map, `${name}` replacement); date fixed timezone offsets for format/parts/from_parts | targeted regex/date tests interp + AOT | **Done** (gzip deferred to step 5) |
| 5 | Crypto + compression suite | pure-Rust AES-128/192/256-GCM + CBC-PKCS7, SHA-512, `ct_equal`, `random_bytes` (OS CSPRNG), gzip via dynamic zlib gz API | known-answer tests (NIST GCM/CBC, SHA-512); `E_CRYPTO`/`E_ZLIB` on invalid data or missing lib | **Done** |
| 6 | Streaming/interactive I/O | `file_stat`, `read_bytes_range`, `write_bytes_at`, `read_lines`, `read_stdin_bytes(max)`; `exec_stream`/`sh_stream` with stdin/env/cwd/line callbacks and binary outputs; `http_download` streaming to file + server `body_file` streaming responses | streamed large/binary data and interactive commands without full buffering; interp + AOT tests | **Done** |
| 7 | Diagnostics/test workflow | error provenance/dependency path in JSON errors; `ail2 test` runner over test plans; `ail2 fmt` or canonical printer; REPL/eval stdin; trace for AOT | failing nodes show dependency chain; `verify`/`attempt` plans run as a suite with summary | Pending |
| 8 | Modules/packages + migration suite | module aliases/namespaces for flat `use`; local vendoring/package manifest (no central registry); migrate 3–5 real Python scripts and record token/LOC/gap findings | migration report; gaps filed as smaller tasks | Pending |

Notes:
- Step 1 keeps `Bytes` on the existing 0xFFF0 tag via a payload discriminator
  (`MatrixData.bytes`), so no tag-space or hot-path regression.
- No pip-equivalent registry: steps 7–8 target self-contained local modules plus
  external tools via `sh`/`exec`. Ecosystem libraries outside stdlib are
  explicitly out of scope for this roadmap.
