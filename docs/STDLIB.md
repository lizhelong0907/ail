# AIL standard library

> For AI-oriented reading order, task recipes and common-error fixes see `docs/AI_MANUAL.md`; for the
> compact paste-as-system-prompt cheat sheet see `docs/AI_PROMPT.md`.

AIL keeps the language small and puts practical tooling in structured builtins
available in both the interpreter and AOT binaries (the runtime embeds
`src/stdlib.rs`). Design rules:

- **Structured results, explicit errors.** Functions return maps/lists (not
  opaque objects) and fail with JSON errors and stable codes: `E_ARGS`,
  `E_REGEX`, `E_DATE`, `E_CSV`, `E_DB`, `E_HTTP`, `E_ZLIB`, `E_ZIP`, `E_TAR`,
  `E_TOML`, `E_YAML`, `E_INI`, `E_MATH`, `E_WS`, `E_ENCODING`, `E_USER`, `E_TLS`, plus
  the core `E_TYPE`/`E_IO`/`E_VERIFY`/... codes. The complete 70-code registry (code, exit
  code, category, summary) lives in `src/errors.rs`, is embedded in the AOT runtime, and is
  printed by `ail errors [--json] [CODE...]` (unknown filter -> `E_ARGS`).
- **No hidden global state.** SQLite opens a connection per call or per batch;
  HTTP is a request -> response function; regex/date/CSV are pure.
- **Parallel by default, explicit sequencing.** Nodes without a data dependency
  may run concurrently. Use `seq([fn() => ..., fn() => ...])` when side effects
  must happen in order (or chain the return values, e.g. `write_file` returns
  the path it wrote). `transaction([fn() => ...], {rollback: fn})` additionally
  rolls back on failure. SQLite write/read calls are tracked by the effect
  checker; either connect them with a data dependency or wrap them in `seq`.
- **Modules resolve through local files, `ail.json` deps, and `AIL_PATH`.**
  `use "lib"` searches relative to the importing file (adding `.ail` when no
  extension; directories try `main.ail`/`mod.ail`/`lib.ail`), then `deps`
  entries in the nearest ancestor `ail.json`, then directories in `AIL_PATH`
  (platform path separator). Diamond imports are loaded once; cycles are
  `E_IMPORT`. Unaliased imports merge nodes flat into the importing plan.
  `use "lib" as m` creates a namespace: imported nodes become `m::name`,
  internal references are rewritten, and expressions reference `m::name`; the
  same module may be imported under multiple aliases (they are independent copies).
- **Vendoring and packages (`ail.json` + `ail add` + `ail pack`).**
  `ail add <alias> <source> [--sha256 HEX] [--registry URL]` copies a module into
  `./vendor/` (`vendor/<alias>.ail` for a file, `vendor/<alias>/` with
  `main.ail`/`lib.ail` for a directory/package) and records
  `"deps": {"<alias>": "vendor/..."}` in `./ail.json`. `<source>` may be:
  - a local file or directory (original behavior);
  - an `http://`/`https://` URL to an archive (`.zip` or `.tar`/`.tar.gz`) or a
    single `.ail` file; `--sha256` verifies the download;
  - a registry name `pkg` or `pkg@1.2.3`: the CLI fetches
    `<registry>/<pkg>/<latest|version>.json` (registry from `--registry`, the
    `"registry"` field in `ail.json`, or `AIL_REGISTRY`), expecting
    `{"name", "version", "url", "sha256"?, "entry"?}`; `url` may be absolute or
    relative to `<registry>/<pkg>/`; `sha256` is verified and `entry` selects the
    module file inside the archive (otherwise the shallowest `main.ail` /
    `lib.ail`, or the only `.ail` file). `--sha256` and the registry hash must
    agree. Errors are `E_IO`/`E_HTTP` JSON with `"code"`.
  `ail pack [out.zip] [dir]` zips `ail.json` + all `*.ail` files (skipping
  `vendor/`, `target/`, `.git/`, hidden dirs) with default name
  `<name>-<version>.zip` — the archive a registry serves.

## Self-hosted stdlib modules (`use "std/<name>"`)

Embedded AIL-source modules (AI CORE M6) — loaded like any module, no files needed:

