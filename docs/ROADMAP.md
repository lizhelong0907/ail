# AIL-2 roadmap: closing the Python gap (AI-first)

Goal: make AIL-2 a real replacement for AI-authored automation/data scripts,
without turning it into Python. Keep the plan-graph model, structured JSON
errors, explicit dataflow/`seq`, deterministic single-file modules, and AOT
deployment. Work is ordered by how often real scripts hit the missing piece.

| # | Step | Concrete deliverables | Acceptance | Status |
|---|---|---|---|---|
| 1 | Binary data + binary I/O | `bytes` value/contract type; binary-safe file/stdin I/O (`read_bytes`, `write_bytes`, `append_bytes`, `read_stdin_bytes`); `bytes_*` helpers; base64/hex/raw zlib/hash input; SQLite BLOB as bytes; HTTP `body`/`body_bytes` | interp + AOT tests for equality/index/len/validate, codecs, file round-trip, SQLite BLOB, HTTP binary response | **Done** (`docs/STDLIB.md` §bytes) |
| 2 | HTML/XML DOM parsing | `html_parse`/`xml_parse` structured node tree (`tag`, `attrs`, `children`); `html_select`/`xml_find` comma selectors with descendant + `>` child combinator and `[attr]`, `=`, `!=`, `~=`, `^=`, `$=`, `*=` attribute tests; `node_text`/`node_attr`; entity decoding; lenient HTML vs strict `E_XML` | parse nested HTML/XML, select nodes, text/attr extraction; interp + AOT tests | **Done** |
| 3 | Production HTTP/networking | pure-std HTTP/1.1 plain client (no curl for `http://`, redirects/timeouts/headers/binary); server chunked request bodies, keep-alive, pipelining, concurrent connections; TLS: built-in pure-Rust TLS 1.3 (was dynamic OpenSSL) backend for `https://` | local client/server tests: chunked, parallel requests, binary, connection errors; no curl dependency for plain HTTP | **Done** (native `http://` + native `https://` via pure-Rust TLS 1.3 (was dynamic OpenSSL) with cert/hostname/IP verification and mTLS; `http_serve` supports HTTPS + mTLS; curl fallback only if OpenSSL absent) |
| 4 | Regex + time depth | regex lookahead/lookbehind, named captures/backrefs (`(?P<name>...)`, `(?<name>...)`, `\k<name>`, `named` map, `${name}` replacement); fixed offsets plus IANA TZif time zones (`America/New_York`, DST, `tz_offset`, `date_from_parts({..., tz})`) for format/parts/from_parts | targeted regex/date tests interp + AOT | **Done** (gzip deferred to step 5) |
| 5 | Crypto + compression suite | pure-Rust AES-128/192/256-GCM + CBC-PKCS7, SHA-512, `ct_equal`, `random_bytes` (OS CSPRNG), zlib/gzip via dynamic system zlib with pure-Rust RFC 1951 inflate + stored-deflate fallback, ZIP archives (`zip_list`/`zip_read`/`zip_extract`/`zip_create`) | known-answer tests (NIST GCM/CBC, SHA-512); Python-generated DEFLATE/zlib/gzip fixtures; `E_CRYPTO`/`E_ZLIB`/`E_ZIP` on invalid data | **Done** |
| 6 | Streaming/interactive I/O | `file_stat`, `read_bytes_range`, `write_bytes_at`, `read_lines`, `read_stdin_bytes(max)`; `exec_stream`/`sh_stream` with stdin/env/cwd/line callbacks and binary outputs; `http_download` streaming to file + server `body_file` streaming responses | streamed large/binary data and interactive commands without full buffering; interp + AOT tests | **Done** |
| 7 | Diagnostics/test workflow | JSON errors include transitive `deps` (interp + AOT); `ail2 test <files/dirs>` JSON summary runner; `ail2 fmt [--write|--check]` canonical AST printer; `ail2 repl` line REPL (assignments/expressions/commands); AOT trace via `AIL2_TRACE` JSONL | failing nodes show dependency chain; verify plans run as a suite with summary | **Done** (`docs/TOOLING.md`) |
| 8 | Modules/packages + migration suite | `use "mod" as alias` namespaces (`alias::name`, multi-alias copies); nearest `ail2.json` manifest deps + `ail2 add` local vendoring; 4 Python/AIL-2 migration pairs with output comparison and report | migration report in `docs/MIGRATION.md`; `examples/migrations/compare.py` matches all JSON outputs | **Done** |