| module | exports | notes |
|---|---|---|
| `use "std/app"` | `app_manifest(spec)`, `app_describe(spec)`, `app_usage(spec)`, `app_main(spec, dispatch)`, `app_mcp_serve(spec, dispatch)` | Dual-use CLI/MCP envelope: `spec = {name, version?, description?, actions: [{name, description?, inputSchema?}]}`, `dispatch = (action, payload) => result`. `app_main` handles `--describe`/`--manifest` (manifest JSON), `--json <action> [payload-json]` (one-line `{ok,result}`/`{ok:false,error}` envelope, exit 10/15/13), `--mcp` (stdio JSON-RPC 2.0 MCP server exposing each action as a tool), human `<action> [payload]`, `--help`. Works in interp + AOT (embedded module). |
| `use "std/regex"` | `re_test(p, t)`, `re_find(p, t)`, `re_match(p, t)`, `re_find_all(p, t)`, `re_replace(p, t, r)`, `re_split(p, t)` | AIL-written backtracking regex engine (code points, byte offsets): literals, `.`, classes with `\d \w \s` and negations, `^ $`, `\b \B`, groups `(...)` `(?:...)` `(?P<n>...)` `(?<n>...)`, alternation, greedy/lazy quantifiers + `{m,n}`, backrefs `\1..\9`, `(?i)`. **Not supported:** lookahead/lookbehind, Unicode property classes, non-ASCII `\w`/case folding (use the builtin for those). 2M-step backtracking budget → `E_REGEX`. `re_split` on zero-width patterns follows standard semantics (builtin drops unmatched segments there). Errors: `fail(..., "regex")` → `E_REGEX`. |
| `use "std/date"` | `date_parse(iso)`, `date_format(ms)`, `date_format_fmt(ms, fmt)`, `date_format_tz(ms, fmt, tz_offset_min)`, `date_parts(ms)`, `date_parts_tz(ms, tz_offset_min)`, `date_from_parts(map)`, `date_add(ms, n, unit)`, `date_diff(a, b, unit)` | AIL-written date/time (UTC + fixed offsets): ISO 8601 + RFC 2822 parsing, civil-day math, all `%` format specifiers, parts/from_parts, arithmetic. Matches builtin `date_*` on the corpus; **IANA zone names are not in AIL** (use `tz_offset_min`, or the builtin for IANA zones); errors `fail(..., "date")` → `E_DATE`. Flat import shadows builtins (optional-arg forms become `_fmt`/`_tz`). |
| `use "std/ini"` | `ini_parse(text)`, `ini_write(map)` | AIL-written INI codec; matches builtin `ini_parse`/`ini_write` (sections as nested maps, `;`/`#` comments, indented continuations, duplicate key/section errors → catchable `E_INI`). Flat import shadows the builtins. |
| `use "std/csv"` | `csv_parse(text)`, `csv_parse_opts(text, opts)`, `csv_records(text)`, `csv_records_opts(text, opts)`, `csv_write(rows)`, `csv_write_opts(rows, opts)` | AIL-written CSV codec; matches builtin `csv_parse`/`csv_records`/`csv_write` (opts `{header, delimiter, types, trim}`); errors `fail(..., "csv")` → catchable `E_CSV`. Importing flat (`use "std/csv"`) shadows the builtins with the AIL versions. |
| `use "std/redis"` | `redis_connect(host, port)`, `redis_connect_tls(host, port, opts)`, `redis_cmd(h, args)`, `redis_close(h)` | AIL-written RESP2 client over `net_*` (+ `net_tls_connect`): replies simple string / error / integer / bulk (binary-safe, CRLF inside values fine) / array (recursive); `redis_cmd(h, ["SET", "k", "v"])` -> `"OK"`, `["GET", "x"]` -> string or `nil`; server `-ERR` replies -> `fail(..., "redis")` → `E_REDIS`. |
| `use "std/smtp"` | `smtp_send(cfg)` | AIL-written SMTP client: `cfg = {host, port?, tls?: "none"|"tls"|"starttls", user?, pass?, from, to: "a@b"|["a@b",...], subject?, body, headers?: {...}, helo?, ca_file?, ca_path?, verify_tls?, timeout_ms?}`; EHLO multiline replies, `AUTH PLAIN`, `MAIL FROM`/`RCPT TO`, `DATA` with CRLF normalization and dot-stuffing, `QUIT`; returns `{ok, accepted, code, lines}`; errors → `E_SMTP` (TLS errors `E_TLS`). |
| `use "std/mqtt"` | `mqtt_connect(cfg)`, `mqtt_publish(h, topic, payload, opts?)`, `mqtt_subscribe(h, topic, pid)`, `mqtt_read(h, timeout_ms)`, `mqtt_ping(h)`, `mqtt_disconnect(h)` | AIL-written MQTT 3.1.1 client: CONNECT (client id, optional user/pass, `tls: true` + `ca_file` for 8883), QoS 0 PUBLISH with `{retain}`, SUBSCRIBE -> SUBACK, `mqtt_read` -> `{topic, payload}` or `nil` on timeout, PINGREQ/PINGRESP, DISCONNECT; errors → `E_MQTT`. |
| `use "std/postgres"` | `pg_connect(cfg)`, `pg_connect_unix(socket_path, cfg)`, `pg_query(h, sql)`, `pg_exec(h, sql, params)`, `pg_close(h)`, `pg_pool(cfg)`, `pg_pool_acquire(pool)`, `pg_pool_release(pool, h)`, `pg_pool_with(pool, fn(h) => ...)`, `pg_pool_close(pool)`, `pg_migrate(h, dir)` | AIL-written PostgreSQL wire protocol (v3.0) client over `net_*` + `net_tls_connect`: `cfg = {host, port?: 5432, user, password?, database?: user, tls?: false, ca_file?, ca_path?, verify_tls?, timeout_ms?}`; StartupMessage, auth trust / cleartext / MD5 / SCRAM-SHA-256 (PBKDF2 + HMAC-SHA-256, server signature verified), TLS via SSLRequest, simple Query and extended Parse/Bind/Describe/Execute/Sync with text params (`nil` -> SQL NULL, int/num/bool -> `str`). Result `{columns: [...], rows: [[string|nil, ...]], tag: "SELECT 2"}` (text format; decode with `int()`/`json()` yourself). Server ErrorResponse -> `fail(..., "postgres")` = `E_POSTGRES` (message carries SQLSTATE; the response is drained through `ReadyForQuery` before raising, so the connection stays usable after an error); socket/TLS errors propagate `E_NET`/`E_TLS`. Chain calls on one connection with `seq([...])` (nodes otherwise run in parallel). Pool: `pg_pool({...cfg, pool_size: 4})` opens N connections into a channel; `pg_pool_with(pool, fn(h) => ...)` acquires, runs, releases on success and on error (re-raises as `E_POSTGRES`); `pg_pool_close(pool)` closes and returns the count. Migrations: `pg_migrate(h, dir)` applies sorted `*.sql` files not yet in `schema_migrations(version text primary key, applied_at timestamptz)`, each in BEGIN/COMMIT (a failing file is rolled back, its version is not recorded, error is `E_POSTGRES`), and returns the versions applied by that call. |
| `use "std/mysql"` | `mysql_connect(cfg)`, `mysql_query(h, sql)`, `mysql_exec(h, sql, params)`, `mysql_close(h)`, `mysql_pool(cfg)`, `mysql_pool_acquire(pool)`, `mysql_pool_release(pool, h)`, `mysql_pool_with(pool, fn(h) => ...)`, `mysql_pool_close(pool)`, `mysql_migrate(h, dir)` | AIL-written MySQL/MariaDB protocol 4.1+ client over `net_*` + `net_tls_connect`: `cfg = {host, port?: 3306, user, password?, database?, tls?: false, ca_file?, ca_path?, verify_tls?, timeout_ms?}`. Auth: `mysql_native_password`, `caching_sha2_password` (fast path; full auth sends cleartext password only when `tls: true`, otherwise `E_MYSQL`), `mysql_clear_password`, `AuthSwitchRequest` re-scrambling. TLS via SSLRequest (32-byte packet, then TLS handshake before HandshakeResponse41). `mysql_query` = COM_QUERY text protocol: result `{columns: [...], rows: [[string|nil, ...]], affected, insert_id}` (`affected`/`insert_id` for INSERT/UPDATE, `rows: []`); `mysql_exec` = COM_STMT_PREPARE + COM_STMT_EXECUTE binary protocol with `nil` → SQL NULL and every param sent as a length-encoded string (server casts); binary rows decode TINY/SHORT/LONG/INT24/LONGLONG (int), YEAR, FLOAT/DOUBLE (number), DATE/DATETIME/TIMESTAMP/TIME (formatted strings), plus all text types (VARCHAR/VAR_STRING/STRING/BLOB/DECIMAL/JSON → string), NULL → nil; `mysql_close` sends COM_QUIT. Server ERR packet → `fail(..., "mysql")` = `E_MYSQL` (message carries errno + SQLSTATE); socket/TLS errors propagate `E_NET`/`E_TLS`. Chain calls on one connection with `seq([...])` — independent nodes run in parallel. Pool: `mysql_pool({...cfg, pool_size: 4})` opens N connections into a channel; `mysql_pool_with(pool, fn(h) => ...)` acquires, runs, releases on success and on error (re-raises as `E_MYSQL`); `mysql_pool_close(pool)` closes and returns the count. Migrations: `mysql_migrate(h, dir)` applies sorted `*.sql` files not yet in `schema_migrations(version varchar(255) primary key, applied_at timestamp)`, splitting each file into statements on top-level `;` (quotes/backslash escapes respected, one COM_QUERY per statement) inside BEGIN/COMMIT; the version row is inserted only after every statement succeeded, so a failing file raises `E_MYSQL` without being recorded and the next call retries it (MySQL DDL implicitly commits — a partially applied DDL file may need `IF NOT EXISTS` / manual cleanup). |
| `use "std/mongo"` | `mongo_connect(cfg)`, `mongo_close(h)`, `mongo_ping(h)`, `mongo_command(h, db, name, value, fields)`, `mongo_insert(h, db, coll, docs)`, `mongo_find(h, db, coll, filter)`, `mongo_find_opts(h, db, coll, filter, opts)`, `mongo_find_one(h, db, coll, filter)`, `mongo_find_one_opts(...)`, `mongo_update(h, db, coll, filter, update)`, `mongo_update_opts(..., opts)`, `mongo_delete(h, db, coll, filter)`, `mongo_delete_one(h, db, coll, filter)`, `mongo_count(h, db, coll, filter)`, `mongo_aggregate(h, db, coll, pipeline)`, `mongo_aggregate_opts(..., opts)` | AIL-written MongoDB wire-protocol client over `net_*` + `net_tls_connect`: `cfg = {host, port?: 27017, user?, password?, auth_source?: "admin", app_name?, tls?: false, ca_file?, ca_path?, verify_tls?, timeout_ms?}`. `hello` handshake (requires OP_MSG, `maxWireVersion >= 6`), SCRAM-SHA-256 (`saslStart`/`saslContinue`, PBKDF2 + HMAC-SHA-256, verifies the server signature, tolerates the extra empty exchange), OP_MSG (2013) sections with BSON encode/decode. BSON mapping: ObjectId ↔ `{"$oid": "24 hex"}`, UTC datetime ↔ `{"$date": millis}`, timestamp ↔ `{"$ts": [seconds, inc]}`, binary subtype 0 ↔ `bytes` (other subtypes → `{"$bin": bytes, "$sub": n}`), regex ↔ `{"$regex": pat, "$options": opt}`, int → int32 when in range else int64, non-integral numbers → double (`{"$double": n}` forces double, `{"$int64": n}` forces int64; integral floats are encoded as ints). `mongo_find`/`mongo_aggregate` auto-paginate cursors with `getMore` (`opts: {sort, projection, limit, skip, batch_size}`); `mongo_update_opts` supports `{multi, upsert}`; inserts/updates/deletes honour `writeErrors` and raise `E_MONGO` (duplicate key code 11000 included); server `{ok: 0}` raises `E_MONGO` with `errmsg (code codeName)`; socket/TLS errors stay `E_NET`/`E_TLS` (connection is closed on a failed connect). Maps are unordered in AIL, so the command document is encoded with the command name first and remaining fields sorted. |
| `use "std/protobuf"` | `pb_varint(n)`, `pb_read_varint(bs, pos)`, `pb_zigzag(n)`, `pb_unzigzag(n)`, `pb_encode([{f, t, v}, ...])`, `pb_fields(bs)`, `pb_decode(bs, [{f, t, name?, rep?}, ...])`, `pb_get(fields, f)`, `pb_all(fields, f)` | Pure AIL protobuf wire codec (wire types 0/1/2/5): types `varint int64 int32 uint64 uint32 enum sint sint32 sint64 bool string bytes msg double float fixed32 sfixed32 fixed64 sfixed64`; `pb_encode` skips `nil` values; negative `int32`/`int64`/`enum` use the 10-byte two's-complement varint, `sint*` use zigzag; `pb_read_varint` handles 10-byte varints incl. `i64::MIN`; `pb_fields` returns `{f, w, v?, raw}`; `pb_decode` maps fields (unknown ones ignored; `rep: true` accumulates a list); errors → `E_PROTOBUF`. AIL ints are signed 64-bit: unsigned values above 2^63-1 read back negative (use `raw`/`double`). |
| `use "std/grpc"` | `grpc_call(cfg)`, `grpc_call_raw(cfg)`, `grpc_frame(msg)`, `grpc_unframe(bytes)`, `grpc_reply(msg)`, `grpc_error(code, msg)`, `grpc_status_name(n)`, `grpc_percent(text)`, `grpc_unpercent(text)` | Pure AIL gRPC unary client + server helpers over HTTP/2: client `cfg = {url, method: "/pkg.Svc/Method", request: bytes|string, metadata?, bearer_token?, timeout_s?, ca_file?, verify_tls?, cert_file?, key_file?}` sends `content-type: application/grpc`, `te: trailers`, a 5-byte length-prefixed frame over `http_request(..., {http2: true})` and returns `{http_status, status, message, body, headers}` — `grpc-status`/`grpc-message` from HTTP/2 trailers are merged into `headers`; `grpc_call` raises `E_GRPC` when `status != 0`, `grpc_call_raw` never raises (status inferred from HTTP status when trailers are missing: 404→12, 401→16, 403→7, 429/502/503/504→14). Server (in `http_serve` handler): `grpc_reply(msg_bytes)` returns `{status: 200, headers: {content-type: application/grpc}, body: framed, trailers: {grpc-status: "0"}}`, `grpc_error(code, msg)` sends a trailers-only error; start the server with `task(fn() => http_serve(...))` when the client nodes depend on module helpers (layering). |
| `use "std/pop3"` | `pop3_connect(cfg)`, `pop3_stat(s)`, `pop3_list(s)`, `pop3_uidl(s)`, `pop3_retr(s, id)`, `pop3_top(s, id, n)`, `pop3_dele(s, id)`, `pop3_rset(s)`, `pop3_noop(s)`, `pop3_quit(s)` | AIL-written POP3 client (plain / `tls: "starttls"` STLS / implicit `tls: "tls"`): `cfg = {host, port?: 110, tls?: "none"|"starttls"|"tls", user, pass, ca_file?, timeout_ms?}`; `pop3_connect` performs greeting + USER/PASS and returns a session map `s`; `pop3_stat(s) -> {count, size}`, `pop3_list(s) -> [{id, size}]`, `pop3_uidl(s) -> [{id, uid}]`, `pop3_retr(s, id) -> {id, text, lines}` (dot-unstuffed), `pop3_top(s, id, n) -> {id, text, lines}`, `pop3_dele`/`pop3_rset`/`pop3_noop` -> `true`, `pop3_quit(s)` sends QUIT and closes; errors -> `E_POP3` (TLS failures `E_TLS`). |
| `use "std/ftp"` | `ftp_connect(cfg)`, `ftp_pwd`, `ftp_cwd`, `ftp_cdup`, `ftp_mkd`, `ftp_rmd`, `ftp_dele`, `ftp_rename`, `ftp_size`, `ftp_list(s, path?)`, `ftp_nlst(s, path?)`, `ftp_retr(s, remote)`, `ftp_stor(s, remote, data)`, `ftp_quit(s)` | AIL-written passive-mode FTP client (plain TCP or implicit `tls: "tls"`): `cfg = {host, port?: 21, user?: "anonymous", pass?: "anonymous@", tls?, ca_file?, timeout_ms?}`; `ftp_connect` reads the 220 greeting and logs in (USER/PASS); `ftp_list(s, "")` (or a path) opens PASV data connection, parses Unix `ls -l` lines into `[{name, size, dir, raw}]`; `ftp_retr` returns data bytes, `ftp_stor(s, remote, bytes|string)` uploads binary (TYPE I) and returns `{ok, size}`; `ftp_size` returns bytes, `ftp_mkd` returns the created path; errors -> `E_FTP`. |
| `use "std/imap"` | `imap_connect(cfg)`, `imap_cmd(s, line)`, `imap_select(s, mailbox)`, `imap_list(s, ref, pattern)`, `imap_search(s, criteria)`, `imap_fetch(s, seq, items)`, `imap_store(s, seq, op, flags)`, `imap_append(s, mailbox, flags, date, message)`, `imap_logout(s)` | AIL-written IMAP4rev1 client (plain / `tls: "starttls"` / implicit `tls: "tls"`): `cfg = {host, port?: 143, tls?, user, pass, ca_file?, timeout_ms?}`; auto-incrementing tags (`A1`, `A2`, ...), RFC 2060 literals `{N}` read exactly and inlined into `raw`; `imap_cmd` returns `{status, text, tag, untagged, raw}`; `imap_select` -> `{exists, uidnext, uidvalidity, untagged, status, text}`; `imap_list` -> `[{attrs, delim, name}]`; `imap_search` (ALL/UNSEEN/SEEN/...) -> `[int]`; `imap_fetch(s, "1", "BODY[]")` -> `{raw, untagged, text}`; `imap_store(s, "2", "+FLAGS", "\Seen")`; `imap_append` sends a literal after the `+` continuation; errors -> `E_IMAP`. |
| `use "std/ssh"` | `ssh_connect(cfg)`, `ssh_exec(s, cmd)`, `ssh_channel_read/write/close(s)`, `ssh_close(s)`, `ssh_serve(port, opts)`, `sftp_connect(s)`, `sftp_read_file(sf, path)`, `sftp_write_file(sf, path, data)`, `sftp_readdir(sf, path)`, `sftp_stat(sf, path)`, `sftp_mkdir(sf, dir)`, `sftp_rmdir(sf, dir)`, `sftp_remove(sf, path)`, `sftp_rename(sf, old, new)`, `sftp_realpath(sf, path)`, `sftp_close(sf)` | AIL-written SSH-2 transport + userauth + channels + SFTP v3 client and server over `net_*`: kex `curve25519-sha256` (`@libssh.org`), ciphers `chacha20-poly1305@openssh.com` / `aes256-gcm@openssh.com` / `aes128-gcm@openssh.com`, host key `ssh-ed25519` (client also verifies `rsa-sha2-256` / `ecdsa-sha2-nistp256`), password + publickey (`ssh-ed25519`) auth. Client `cfg = {host, port?: 22, user, password? \| key_file?, host_key? \| known_hosts? \| insecure?: true, timeout_ms?: 15000}`; `ssh_exec` returns `{status, stdout, stderr}`. Server `opts = {host?, host_key_file? \| host_key_seed?: bytes32, password?: "pw" \| fn(user, pass) => bool, authorized_keys?: [lines] \| path, exec?: fn(cmd) => {status, stdout, stderr}, sftp?: true, sftp_root?, max_connections?: 0, timeout_ms?: 15000}` returns `{port, connections, errors, host, last_error}`; `sftp: true` serves the SFTP v3 subsystem under `sftp_root`. `sftp_readdir` returns `[{name, size, type, perm, mtime}]`, `sftp_stat` returns `{size, type, perm, mtime}`. Verified against real OpenSSH `ssh` / `sftp` clients. Limits: no compression/rekey, one channel per connection, server send ignores peer window, SFTP lacks symlink/statvfs. Errors: `E_SSH`, `E_SFTP`. |
| `use "std/amqp"` | `amqp_connect(cfg)`, `amqp_queue_declare(h, q, opts)`, `amqp_queue_bind(h, q, ex, rk, opts)`, `amqp_exchange_declare(h, ex, type, opts)`, `amqp_basic_publish(h, ex, rk, body, opts)`, `amqp_basic_get(h, q, opts)`, `amqp_basic_consume(h, q, opts)`, `amqp_read_delivery(h, timeout_ms)`, `amqp_basic_ack(h, tag, multiple)`, `amqp_basic_nack(h, tag, opts)`, `amqp_basic_qos(h, n, opts)`, `amqp_queue_purge(h, q)`, `amqp_queue_delete(h, q, opts)`, `amqp_close(h)` | AIL-written AMQP 0-9-1 client (RabbitMQ wire protocol) over `net_*` (+ `net_tls_connect` when `tls: true`): `cfg = {host?: "127.0.0.1", port?: 5672, user?: "guest", password?: "guest", vhost?: "/", tls?, ca_file?, ca_path?, verify_tls?, timeout_ms?}`. Handshake (Start/Start-Ok PLAIN/Tune/Tune-Ok/Open), channel 1 opened by `amqp_connect`; field tables (nil/bool/int/double/string/bytes/list/map) and content properties (content_type, content_encoding, headers, delivery_mode, priority, correlation_id, reply_to, expiration, message_id, timestamp, type, user_id, app_id, cluster_id). `amqp_basic_publish` returns `true`; `amqp_basic_get` returns `nil` or `{delivery_tag, redelivered, exchange, routing_key, message_count, ...properties, body: bytes}`; `amqp_read_delivery` returns a Basic.Deliver message (includes `consumer_tag`) or `nil` on timeout; `amqp_queue_declare` -> `{queue, messages, consumers}`; `amqp_queue_purge`/`amqp_queue_delete` -> `{messages}`. Every function takes `opts` as a map (`{}` for defaults) and calls must be chained inside one node or with `seq([...])`. Broker Connection.Close / Channel.Close is acknowledged and raised; errors -> `E_AMQP`. Limits: channel 1 only, no publisher confirms/transactions/recover, heartbeats negotiated 0. |
| `use "std/kafka"` | `kafka_connect(cfg)`, `kafka_metadata(h, topics, opts)`, `kafka_create_topic(h, topic, partitions, replication_factor, opts)`, `kafka_produce(h, topic, partition, messages, opts)`, `kafka_fetch(h, topic, partition, offset, opts)`, `kafka_list_offsets(h, topic, partition, timestamp, opts)`, `kafka_earliest_offset(h, topic, partition)`, `kafka_latest_offset(h, topic, partition)`, `kafka_error_name(code)`, `kafka_close(h)` | AIL-written Kafka wire-protocol client (classic protocol v0: Metadata, Produce, Fetch, ListOffsets, CreateTopics; legacy MessageSet magic 0, CRC-32 IEEE via `crc32`) over `net_*` (+ TLS when `tls: true`): `cfg = {host?: "127.0.0.1", port?: 9092, tls?, ca_file?, ca_path?, verify_tls?, timeout_ms?}`; one in-flight request per connection (correlation id 1) — chain calls inside one node or with `seq([...])`. `kafka_metadata(h, ["t"], {})` -> `{brokers: [{node_id, host, port}], topics: [{name, error_code, partitions: [{partition, leader, error_code, replicas, isr}]}]}` (`[]` = all topics). `kafka_create_topic` -> `{topic, error_code}` (0 or 36 = already exists; nil partitions/replication => 1). `kafka_produce(h, topic, partition, ["a", {key: "k", value: "b"}, bytes], {acks?: 1})` -> `{topic, partition, offset, count}` (`acks: 0` fire-and-forget returns `offset: nil`). `kafka_fetch(...)` -> `{topic, partition, high_watermark, messages: [{offset, magic, attributes, key: bytes\|nil, value: bytes}]}`. `kafka_list_offsets(..., timestamp)` with `-2` earliest / `-1` latest. Non-zero error codes raise `E_KAFKA` with `kafka_error_name`. Limits: no consumer groups/offset commit, no SASL, no compression, no record batches v2/headers/idempotence. |
| `use "std/gui"` | `gui_app(title, initial_state, view_fn, update_fn)`, `gui_state(app)`, `gui_tree(app)`, `gui_dispatch(app, action, payload)` (always 3 args; pass `nil` as payload), `gui_click(app, action)` (2-arg alias for nil payload), `gui_render(app)`, `gui_render_html(app)`, `gui_render_text(app)`, `gui_serve(app, opts)`, widgets `gui_window(title, children, opts)`, `gui_vbox(children, opts)`, `gui_hbox(children, opts)`, `gui_panel(title, children, opts)`, `gui_label(text, opts)`, `gui_heading(text, opts)`, `gui_button(label, action, opts)`, `gui_input(name, value, action, opts)`, `gui_textarea(name, value, action, opts)`, `gui_select(name, value, options, action, opts)`, `gui_checkbox(name, checked, action, opts)`, `gui_radio(name, value, checked, action, opts)`, `gui_slider(name, value, min, max, step, action, opts)`, `gui_tabs(tabs, active, action, opts)`, `gui_modal(title, open, children, close_action, opts)`, `gui_tooltip(text, opts)`, `gui_progress(value, max, opts)`, `gui_image(src, opts)`, `gui_canvas(shapes, w, h, opts)`, `gui_table(headers, rows, opts)`, `gui_list(items, opts)`, `gui_spacer(opts)`, `gui_divider(opts)`, `gui_html(raw, opts)` | Declarative desktop-style GUI toolkit: app = `{title, state}` + `view_fn(state) -> node` + `update_fn(state, event) -> new_state` (`event = {action, payload}`); node maps with optional `id`, `style` (CSS map, `_` -> `-`), `disabled`. HTML renderer for all widgets (inline SVG canvas shapes rect/circle/line/polyline/text, tables, images, progress, slider/checkbox/input with `data-action`), full HTML document with CSS and JS event runtime POSTing `/event`; `gui_render_text` gives a plain-text snapshot; `gui_serve(app, opts)` starts an HTTP server (default 127.0.0.1:8080): GET `/` full HTML, GET `/state` fragment, POST `/event` JSON `{action, payload} -> {ok, html}` (bad JSON -> 400 `{ok:false,error}`); opts `{host?, port?, max_requests?, timeout_ms?}` forwarded to `http_serve`. All user text/attributes HTML-escaped. Errors: `fail(..., "gui")` -> `E_GUI`; bad app -> `E_GUI`. Client-side local state: `data-gui-key` inputs/selects/textareas/radios plus JS `guiSnap`/`guiRestore` preserve focus, selection, values, checked state and scroll positions across `/event` innerHTML replacement (`local` snapshot posted with each event; `window.guiState` exposes last snapshot). Native windowing: `gui_native_run(app, opts)` returns the final app and dispatches clicks to layout hit regions; `opts.backend` = `"win32"` (user32/gdi32), `"cocoa"` (Objective-C runtime FFI: NSApplication/NSWindow/NSView + objc_msgSend/class_addMethod, macOS only), `"wayland"` (libwayland-client + xdg-shell protocol v1 + wl_shm software XRGB8888 framebuffer: wl_compositor/wl_shm/xdg_wm_base/xdg_surface/xdg_toplevel/wl_seat/wl_pointer/wl_keyboard), or `"x11"` (libX11); auto-select: Win32 on Windows, Cocoa when libobjc available, Wayland only when `WAYLAND_DISPLAY` is set and `DISPLAY` is unset, X11 otherwise. Wayland backend requires `libwayland-client.so.0`, `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR`; it draws rects/text bars from the same shared layout and opens/closes on Esc/close, clicking buttons/checkboxes/inputs/radios/tabs etc. Cocoa backend has no local macOS runtime validation (requires macOS/CI to validate). Also `gui_accessibility(app)` flat role/name/value/action/checked tree including combobox/textbox(multiline)/radio/tablist/dialog/tooltip. |
| `use "std/image"` | `image_new(w, h, color)`, `image_from_pixels(w, h, pix)`, `image_pixel(im, x, y)`, `image_set_pixel(im, x, y, color)`, `image_fill(im, color)`, `image_crop(im, x, y, w, h)`, `image_flip_h(im)`, `image_flip_v(im)`, `image_rotate90(im)`, `image_resize_nearest(im, nw, nh)`, `image_grayscale(im)`, `image_blend(a, b, alpha)`, `image_diff(a, b)`, `png_encode(im)`, `png_encode_rgb(im)`, `png_encode_gray(im)`, `png_encode_palette(im)`, `png_encode_palette_bits(im, 1|2|4|8)`, `png_encode_rgba16(im)`, `png_decode(bytes)`, `bmp_encode(im)`, `bmp_encode8(im)`, `bmp_encode_rle8(im)`, `bmp_encode_rle4(im)`, `bmp_decode(bytes)`, `ppm_encode(im)`, `ppm_decode(bytes)`, `gif_encode(im)`, `gif_decode(bytes)`, `gif_decode_frames(bytes)`, `webp_decode(bytes)`, `webp_encode(im)`, `jpeg_decode(bytes)`, `jpeg_encode(im)`, `jpeg_encode422(im)`, `jpeg_encode420(im)`, `image_encode(im, "png"\|"bmp"\|"ppm"\|"gif"\|"jpeg")`, `image_decode(bytes)` | Pure AIL 8-bit RGBA image toolkit: image value `{w, h, pix: [r,g,b,a,...]}` (ints 0..255); PNG encoder 8-bit RGBA non-interlaced and decoder for 1/2/4/8/16-bit gray, palette (`PLTE`/`tRNS`), RGB, gray+alpha, RGBA (all 5 row filters incl. Paeth, CRC32 verified, zlib via `zlib_compress_bytes`/`zlib_decompress_bytes`, 16-bit samples downconverted by high byte, Adam7 interlaced passes), BMP decoder 1/4/8/16/24/32-bit BI_RGB (palette from BITMAPINFOHEADER clr_used, 5-5-5 16-bit, top-down/bottom-up) plus RLE8/RLE4 paletted compression (run/absolute/delta/EOL/EOB), BMP encoder 24-bit BI_RGB + `bmp_encode8` 8-bit palette + `bmp_encode_rle8` RLE8 + `bmp_encode_rle4` 4-bit palette, PPM P6 binary; PNG encoder RGBA/RGB/gray + palette 1/2/4/8-bit with PLTE/tRNS + RGBA16; GIF87a/89a LZW decoder (global/local palette, transparency, interlaced frames, animation frames with disposal/delay via `gif_decode_frames` returning `[{image, delay_ms, disposal}]`, transparent background preserves palette RGB at alpha 0) and encoder (exact global palette when ≤256 distinct colors, else 3-3-2 quantized; 9-bit literal LZW with periodic clear codes); JPEG baseline decoder (`jpeg_decode`: SOF0 8-bit 1-component gray or 3-component YCbCr, DQT/DHT/DRI, canonical Huffman + zigzag dequant, 8-bit IDCT, 4:4:4 exact sampling and bilinear chroma upsampling for 4:2:0/4:2:2, restart markers, byte stuffing; progressive/12-bit rejected with E_IMAGE) and encoder (`jpeg_encode`: baseline 4:4:4 SOF0/SOS with standard Annex-K DC/AC Huffman tables, DQT quant=1, 8-bit YCbCr conversion, forward 2D DCT, zigzag/run-length coding, byte stuffing/EIO; PIL/libjpeg-readable, near-lossless); auto-detect decode by magic. Errors: `fail(..., "image")` → `E_IMAGE`; bad args `E_ARGS`. WebP: decode lossy+lossless and lossless RGBA encode via system `libwebp` (`libwebp.so.7`/`libwebp.so`/`libwebp.dylib`/`webp.dll`) through AIL FFI; requires libwebp at runtime (clean `E_IMAGE` if missing; FFI sandbox policy applies); no WebP animation API. Limits: PNG encoder is non-interlaced (RGBA/RGB/gray/palette 1/2/4/8 + RGBA16); no JPEG progressive encoding; baseline encoder supports 4:4:4/4:2:2/4:2:0. |
| `use "std/tensor"` | `tensor(shape, data)`, `tensor_var(name, shape, data)`, `tensor_param(name, shape, data)`, `tensor_const(shape, data)`, `tensor_zeros(shape)`, `tensor_ones(shape)`, `tensor_full(shape, value)`, `tensor_arange(n)`, `tensor_rand(shape, seed)`, `tensor_shape(t)`, `tensor_data(t)`, `tensor_size(t)`, `tensor_rank(t)`, `tensor_add(a, b)`, `tensor_sub(a, b)`, `tensor_mul(a, b)`, `tensor_div(a, b)`, `tensor_neg(a)`, `tensor_scale(a, s)`, `tensor_matmul(a, b)`, `tensor_transpose(a)`, `tensor_reshape(a, shape)`, `tensor_relu(a)`, `tensor_sigmoid(a)`, `tensor_tanh(a)`, `tensor_softmax(a)`, `tensor_layernorm(a, eps?)`, `tensor_sum(a)`, `tensor_mean(a)`, `tensor_mse(pred, target)`, `tensor_cross_entropy(logits, labels)`, `tensor_backward(loss)`, `tensor_sgd(params, grads, opts)`, `tensor_adam_init(params)`, `tensor_adam_step(params, grads, state, opts)`, `tensor_opencl_probe()` | Pure AIL CPU tensor graph (`{kind: "leaf"\|"op", shape, data, ...}` flat row-major data): elementwise add/sub/mul/div with last-dim/scalar broadcasting, neg/scale, 2-D matmul/transpose, reshape, relu/sigmoid/tanh, row softmax, layernorm, sum/mean/MSE/softmax-cross-entropy; reverse-mode autograd (`tensor_backward(loss) -> {loss, grads: {leaf_name: {shape, data}}}`) with exact gradient formulas for all ops (verified numerically), optimizers `tensor_sgd` and `tensor_adam_step` (bias-corrected Adam). XOR MLP (2-4-2 tanh + CE) trains to loss < 0.002 and linear regression converges with SGD. `tensor_opencl_probe()` dynamically dlopens libOpenCL (Linux/macOS/Windows names) and calls `clGetPlatformIDs`/`clGetDeviceIDs`, returning `{available, backend: "opencl"\|"cpu", platforms, devices, reason}`; execution is always CPU (no OpenCL kernels), missing library/devices report `available:false` with CPU fallback reason. Errors: `fail(..., "ml")` -> `E_ML` (shape/data/rank/div-zero/label/eps validation). Limits: 2-D matmul, no conv2d/RNN, tree-shaped autograd without shared-subgraph memoization, no GPU kernels. |
| `use "std/autodiff"` | `ad_var(name)`, `ad_const(v)`, `ad_add(a, b)`, `ad_sub(a, b)`, `ad_mul(a, b)`, `ad_div(a, b)`, `ad_neg(a)`, `ad_pow(a, n)`, `ad_sin(a)`, `ad_cos(a)`, `ad_tan(a)`, `ad_exp(a)`, `ad_ln(a)`, `ad_tanh(a)`, `ad_relu(a)`, `ad_sigmoid(a)`, `ad_eval(expr, env)`, `ad_diff(expr, var)`, `ad_grads(expr, vars, env)`, `ad_grad_vector(expr, vars, env)`, `ad_sgd(expr, vars, env, opts)`, `ad_adam(expr, vars, env, opts)` | Pure AIL symbolic expression trees + exact symbolic differentiation (sum/product/quotient/power, sin/cos/tan/exp/ln/tanh/relu/sigmoid rules; relu subgradient op) evaluated at env maps; gradient maps/vectors; SGD with optional momentum (`{lr, steps, momentum}`) and Adam (`{lr, steps, beta1, beta2, eps}`) returning `{params, value, history}`; errors `E_AUTODIFF`. Limits: scalar loss expressions (no tensor/GPU graph). |
| `use "std/dataframe"` | `df_from_rows(columns, rows)`, `df_from_records(records, columns_or_nil)`, `df_to_records(d)`, `df_from_csv(text)`, `df_to_csv(d)`, `df_columns(d)`, `df_len(d)`, `df_rows(d)`, `df_get(d, row, col)`, `df_col(d, col)`, `df_select(d, cols)`, `df_filter(d, row_map => bool)`, `df_map_col(d, col, v => new)`, `df_add_col(d, name, row_map => value)`, `df_drop_col(d, col)`, `df_sort(d, col, "asc"\|"desc")`, `df_head(d, n)`, `df_tail(d, n)`, `df_slice(d, start, count)`, `df_group_agg(d, group_cols, [{col?, op, as?}])`, `df_join(left, right, left_on, right_on, "inner"\|"left")`, `df_describe(d, numeric_cols)`, `df_value_counts(d, col)` | Pure AIL table toolkit: value `{columns: [...], rows: [[...]]}`; records/CSV round-trips, column select/add/drop/map, row filter/sort/head/tail/slice, group-by aggregates (count/sum/mean/min/max/first/last, plus empty-key whole-table aggregates), inner/left join with duplicate right-column `_right` suffix and null padding, numeric describe, value counts, CSV escaping (quotes/commas/newlines via builtin `csv_parse` + local writer). Errors: `fail(..., "dataframe")` → `E_DATAFRAME`. Limits: no window functions/multi-key join/outer join/typed columns. |
| `use "std/audio"` | `wav_decode(bytes)`, `wav_encode(audio, bits)`, `wav_encode16(audio)`, `audio_from_samples(rate, channels, samples)`, `audio_silence(rate, channels, seconds)`, `audio_frames(a)`, `audio_duration(a)`, `audio_channel(a, ch)`, `audio_mix(a, b)`, `audio_gain(a, factor)`, `audio_clamp(a)`, `audio_reverse(a)`, `audio_trim(a, start_s, end_s)`, `audio_concat([a, ...])`, `audio_resample(a, new_rate)`, `audio_rms(a)`, `audio_peak(a)`, `audio_fade(a, in_s, out_s)`, `audio_tone(rate, freq, seconds, amp)`, `flac_decode(bytes)`, `flac_encode(audio)`, `aac_encode(audio, opts)`, `aac_decode(bytes)` | Pure AIL PCM WAV codec + DSP toolkit; audio value `{rate, channels, samples: [float...]}` interleaved normalized [-1,1]; decode PCM 8/16/24/32-bit and IEEE float32 (RIFF chunk scan, pad alignment, unsupported tags `E_AUDIO`), encode PCM 8/16/24/32-bit little-endian RIFF/WAVE; linear resample, mix (zero-pad+clip), gain/clamp/reverse/trim/concat/fade/tone, RMS/peak. FLAC decoder: `fLaC` metadata/STREAMINFO, constant/verbatim/fixed (order 0–4)/LPC subframes, Rice & Rice2 residual partitions (escape/raw), wasted bits, independent/left-side/right-side/mid-side stereo, 8/12/16/20/24-bit samples; returns `{rate, channels, bits_per_sample, samples}`. FLAC encoder writes valid fLaC (STREAMINFO, 16-bit independent channels, 4096-sample blocks, UTF-8 frame numbers, CRC-8 header + CRC-16 footer): per channel chooses fixed predictor order 0–4 + Rice partition 0 with estimated-bit minimization, verbatim fallback; FFmpeg/our decoder-readable. AAC via system `ffmpeg` (runtime-probed; no build-time dependency): `aac_encode(audio, opts)` where `opts` is a map or `nil` (`{bitrate?: 8000..512000 default 128000, mux?: "m4a" default | "adts"}`), returns M4A (ADTS with `mux:"adts"`); `aac_decode(bytes)` decodes M4A/ADTS to `{rate, channels, bits: 16, samples}` normalized to [-1,1] (via ffmpeg 16-bit PCM WAV + internal WAV decoder); temp files are uuid-named in `temp_dir()` and cleaned on success and error; missing ffmpeg or invalid data raises `E_AUDIO` (bad opts `E_AUDIO`). Lossy support: MP3/Opus/Vorbis/AAC; FLAC encoder uses fixed predictors + Rice (no LPC coefficients). Errors: `fail(..., "audio")` → `E_AUDIO`; bad args `E_AUDIO`/`E_ARGS`. |
`mp3_encode(audio)` / `mp3_decode(bytes)` — MP3 via system `libmp3lame` (mono/stereo, adaptive bitrate, LAME gapless tag embedded so `mp3_decode`/decoders trim encoder delay) and `libmpg123` (native S16 output decoded to normalized float samples; returns `E_AUDIO` when libraries missing or data invalid).
`opus_encode(audio)` / `opus_decode(bytes)` — Ogg Opus via system `libopus`: 48 kHz 20 ms frames, pure-AIL Ogg page mux/parse with CRC-32, OpusHead/OpusTags, granule/pre-skip trimming; mono/stereo; returns `E_AUDIO` on missing lib or malformed stream. External ffmpeg/libopus Ogg Opus files decode.
`vorbis_encode(audio)` / `vorbis_decode(bytes)` — Ogg Vorbis via system `libsndfile` virtual I/O callbacks (read/write/seek/tell, C memory state), mono/stereo; returns normalized audio; `E_AUDIO` on missing lib or invalid data.
`aac_encode(audio, opts)` / `aac_decode(bytes)` — AAC via system `ffmpeg` (`m4a` default or `adts`; `aac_decode` returns 16-bit PCM normalized audio). Temp files are cleaned on success and error; missing ffmpeg / invalid stream raises `E_AUDIO`.

| `use "std/video"` | `video_probe(bytes)`, `video_decode(bytes, opts)`, `video_encode(video, opts)`, `video_extract_audio(bytes)` | Video probe/decode/encode/extract via system `ffprobe`/`ffmpeg` (runtime-probed; no build-time dependency): `video_probe` -> `{format, duration_ms, streams: [{index, codec_type, codec, width, height, fps, sample_rate, channels, duration_ms}], width, height, fps, codec}`; `video_decode(bytes, opts)` (`opts` map or `nil`, `{max_frames?: int}`) -> `{width, height, fps, duration_ms, frames: [bytes RGBA, ...]}`; `video_encode({width, height, fps, frames}, opts)` (`opts` map or `nil`, `{codec?: default libx264 with fallback to mpeg4 if unavailable, container?: "mp4"}`) accepts RGBA frames and writes H.264/MP4; `video_extract_audio(bytes)` -> `{rate, channels, bits: 16, samples}` (16-bit PCM normalized). Temp files in `temp_dir()` with uuid names are cleaned on success/error; missing ffprobe/ffmpeg, invalid data, no video/audio stream, bad dimensions/frames/codec -> `E_VIDEO`. |
| `use "std/linalg"` | `zeros(r, c)`, `full(r, c, v)`, `identity(n)`, `diag(v)`, `transpose(a)`, `add(a, b)`, `sub(a, b)`, `scale(a, s)`, `hadamard(a, b)`, `matmul(a, b)`, `matvec(a, v)`, `vecmat(v, a)`, `dot(u, v)`, `outer(u, v)`, `norm(v)`, `distance(u, v)`, `normalize(v)`, `trace(a)`, `det(a)`, `solve(a, b)`, `inverse(a)`, `pow(a, n)` | Pure AIL dense matrix/vector linear algebra: matrices as row lists `[[...], ...]`, vectors as lists; Gaussian elimination with partial pivoting for `solve`/`inverse`, determinant via elimination (floating-point; singular matrix → `E_LINALG`), integer matrix power by squaring with identity result. Dimension errors → `E_LINALG`; bad args `E_ARGS`. |
| `use "std/stats"` | `sum(xs)`, `mean(xs)`, `median(xs)`, `mode(xs)`, `quantile(xs, p)`, `percentile(xs, p)`, `variance(xs, ddof)`, `stddev(xs, ddof)`, `covariance(xs, ys, ddof)`, `correlation(xs, ys)`, `linreg(xs, ys)`, `histogram(xs, bins)`, `zscore(xs)`, `moving_average(xs, window)`, `erf(x)`, `normal_pdf(x, mu, sigma)`, `normal_cdf(z)` | Pure AIL descriptive statistics + distributions: `linreg` returns `{slope, intercept, r2, n}`; `histogram` returns `{edges, counts}`; `erf` uses the Abramowitz-Stegun 7.1.26 approximation (|err| < 1.5e-7), `normal_cdf` built on it; empty/constant-data errors → `E_STATS` (e.g. `mean([])`, `zscore` of constant list). |
| `use "std/ml"` | `sigmoid(x)`, `relu(x)`, `tanh(x)`, `softmax(xs)`, `layer_forward(x, w, b, act)`, `mlp_forward(layers, x)`, `knn(train_x, train_y, query, k)`, `logistic_fit(xs, ys, opts)`, `kmeans(points, k, opts)`, `confusion_matrix(y_true, y_pred, labels)` | Pure AIL deterministic ML toolkit: dense layer `w = [out][in]`, `b = [out]`, activations `"linear"\|"relu"\|"sigmoid"\|"tanh"\|"softmax"`; `knn` majority vote (ties → smallest label); `logistic_fit` full-batch gradient descent `opts {lr?: 0.1, epochs?: 200, l2?: 0.0}` → `{weights, bias, loss, epochs}`; `kmeans` deterministic init: first k points or `opts.init`, `opts.max_iter?: 50` → `{centroids, labels, inertia, iterations}`; `confusion_matrix` → `{labels, matrix, accuracy}`. Dimension/data errors → `E_ML`. |
| `use "std/tcp_server"` | `tcp_serve(port, handler, opts?)` | AIL-written concurrent TCP server framework on `task` + `net_*`: binds `host:port` (`port: 0` -> ephemeral, reported in `port`), accepts connections and runs `handler(conn)` on a task per connection, closing `conn` afterwards; handler errors are caught and counted instead of stopping the server. `opts = {host?: "127.0.0.1", max_connections?: 0 (unlimited), timeout_ms?: 30000 (accept deadline, 0 = none), max_workers?: 16 (when pending reaches this the oldest task is awaited = backpressure; 0 = unlimited)}`. Returns `{host, port, connections, errors, last_error, stopped}` — `stopped: true` after the deadline/max_connections, `stopped: false` with `last_error` + `code` if the accept loop was cancelled/failed; the listener is always closed. |
| `use "std/async"` | `after(ms, fn)`, `timeout(ms, fn)`, `select(channels, timeout_ms)` | AIL-written timer / timeout / channel-select helpers on `task` + `recv(ch, {timeout_ms})` + `sleep_ms`; see Concurrency below. |
| `use "std/json"` | `json_encode(v)`, `json_decode(s)` | AIL-written JSON codec; `json_encode` matches builtin `json(x)`, `json_decode` matches `parse_json(s)` (numbers Int unless fraction/exponent). Bad input: catchable `E_USER` via `fail(..., "json")`. `use "std/json" as j` → `j::json_encode`. |
| `use "std/<unknown>"` | — | `E_IMPORT` (`unknown stdlib module: std/<name>`) |