Post-roadmap additions (also completed, with interp + AOT tests):
- Built-in `https://` TLS client via runtime-pure-Rust TLS 1.3 (was dynamic OpenSSL) (cert/hostname/IP
  verification, SNI, `ca_file`/`ca_path`, `verify_tls`, `cert_file`/`key_file`
  mTLS, `E_TLS`, `decompress: true` gzip/deflate response decoding, curl
  fallback only if OpenSSL is absent).
- `http_serve` HTTPS listener and mutual TLS (`tls_cert`, `tls_key`,
  `tls_client_ca`, `req.tls`).
- CSS selector `>` child combinator and rich attribute operators; IANA TZif
  time zones with DST; pure-Rust DEFLATE inflate + ZIP read/write; multipart
  encode/parse (`multipart_encode`, `multipart_parse`).
- WebSocket client/server (`ws_exchange`, `ws_serve`) with TLS/mTLS,
  fragmentation, ping/pong and close handling, **permessage-deflate**
  (no-context-takeover negotiation) and **subprotocol negotiation**; TAR
  archives (`tar_list`/`tar_read`/`tar_extract`/`tar_create`, PAX long names,
  automatic gzip); TOML (`toml_parse`/`toml_write`), full YAML subset
  (`yaml_parse`/`yaml_parse_all`/`yaml_write`/`yaml_write_all`: anchors/aliases,
  merge keys, `!!` tags, multi-document streams) and INI (`ini_parse`/
  `ini_write`); math builtins; `pbkdf2_hmac`, `uuid`, `random_int`,
  `random_float`; `url_build_query`, DOM serialization, `remove_dir_all`,
  `copy_tree`, `basename`/`extension`, RFC 2822 date parsing and more strftime
  directives.
- **HTTP/2** client/server (TLS ALPN `h2` + cleartext h2c prior knowledge,
  HPACK with static/dynamic tables + Huffman, flow control, CONTINUATION,
  PING/SETTINGS/GOAWAY/RST_STREAM) with curl/nghttp2 interop; `http2: true/false`
  client option.
- **ZIP64** (EOCD64 + extra fields, >65535 entries) and **encrypted ZIP**
  (traditional PKWARE ZipCrypto via `{password}`); YAML anchors/merge/tags/
  multi-document streams.
- **Bundled tzdata**: compressed ~499-zone IANA TZif bundle embedded in the
  runtime so IANA zones work on Windows and hosts without system tzdata
  (`AIL2_TZ_BUILTIN=1` forces it).
- **Pure-Rust SQLite engine**: built-in SQLite 3 file-format-compatible
  database (multi-page B-trees, overflow pages, autoindexes for PK/UNIQUE,
  `AUTOINCREMENT`/`sqlite_sequence`, type affinity) implemented in Rust with
  no C compiler, no `build.rs`, no amalgamation, and no runtime library; SQL
  subset covers DDL/DML/SELECT/joins/groups/aggregates/expressions/parameters.
- **Windows TLS self-contained**: OpenSSL 3 DLLs are vendored in
  `vendor/windows/`, embedded in `ail2.exe` (extracted on startup), copied next
  to AOT outputs by `ail2 build`, and also auto-discovered from exe dir, PATH,
  `AIL2_DLL_DIR`, Git for Windows, MSYS2, OpenSSL and Python directories.

Notes:
- Step 1 keeps `Bytes` on the existing 0xFFF0 tag via a payload discriminator
  (`MatrixData.bytes`), so no tag-space or hot-path regression.
- Scope (updated): everything stays on the backlog **except mobile**, which is
  explicitly deferred for now. That includes GUI/desktop, multimedia/data
  science/ML, AOT-compiler fuzzing, and P-521 / TLS 1.0–1.1 support (both have since landed,
  with legacy TLS 1.0/1.1 compatibility-only).
  `sh`/`exec` remain escape hatches, not the target architecture. (Since this
  note was first written, SSH/SFTP, AMQP/Kafka modules and the remote package
  registry (`ail2 add` URL/registry + `ail2 pack`) have landed.)