### Dual-use GUI bridge (`std/gui`)

`gui_manifest(app)` returns `{format: "ail.gui.manifest.v1", name, title, actions: [{name, role, label, payloadSchema}], stateSchema}` inferred from the view tree/state (select/tab enums, slider min/max). `gui_serve(app, opts)` keeps `GET /`, `GET /state`, `POST /event` and adds `GET /manifest` (`protocol: "ail.gui.bridge.v1"` + endpoints/event description) and `GET /state.json` (`{ok, title, state, accessibility}`); `POST /event` errors include `{ok:false,error,code,node,line,data}`. `gui_native_run(app, {bridge_port: N})` (or `bridge: true` / `port`) starts the same HTTP bridge over a shared state cell, so native clicks and AI HTTP calls mutate one state.

Number literals accept exponents (`1.5e3`, `2e-3`) — lexed as `Num`.

## CLI, stdin, logging, debugging

| builtin | behavior |
|---|---|
| `args()` | list of script arguments (`ail run plan.ail -- a b` or AOT binary argv) |
| `cli(spec?)` | parse script args -> `{positional: [...], flags: {...}}`. Without spec: `--key=value` string, `--flag` `true`, `--` ends flags. With `spec = {flags: {name: "bool"\|"string"\|"int"\|"number"}, defaults: {...}}`: supports `--name value`, `--name=value`; booleans use `--name`/`--name=false`; unknown flags are `E_ARGS`. |
| `arg(name, default?)` | simple lookup in flags (accepts `--name` or `name`), else default/`nil` |
| `read_stdin()` | read all of stdin as string |
| `read_line(prompt?)` | print optional prompt, read one line (strips newline); `nil` at EOF |
| `eprint(x)` | print display form to stderr |
| `log(level, msg, fields?)` | write one JSON line to stderr with `ts` (UTC ISO ms), `level`, `msg`, merged `fields` |
| `debug(label, value)` | write `{"debug": label, "value": <json>}` to stderr; returns `value` unchanged |
| `fail(msg [, kind_or_opts [, data]])` | raise a structured error: `kind` is a category string (`io/type/args/db/http/...`) or an explicit custom code starting `E_` (e.g. `"E_VALIDATION"`); `opts = {code?: "E_...", data?: <json>}` defines a user error type + structured payload; optional third arg attaches `data` (must be JSON-serializable). Error maps/JSON carry `{code, msg, node, line, deps, stack, data}`; custom codes are limited to 1..=64 ASCII letters/digits/`_`/`-`, start with `E_` or be uppercase, invalid code/option -> `E_ARGS`. |
| `exit(code)` | exit process with code |

## Files

Existing: `read_file`, `write_file` (returns path, creates parents), `read_json`,
`write_json` (returns path), `file_exists`, `mkdir` (recursive, returns path),
`parent`, `glob`, `cwd`, `env(name, default?)`.

Added: `append_file(path, value)` (returns path), `list_dir(path)` (sorted names),
`remove_file(path)`, `remove_dir_all(path)` (returns path), `rename(old, new)`
(returns new), `copy_file(src, dst)` (returns dst), `copy_tree(src, dst)`
(recursive directory copy, returns dst), `temp_dir()`, `file_size(path)`,
`basename(path)`, `extension(path)` (includes leading dot, or `""`).

Streaming/random-access helpers:
- `file_stat(path) -> {exists, is_file, is_dir, size, mtime_ms, path}` (missing
  path returns `exists: false`, not an error).
- `read_bytes_range(path, offset [, length]) -> bytes` (offset >= 0; length capped 256 MiB; beyond EOF returns empty).
- `write_bytes_at(path, offset, data) -> path` (creates/overwrites range; returns path).
- `read_lines(path) -> list<string>` (splits `\n`, strips `\r`, no trailing empty line).
- `read_stdin_bytes([max]) -> bytes` (optional byte limit; unbounded by default).

Process streaming (`exec_stream`, `sh_stream`):
- `exec_stream(prog, args? , opts?) -> {code, out, err, out_bytes, err_bytes}`
  runs `prog` with piped stdin/stdout/stderr; `sh_stream(script, opts?)` runs via
  `sh -c` (Windows `cmd /C`). opts `{input?: string|bytes, env?: map (nil removes), cwd?: string, on_line?: fn({stream, line})}`.
  stdin is closed after `input`; stdout/stderr are drained concurrently to avoid
  deadlocks; `on_line` is called for each complete line (event `stream` is
  `"stdout"`/`"stderr"`, `line` is lossy text); callback errors fail the call
  after child cleanup. Binary output is in `out_bytes`/`err_bytes`.

## Numbers and math

`abs(x)` preserves Int/Num; `sqrt`, `pow(a, b)`, `log2`, `log10`, `exp`, `sin`,
`cos`, `tan`, `asin`, `acos`, `atan`, `atan2(y, x)`, `hypot(a, b)` return Num;
`floor`/`ceil`/`round(x)` return Int; `round(x, digits)` returns Num (half away
from zero, not banker's rounding); `ln(x)` natural log and `log_base(x, base)`
(plain `log` remains the structured logging builtin); `pi()`, `e()`;
`is_nan(x)`, `is_inf(x)`; `random_float()` uniform in `[0, 1)` from OS entropy.
Domain/range errors return `E_MATH` (e.g. `sqrt(-1)`, `ln(0)`, `asin(2)`).

## Text and regex (pure Rust engine, no external crate)

`re_test(pattern, text) -> bool`, `re_find(pattern, text) -> string|nil`,
`re_match(pattern, text) -> {match, start, end, groups, named}|nil` (byte offsets;
`groups` is capture groups 1..N with `nil` for unmatched; `named` maps named
groups to strings/nil),
`re_find_all(pattern, text) -> list<string>`,
`re_replace(pattern, text, replacement) -> string` (all matches; `$0..$99`,
`${N}`, `${name}`, `$$`), `re_split(pattern, text) -> list<string>`.

Syntax: literals, `.`, character classes `[a-z]`, `[^...]`, `\d \D \w \W \s \S`,
anchors `^ $`, word boundaries `\b \B`, groups `(...)`, non-capturing `(?:...)`,
alternation `|`, quantifiers `* + ? {m} {m,} {m,n}` with lazy `*? +? ??`,
escapes, backreferences `\1`..`\9`, named groups `(?P<name>...)` / `(?<name>...)`,
named backreferences `\k<name>` / `\g<name>`, positive/negative lookahead
`(?=...)` / `(?!...)`, positive/negative lookbehind `(?<=...)` / `(?<!...)`, and
leading `(?i)` case-insensitive flag.
Invalid patterns or runaway backtracking (2M step budget) return `E_REGEX`.
Not supported: Unicode property classes, variable-length lookbehind optimization
(lookbehind tests candidate start positions).

## Dates and times (UTC)

All timestamps are integer milliseconds since Unix epoch (Int).
`now()` is still seconds (Num); `now_ms()` is milliseconds (Int).

- `date_parse(iso) -> ms`: `YYYY-MM-DD`, optional `THH:MM[:SS[.fff]]`, optional
  `Z` or `±HH:MM` / `±HHMM` timezone offset; also parses RFC 2822 dates such as
  `Mon, 15 Jul 2024 12:34:56 +0200` or `15 Jul 2024 12:34:56 GMT`.
- `date_format(ms [, fmt [, tz_or_offset]]) -> string`: default
  `%Y-%m-%dT%H:%M:%S%.3fZ`; supports `%Y %y %C %m %d %e %H %I %M %S %.3f %p
  %a %A %b %B %F %T %R %s %j %u %w %z %:z %n %t %%`.
  `tz_offset_min` shifts local calendar fields and renders `%z`/`%:z` (e.g.
  `-300` -> `-0500`/`-05:00`); `%s` remains true UTC epoch seconds.
- `date_parts(ms [, tz_offset_min]) -> {year, month, day, hour, minute, second, ms,
  weekday, yearday, epoch_ms, tz_offset_min}` (`weekday` 1=Mon..7=Sun; calendar
  fields shifted by the offset, `epoch_ms` unchanged).
- `date_from_parts({year, month, day, hour?, minute?, second?, ms?, tz_offset_min?}) -> ms`
  (map fields are local wall time at `tz_offset_min`).
- `date_add(ms, amount, unit)` / `date_diff(a, b, unit?)`: units `ms s m h d w`;
  `date_diff` returns `(b - a) / unit`.
- **IANA time zones**: `date_format`, `date_parts`, `date_from_parts` (map field
  `tz`) and `tz_offset(tz, ms)` accept an IANA zone name such as
  `"America/New_York"` or `"Europe/London"` in place of an integer offset.
  Zones are parsed from TZif files (`TZDIR`, then `/usr/share/zoneinfo`,
  `/usr/share/lib/zoneinfo`, ...). A compressed tzdata bundle (~499 zones,
  gzip+base64) is embedded as a fallback, so IANA zones work on Windows and on
  hosts without system tzdata; `AIL_TZ_BUILTIN=1` forces the embedded copy.
  DST transitions are honored. Fixed-offset strings (`"Z"`, `"UTC"`, `"UTC+8"`,
  `"+08:00"`) are also accepted. `date_parts` reports the active
  `tz_offset_min`. An unknown zone is `E_DATE`. `date_parse` understands ISO
  offsets; the default timezone for formatting without an argument remains UTC.

## CSV, TOML, YAML

- `csv_parse(text, opts?) -> {headers: [...], rows: [[...]]}`; opts:
  `{header: true|false, delimiter: ",", types: false, trim: false}`. Handles
  quoted fields, doubled quotes, embedded delimiters/newlines, CRLF, UTF-8 BOM;
  blank lines skipped; unclosed quotes / bad quoting are `E_CSV`. With
  `types: true`, empty -> `nil`, integer/float/bool parsed, else string.
- `csv_records(text, opts?) -> list<map>` (requires header; missing trailing
  fields become `nil`, extra fields are `E_CSV`).
- `csv_write(rows, opts?) -> string`: rows list of maps (keys form header,
  sorted; `header: false` omits it) or list of lists (`header: [...]` adds a
  header row); opts delimiter; quotes fields containing delimiter/quote/newline.
  Non-string cells: `nil` -> empty, bool/int/num display, maps/lists JSON.

## TOML, YAML, INI

- `toml_parse(text) -> value`, `toml_write(value) -> string` (`E_TOML`):
  tables `[a.b]`, arrays of tables `[[items]]`, dotted and quoted keys, arrays
  (multiline/trailing commas), inline tables, basic/literal/multiline strings,
  decimal/hex/octal/binary integers, floats (`inf`/`nan`), booleans. Date/time
  literals are returned as their raw ISO string (pass to `date_parse` when
  needed). `toml_write` accepts maps/lists/scalars (nil and bytes are not
  representable and raise `E_TOML`); duplicate keys, duplicate table headers and
  malformed syntax raise `E_TOML` with line/column.
- `yaml_parse(text) -> value`, `yaml_write(value) -> string` (`E_YAML`):
  common configuration subset — block mappings and sequences by indentation,
  compact `- key: value` entries, flow `[...]`/`{...}`, quoted/plain scalars,
  null/`~`, booleans (true/false/yes/no/on/off), decimal/hex/octal/binary ints
  and floats (`.inf`/`.nan`), block scalars `|`/`>` with `-`/`+` chomping,
  comments, document markers. Anchors and aliases (`&name` / `*name`, including
  in flow collections), merge keys (`<<: *anchor` or a list of mappings; explicit
  keys win), and standard tags (`!!str`, `!!int`, `!!float`, `!!bool`,
  `!!null`, `!!binary` base64 -> bytes; unknown tags are ignored) are supported.
  Duplicate keys and tab indentation are `E_YAML`. Complex keys (`?`) and
  custom tag semantics are not supported. `yaml_write` emits deterministic block
  YAML (anchors are resolved, not emitted); `bytes` values are written as base64
  strings.
- `yaml_parse_all(text) -> list<value>`, `yaml_write_all(list) -> string`:
  multi-document YAML streams separated by `---` / terminated by `...`
  (anchors reset per document). `yaml_parse` returns the first document (or nil
  for an empty stream); `yaml_write_all` emits `---` separators and round-trips
  through `yaml_parse_all`.
- `ini_parse(text) -> map`, `ini_write(map) -> string` (`E_INI`): sections
  `[name]` become nested maps; keys before any section are top-level; `key =
  value` / `key: value`, `;`/`#` comment lines, indented continuation lines;
  values are strings. Duplicate sections/keys are `E_INI`; `ini_write` emits
  top-level keys then sections (sorted) and round-trips through `ini_parse`.

## SQLite

SQLite support is a **built-in pure-Rust engine** (no C compiler, no `build.rs`,
no vendored C amalgamation, no `libsqlite3`/`sqlite3.dll` at runtime, no Cargo
dependencies). It reads and writes the real SQLite 3 file format for ordinary
rowid tables: page 1 `sqlite_master`, multi-page table B-trees with interior
pages and splits, overflow-page record chains, `INTEGER PRIMARY KEY` rowid
aliasing, autoindex B-trees for single/composite `PRIMARY KEY` and `UNIQUE`
constraints, and `AUTOINCREMENT` via `sqlite_sequence`. Files produced by
`ail` pass `PRAGMA integrity_check` and are readable/writable by standard
`sqlite3` tools (and vice versa); complex SQL is executed in Rust, file
compatibility is the subset described below. All errors are `E_DB`.

- `sqlite_query(path, sql, params?) -> list<map>` (must return columns).
  Column types: INTEGER->Int, FLOAT->Num, TEXT->string, BLOB->bytes, NULL->nil.
  Duplicate column names keep the last. Empty result -> `[]`.
- `sqlite_exec(path, sql, params?) -> {changes, last_id}` for DDL/DML; errors
  if the statement returns columns.
- `sqlite_batch(path, ops, opts?) -> [results...]`: one connection for all ops.
  Each op is a SQL string or `{sql, params?}`. Query ops return `{rows: [...]}`;
  other ops return `{changes, last_id}`. Default `transaction: true` wraps in
  BEGIN/COMMIT and rolls back on any error (errors include the op index);
  `{transaction: false}` disables it. `:memory:` works inside a batch.
- `params`: list binds `?`/`?N` positionally; map binds `:name`/`@name`/`$name`;
  values: Int, Num, Bool (0/1), string -> TEXT, nil -> NULL, bytes -> BLOB
  (`{blob_base64: "..."}` is also accepted), maps/lists -> JSON TEXT.
- Use `seq([fn() => sqlite_exec(...), fn() => sqlite_query(...)])` or a data
  dependency when operations across nodes touch the same DB path.

Supported SQL: `CREATE [TEMP] TABLE [IF NOT EXISTS]` (column types/affinities,
`PRIMARY KEY`, `INTEGER PRIMARY KEY [AUTOINCREMENT]`, `NOT NULL`, `UNIQUE`,
`DEFAULT`, `CHECK`/`REFERENCES` accepted but not enforced, table-level
`PRIMARY KEY (...)`/`UNIQUE (...)`), `DROP TABLE [IF EXISTS]`, `INSERT [OR ...]
INTO ... VALUES (...), (...)` / `DEFAULT VALUES`, `SELECT [DISTINCT]` with
`FROM`, `INNER`/`LEFT`/`CROSS`/comma joins and `ON`, `WHERE`, `GROUP BY`,
`HAVING`, `ORDER BY` (ASC/DESC, aliases, ordinal positions), `LIMIT`/`OFFSET`,
`UPDATE ... SET ... WHERE`, `DELETE ... WHERE`, `BEGIN`/`COMMIT`/`ROLLBACK`.
Expressions: arithmetic, `||`, comparisons, `AND`/`OR`/`NOT`/`IS [NOT] NULL`/
`IS`, `IN`, `LIKE`, `BETWEEN`, string/number/hex literals, parameters, `*`,
`table.*`; aggregates `COUNT` (incl. `COUNT(*)`), `SUM`, `AVG`, `MIN`, `MAX`,
`TOTAL`, `GROUP_CONCAT`; scalar functions `LOWER`, `UPPER`, `LENGTH`, `ABS`,
`ROUND`, `COALESCE`, `IFNULL`, `NULLIF`, `SUBSTR`, `TRIM`/`LTRIM`/`RTRIM`,
`TYPEOF`, `HEX`, `INSTR`, `REPLACE`, `LIKE`, `UNICODE`, `CHAR`, `RANDOM`,
`MIN`/`MAX` (multi-arg). `sqlite_master`/`sqlite_schema` and
`sqlite_sequence` are queryable. SQLite type affinity is applied on writes;
`INTEGER PRIMARY KEY` columns are stored as NULL in records and reconstructed
from the rowid (matching SQLite's file format).

Deliberately not implemented (the engine is self-contained, not a port of
SQLite): subqueries, `UNION`/`INTERSECT`/`EXCEPT`, `CASE`, `CAST`, window
functions, `GLOB`, `COLLATE`/custom collations, triggers/views, `ALTER TABLE`,
foreign-key/CHECK enforcement, `WITHOUT ROWID` tables, `CREATE INDEX` (explicit
indexes are not persisted/used; autoindexes for PK/UNIQUE are), `PRAGMA`
statements, and multiple statements in one string (the first statement is
executed, matching `sqlite_prepare`). Explicit indexes from externally-created
files are ignored (table scans still work); rewriting such a file preserves
tables/autoindexes/`sqlite_sequence`, not other index metadata.

## systemd units (`systemd_unit`, `ail service`)

- `systemd_unit(opts) -> string` builds a systemd `.service` unit (pure string generation, works in
  interpreter and AOT). `opts`:
  - exactly one of `plan` (path to a `.ail` plan -> `ExecStart="<current ail binary>" run "<plan>"`),
    `binary` (executable path), or `command` (raw ExecStart command line, used verbatim);
  - `args` (list of strings, quoted/escaped for `plan`/`binary`; paths/args with spaces are
    double-quoted, `%` -> `%%`, `$` -> `$$`);
  - `name` (unit base name, default `ail-app`; letters/digits/`-_.` only, `.service` stripped),
    `description` (default `AIL service <name>`), `after` (string or list, default
    `network.target`), `wanted_by` (string or list, default `default.target`),
    `workdir` -> `WorkingDirectory=`, `user`/`group`, `env` (map -> sorted
    `Environment="K=V"` lines with values escaped), `env_file` (string/list),
    `type` (default `simple`), `restart` (default `on-failure`), `restart_sec` (default `5`).
  Errors: `E_TYPE` for missing exec source / bad name / wrong option types.
- CLI `ail service <plan.ail|binary> [--name N] [--user|--system] [--dir DIR] [--workdir DIR]
  [--env K=V]... [--restart MODE] [--print] [--reload] [--now]`:
  resolves the target to an absolute path, generates the unit with `systemd_unit`, and writes
  `<dir>/<name>.service` (default dir: `$XDG_CONFIG_HOME/systemd/user` or `~/.config/systemd/user`
  for `--user`, `/etc/systemd/system` for `--system`). Plans get `WorkingDirectory=` = plan parent
  by default. `--print` writes the unit to stdout without touching disk. `--reload` runs
  `systemctl [--user] daemon-reload` and `--now` also `enable --now <name>.service`; failures are
  reported as `reloaded: false` + `reload_error` (and `started`/`start_error`) in the JSON output
  rather than aborting after the file was written. Output: `{"path","name","service","bytes",
  "reloaded",...}`. Missing target -> `E_IO`, bad flags -> `E_ARGS`, invalid unit name -> `E_TYPE`.

## Cross-process shared state (`shared_state_*`)

Safe shared key/value state for cooperating processes (or tasks), stored in a
SQLite database file and serialized with an OS file lock (`<path>.lock`,
blocking `flock`/`File::lock`). Every mutation loads the SQLite state, applies
the change and commits by writing `<path>.tmp.<pid>.<seq>` + atomic rename, so
readers never see a torn file and concurrent processes never lose updates.
Values are arbitrary JSON-able AIL values (numbers, strings, bools, nil, lists,
maps).

- `shared_state_get(path, key)` -> value or `nil` when missing.
- `shared_state_set(path, key, value)` -> `{key, prev, created}` (`created` true when the key was absent).
- `shared_state_delete(path, key)` -> bool (whether the key existed; no write when absent).
- `shared_state_update(path, key, default, fn(old) => new)` -> `{key, prev, value}` —
  atomic read-modify-write; the callback receives `old` (or `default` when absent).
- `shared_state_incr(path, key, delta?)` -> new number (default `delta` = 1; missing/nil = 0;
  non-numeric existing value is `E_TYPE`; integer results come back as Int).
- `shared_state_list(path, prefix?)` -> map of key -> value (optional key prefix filter).
- `shared_state_tx(path, fn(state) => ?)` -> `{result, written, keys}` — runs `fn` under the
  exclusive lock with the whole state map. If the callback returns a map with `"state"`
  (a map), that map replaces the stored state (written only if changed); `"result"` is
  returned in `result`. Returning anything else leaves state untouched and returns it as
  `result`. Callback errors abort without writing. **Do not call `shared_state_*` on the
  same path inside the callback** — same-thread reentrancy is detected and returns `E_DB`
  (`reentrant call ...`), cross-path lock order is up to you.
- `shared_state_wait(path, key, fn(value) => bool, timeout_ms)` -> `{ok, value, waited_ms}` —
  polls (10 ms) the key until the predicate is truthy (`ok: true`) or the timeout elapses
  (`ok: false`, last value returned; not an error). Predicate runs unlocked.

Note: nodes are parallel by default; chain operations on the same state file that must
be ordered via `seq([fn() => ..., fn() => ...])` or data dependencies. Example:

```
p = "/var/lib/app/state.db"
n = fold(range(0, 100), 0, fn(acc, i) => shared_state_incr(p, "jobs", 1))
```
Errors use `E_DB`/`E_TYPE`; all operations work in the interpreter and AOT binaries.

## Packet crafting/parsing and raw sockets (`*_packet_*`, `raw_*`)

Pure-Rust codecs (work everywhere) plus Linux raw sockets for L2/L3 experiments:

- `checksum16(bytes|string)` -> int: RFC 1071 one's-complement checksum (odd length padded).
- `ipv4_packet_build({dst, src?, protocol?|"icmp"|"tcp"|"udp"|..., ttl?: 64, id?: 0, tos?: 0, flags?: 0, frag?: 0, payload?: bytes|string})`
  -> bytes (20-byte IPv4 header + payload, header checksum filled in; total_len <= 65535).
- `ipv4_packet_parse(bytes) -> {version, ihl, header_len, tos, total_len, id, flags, frag, ttl, protocol, checksum, checksum_ok, src, dst, payload}`
  (validates version 4/IHL/truncation, checksum_ok recomputes the header checksum).
- `udp_packet_build({dst_port, src_port?, payload?, src?, dst?}) -> bytes` — when both `src` and `dst`
  IPv4 strings are given the UDP checksum includes the pseudo-header (0 maps to 0xffff); without
  them the checksum is 0 (valid "no checksum" for IPv4).
- `udp_packet_parse(bytes) -> {src_port, dst_port, length, checksum, payload}`.
- `icmp_echo_build({id?: 1, seq?: 1, payload?, type?: "echo_request"|"echo_reply"|0|8}) -> bytes`
  (checksum computed).
- `icmp_packet_parse(bytes) -> {type, type_name, code, checksum, checksum_ok, id, seq, payload}`
  (`id`/`seq` for echo request/reply, else `nil`).
- Raw sockets (Linux and macOS, need root or `CAP_NET_RAW`; Windows/other platforms return `E_NOTIMPL`;
  macOS uses the BSD `sockaddr_in` layout with `sin_len`, Linux the 16-byte family/port/addr layout):
  - `raw_socket_open(opts?|protocol)` -> handle int. `opts = {protocol?: "icmp"|"tcp"|"udp"|"raw"|<0..255>, family?: "ipv4"}`.
    Without privileges returns `E_NET` with `permission denied (raw sockets need root or CAP_NET_RAW)`.
  - `raw_send_to(h, data, ip, port?) -> bytes sent` (sockaddr_in with `port` default 0).
  - `raw_recv_from(h, max_bytes?: 65535, {timeout_ms?: 30000}) -> {data: bytes, len, ip, port} | nil`
    (poll slices check cancellation; `timeout_ms: 0` does a single non-blocking check).
  - `raw_close(h) -> bool`.
- Bad/truncated packets raise `E_NET`; wrong option types raise `E_TYPE`.

## HTML / XML DOM (`html_parse`, `xml_parse`, `html_select`, `xml_find`, `node_text`, `node_attr`)

Structured tree values instead of regex scraping. `html_parse(text)` (lenient:
void tags, auto-closed tags, comments/doctype, raw `<script>`/`<style>`, entity
decoding, lowercased tags/attrs) and `xml_parse(text)` (strict: mismatched,
unclosed, duplicate attributes and bad markup raise `E_XML`; CDATA preserved;
entities decoded) both return a document node:

```
{tag: "#document" | "div" | ..., attrs: {name: value, ...}, children: [node | "text", ...]}
```

- `html_select(root, selector)` / `xml_find(root, selector)`: selector list
  separated by commas; compound selectors `tag`, `*`, `#id`, `.class`, attribute
  tests `[attr]`, `[attr=value]`, `[attr!=value]`, `[attr~=word]`,
  `[attr^=prefix]`, `[attr$=suffix]`, `[attr*=substr]` (quoted values allowed);
  whitespace means descendant (`ul li`, `li.active a`) and `>` means direct
  child (`div > p`, `table > tbody > tr`). Results are a list in document order
  (de-duplicated across comma alternatives).
- `node_text(node)` recursively collects text with normalized whitespace.
- `node_attr(node, name)` returns the attribute string or `nil`.
- `html_text(html)` remains the quick strip-tags helper when a DOM is not needed.

## HTTP client and server

- `http_get(url, opts?)` / `http_post(url, body [, opts?])` -> response map
  (same shape as `http_request`, follows redirects, 30s timeout). Both `http://`
  and `https://` use the native client.
- **HTTP proxy** (`http_request`/`http_get`/`http_post`/`http_download`): `proxy: "http://[user:pass@]host:port"`
  routes through an HTTP proxy — plain `http://` targets use absolute-form request lines
  (`GET http://host/path HTTP/1.1`), `https://` targets use `CONNECT host:port` + TLS inside the
  tunnel; `user:pass` becomes `Proxy-Authorization: Basic ...`. `proxy: false` (or `nil`/`""`)
  disables proxying. Without the option the client honors `HTTP_PROXY`/`http_proxy` (http),
  `HTTPS_PROXY`/`https_proxy` (https), `ALL_PROXY`/`all_proxy` (fallback) and
  `NO_PROXY`/`no_proxy` (comma-separated hosts/domains/optional `:port`, `*` = all). Proxy errors
  are `E_HTTP`; SOCKS and `https://` proxies are rejected with a clear message.
- **Built-in TLS 1.3 (pure Rust)**: `https://`, `wss://` and TLS servers use our own TLS 1.3
  implementation — no OpenSSL, no `dlopen`, no C library, no external crate, no curl. Suites
  `TLS_AES_128_GCM_SHA256`, `TLS_AES_256_GCM_SHA384` and `TLS_CHACHA20_POLY1305_SHA256`
  (ChaCha preferred when the CPU lacks AES-NI), X25519 key exchange, RSA (PKCS#1 v1.5 /
  PSS), ECDSA P-256/P-384/P-521 and Ed25519 certificates, SHA-256/SHA-384/SHA-512/HMAC/HKDF, AES-GCM.
  Client-side verification
  checks the certificate chain against `ca_file` / `ca_path` or the system bundle
  (`/etc/ssl/certs/ca-certificates.crt`, `/etc/pki/tls/certs/ca-certificates.crt`,
  `/etc/ssl/cert.pem`), validity dates, hostname/IP SAN (wildcard `*.example.com` matches one
  label) and the server `CertificateVerify` signature; `verify_tls: false` disables all three.
  `cert_file` + `key_file` present a client certificate (mTLS; PKCS#8, PKCS#1 RSA, SEC1 EC keys).
  ALPN (`h2` / `http/1.1`) negotiates HTTP/2 automatically. Failures return `E_TLS`.
  **TLS 1.2 client fallback**: the client offers TLS 1.3 (preferred) and TLS 1.2; when a legacy server
  selects TLS 1.2 it negotiates ECDHE_RSA / ECDHE_ECDSA with `AES_128_GCM_SHA256` / `AES_256_GCM_SHA384`
  or `CHACHA20_POLY1305_SHA256` (RFC 7905: 12-byte fixed IV, no explicit nonce on the wire),
  ECDHE on x25519 or secp256r1, TLS 1.2 PRF (SHA-256 / SHA-384) and the RFC 5288 AES-GCM record format
  (4-byte salt + 8-byte explicit nonce), with the same certificate-chain / hostname verification,
  ServerKeyExchange signature check, server Finished verification and mTLS (`cert_file`/`key_file`).
  Offered signature schemes: ECDSA P-256/SHA-256, ECDSA P-384/SHA-384, ECDSA P-521/SHA-512, Ed25519,
  RSA-PSS and RSA-PKCS#1 (SHA-256/SHA-384/512); offered groups x25519, secp256r1, secp384r1,
  secp521r1. Certificate verification supports RSA, ECDSA P-256/P-384/P-521 and Ed25519 keys in the
  leaf and any chain certificate (certificate signatures themselves may be Ed25519, ECDSA
  P-256/P-384/P-521 or RSA). Client TLS 1.3 P-521 key exchange requires opts `curve: "p521"`
  (also accepts keys `group`/`groups`; default sends x25519 only); TLS 1.2 ECDHE P-521 is automatic
  when the server selects group 0x0019.
  **TLS 1.2 server side**: a TLS 1.3-capable client negotiates TLS 1.3; clients that only offer
  TLS 1.2 (legacy curl/OpenSSL/Python) are served over TLS 1.2 ECDHE (x25519) with
  `ECDHE_RSA_AES_128/256_GCM` / `ECDHE_ECDSA_AES_128/256_GCM` (plus `ECDHE_*_CHACHA20_POLY1305_SHA256`),
  ServerHello with ALPN and
  extended_master_secret (when offered), TLS 1.2 Certificate + ServerKeyExchange (RSA-PSS,
  ECDSA P-256/P-384/P-521 or Ed25519 signature chosen from the client's signature_algorithms),
  optional `CertificateRequest` / client-certificate chain + CertificateVerify verification
  (`client_ca`), RFC 5288 AES-GCM records and both Finished checks. Applies to `net_tls_accept`,
  HTTPS/WSS servers and every other TLS server builtin.
  **TLS 1.0 / 1.1 legacy compatibility (client + server)**: when the peer only offers TLS 1.0/1.1,
  both sides negotiate `ECDHE_RSA`/`ECDHE_ECDSA` with `AES_128_CBC_SHA` / `AES_256_CBC_SHA`
  (ECDHE x25519 or secp256r1), the RFC 2246/4346 PRF (MD5/SHA-1 with secret splitting),
  MAC-then-encrypt CBC records (implicit chained IV on TLS 1.0, random explicit IV on TLS 1.1),
  legacy ServerKeyExchange / CertificateVerify signatures (RSA PKCS#1 v1.5 MD5+SHA1 or ECDSA
  SHA-1, DER), secure-renegotiation extension on the server, and optional mTLS
  (`client_ca` + `cert_file`/`key_file`). Legacy versions are chosen only when TLS 1.3/1.2 are
  not offered; AEAD suites stay preferred. RC4/3DES/RSA-key-exchange legacy suites are rejected
  with `E_TLS`.
  **Private keys** (server certificates and mTLS client certificates, TLS 1.2 + 1.3): RSA
  (PKCS#8/PKCS#1), ECDSA P-256/P-384/P-521 and Ed25519 (PKCS#8) keys can sign — PKCS#8, SEC1 and
  PKCS#1 PEM blocks are parsed, the key's public half is derived and checked against the
  certificate. TLS 1.0/1.1 are compatibility-only (deprecated CBC/SHA-1); other EC curves and
  legacy non-ECDHE/RC4/3DES suites stay unsupported and are rejected with a clear `E_TLS`.
  A clean TCP close at a record boundary (servers that skip `close_notify`) is treated as end-of-stream;
  a timeout returns the usual `E_NET` timeout error.
  Options: `verify_tls: false` disables verification (explicit opt-in for
  self-signed/local endpoints); `ca_file: path`, `ca_path: dir` select custom CA
  trust locations (e.g. test certs or internal CAs); `cert_file` + `key_file`
  present a client certificate for mutual TLS. `http_download` supports the
  same TLS options and native HTTPS streaming/redirects.
- `http_request(url, opts?) -> {status, body, body_bytes, headers, url}`; opts
  `{method: "GET", headers: {...}, body: ..., timeout_s: 30,
  follow_redirects: true, max_redirects: 5, verify_tls: true, ca_file?, ca_path?,
  cert_file?, key_file?, decompress: false, http2?}`
  (`body` string/bytes is sent raw, map/list/number/bool is JSON-serialized;
  header CR/LF rejected). With `decompress: true` the request advertises
  `Accept-Encoding: gzip` (unless set explicitly) and decodes `gzip`/`deflate`
  response bodies for `body`/`body_bytes` (on decode, `content-encoding` is
  removed and `content-length` updated to the decoded size); `http_get`/`http_post`
  pass the option through. Both `http://` and `https://` are native std clients
  (no curl, no external process): Content-Length/chunked
  responses, binary bodies, case-normalized `headers`, redirect resolution
  including relative/dot-segment URLs. **HTTP/2**: for `https://` the native
  client offers ALPN `h2, http/1.1` by default and uses HTTP/2 when the server
  selects `h2` (full HPACK decoding incl. Huffman + dynamic table, flow control,
  CONTINUATION, PING/SETTINGS/WINDOW_UPDATE/GOAWAY). `http2: false` forces
  HTTP/1.1; `http2: true` requires `h2` over TLS or uses cleartext prior
  knowledge (`h2c`) for `http://`. Response `url` is the
  final URL after redirects; `body` is lossy UTF-8 and `body_bytes` is raw.
- `http_download(url, path, opts?) -> {status, path, bytes, headers, url}` streams
  a response body directly to a file (no full-body buffering; cap 4 GiB;
  native `http://` and `https://` via the built-in pure-Rust TLS 1.3 client); opts are the same as `http_request` (`method`, `headers`, `body`,
  `timeout_s`, `follow_redirects`, `max_redirects`, `verify_tls`, `ca_file`,
  `ca_path`, `cert_file`, `key_file`). Creates parent directories. Redirects
  keep the final URL.
- `multipart_encode(parts, opts?) -> {body: bytes, content_type, boundary}`:
  builds a `multipart/form-data` body from a list of maps `{name, value}` (plain
  field) or `{name, filename, data, content_type?}` (file part; data string or
  bytes). `opts.boundary` overrides the random boundary; CR/LF/quote injection in
  names/filenames/content types is `E_ARGS`.
- `multipart_parse(content_type, body) -> list<{name, filename, content_type, data}>`:
  parses a multipart body (`body` bytes or string) into parts; `filename` and
  `content_type` are `nil` when absent, `data` is bytes. Useful in `http_serve`
  handlers with `req["headers"]["content-type"]` and `req["body_bytes"]`.
  For `application/x-www-form-urlencoded` use `parse_query(bytes_to_text(body))`.
- `http_serve(port, handler, opts?)` blocks accepting connections:
  opts `{host: "127.0.0.1", max_requests: 0 (unlimited), timeout_ms: 15000,
  tls_cert?: path, tls_key?: path, tls_client_ca?: path,
  rate_limit?: number | {rate: req_per_sec, burst?: N}, bearer_token?: string,
  auth?: fn(req) => bool | {allow, status?, body?, headers?}}`.
  Handler responses may include `trailers: {...}` (HTTP/2 only): sent as a trailing HEADERS frame
  with END_STREAM after the body (used by `std/grpc`); the HTTP/2 client merges response trailers
  into `headers` (e.g. `grpc-status`, `grpc-message`).
  Thread-per-connection HTTP/1.1 + HTTP/2 server. HTTP/2 is negotiated via TLS
  ALPN (`h2`) or detected as cleartext prior knowledge (`h2c`, connection
  preface); it supports HPACK decoding (static/dynamic tables + Huffman),
  request/response header and DATA frames, CONTINUATION, flow control
  (WINDOW_UPDATE), PING/SETTINGS/GOAWAY/RST_STREAM; server push and priority
  are ignored. HTTP/1.1 mode has keep-alive (honors `Connection: close`,
  HTTP/1.0 defaults), pipelined request buffering, chunked request bodies
  (extensions + trailers), concurrent connections, idle timeout `timeout_ms`,
  body cap 16 MB. If `tls_cert` + `tls_key` (PEM) are
  given the listener speaks HTTPS via the built-in pure-Rust TLS 1.3 server
  (RSA, ECDSA P-256/P-384/P-521 or Ed25519 private keys in PKCS#8/PKCS#1/SEC1); adding
  `tls_client_ca` (PEM CA) enables mutual TLS requiring a client certificate
  (`E_TLS` on TLS setup failure, fatal `certificate_required` alert sent). Handler receives `req = {method, path, query, raw_path, version,
  tls, headers: {...lowercase}, body, body_bytes, remote, client_ip}` (`tls` is a bool;
  `remote` is `ip:port`, `client_ip` the peer address) and
  returns:
  - map `{status?: 200, headers?: {...}, body?: ..., body_file?: path}` — if
    `body_file` is a string path, the response streams that file (chunked copy,
    `Content-Length` from metadata, default `application/octet-stream`; read
    errors become 500 JSON); otherwise:
    string body is sent raw
    (default `text/plain`), `bytes` body is raw `application/octet-stream`,
    map/list/number/bool body is JSON-encoded (default `application/json`),
    `nil` body empty;
  - string -> 200 `text/plain`; `nil` -> 404 `not found`.
  Handler errors are caught and sent as HTTP 500 JSON error; malformed request
  -> 400. Returns `{port, served, host, tls}` when `max_requests` is reached.
  Server responses always use `Content-Length` (keep-alive friendly).
  `timeout_ms` is the per-connection idle timeout; with `max_requests > 0` the
  call returns once that many requests have been handled. Returns
  `{port, served, host, tls, http2: true}`.
  Policy options (checked before the handler, in this order; apply to HTTP/1.1 and HTTP/2):
  - `rate_limit`: token bucket per client IP. A plain number means that many requests/second
    with `burst = max(rate, 1)`; the map form `{rate, burst}` sets tokens/sec and bucket capacity
    (`burst >= 1`, default `max(rate, 1)`). Over-limit requests get `429` with `Retry-After:
    <seconds>` and JSON `{"error":"rate limit exceeded"}`; buckets refill continuously and stale
    entries are pruned past 100k keys. Rejected requests still count toward `max_requests`.
  - `bearer_token`: requires `Authorization: Bearer <token>` (scheme compared case-insensitively,
    token compared in constant time via `ct_equal`); otherwise `401` JSON `{"error":"unauthorized"}`
    with `WWW-Authenticate: Bearer realm="ail"`.
  - `auth: fn(req) => ...`: return `true` to allow, `false`/`nil` → `401` JSON; return
    `{allow: false, status?, body?, headers?}` for a custom denial (default status 401, JSON body);
    an error raised inside the callback becomes `500` with its error JSON. Return `{allow: true}`
    allows the request. Lambdas may be node lambdas, inline lambdas or native AOT functions.
  Layering note: a node barrier finishes only when every node in its layer has finished, so the
  client nodes must run in the SAME layer as `http_serve` (they depend only on the same inputs, e.g.
  `cert`), not on an intermediate node — otherwise the client layer waits for the server and the
  server waits for the client. Inline retries in the client's `seq([...])` instead of separate
  retry-helper nodes. Failed TLS handshakes do not count toward `max_requests`; redirects followed by
  `http_request` do count (one request per hop).


## WebSocket (`ws_exchange`, `ws_serve`)

- `ws_exchange(url, messages, opts?) -> {messages, closed, close_code, close_reason, protocol, permessage_deflate, url}`
  connects to `ws://` or `wss://` (TLS via the built-in pure-Rust TLS 1.3
  client, same `verify_tls`/`ca_file`/`ca_path`/`cert_file`/`key_file` options
  as `http_request`), performs the HTTP/1.1 upgrade, sends `messages`, then
  reads responses. Each input message is a string (text frame), `bytes`
  (binary frame), or map `{type: "text"|"binary"|"ping"|"close", data?, code?,
  reason?}`. opts: `{expect: N, timeout_s: 30, headers: {...}, verify_tls,
  ca_file, ca_path, cert_file, key_file, subprotocols?: [string],
  subprotocol?: string, permessage_deflate?: bool}`. `subprotocols` requests
  `Sec-WebSocket-Protocol`; the selected protocol is returned in `protocol`
  (nil if none) and a server selecting an unrequested protocol is `E_WS`.
  `permessage_deflate: true` offers RFC 7692 `permessage-deflate` with
  `client_no_context_takeover`/`server_no_context_takeover`; `permessage_deflate`
  in the result is true when negotiated. Server responses selecting unsupported
  extensions or context takeover are `E_WS`. `expect` defaults to the number of
  text/binary messages sent; `expect: 0` reads until the peer closes. Returned
  messages are `{type: "text"|"binary", data: string|bytes}`. Incoming pings are
  answered with pongs automatically (ping/pong frames are not included in
  messages); a peer close frame sets `closed: true`, `close_code` and
  `close_reason`, and is echoed. After reaching `expect`, the client sends a
  close frame (1000).
- `ws_serve(port, handler, opts?) -> {port, connections, messages, host, tls}`
  accepts WebSocket connections (thread per connection, blocks until
  `max_connections` is reached when set). opts: `{host: "127.0.0.1",
  max_connections: 0, max_messages: 0, timeout_ms: 30000, tls_cert?, tls_key?,
  tls_client_ca?, subprotocols?: [string], subprotocol?: string,
  permessage_deflate?: bool, rate_limit?, bearer_token?, auth?}` (TLS/mTLS uses the same dynamic OpenSSL server
  backend as `http_serve`). Security policy is the same as `http_serve`: `rate_limit` (requests/sec number or
  `{rate, burst}`) is a per-client-IP token bucket (429 + `Retry-After`), `bearer_token` checks
  `Authorization: Bearer <token>` in constant time (401 + `WWW-Authenticate`), and
  `auth: fn(req) => bool | {allow, status?, body?, headers?}` may deny the request (the request map has
  `method`, `path`, `query`, `headers` (lowercase names), `remote` and `client_ip`). Rejections are written as
  HTTP JSON error responses before the 101 upgrade (the client sees `E_WS`). With `subprotocols`, the first client-requested
  protocol also allowed by the list is echoed; no acceptable match returns 400.
  With `permessage_deflate: true`, a client offering `permessage-deflate` is
  accepted with `server_no_context_takeover; client_no_context_takeover`; data
  frames use RSV1 and RFC 7692 payloads. `handler(msg)` receives
  `{type: "text"|"binary", data, protocol}` and returns a string (text frame),
  `bytes` (binary frame), `nil` (no reply), or a
  map `{type: "text"|"binary"|"ping"|"close", data?, code?, reason?}`; a close
  reply (or `{close: true, code?, reason?}`) closes the connection. Incoming
  pings are answered automatically; fragmented messages (including compressed
  messages) are reassembled; client frames must be masked; 16 MiB message cap.
  Handshake/domain failures are `E_WS`, TLS setup/verification failures `E_TLS`.

## Binary data (`bytes`)

`bytes` is a first-class value/contract type (`x: bytes = read_bytes(p)`;
`type(b) == "bytes"`), immutable, equality-comparable, indexable to Int 0..255;
`len/get/has/values`, `validate(..., "bytes")` and `type` work directly.

- `bytes_from_text(s)`, `bytes_to_text(b)` (strict UTF-8, `E_ENCODING`),
  `bytes_to_text_lossy(b)`, `bytes_from_ints([0..255])`, `bytes_to_ints(b)`,
  `bytes_slice(b, start [, end])` (negative indices allowed),
  `bytes_concat(b1, b2, ...)`, `bytes_from_f64(x)` / `bytes_to_f64(b)` (8-byte
  little-endian IEEE-754 binary64), `bytes_from_f32(x)` / `bytes_to_f32(b)` (4-byte binary32)
  little-endian IEEE-754 binary64 conversion; used by BSON/MySQL-style protocols).
- File/stdin: `read_bytes(path)`, `write_bytes(path, b)` (returns path),
  `append_bytes(path, b)`, `read_stdin_bytes()`; `file_size` works on binary files.
- `json(b)` yields a JSON string holding base64; `str(b)` renders `b"<base64>"`.
- Text-or-bytes inputs accepted by `b64_encode`, `hex_encode`, `sha256`,
  `hmac_sha256`, `zlib_compress`. Raw byte variants: `b64_decode_bytes`,
  `hex_decode_bytes`, `zlib_compress_bytes`, `zlib_decompress_bytes`.
- SQLite BLOB binds from `bytes` (and legacy `{blob_base64: "..."}`), and
  returns `bytes` on query. HTTP server requests include `body_bytes`; response
  bodies may be `bytes` (default `application/octet-stream`); `http_request`/
  `http_get`/`http_post` responses include `body_bytes`.

## Compression, hashing, encodings, URLs, HTML

- `zlib_compress(text|bytes) -> base64 string`, `zlib_decompress(base64) -> text`;
  raw variants `zlib_compress_bytes`, `zlib_decompress_bytes`. Uses system zlib
  when present, otherwise a built-in pure-Rust RFC 1951 inflate / stored-block
  deflate fallback (works even with no zlib shared library). Invalid data is
  `E_ZLIB`; 128 MiB cap.
- `gzip_compress(text|bytes) -> base64 string`, `gzip_decompress(base64) -> text`,
  raw bytes variants `gzip_compress_bytes`, `gzip_decompress_bytes` (system zlib
  `gz*` API when available, otherwise the same pure-Rust deflate fallback;
  concatenated gzip members, CRC/ISIZE validation, 128 MiB cap; `E_ZLIB` on
  invalid data).
- **ZIP archives** (pure Rust; reads/writes stored + DEFLATE entries, UTF-8
  names, CRC32 checked, **ZIP64** read/write (Zip64 EOCD locator/record and
  extra fields; archives with >65535 entries), **traditional PKWARE ZipCrypto
  encryption** (flag bit 0, 12-byte encryption header, 1-byte CRC check) and
  **WinZip AES-128/192/256 encryption** (method 99 + 0x9901 extra field,
  AE-2, PBKDF2-HMAC-SHA1 1000 iterations, AES-CTR little-endian counter from
  1, 10-byte HMAC-SHA1 authentication, salt+2-byte verifier), 256 MiB
  per-entry cap):
  - `zip_list(zip) -> list<{name, size, compressed_size, method, crc32, is_dir,
    encrypted, encryption}>` where `zip` is a path string or the archive
    `bytes`; `method` is `"store"` or `"deflate"`; `encryption` is
    `"zipcrypto"`, `"aes-128"`, `"aes-192"`, `"aes-256"` or nil.
  - `zip_read(zip, name [, opts_or_password]) -> bytes` extracts one entry;
    encrypted entries require `{password: "..."}` (or a password string).
    Wrong/missing password, HMAC or CRC errors are `E_ZIP`.
  - `zip_extract(zip, dest_dir [, opts_or_password]) -> list<path>` extracts
    safely (absolute paths, `..`, backslashes, drive colons in entry names are
    `E_ZIP`; creates parents and directories; returns extracted file paths).
  - `zip_create(path, entries [, opts]) -> path` creates an archive from a map
    `name -> string|bytes` or a list of `{name, data}` (a trailing `/` with
    `data: nil` or omitted creates a directory entry); compressible entries use
    raw DEFLATE when system zlib is available, otherwise stored blocks.
    `opts.password` encrypts every non-directory entry; `opts.encryption`
    selects `"zipcrypto"` (default; random 12-byte header, CRC high byte
    check) or `"aes"`/`"aes256"`/`"aes192"`/`"aes128"` (WinZip AES-2 with
    HMAC-SHA1; interoperates with 7-Zip/pyzipper). ZIP64 structures are written
    automatically when entry count/offsets require them. Path traversal names
    are rejected with `E_ZIP`.
- **TAR archives** (ustar + PAX/GNU long names; path or bytes input; gzip is
  auto-detected via magic bytes for `.tgz`/`.tar.gz`/`.tar` inputs; `E_TAR`):
  - `tar_list(tar) -> list<{name, size, type, mtime, link}>` (`type`:
    `file`/`dir`/`symlink`/`hardlink`/`device`/`other`; `link` is nil for
    non-links).
  - `tar_read(tar, name) -> bytes` reads a regular file (not links/dirs).
  - `tar_extract(tar, dest_dir) -> list<path>` extracts regular files and
    directories safely (absolute/`..`/backslash/colon names are `E_TAR`;
    symlinks/hardlinks/device entries are refused with `E_TAR`; 256 MiB/file).
  - `tar_create(path, entries) -> path` from a map `name -> string|bytes` or a
    list of `{name, data?, type?}` (`type: "dir"` or trailing `/` for dirs);
    long paths use PAX headers. If `path` ends with `.tgz` or `.tar.gz` the
    archive is gzip-compressed; otherwise raw `.tar` bytes are written.
- `b64_encode(s)`, `b64_decode(s)`, `hex_encode(s)`, `hex_decode(s)`.
- `sha256(s) -> hex`, `sha512(s) -> hex` (optimized scalar SHA-512: direct chunk processing, 16-word ring schedule, 80 unrolled rounds; SHA-384 shares the core), `md5(s) -> hex` (legacy checksums),
  `sha1(s) -> hex` (legacy checksums), `hmac_sha256(key, s) -> hex`,
  `hmac_sha512(key, s) -> hex`, `ct_equal(a, b) -> bool` (constant-time
  comparison for bytes/strings); hash inputs accept strings or `bytes`.
  SHA-256 (builtin, `hmac_sha256`, `pbkdf2_hmac("sha256", ...)`, TLS transcript
  hashing) uses the x86 SHA-NI instructions when the CPU supports them (~6–10×
  faster than the portable path); `AIL_NO_SHANI=1` forces software.
- `pbkdf2_hmac(algo, password, salt, iterations [, dklen]) -> bytes` with
  `algo` `sha256`/`sha512`/`sha1` (iterations 1..10M, default dklen = hash size),
  `uuid()` (random v4), `random_int(lo, hi)` (inclusive, OS CSPRNG),
  `random_float()` (`[0, 1)`).
- `random_bytes(n) -> bytes` (0..1 MiB; OS CSPRNG: `/dev/urandom` / `BCryptGenRandom`).
- AES-256/192/128 (pure Rust, keys 16/24/32 bytes):
  - `aes_gcm_encrypt(key, plaintext, opts?) -> {nonce, ciphertext, tag}`; opts
    `{nonce?: bytes, aad?: bytes|string}`; omitting `nonce` generates 12 random
    bytes; GCM tag is 16 bytes. `aes_gcm_decrypt(key, nonce, ciphertext, tag, aad?) -> bytes`,
    authentication failure is `E_CRYPTO`; empty or >1 MiB nonces are rejected (`E_CRYPTO`) by both encrypt and decrypt.
  - `aes_cbc_encrypt(key, iv, plaintext) -> bytes` / `aes_cbc_decrypt(key, iv, ciphertext) -> bytes`
    (16-byte IV, PKCS#7 padding; bad padding/key is `E_CRYPTO`).
- ChaCha20 / Poly1305 (RFC 8439, pure Rust; ChaCha20 uses AVX2 8-block parallelism (~3 GB/s) and
  Poly1305 uses an AVX2 8-block 26-bit-limb path with precomputed r^1..r^8 (~3.5 GB/s) when the
  CPU supports AVX2; `AIL_NO_CHACHA_AVX2=1` forces the scalar paths):
  - `chacha20_xor(key, nonce, data, counter?) -> bytes` — raw stream XOR; key 32 bytes, nonce
    12 bytes, `counter` block counter (int `0..2^32-1`, default 0); `data` string or bytes.
  - `chacha20_poly1305_encrypt(key, plaintext, opts?) -> {nonce, ciphertext, tag}`; opts
    `{nonce?: bytes(12), aad?: bytes|string}` (random 12-byte nonce when omitted; 16-byte tag).
    `chacha20_poly1305_decrypt(key, nonce, ciphertext, tag, aad?) -> bytes`; wrong key/tag/aad or
    bad sizes is `E_CRYPTO` (tag compare constant-time).
- Public-key primitives (all pure Rust, RFC vectors in tests):
  - `x25519(priv[, peer_pub]) -> bytes` — 32-byte private key; 1 arg derives the public key
    (`x25519_base`), 2 args compute the shared secret (X25519 RFC 7748); a low-order peer public key
    producing the all-zero shared secret is rejected with `E_CRYPTO` (matching the TLS ECDHE checks).
  - `ed25519_public(seed) -> bytes` (32-byte seed -> 32-byte public key),
    `ed25519_sign(seed, msg) -> bytes` (64-byte signature), `ed25519_verify(pub, msg, sig) -> bool`
    (RFC 8032; wrong sizes `E_ARGS`).
  - `poly1305(key, msg) -> bytes` — 16-byte MAC (RFC 8439, 32-byte one-time key). AVX2 8-block
    path for >=64-byte messages (4-block remainder, scalar 44-bit donna64 tail); identical outputs
    with and without `AIL_NO_CHACHA_AVX2=1`.
  - `rsa_verify_sha256(n, e, msg, sig) -> bool` — RSASSA-PKCS1-v1_5 SHA-256 with big-endian modulus
    `n` / exponent `e` (signature left-padded to the modulus length, as in SSH).
  - `ecdsa_p256_verify(x, y, msg, r, s) -> bool` — ECDSA P-256 over SHA-256 with 32-byte affine
    coordinates and big-endian `r`/`s` (1..32 bytes).
  - `ecdsa_p521_verify(x, y, msg, r, s) -> bool` — ECDSA P-521 (secp521r1) over SHA-512 with 66-byte
    affine coordinates and big-endian `r`/`s` (1..66 bytes); wrong sizes `E_ARGS`.
- `crc32(data) -> int` — CRC-32 (IEEE 802.3, reflected, same as zlib/gzip); accepts string or bytes.
- `url_encode(s)`, `url_decode(s)` (form `+` -> space),
  `url_build_query(map) -> string` (sorted keys, percent-encoded, nil -> empty),
  `parse_query(q) -> map` (round-trips with `url_build_query`),
  `parse_url(url) -> {scheme, host, port, path, query, fragment}`.
- `html_serialize(node)` / `xml_serialize(node)`: serialize a DOM node back to
  HTML/XML markup (escapes text/attribute values; HTML void tags stay unclosed;
  XML uses self-closing tags for empty elements; parser comments/doctype are
  not retained in the DOM).
- `html_escape(s)`, `html_unescape(s)`, `html_text(html) -> normalized text`
  (drops tags, script/style contents, decodes common/numeric entities),
  `html_links(html) -> list<href>`. These are lightweight string helpers; use the DOM functions above when structure matters.

## Mutable byte buffer (`buffer`)

A `buffer` is a shared mutable handle over a byte vector (contract type `buffer`, `type(b) == "buffer"`).
Every clone of the value sees the same bytes; snapshots copy.

| builtin | behavior |
|---|---|
| `buf_new(size [, fill])` | new buffer of `size` bytes (default fill 0); size 0..=256 MiB |
| `buf_from_bytes(bytes)` / `buf_to_bytes(buf)` | mutable buffer from bytes / immutable snapshot copy (`bytes`) |
| `buf_len(buf)` | current length |
| `buf_get(buf, i)` | byte at `i` as Int 0..255; out of range `E_INDEX` |
| `buf_set(buf, i, v)` | write byte `v` (0..255) at `i`; returns the buffer |
| `buf_push(buf, v)` | append byte; returns the buffer |
| `buf_fill(buf, v)` | set every byte to `v`; returns the buffer |
| `buf_slice(buf, start [, end])` | copy range to `bytes` (negative indices clamp like `bytes_slice`) |
| `buf_copy(dst, dst_off, src, src_off, n)` | copy from buffer or bytes (overlaps well-defined via snapshot); returns `dst` |

Mutation is immediate and visible through every handle. Nodes with no data path between them may run in
the same parallel layer — chain the returned value or use `seq([...])` when order matters. A `buffer`
parameter in an FFI signature passes the buffer's data pointer to C (lock held during the call).

## Mutable lists and maps (`vec_*` / `dict_*`)

Immutable lists/maps copy on every append or key update (`flat_map([xs, [v]], …)`, `put(m, k, v)`, …), so
building a big container in a `loop_while` is O(n^2). These handles are O(1) amortized, like `cell`:
the handle is an integer id, contents are shared and thread-safe, mutators return the handle so they
chain inside `loop_while` states.

Lists:
- `vec_new() -> h` — empty list handle.
- `vec_from(xs) -> h` — copy of a list (`Value::Ints`/`Strs`/`Floats`/records materialized).
- `vec_push(h, v) -> h`, `vec_pop(h) -> v | nil`, `vec_len(h) -> n`
- `vec_get(h, i) -> v | nil` (out of range or negative -> `nil`, like `get` on lists)
- `vec_set(h, i, v) -> h` (out of range -> `E_INDEX`)
- `vec_slice(h, start, end) -> list` (same clamping as `slice`)
- `vec_extend(h, xs) -> h`, `vec_clear(h) -> h`
- `vec_to_list(h) -> list` — snapshot as an ordinary immutable list

Maps:
- `dict_new() -> h`, `dict_from(m) -> h`
- `dict_set(h, k, v) -> h` (non-string key -> `E_TYPE`), `dict_del(h, k) -> h`
- `dict_get(h, k) -> v | nil`, `dict_has(h, k) -> bool`, `dict_len(h) -> n`
- `dict_keys(h) -> list` (sorted), `dict_extend(h, m) -> h`, `dict_clear(h) -> h`
- `dict_to_map(h) -> map` — snapshot as an immutable map (sorted, equal to `put`-built maps)

Error cases: unknown handle -> `E_CHANNEL` (`unknown vec handle N` / `unknown dict handle N`),
wrong-type handle or non-string key -> `E_TYPE`.

`put(m, k, v)` itself is copy-on-write: it copies the entry vector (shared `Arc` keys/values) instead of
re-allocating every key string and re-sorting, so occasional updates on large maps stay cheap; for loops
building a map from scratch use `dict_new`/`dict_set`. The self-hosted `std/json`, `std/csv` and
`std/regex` modules build their results with `vec_new`/`vec_push`/`dict_new`/`dict_set`.

## Raw sockets and DNS (`net_*`)

Integer handles (same pattern as `cell`/`vec`/`dict`), one table for TCP, UDP and Unix sockets. Every
blocking call takes `timeout_ms` in its options map (default 30000) and raises `E_NET` on timeout; EOF is
reported as zero bytes. IPv4 and IPv6 both work (host literals or hostnames).

- `net_resolve(host, {server, port, timeout_ms, type})` — IP literal passthrough, else `/etc/hosts`
  first, then our own DNS client: UDP query to the first `nameserver` in `/etc/resolv.conf` (overridable
  with `{server: "ip", port: n, dns_port: n}`), CNAME following, TCP fallback on truncation (TC bit).
  Result shape depends on `type`:
  - `"A"` / `"AAAA"` (default: both) → `list<string>` of addresses. A family failure is tolerated when the
    other family answered. `/etc/hosts` applies to addresses only.
  - `"MX"` → `list<{preference, exchange}>` sorted by preference.
  - `"SRV"` → `list<{priority, weight, port, target}>` sorted by priority/weight/port/target.
  - `"TXT"` → `list<string>`, character-strings inside one record concatenated.
  Empty answer sets and NXDOMAIN raise `E_NET`; IP literals are rejected for MX/SRV/TXT.
- `net_tcp_connect(host, port, opts) -> h`, `net_tcp_listen(host, port, opts) -> h` (port 0 = ephemeral; `""`
  means `0.0.0.0`, `"::"` binds IPv6; `{nonblocking: true}` starts a non-blocking socket: listeners return
  nil from `net_accept` when no connection is queued, connectors return immediately and are polled via
  `poll_add(p, h, ["out"])` + `net_connected(h)`), `net_accept(h, opts) -> conn | nil` (nil on timeout for
  blocking listeners, nil immediately for non-blocking ones).
- **Non-blocking sockets + event loop** (no new syntax; plain handles + builtins):
  `net_set_nonblocking(h, flag?) -> bool` switches any plain socket (TCP/UDP/Unix, listener or stream)
  between blocking and non-blocking; in non-blocking mode `net_read(h, n)` returns `nil` when no data is
  ready (empty bytes still means EOF), `net_write(h, data)` performs one write and returns the byte count
  written or `nil` (partial writes are possible — loop on the remainder), `net_accept` never waits.
  `net_read_exact`/`net_read_all` require blocking sockets; TLS streams are blocking-only
  (`net_set_nonblocking`/non-blocking I/O raise `E_NET` and `net_tls_accept`/`net_tls_connect`
  automatically switch a non-blocking handle back to blocking — run TLS connections on `task` workers,
  or keep the accept loop non-blocking and hand each connection to `task(fn() => ...)` after upgrading).
  Poller builtins (level-triggered; Linux `epoll`, other Unix `poll(2)`, Windows `WSAPoll`, no
  allocation per event beyond the returned records):
  - `poll_new() -> p`, `poll_close(p) -> bool`
  - `poll_add(p, socket, events?) -> p` — events `"in"` (default), `"out"`, `"inout"`, a list of those,
    or `{in: true, out: true}`; sockets are the same handles from `net_tcp_listen`/`net_accept`/
    `net_tcp_connect`/`net_udp_bind`/`net_unix_*`; registering the same handle twice is `E_NET`
  - `poll_mod(p, socket, events) -> p`, `poll_del(p, socket) -> p`
  - `poll_wait(p, timeout_ms?) -> [{handle, events}]` — each `events` is a subset of `["in", "out", "err",
    "hup"]`; `[]` on timeout; `-1`/`nil`/omitted blocks until an event
  ```
  l = net_tcp_listen("127.0.0.1", 8080, {nonblocking: true})
  p = poll_add(poll_new(), l, ["in"])
  loop_while({}, fn(_) => true, fn(s) => when poll_wait(p, 100) { evs => fold_while(evs, ...) })
  ```
- `net_read(h, n, opts) -> bytes` (empty = EOF, short reads allowed), `net_read_exact(h, n, opts) -> bytes`
  (`E_NET` on early EOF), `net_read_all(h, opts) -> bytes` (until EOF), `net_write(h, bytes|text, opts) -> n`
  (writes all bytes; on a UDP handle the 3rd argument is a `"host:port"` string destination instead of opts).
- **Cooperative cancellation**: blocking `net_accept`, `net_read`, `net_read_exact`, `net_read_all` and
  `net_write` wait in ~20 ms slices and check `task_cancelled()` between slices, so a `task` blocked on a
  socket raises catchable `E_CANCELLED` promptly (timeout semantics unchanged: per call, default 30000 ms).
- `net_close(h) -> bool` (false if already closed), `net_peer(h) -> {ip, port, family}`,
  `net_local(h) -> {ip, port, family}` (works on listeners and UDP sockets after `bind`).
- `net_udp_bind(host, port) -> h`, `net_udp_send(h, host, port, data, opts) -> n`,
  `net_udp_recv(h, {max: 65535, timeout_ms}) -> {data, ip, port} | nil` (nil on timeout).
- Unix domain sockets (Unix only; on Windows `E_NOTIMPL` because Rust std's Windows AF_UNIX API is
  unstable — use TCP or named pipes): `net_unix_listen(path) -> h`,
  `net_unix_connect(path, opts) -> h`, accepted with the same `net_accept`.
- TLS upgrade in place (pure Rust stack, see the HTTP section): `net_tls_connect(h, host, opts) -> h`
  upgrades a connected TCP handle (client side; opts `{verify_tls, ca_file, ca_path, cert_file, key_file,
  timeout_s}`; negotiates TLS 1.3, falling back to TLS 1.2 with legacy servers) and
  `net_tls_accept(h, cert_file, key_file, {client_ca, timeout_ms}) -> h` upgrades an accepted TCP
  connection (server side, TLS 1.3 only). The same handle id keeps working with `net_read`/`net_write`/
  `net_read_exact`/`net_read_all`/`net_peer`/`net_local`/`net_close`; TLS failures raise `E_TLS`.

Errors: unknown/closed handle -> `E_NET` (`unknown net handle N`), unknown poller -> `E_NET`, wrong handle kind -> `E_NET`,
non-integer handle -> `E_TYPE`. Note: with `task`, put `await` behind a data dependency on the client work
(`done = when resp { _ => await(srv) }`) — a layer waits for every node in it, so a bare `await(srv)` in
the same layer as the client steps blocks that layer.

## FFI (C ABI)

`ffi_open(path?) -> handle`, `ffi_call(handle, symbol, signature, args?) -> value`, `ffi_close(handle)`
call arbitrary C ABI symbols from shared libraries (libc, system APIs, third-party libraries).
`ffi_open("")` (or `nil`/omitted) opens the current process, which resolves libc symbols on Unix.
Calls go through the system `libffi` loaded at runtime (`libffi.so.8`/`.so.7`/`.so` via dlopen, like
SQLite — no build-time dependency); mixed argument kinds, structs by value and callbacks all work.

- `signature` is `"<ret>(<arg>, ...)"`; `const` and spaces are ignored. C types: `void`, `char`/`int8`/
  `uint8`/`byte`, `short`/`int16`/`ushort`/`uint16`, `int`/`uint`, `long`/`ulong`/`int64`/`uint64`/
  `size_t`, `float`, `double`, `string`/`char*` (NUL-terminated copy; a returned `char*` is copied back
  as a string, NULL → `nil`), `ptr`/`void*` (address as `Int`, any `T*` for primitive `T` is also a raw
  pointer), `buffer` (argument only: passes the buffer's data pointer), any registered struct name
  (`Point`) or struct pointer (`Point*`), and a trailing `...` for variadic C functions (extra arguments
  are typed from their AIL value: int → `long`, number → `double`, string → `char*`, nil → pointer).
  Any number of arguments, any mix of integer/float/pointer/struct kinds.
- **Structs/unions**: `ffi_struct(name, fields, is_union?) -> name` registers a C struct layout (third
  argument `true` registers a union; default `false`; must be registered before use in a signature).
  `fields` is a spec string `"double x; double y; int arr[3]; int flags : 3"`, a list of `[name, type]`
  pairs, or a map `{x: "double", y: "double", flags: {type: "int", bits: 3}}` (types may carry `[N]`
  arrays; nested struct names and `T*` pointers are allowed). Bitfields pack LSB-first following the
  GNU/Clang SysV C ABI rules validated against a compiled C fixture (`sizeof`/`offsetof`/pass/return):
  fields are packed at the current bit cursor and move to the next naturally aligned base-type unit only
  when the field would cross that unit's boundary; zero-width `: 0` aligns to the base-type boundary;
  signed bitfields sign-extend on decode. MSVC's bitfield allocation rules can differ; portable headers
  should avoid relying on MSVC-specific packing. In AIL a struct/union value is a map/record keyed by
  field names: struct-by-value arguments take `{x: 3.0, y: 4.0}`, struct returns produce a record,
  `Struct*` arguments accept either a pointer int (from `ffi_alloc` / C) or a map (marshalled into a
  temporary struct for the call), array fields are lists, union maps may set one member (decode exposes
  all members at offset 0). Anonymous nested struct/union members are flattened/promoted to their
  parent's field names (C11 anonymous-member rules), including nested and array fields.
- **C memory**: `ffi_alloc(type_or_size, count?) -> ptr` (zeroed, 8-byte aligned; `type_or_size` is a
  registered struct name, a type name or a byte count), `ffi_free(ptr) -> bool`, `ffi_get(ptr, type) ->
  value`, `ffi_set(ptr, type, value) -> ptr`. Pointer arithmetic is plain integer arithmetic on `ptr`
  (`arr + i * 4`). Strings written into memory by `ffi_set` are interned for the process lifetime.
- **Callbacks**: `ffi_callback(signature, fn) -> ptr` returns a C function pointer backed by an AIL
  function via a libffi closure (e.g. `ffi_callback("int(void*, void*)", (a, b) => ...)` for `qsort`,
  `ffi_callback("char*(int)", x => "n" + str(x))`). The AIL function receives one argument per parameter
  (structs as records, pointers as ints, strings as text) and its result is converted to the C return
  type (strings are kept alive). An error raised inside the callback cannot unwind through C: the C
  caller receives a zero return value and the error is stored on the callback —
  `ffi_callback_error(cb) -> nil | {code, msg, calls}` (takes and clears it). `ffi_callback_free(cb) ->
  bool` releases the closure (and its interned strings). **Variadic callbacks** use an explicit typed
  tail because libffi closures cannot discover unknown varargs: `ffi_callback("int(const char*, ...:int,int)", fn(tag, rest) => ...)`
  builds a closure with the fixed prefix plus the declared vararg types; the AIL function receives the
  fixed parameters followed by one list of decoded varargs (`rest == [7, 11]`). An untyped `...` in a
  callback signature (or other unsupported combination) is rejected with `E_FFI`.
- **C header parsing**: `ffi_parse_header(source_text) -> parsed` and `ffi_load_header(path) -> parsed`
  parse a C header into a map `{structs, typedefs, enums, constants, functions, warnings}`:
  - `structs: {Name: {fields: [{name, ctype, array, bits}], kind: "struct"|"union"}}` (fields
    normalized to `ffi_call` type names; bitfield widths are preserved in `bits`; inline nested
    struct/union bodies are parsed recursively, named inline types can be used as field types, and
    anonymous members are promoted to the parent field list);
  - `typedefs: {Alias: ctype}` and `enums: {Name: {MEMBER: int}}`; `constants` merges enum members with
    numeric `#define NAME <const-expr>` macros (simple constant expressions with `+ - * / % << >> & | ^ ~ ()`);
  - `functions: {name: {ret, args: [{name?|nil, ctype}], variadic, sig}}` where `sig` can be passed straight
    to `ffi_call`; `static inline` function bodies and function-like macros are skipped; opaque pointer
    targets (`FILE*`) become `void*`, defined struct pointers keep `Struct*`, function-pointer params
    become `ptr`; unresolved array lengths degrade to a pointer with a warning; export macros (`API_EXPORT int`)
    and `__attribute__((...))` noise are stripped.
  `ffi_define_structs(parsed) -> [registered names]` registers every struct from the parsed map (dependency
  order; pointer cycles are broken by using `void*` for still-pending struct pointers). Typical use:
  `h = ffi_load_header("foo.h"); ffi_define_structs(h); lib = ffi_open("libfoo.so"); ffi_call(lib, "foo", h["functions"]["foo"]["sig"], [...])`.
- Errors: bad signature/unknown type/missing symbol/missing library/unknown or closed handle `E_FFI`;
  missing struct field / wrong field list length / array length `E_ARGS`; wrong value type `E_TYPE`.
  Handles are small integers; double-close or use after close is `E_FFI`. `ffi_call`/`ffi_struct` etc.
  have no implicit statement order — chain nodes with `seq([...])` or dataflow when registration must
  precede a call.

```
h = ffi_open("")
ffi_struct("div_t", "int quot; int rem")
q = ffi_call(h, "div", "div_t(int, int)", [17, 5])          # {quot: 3, rem: 2}
x = ffi_call(h, "ldexp", "double(double, int)", [2.0, 3])    # 16.0  (mixed int/double)
n = ffi_call(h, "strlen", "ulong(char*)", ["hello"])
cmp = ffi_callback("int(void*, void*)", (a, b) => when ffi_get(a, "int") - ffi_get(b, "int") { d => ... })
buf = buf_new(64)
ffi_call(h, "snprintf", "int(buffer, ulong, char*, ...)", [buf, 64, "%d-%s", 42, "ok"])
ffi_close(h)
```

## Sandbox / capabilities (`sandbox_set`, `sandbox_get`)

`sandbox_get() -> map`: returns `{active: false}` when no policy is installed, or
`{active: true, read, write, exec, env, ffi, net, net_ports}` where each category is `true`
(allow all), `false` (deny all), or a list of patterns.

`sandbox_set(policy_map) -> status`: installs a capability policy (first call) or tightens the
active one. Categories: `read`/`write` (path prefixes or `*`/`?` globs; paths are canonicalized so
`..`/symlinks cannot escape), `exec` (program names/paths; `sh` needs `sh`/`cmd` or `*`, `daemonize`
needs `daemonize` or `*`), `env` (variable-name globs), `ffi` (library names/paths; `ffi_open("")`
needs `true`/`*`), `net` (host patterns with optional `:port`/`:port-range`, or `raw` for raw
sockets; unix socket paths match as host) and `net_ports` (port/range list). An absent key on first
install denies that category (default deny); on a later call absent keys keep the existing rule,
`false`/`nil` denies the category, and any attempt to widen an allowed category fails with
`E_SANDBOX` (`cannot loosen`). Unknown keys raise `E_ARGS`, bad value types `E_TYPE`. Denied
operations raise `E_SANDBOX` with the action and target.

The same policy can be supplied before the plan runs with `ail run/build/test ... --sandbox POLICY`
(inline JSON, `@file`, file path, or `strict`) or `AIL_SANDBOX` (interpreter and AOT binaries;
`--sandbox` passed to `ail build` is baked into the binary and env policies can only tighten it).
`fail("...", "sandbox")` raises `E_SANDBOX`. The policy gates AIL builtins (file/archive/network/
exec/env/FFI/sqlite/shared-state/daemonize/TLS key reads); it is not an OS-level sandbox.

## Loops (`loop_while`)

`loop_while(init, cond_fn, body_fn) -> value`: while `cond_fn(state)` is truthy, `state = body_fn(state)`;
returns the final state. State may be any value — a `[acc, i]` pair, a record/map, or a `buffer` mutated in
the body. `body_fn` can return `stop(v)` to break out with `v` immediately, `continue(v)` (= returning
`v`), or `nil` to stop and return the current state (the `fold_while` convention). It is a runtime loop:
iteration count is not limited by the call stack.

```
total = loop_while([0, 0], fn(s) => s[1] < 100000, fn(s) => [s[0] + s[1] + 1, s[1] + 1])[0]
found = loop_while(1, fn(i) => i < 1000, fn(i) => when i * i { q if q > 500 => stop(i), _ => i + 1 })
```

Nested calls are capped at 1000 (`E_DEPTH`, catchable with `attempt`) — deep recursion is an error, not a
crash; use `loop_while` for long iterations.

Performance: scalar affine int states, fixed-length int/float/mixed tuple states, and fixed-shape nested
scalar list states (`[[a,b],[c,d]]` with int/float/bool slots up to 4×4/12 slots, including row aliases
`s[k]`) run as register loops in both interpreter and AOT (no per-iteration list allocation); overflow,
`% 0`, dynamic shapes, non-scalar elements and bodies using unsupported forms fall back to the generic
loop with identical results and errors — see `BENCH.md`.

## Concurrency (`task`, `channel`, `cell`)

- `task(fn) -> handle`: run a zero-arg thunk (`fn() => expr`) on an OS thread (8 MiB stack). `await(h)`
  joins it and returns its value; an error raised inside the task is re-raised at `await` with its original
  code; awaiting the same or an unknown handle is `E_CHANNEL`. Never-awaited tasks detach.
  `cancel(h)` / `cancelled()` give cooperative cancellation (`E_CANCELLED` at checkpoints — see below).
- `channel([capacity]) -> handle`: unbounded by default; `capacity > 0` gives a bounded queue (`send`
  blocks when full). `send(ch, v)` (nil; `E_CHANNEL` once closed), `recv(ch) -> {value: v} | nil` (blocks;
  `nil` means closed and drained), `recv(ch, {timeout_ms: N}) -> {value: v} | {timeout: true} | nil`
  (waits up to N ms; `nil` still means closed), `try_recv(ch) -> {value: v} | nil` (never blocks), `close(ch)`.
- `cancel(h) -> bool`: request cooperative cancellation of a running task (`true` if it was still
  running, `false` if already finished; unknown/awaited handle is `E_CHANNEL`). Cancellation points —
  checked inside the task and raising `E_CANCELLED` — are: `loop_while`/`fold_while`/`fold` iterations,
  `sleep_ms`, blocking `recv`, a blocking `send` on a full bounded channel, and `await` (which also
  forwards the request to the awaited task and leaves that handle awaitable by someone else).
  `cancelled() -> bool` reports whether the current task was cancelled (`false` outside tasks).
  `await(h)` returns the task's own outcome: a task that hit a cancellation point fails with
  `E_CANCELLED` (re-raised at `await`), while a task that caught `E_CANCELLED` with `attempt` and
  returned a value delivers that value. Tasks blocked in a non-checkpoint call (e.g. a socket read
  without `timeout_ms`) still stop only when that call returns.
- `use "std/async"`: `after(ms, fn) -> task handle` (timer; `await(h)` gets `fn()`'s value),
  `timeout(ms, fn) -> {ok: true, value: v} | {ok: false, timeout: true} | {ok: false, error: e}` (returns
  early on expiry and calls `cancel(t)` on the task), `select(channels, timeout_ms) -> {index: i, value: v} |
  {timeout: true} | nil` (nil when every channel is closed; polls with `recv(ch, {timeout_ms: 0})` every
  1 ms). Chain calls on one channel with `seq([...])` — independent plan nodes run in parallel.
- `cell(init) -> handle`: shared mutable slot for any value. `cell_get(c)`, `cell_set(c, v)` (returns `v`),
  `cell_update(c, fn)` (applies `fn(old)` under the lock, returns the new value).
- Handles are integers; wrong/closed/unknown handles are `E_CHANNEL` / `E_TYPE`. Ordering is still
  dataflow: chain nodes that touch the same handle, or use `seq([...])`.

```
ch = channel()
t = task(fn() => loop_while(0, fn(i) => i < 5, fn(i) => when i { k => when send(ch, k * k) { _ => k + 1 } }))
total = loop_while(0, fn(s) => true, fn(s) => when recv(ch) { {value: v} => s + v, nil => stop(s) })
r = await(t)
```

## System integration (`signal_*`, `watch_*`, `pid`)

- `pid() -> int` (current process id), `pid_alive(pid) -> bool` (`kill(pid, 0)`; EPERM counts as alive).
- `daemonize(opts?) -> {pid, forked, respawned, setsid, stdout, stderr, pid_file}` (Unix and Windows):
  detaches the process. opts: `{pid_file?, chdir?, stdin?: "/dev/null", stdout?: "/dev/null", stderr?: stdout,
  fork?: true, setsid?: true}` — on Unix `stdout`/`stderr` default to `/dev/null`, `fork: false` detaches
  in-process (`setsid` + `chdir` + `dup2` stdio + pid file). With the default `fork: true` the runtime
  re-execs itself as a detached child running the same plan with `AIL_DAEMON_CHILD=1` (forking a threaded
  evaluator is unsafe) and the parent exits 0 immediately; the child's `daemonize()` returns the PID
  without respawning. On Windows the defaults are `NUL`; `fork: true` re-execs with
  `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP` plus stdio redirection/chdir/pid_file and reports
  `setsid: false` (no Unix session exists); `fork: false` has no in-process detach equivalent — it applies
  `chdir` + `pid_file`, leaves stdio/current process attached, and returns
  `{forked: false, respawned: false, setsid: false}`. Call it first and make later nodes depend on it
  (`d = daemonize(...); work = when d { info => ... }`) — nodes evaluated before it also run once in the
  parent.
- Signals (Unix and Windows; plain handles + builtins, no callbacks in signal context):
  `signal_subscribe(names) -> handle` installs handlers for the given signals — on Unix names like `"int"`,
  `"SIGTERM"`, `"hup"`, `"usr1"`, `"usr2"`, `"alrm"`, `"chld"`, `"pipe"`, `"winch"` or numbers 1..=64,
  a single name/number or a list (`SIGKILL`/`SIGSTOP` are rejected: they cannot be caught). Installed
  handlers use `SA_RESTART` and only increment per-signal counters, so the rest of the program keeps
  running; `signal_next(handle, timeout_ms?) -> "SIGINT" | nil` blocks (or waits up to `timeout_ms`,
  `-1`/`nil`/omitted = forever) and consumes one pending signal, returning its canonical name
  (`SIGUSR1`, `SIGTERM`, ...); `nil` on timeout. `signal_send(sig, pid?) -> bool` sends a signal (default
  target: the current process) and raises `E_IO` if `kill` fails.
  On Windows `SetConsoleCtrlHandler` maps `CTRL_C_EVENT` -> `"SIGINT"` and `CTRL_BREAK_EVENT` ->
  `"SIGBREAK"` (numeric 21; accepted names `"int"`/`"ctrl_c"`/`"ctrl"` and `"break"`/`"ctrl_break"`);
  other signals raise `E_NOTIMPL`. `signal_send` to self dispatches the console handler directly
  (headless-safe); another pid uses `GenerateConsoleCtrlEvent(ctrl, pid)` (pid is a process-group id)
  and raises `E_IO` on failure.
- File watching: `watch_dir(path, {recursive: true}) -> handle` watches a directory. On Linux it uses
  inotify (`create`, `modify`, `close_write`, `attrib`, `delete`, `moved_from`, `moved_to`,
  `delete_self`, `move_self`; with `recursive: true` every existing subdirectory is watched and new
  subdirectories are added when a directory `create`/`moved_to` event is processed). On non-Linux
  platforms (and on Linux when `AIL_WATCH_POLL=1` forces it) a portable 40 ms polling snapshot
  watcher reports `create`/`modify`/`close_write`/`attrib`/`delete`/`moved_from`/`moved_to` for
  recursively scanned paths: file identity comes from `dev`/`ino` on Unix and
  `CreateFileW`/`GetFileInformationByHandle` volume serial + file index on Windows, so renames are
  paired into `moved_from` (old path) and `moved_to` (new path); created/modified files include
  `close_write`, and permission/readonly changes emit `attrib`. `watch_next(handle,
  timeout_ms?) -> {path, events: [...]} | nil` returns one event record per call (`path` is absolute,
  `events` is a list such as `["create"]` or `["modify", "close_write"]`), `nil` on timeout (`-1`/`nil`
  blocks); events already read from the kernel are queued so none are lost between calls.
  `watch_close(handle) -> bool`. Note the inotify limitation: files created inside a freshly created
  subdirectory before the watcher has processed the directory's own `create` event can be missed.
- `sh(cmd)` waits for stdout/stderr pipes to close, so a background child that inherits them keeps `sh`
  blocked until it exits — redirect its stdio (`"sleep 30 >/dev/null 2>&1 & echo $!"`).

## Testing

AIL plans are tests: `verify(cond, "msg")` and `verify_eq(actual, expected)`
exit 10 on failure with the node/line; `validate(value, schema)` checks shapes;
`attempt(fn() => expr, e => fallback)` captures structured error maps
`{code, msg, node, line, stack, data}`; `stack` lists lambda call frames
(innermost first, interpreter and AOT; formatted `name @ call_node` where AOT
reuses the outer plan-node context), `data` is the
JSON-decoded payload from `fail(msg, {code, data})` / third arg. `debug`/`log`
inspect intermediate values without changing results. Run tests with `ail run tests.ail --trace trace.jsonl`.


## Headless browser rendering / WebGL (`use "std/browser"`)

`browser_path(opts?) -> string` locates an installed Chromium-based browser (Microsoft Edge / Google Chrome /
Chromium on Windows, Linux, macOS; `opts.browser` or `AIL_BROWSER` overrides).
`browser_dom(html, opts?) -> {dom, text, title, result}` serves the page on a loopback port, injects a bridge
script, drives headless Chromium/Edge (real DOM/CSS/JS execution), and returns the rendered DOM, visible text,
document title and `window.__ail_result` (any JSON value set by page JS). `browser_screenshot(html, opts?) ->
bytes` renders HTML/CSS/JS to a PNG via `--screenshot` (validated PNG signature; headless WebGL uses ANGLE
SwiftShader flags automatically). `browser_webgl_info(opts?) -> {ok, version, vendor, renderer, pixel?}` opens a
real WebGL context, clears `#0080ff`, reads a pixel via `gl.readPixels` and reports the result. Options:
`{browser?, width?, height?, wait_ms?, virtual_time_ms?, dir?, port?}`. Errors: `fail(..., "browser") ->
E_BROWSER`. Requires an installed browser; no bundled engine.
