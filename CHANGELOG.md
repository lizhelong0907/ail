# Changelog

## 0.1.1 — 2026-12-30

### Tooling
- `ail fmt` now preserves source comments (full-line comments stay above their statement, trailing
  comments stay inline), keeps one blank line where the source had a blank line between statements,
  and prints minimal parentheses by operator precedence instead of parenthesising every binary
  expression. Accepts several files and directories (`std/`, `examples/` are canonical again);
  CI gates `ail fmt --check std examples`.
- `ail check` accepts several files and directories, keeps the single-file JSON shape and gains a
  `warnings` array; multi-file output is `{"ok":…,"files":[…]}`. Advisory lint `W_UNUSED` reports
  unused lambda parameters, `let` bindings and `when` pattern binds without failing the check.

### AOT / build
- `ail build` probes `rustc` (or `$AIL_RUSTC`) before writing anything and fails with an `E_AOT`
  message naming the install hint (rustup.rs), `AIL_RUSTC`, and the `--emit-rs` escape hatch.
- Release archives now bundle a minimal Rust toolchain (`toolchain/bin/rustc`, driver + LLVM libs,
  host `rustlib` with std and the self-contained linker), so `ail build` works on a machine with no
  Rust installation. Discovery order: `$AIL_RUSTC`, `<exe_dir>/toolchain/bin/rustc`,
  `<exe_dir>/../lib/ail/toolchain/bin/rustc` (Unix installer), `<exe_dir>/../toolchain/bin/rustc.exe`
  (Windows installer), `rustc` on PATH. `install.sh` / `install.ps1` install the bundled toolchain;
  the release workflow verifies a rustc-free `ail build` on Linux, macOS and Windows (Windows bundles
  the `x86_64-pc-windows-gnu` toolchain, which ships its own linker).

### Runtime performance
- Shared process-wide worker pool (`eval::par`, std-only) for parallel plan layers and `gather` in
  both interpreter and generated AOT code; the pool grows to the submitted batch size so a layer's
  concurrency is never capped by the core count (a layer's independent nodes may block on each
  other), nested parallelism falls back to scoped threads so the pool cannot deadlock, and a
  panicking worker becomes `E_RUNTIME` instead of a process panic.
- `map(list, x => {fields})` builds one flat `Recs` table; `fold` over `Recs` folds a numeric
  column directly. `xs = map(range(0,1000000), i => str(i)); rows = map(xs, s => {v: s, n: len(s)});
  fold(rows, 0, (acc, r) => acc + r["n"])`: interpreter 0.44 s → 0.24 s, AOT 0.26 s → 0.24 s.


## 0.1.0 — AIL prototype

### Dual-use apps (human + AI)
- Added `src/schema.rs` + `ail doc --json` (`ail.doc.v1`) and `ail manifest`
  (`ail.manifest.v1`): contracts → JSON Schema 2020-12 subset, fn-contract
  nodes as actions with `inputSchema`/`outputSchema`, type aliases `$defs`.
- Added `ail mcp <file.ail>`: stdio MCP JSON-RPC 2.0 server (`initialize`,
  `ping`, `tools/list`, `tools/call`) executing each action in a pruned
  dependency-closure plan with structured `isError` results.
- Added `std/app` (`app_main`, `app_manifest`, `app_describe`, `app_usage`,
  `app_mcp_serve`): `--describe` / `--json` / `--mcp` + human mode from one
  `spec`/`dispatch`; embedded in interp and AOT.
- Extended `std/gui`: `gui_manifest(app)` (actions + payload schemas + inferred
  state schema), `gui_serve` `GET /manifest` + `GET /state.json` (existing
  `/`, `/state`, `/event` unchanged; event errors now include code/node/line/data),
  shared-state app wrapper and `gui_native_run(app, {bridge_port: N})` bridge
  across Win32/X11/Wayland/Cocoa backends with revision-based repaint.
- Static checks: immediate lambda calls, let-bound lambda calls, interface-field
  calls and `gui_dispatch` arity are caught by `ail check`; arity errors may
  carry a structured `hint` field (JSON shape unchanged when absent).
- Tests: `doc_json_manifest_contract_schemas_and_static_arity_hints`,
  `std_app_cli_dual_mode_and_aot`, `mcp_stdio_server_lists_and_calls_actions`,
  `gui_manifest_state_endpoints_and_native_bridge`; docs `docs/DUAL_USE.md`,
  README/TOOLING/STDLIB/AI_PROMPT/AI_MANUAL updated.


### One-command installer script
- Added root `install.sh` (Linux/macOS, POSIX sh): local checkout install (`--local [BINARY]`, builds with cargo if
  missing), source build (`--source`), and release download (default GitHub origin derived base or
  `AIL_RELEASE_BASE_URL`): detects OS/arch, downloads `ail-vX.Y.Z-<os>.tar.gz` + `SHA256SUMS`, verifies sha256
  (`sha256sum`/`shasum`/`openssl`), atomically installs `ail` to `~/.local/bin` (or `/usr/local/bin` as root,
  `--prefix`/`AIL_INSTALL_DIR` override), verifies `ail --version`, and prints a PATH hint; `--version`, `--sha256`,
  `--release-url`, `--help`.
- README install section now leads with `./install.sh --local` / `./install.sh --version 0.1.0` and separates core
  install from optional runtime capabilities (ffmpeg/libwebp/libffi/X11/Wayland/Chrome); release workflow checks out
  the repo and attaches `install.sh` to GitHub Releases.
- Verified: local install, simulated release archive + SHA256SUMS over `file://`, tampered `--sha256` rejection;
  `sh -n install.sh` clean.
- Added `install.ps1` for Windows (Windows PowerShell 5.1+ / 7+): `-Local [BINARY]`, `-Binary`, `-Source`,
  `-Version`, `-Prefix`/`-InstallDir`, `-Sha256`, `-ReleaseUrl`, `-NoPath`, `-Help`; downloads
  `ail-vX.Y.Z-windows-x86_64.zip`, verifies `SHA256SUMS` using .NET `SHA256` (stock PS 5.1 in the test VM lacked
  `Get-FileHash`), extracts with .NET `ZipFile` (also avoids missing `Expand-Archive`), installs atomically to
  `%LOCALAPPDATA%\ail\bin\ail.exe`, verifies `ail.exe --version` and updates the user PATH (unless `-NoPath`).
  Tested with real Windows PowerShell interop: `-Help`, `-Local`, simulated release zip+checksums via `file://`,
  and tampered `-Sha256` rejection; release workflow now attaches both `install.sh` and `install.ps1`.

### Renamed command and file extension to `ail` / `.ail`
- Dropped the legacy "2" suffix across user-facing naming: Cargo package/binary is `ail` (`ail --version` prints
  `ail 0.1.0`), default source extension is `.ail` (`main.ail`/`mod.ail`/`lib.ail` module lookup,
  `with_extension("ail")`, `.ail` standard modules/examples/fixtures), package manifest is `ail.json`,
  environment variables are `AIL_*` (`AIL_PATH`, `AIL_SANDBOX`, `AIL_TRACE`, `AIL_REGISTRY`, `AIL_CACHE_DIR`,
  crypto/CPU toggles, etc.), AOT runtime crate is `ailrt`, cache/temp prefixes are `ail*`.
- Renamed `std/*.ail2` → `std/*.ail`, `examples/**/*.ail2` → `.ail` (including `examples/migrations/ail/`),
  updated all tests, docs, examples, bench/experiment scripts, GitHub workflows and installed command;
  historical naming in changelog/docs/results was scrubbed as well. Fixed the only length-sensitive
  occurrence after bulk replacement (tar ustar field must stay 4 bytes: `b"ail\0"`), adjusted a map-pattern
  test literal to avoid regenerating the old string, and relaxed test certificate CN assertions to match
  the existing fixture certificates (whose encoded CNs are still `ail2 ...` bytes). Full suite:
  16 unit + 161 integration + 3 portable green.

### Interface embedding and composition
- Go-style interface embedding: `interface{Reader, Writer}` / mixed `interface{ReadWriter, close: fn() => bool, read: fn() => string}`.
  AST `InterfaceMember::{Field, Embed}`, parser accepts bare type names beside `name: fn(...) => ...`;
  `resolve_type_expr` flattens embedded interfaces recursively into the field union: embedded names
  must resolve to another interface (non-interface -> `E_STATIC`), same-name fields with equal contracts
  merge (including explicit+embedded duplicates), conflicting contracts / cycles -> `E_STATIC`; checked
  for unused type aliases too. No method promotion, default implementation, or behavior inheritance;
  interface values remain plain maps and runtime/AOT consume the same flattened flat contract.
- New integration test `interface_embedding_flattens_and_composes_fields_interp_and_aot`: multi-level
  embedding, duplicate field merge, explicit+embedded mix, value satisfying base interface, nested
  record field, typed param using embedded interface, runtime missing embedded field `E_TYPE`, 7 static
  error cases (non-interface embed, unknown, conflict, two cycles, non-fn field, missing field) and
  dynamic non-fn embedded field `E_CONTRACT` interp+AOT parity → integration 161. Also fixed the
  formatter so zero-argument lambdas emit parseable `fn() => ...` instead of invalid `() => ...`
  (round-trip regression assertion added to the embedding test). Docs updated in `docs/BNF.md`,
  `docs/AI_MANUAL.md`, `docs/AI_PROMPT.md`, `docs/AI_CORE.md`, `README.md`.

### Function contracts and structural interfaces
- New type syntax `fn(T1, T2) => R` and `interface{field: fn(...) => ...}` (Go-like structural contracts,
  no classes/inheritance/generics/methods): `interface{...}` is equivalent to a `record{...}` whose
  fields must resolve to function types (non-function field -> `E_STATIC`, including unused type aliases);
  interface values are plain maps, extra fields allowed, called with `h["field"](args)`.
- Parser/AST/alias resolution (`TypeExpr::Fn`, `TypeExpr::Interface`), runtime `matches` (lambda arity,
  builtin arity, AOT/native lambda arity recorded on `NativeFn`), static compatibility/shape/call checks
  (`contract_compat`, `contract_shape_check`, `infer_type_of` lambdas, call arity/arg-kind checks through
  `f(...)`, `h["field"](...)`), AOT `type_code`+`Value::native_lambda` parity; `ail check` rejects wrong
  lambda arity/param/return, missing/wrong interface fields, wrong call arity/argument kinds; runtime
  mismatch -> `E_CONTRACT`, annotated lambda param mismatch -> `E_TYPE`.
- New integration tests `function_contracts_and_structural_interfaces_work_in_interp_and_aot` and
  `function_and_interface_contracts_static_and_runtime_errors` (12 static + 4 runtime error cases,
  interp + AOT parity) → integration 160. Docs updated in `docs/BNF.md`, `docs/AI_MANUAL.md`,
  `docs/AI_PROMPT.md`, `docs/AI_CORE.md`, `README.md`; builtin count unchanged (358).

### AI availability evaluation v7, internal crypto hardening and final closeout
- New `experiment/eval_v7.py` (8 tasks: FFI, AAC/video media, system signals+watcher, extended GUI
  widgets/local state, tensor autograd fit, local HTTPS with `ca_file`, weighted-graph Dijkstra, 3-file
  multi-file project) with deterministic local verifiers and `--selftest` reference solutions (8/8 pass).
  Real run with `deepseek-flash` and `kimi-k2.7-code` (up to 3 repair attempts, real `ail run` feedback):
  **12/16 passed** (first-attempt 6/16) — deepseek-flash 7/8, kimi-k2.7-code 5/8. Failures recorded
  honestly in `experiment/RESULTS_V7.md` / `experiment/eval_v7_results.json` (GUI fixed-arity
  `gui_dispatch` calls failed for both models; kimi also missed system/tensor programs). No keys printed.
- Internal crypto malformed-input / fuzz hardening (no external audit; gap #17 remains an external
  pre-release item): `x25519(priv, peer)` now rejects low-order peer keys producing the all-zero shared
  secret (`E_CRYPTO`, matching TLS ECDHE checks); `aes_gcm_decrypt` rejects >1 MiB nonces like encrypt;
  new `crypto_malformed_inputs_and_tls_garbage_return_structured_errors` runs ~2000 deterministic
  malformed crypto inputs (AES-GCM/CBC, ChaCha20/Poly1305, X25519, Ed25519, ECDSA P-256/P-521, RSA,
  hex/base64) plus a local TCP server sending malformed TLS records to `http_get` and asserts structured
  `E_*` errors / no panics; interp+AOT parity.
- Added `docs/AI_MANUAL.md` (task-oriented AI manual): reading order/prompt recipe, plan-graph mental
  model, syntax/loop/arity/ordering rules, error/debug workflow, 10 verified complete recipes (JSON/file,
  HTTP server+retry, SQLite seq, multi-file modules, channel/task, FFI, WAV audio, GUI state/HTML/a11y,
  tensor autograd, local HTTPS), core builtin/module API index by task, and the common failure table from
  eval v4–v7; all recipes checked with `ail check` + `ail run`. Linked from `AI_PROMPT.md`, `README.md`,
  `STDLIB.md`, `AI_CORE.md`; fixed the stale token-count note in `AI_PROMPT.md`.
- Repository/workspace cleanup (no functional change): extended `.gitignore` for `__pycache__/`, `*.pyc`
  and `bench/native/native_c`/`native_rust`; untracked the historical pyc, removed compiled benchmark
  binaries (sources kept) and unreferenced one-off experiment outputs (kept all scripts, RESULTS files and
  JSONs referenced by docs); removed ~100 GB of `/tmp` test/scratch directories, stopped orphaned fixture /
  Xvfb / weston test processes, and removed the `C:\ailwin` scratch directory after preserving
  `ail.exe`, `libffi-8.dll`, `native_driver.ps1` and `accept.ps1` in `/mnt/d/test/wow`.
- Final documentation/gap checklist closeout: corrected stale entries (TLS 1.0/1.1 already done,
  DataFrame/autodiff/stdlib done, error registry 70 codes, builtin count 358), recorded Step 6 status
  and remaining external/deferred items are summarized in `docs/ROADMAP.md`.

### ML tensor graph + interpreter register-loop performance
- New `std/tensor.ail` (embedded as `STD_TENSOR`, loaded with `use "std/tensor" as t`): pure-AIL CPU
  tensor graph with `{kind, shape, data}` leaves/ops, elementwise add/sub/mul/div (last-dim and scalar
  broadcasting), neg/scale, 2-D matmul/transpose/reshape, relu/sigmoid/tanh, row softmax, layernorm,
  sum/mean/MSE/softmax-cross-entropy, reverse-mode `tensor_backward` with exact gradients for every op,
  `tensor_sgd` and bias-corrected Adam (`tensor_adam_init`/`tensor_adam_step`), constructors
  (`tensor`, `tensor_var`, `tensor_zeros/ones/full/arange/rand`) and `tensor_opencl_probe()` which
  dlopens libOpenCL and queries `clGetPlatformIDs`/`clGetDeviceIDs`, returning
  `{available, backend, platforms, devices, reason}` with CPU fallback (`E_ML` on invalid shapes/data).
  XOR MLP trains to loss < 0.002 in 250 Adam steps; linear regression converges with SGD; all gradients
  match finite differences (< 1e-8 max error). OpenCL kernels are intentionally not used (CPU path only;
  local OpenCL has no devices/ICD, probe reports `available:false`, CPU fallback).
- Interpreter register-loop tuning (`src/eval.rs`): `lexec`, `eval_num_expr` and the tight-loop state
  update no longer zero 16/32/512-byte operand stacks each condition/body evaluation (MaybeUninit with
  explicit write-before-read), and `eval_num_expr` now runs checked i64 arithmetic instead of i128 +
  range checks (same overflow/`% 0`/`i64::MIN % -1` fallback semantics). Measured median 7 runs
  (`bench/loop_bench.py --bin ... --runs 7`): tuple state 1e6 `27.84→20.07 ms` (-28%), nested int
  200k `7.63→6.06 ms` (-21%), `when` bind body `8.19→6.71 ms` (-18%), `vec_push` 200k
  `24.45→20.81 ms` (-15%), nested mixed/skeptical noise; AOT reference tuple 8.32 ms, nested int 3.73 ms.
  Tensor XOR 250-step training 275.6 ms interp vs 57.7 ms AOT (identical loss).
- Tests: new `tensor_graph_autograd_optimizers_and_opencl_probe_interp_and_aot` (interp+AOT parity,
  numeric gradient checks, XOR/regression, optimizer state, OpenCL probe shape, E_ML error paths);
  `bench/loop_bench.py` reproducible before/AOT comparison.

### GUI desktop: Wayland + Cocoa backends, client local state, expanded widgets
- `std/gui.ail` adds new widget constructors and rendering for `gui_select`, `gui_textarea`,
  `gui_radio`, `gui_tabs`, `gui_modal`, `gui_tooltip` across HTML, `gui_render_text`, accessibility tree
  and the shared native layout (`_g_x11_walk`, used by X11/Win32/Wayland): select options accept strings or
  `{value,label}` maps, tabs render headers + active panel, modal has overlay/close action and closed
  placeholder, a11y exposes combobox/textbox(multiline)/radio/tablist/dialog/tooltip roles.
- HTML client local-state fidelity: inputs/selects/textareas/radios/sliders carry `data-gui-key`;
  `guiSnap`/`guiRestore` capture focus, selection range, values/checked state and scroll positions before
  `/event`, restore them after innerHTML replacement, post `local` in the event JSON and expose
  `window.guiState`. JS binding supports `data-value` payloads (tabs), radios, select/textarea.
- Wayland native backend (`gui_native_run` backend `"wayland"`): raw FFI to libwayland-client implementing
  wl_registry/wl_compositor/wl_shm/wl_surface/wl_seat/wl_pointer/wl_keyboard plus constructed xdg-shell
  v1 interface descriptors (xdg_wm_base/xdg_surface/xdg_toplevel), memfd SHM XRGB8888 software framebuffer
  drawn from the shared rect/text layout, configure/ack/attach/damage/commit flow, pointer clicks mapped
  to widget actions, Esc/toplevel close, 10ms poll event loop and full cleanup. Auto-selects Wayland when
  `WAYLAND_DISPLAY` is set without `DISPLAY` (explicit `backend:"wayland"` always); requires
  `libwayland-client.so.0`. Verified under `weston --backend=x11 --shell=kiosk` inside Xvfb with xdotool
  real clicks: new `gui_wayland_native_window_handles_clicks_interp_and_aot` passes interp and AOT
  (button count=1, checkbox flag=true, Esc closes).
- macOS Cocoa backend (`backend:"cocoa"`/auto on macOS): pure Objective-C runtime FFI via libobjc +
  AppKit (`objc_getClass`, `sel_registerName`, `objc_msgSend` per-signature, `objc_allocateClassPair`,
  `class_addMethod` for `drawRect:`/`mouseDown:`/`keyDown:`, `NSRectFill`, manual
  `nextEventMatchingMask:untilDate:inMode:dequeue:` pumping, Esc keyCode 53). Local Linux validation is
  static (`ail check` + source wiring assertions + non-macOS clean E_GUI fallback); requires macOS/CI
  runtime validation.
- Tests: `gui_extended_widgets_local_state_and_cocoa_wiring` (interp+AOT parity, HTML/text/a11y/local
  state/Cocoa wiring) and `gui_wayland_native_window_handles_clicks_interp_and_aot`; existing X11/Win32
  tests remain green. Auto-select priority Win32 → Cocoa → Wayland(no DISPLAY) → X11 keeps X11 tests working
  in environments with an ambient `WAYLAND_DISPLAY`.

### Platform portability: Windows signals/daemonize/poller, macOS raw sockets, portable watcher events
- Windows signals: `SetConsoleCtrlHandler` maps `CTRL_C_EVENT`/`CTRL_BREAK_EVENT` to `SIGINT` (2) /
  `SIGBREAK` (21); `signal_subscribe` accepts `int`/`ctrl`/`break`/`ctrl_break` (other signals raise
  `E_NOTIMPL`), `signal_next` works from the shared counter table, and `signal_send` dispatches to self
  directly or uses `GenerateConsoleCtrlEvent` for another process group. C compiled/ran real Windows tests
  via WSL interoperability.
- Windows `daemonize`: default `fork:true` re-execs `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP` with
  stdin/stdout/stderr redirection (default `NUL`), `chdir`, pid_file and `AIL_DAEMON_CHILD=1`; reports
  `setsid:false`; `fork:false` applies chdir/pid_file without detaching and returns
  `forked:false, respawned:false, setsid:false`. Verified by `portable_windows_daemonize_respawn_and_fork_false`.
- Windows poller: `WSAPoll` backend (POLLRDNORM/POLLWRNORM/POLLERR/POLLHUP/POLLNVAL mapped to the existing
  in/out/err/hup events) with `RawSocket` handles; `portable_poller_tcp_ready_works_on_this_os` exercises
  empty poll, listener readiness, read/write readiness, poll_mod/poll_del/close across Linux and Windows.
- Unix-domain sockets on Windows now fail with clear `E_NOTIMPL` (Rust std Windows AF_UNIX is still
  unstable). Raw sockets added for macOS with the BSD `sockaddr_in` (`sin_len` byte) layout; Windows
  keeps `E_NOTIMPL`. `cargo check --target aarch64-apple-darwin` and `--target x86_64-pc-windows-gnu` pass.
- Portable polling watcher now pairs renames by file identity (`dev`/`ino` on Unix,
  `CreateFileW` + `GetFileInformationByHandle` volume serial + file index on Windows), emits
  `moved_from`/`moved_to`, includes `close_write` for created/modified files, and `attrib` for
  mode/readonly changes. Linux inotify path unchanged.
- Tests: `portable_polling_watch_fallback_works` extended (interp+AOT) to assert
  create/modify/close_write/attrib/delete/moved_from/moved_to; portable.rs adds watcher rename event
  and cross-platform poller tests; Windows portable suite (7 tests) passes three consecutive runs via
  WSL interop with `AIL_TEST_BIN=Z:/.../ail.exe` (poller, signals, daemonize, watcher, CLI, Win32 GUI,
  browser). Remaining Windows/macOS full-suite validation is covered by CI cross-check / macOS runner.

### Multimedia: AAC audio and video module (`std/video.ail`)
- `std/audio`: added `aac_encode(audio, opts)` / `aac_decode(bytes)` via system `ffmpeg` (runtime-probed,
  no Cargo/build dependency): M4A (default, `movflags +faststart`) or ADTS (`mux:"adts"`), bitrate
  8000..512000 (default 128000), 16-bit PCM normalized decode; uuid temp files in `temp_dir()` always
  cleaned on success and error; missing ffmpeg or bad stream -> `E_AUDIO`.
- New `std/video.ail` embedded in `main.rs` (`STD_VIDEO`): `video_probe(bytes)` (ffprobe JSON ->
  `{format, duration_ms, streams: [{index, codec_type, codec, width, height, fps, sample_rate,
  channels, duration_ms}], width, height, fps, codec}`), `video_decode(bytes, opts)` (rawvideo RGBA ->
  `{width, height, fps, duration_ms, frames: [bytes]}`; `max_frames`), `video_encode({width,height,fps,
  frames}, opts)` (rawvideo -> MP4, default libx264 with runtime fallback to mpeg4, `codec`/`container`
  options), `video_extract_audio(bytes)` (ffmpeg PCM16 WAV -> normalized audio). All temp files cleaned;
  missing ffmpeg/ffprobe or invalid streams -> `E_VIDEO`.
- Added `E_VIDEO` to `src/errors.rs` (media category, exit 13) and `fail(..., "video")` mapping; error
  registry coverage test picks it up automatically.
- Added tiny committed fixtures `tests/fixtures/sample.m4a` (1926 B) and `sample.mp4` (3568 B, 8x8
  h264 + AAC); new test `aac_audio_and_video_modules_work_in_interp_and_aot` covers encode/decode/
  probe/frames/max_frames/extract_audio/error paths and interp/AOT parity, skipping clearly when
  ffmpeg/ffprobe are unavailable.
- Docs: STDLIB audio/video rows, AI_PROMPT module list; gap checklist #9 updated.

### FFI completeness (nested structs/unions, bitfields, variadic callbacks)
- `ffi_struct(name, fields, is_union?)` now accepts an optional `is_union` boolean (no new builtin;
  total remains 358). Union layout overlays members at offset 0 with max size/alignment; map encoding
  sets any member, decoding exposes all members; arrays of nested structs/unions and pass/return by
  value work.
- Nested struct/union support: header parser recursively parses inline/named/anonymous nested bodies
  (`ffi_parse_header`), preserves `bits`, emits `kind` for structs/unions, and promotes C11 anonymous
  members into the parent field list. `FfiStruct` registers nested types with full recursive layout;
  `ffi_get`/`ffi_set`/`ffi_call`/callbacks marshal nested maps and arrays.
- Bitfields: widths are preserved as `{type, bits}` / `"int flags : 3"`; layout follows the GNU/Clang
  SysV packing rule (pack at current bit cursor, move to next naturally aligned base-type unit only
  when crossing a unit boundary), including zero-width alignment and signed sign-extension. A compiled
  C fixture asserts `sizeof`/`offsetof`, cross-unit 64-bit bitfields (`Bits64`), zero-width, signed
  bitfields, nested arrays, anonymous member promotion, and interp/AOT parity.
- Variadic callbacks: `ffi_callback("int(const char*, ...:int,int)", fn(tag, rest) => ...)` builds a
  libffi closure with an explicit typed vararg tail; the AIL callback receives fixed args plus a list
  of decoded vararg values. Untyped `...` is rejected with `E_FFI` (libffi closures cannot discover
  unknown varargs). C fixture calls a real `int (*)(const char*, ...)` variadic callback; interp/AOT
  parity covered.
- New integration test `ffi_nested_structs_unions_and_bitfields_match_c_layout`; all existing FFI tests
  remain green (`cargo test --release`: 152 passed + 1 timing flake `daemonize...` passes isolated).

### Release workflow and documentation closeout
- Added `.github/workflows/release.yml`: pushing a `v*` tag builds release binaries on
  ubuntu-latest / windows-latest / macos-latest, packages `ail-<tag>-<platform>.tar.gz` (`.zip` on
  Windows), uploads artifacts, computes `SHA256SUMS`, and creates a GitHub Release with `gh` (no signing
  or notarization; only official actions + preinstalled `gh`).
- README updated with release artifacts, all new `ail build` options (`--opt-level`/`--fast`,
  `--target`, `--gui`/`--windows-subsystem`, `--icon`, `--emit-rs`), `ail errors`, large-plan compile
  benchmark numbers (-61% warm), current test counts, and an accurate status section (package registry and
  hole resolver are implemented; remaining gaps link to the gap checklist). TOOLING/BENCH verified against
  the implemented flags and measurements; gap checklist updated with the codegen split, build packaging,
  error registry, and release workflow.
- Final verification: `cargo build --release` and `cargo test --release` (16 bin unit + 152 integration +
  2 portable) green; the 2,794-line Win32 GUI `auto.ail` cross-built in one step with the new CLI
  (`--target x86_64-pc-windows-gnu --gui --icon auto.ico --opt-level 3`) in 48.5 s wall to a 16,690,117 B
  PE with `Subsystem=2` and `.rsrc` 0x8580 (previous wrapper flow needed 76+ s cold); generated Rust has
  213 `fn node_`/`fn layer_` definitions.

### Error-code registry (`src/errors.rs`, `ail errors`)
- New `src/errors.rs` static registry `ErrorInfo { code, exit_code, category, summary }` covering all
  70 `E_*` codes emitted by `src/*.rs` and `std/*.ail` (categories: core/io/toolchain/sandbox/ffi/net/
  crypto/data/protocol/math/media/ui/system). `AilError::exit_code()` now looks up this table (fallback
  13; E_VERIFY/E_CONTRACT=10, E_STATIC/E_EFFECT=15, E_DEBUG=5 preserved). `codegen::runtime_source()`
  embeds the module in the AOT runtime so interpreter and AOT exit codes match.
- New CLI `ail errors [--json] [CODE...]`: aligned human table or JSON array of
  `{code, exit_code, category, summary}`; exact-code filters, unknown filter is `E_ARGS`; exits 0.
- New integration test `error_code_registry_covers_sources_and_matches_exit_codes` scans every
  `E_*` literal in `src/*.rs` (except `errors.rs`) and `std/*.ail`, asserts complete registration,
  checks human/JSON output and unknown-filter E_ARGS, and verifies interp/AOT E_VERIFY exit 10 with
  identical error JSON, E_STATIC exit 15 and parse exit 13.
- Docs updated (TOOLING.md error-code section, STDLIB.md, AI_PROMPT.md, gap checklist item 19).

### AOT build packaging options (`--opt-level`, `--target`, `--gui`, `--icon`, `--emit-rs`)
- `ail build` now accepts `--opt-level N` (0..3, default 3), `--fast` (=1), `--target TRIPLE`
  (cross-compiles both runtime rlib and program; rlib cache keyed by target), `--windows-subsystem`/`--gui`
  (`-mwindows` on GNU, `/SUBSYSTEM:WINDOWS` on MSVC), `--icon FILE.ico` (ICO header validation, temp .rc,
  windres/llvm-rc probing via `AIL_WINDRES`/`x86_64-w64-mingw32-windres`/`windres`, links the resource
  object; clean `E_ARGS`/`E_AOT` errors for non-Windows targets, bad files, missing tools), and
  `--emit-rs FILE` (keeps generated Rust). Runtime rlib remains `-O`.
- `x86_64-pc-windows-gnu --gui --icon` produces a GUI-subsystem PE (`Subsystem=2`) with an embedded
  `.rsrc` section without any external wrapper; documented in README/TOOLING.
- New integration test `aot_build_options_opt_level_emit_rs_and_windows_packaging` covers opt-level
  0/1/3 and `--fast` output parity, invalid values (E_ARGS), `--emit-rs` containing `fn node_`/`fn layer_`,
  non-Windows `--gui` error, and (when target/linker/windres exist) the Windows PE subsystem + `.rsrc` check.

### AOT codegen split into per-node/per-layer functions (compile speed)
- `src/codegen.rs::generate` now emits one top-level `fn node_<i>(holes: &Holes, deps...) -> Result<Value,
  AilError>` per plan node, one `fn layer_<i>(..., &mut __trace)` per topological layer (parallel layers
  spawn closures that call `node_<i>`), and `fn group_<i>` for mutually recursive lambda groups. Dependency
  values are passed explicitly (only the prior-node variables actually referenced; `Value` clones are
  8-byte Arc/immediate). `run()` is now tiny. Trace entries, contracts, `with_line`/`with_deps`, error stack
  and parallel-layer join/error behavior are unchanged.
- Codegen simplification: `expr_code_try` elides the redundant `Ok(...)?` wrapper around pure subexpressions
  in list/map/record-literal fields and call arguments; list/map literals with >8 elements are emitted as
  sequential `Vec::push` statements instead of a single huge `vec![...]` expression (eliminates quadratic
  LLVM unwind-cleanup/ThinLTO blow-up on large aggregate nodes).
- Scheduler ordering fix (interpreter `node_deps` + AOT `topo_layers`): `ffi_define_structs` now precedes
  later nodes that use `ffi_call`/`ffi_alloc`/`ffi_set`/`ffi_get`/`ffi_free`/`ffi_struct`, since the struct
  layout registry is process-global state not represented in AIL dataflow (removes an interp/AOT race
  exposed by the FFI header test under parallel test load).
- Benchmark (`bench/compile_bench.py --helpers 120 --width 12 --runs 3`): warm AOT build 36.66 s → **14.31 s**
  (-61.0%), cold 81.49 s → 44.60 s (-45.3%); generated Rust 1,186,999 B / 2 fn → 617,012 B / 141 fn; AOT
  runtime unchanged within noise (15-run median 5.13 → 4.97 ms); output `725656` identical. Details in
  `BENCH.md`; new integration test `large_parallel_plan_codegen_split_matches_interp` covers a 16-node
  parallel layer, >8-element list/map literals, and a mutually recursive lambda pair.

### Headless browser HTML rendering and WebGL (`std/browser.ail`)
- New std module `std/browser.ail` (registered in `src/main.rs` + `E_BROWSER` category in `src/stdlib.rs`):
  `browser_path(opts?)`, `browser_dom(html, opts?) -> {dom, text, title, result}` (loopback HTTP page +
  injected bridge script, `window.__ail_result` capture, headless Edge/Chrome/Chromium),
  `browser_screenshot(html, opts?) -> PNG bytes` (waits for detached launcher child output, validates PNG
  signature) and `browser_webgl_info(opts?)` (real WebGL context, clear `#0080ff`, `gl.readPixels`).
- Verified on the Windows host with Microsoft Edge: DOM title/result/visible text (`JS 120x60`), 240x160
  screenshot decoded by `std/image` showing red CSS box on green background, WebGL 1.0
  `{ok:true, pixel:[0,128,255,255], version:"WebGL 1.0 (OpenGL ES 2.0 Chromium)"}`; added Windows-only
  `portable_browser_html_and_webgl_work` in `tests/portable.rs`.
- Docs updated (`STDLIB.md`, `AI_PROMPT.md`, `TOOLING.md`); Wayland and Cocoa native window backends remain
  unimplemented, but browser HTML rendering and WebGL are now implemented and tested.

### Windows libffi loading + Win32 native GUI backend (real Windows click test)
- Windows FFI: `src/stdlib.rs` now loads `libffi-8.dll` on Windows (candidates from `AIL_LIBFFI`,
  `ProgramFiles`/`ProgramFiles(x86)` Git paths, `C:\msys64\...`), resolves symbols via `GetProcAddress`, and
  probes the default Windows libffi ABI, enabling `ffi_call` (mixed/struct args), `ffi_struct` and
  `ffi_callback` on Windows instead of returning unsupported.
- `std/gui.ail`: new Win32 backend (`_g_win32_run`, `_g_win32_draw`) using user32/gdi32 FFI:
  `RegisterClassA`/`CreateWindowExA`, `PeekMessageA`/`TranslateMessageA`/`DispatchMessageA` loop,
  `WNDPROC` callback for `WM_LBUTTONDOWN`/`WM_KEYDOWN` Esc/`WM_CLOSE`/`WM_PAINT`, GDI `FillRect`/`TextOutA`
  drawing from the same layout ops as X11, hit-test dispatch to `gui_dispatch`; `gui_native_run` auto-selects
  Win32 on Windows / X11 elsewhere (`backend` opt overrides).
- Verified on the real Windows host via WSL interop: `ail.exe run` opened an `Ail2Native` window, PowerShell
  `FindWindowA` + `PostMessageA` clicked Increment/checkbox, final state `{count:1, flag:true}`; added
  Windows-only `portable_gui_win32_native_window_handles_clicks` in `tests/portable.rs` using FindWindowA/
  PostMessageA directly (clicks + Esc close).

### Lossy audio: Ogg Vorbis encode/decode (libsndfile virtual I/O FFI)
- `std/audio.ail`: `vorbis_encode(audio) -> bytes` and `vorbis_decode(bytes) -> audio` via libsndfile's
  `sf_open_virtual` with AIL FFI callbacks (get_filelen/seek/read/write/tell) and C-memory state; mono/stereo,
  in-memory encode/decode without temp files, `E_AUDIO` on missing library/invalid data.
- Verified with `ffprobe` (codec_name=vorbis, 0.2 s exact duration for 48 kHz mono/stereo) and an ffmpeg-generated
  44.1 kHz stereo fixture (`tests/fixtures/audio_vorbis.ogg`, 22050 frames); integrated into
  `wav_audio_module_works_in_interp_and_aot` (mono/stereo/external/E_AUDIO, interp + AOT parity).

### Lossy audio: Ogg Opus encode/decode (libopus FFI + pure-AIL Ogg)
- `std/audio.ail`: `opus_encode(audio) -> bytes` (resamples to 48 kHz, 20 ms 960-sample frames, mono/stereo,
  libopus encoder, Ogg pages with CRC-32, OpusHead/OpusTags, per-page granule positions and end trimming) and
  `opus_decode(bytes) -> audio` (pure-AIL Ogg page/packet parser with lacing and continued packets, OpusHead
  pre-skip/original rate, libopus decoder, granule end trim, resample back to original rate).
- Verified with `ffprobe`/`ffmpeg` (exact 0.2 s duration and 9600 samples for a 48 kHz tone) and decoding an
  ffmpeg/libopus stereo fixture (`tests/fixtures/audio_opus.opus`, 24000 samples); integrated into
  `wav_audio_module_works_in_interp_and_aot` (mono/stereo/external/E_AUDIO paths, interp + AOT parity).

### Lossy audio: MP3 encode/decode (libmp3lame + libmpg123 FFI)
- `std/audio.ail`: `mp3_encode(audio) -> bytes` (mono/stereo, quality 3, adaptive 32/64/128 kbps by rate,
  chunked 1152-frame encoding, LAME gapless info frame written at stream start so decoders trim delay/padding)
  and `mp3_decode(bytes) -> audio` (libmpg123 feed/read loop, S16LE/BE detection, normalized float samples,
  `E_AUDIO` on missing libs / invalid stream / unsupported encoding).
- Verified with `ffprobe` (codec_name=mp3, sample rates/channels/gapless duration) and integrated into
  `wav_audio_module_works_in_interp_and_aot` with mono 440 Hz and stereo tones, RMS/peak/rate/channel/length
  assertions and E_AUDIO paths (interp + AOT parity).

### Map-state loop_while register fast paths (interp + AOT)
- Fixed-shape scalar-int map `loop_while` states (`{i: 0, sum: 0}`) now compile once to i128 register
  programs in both the interpreter (`try_lw_fast_map`) and AOT inline loops (`__lwv0..` slots keyed by
  map field; top-level `let` chains become `__lwlN` per-iteration registers). Pure fast path bails to the
  generic loop on key/shape/type/overflow mismatch.
- 2M-iteration 5-field map loop: interp 1.05 s → 0.10 s, AOT 0.37 s → 0.027 s; with two body `let`s:
  0.074 s interp / 0.014 s AOT. `loop_while_nested_and_affine_register_fast_paths` extended with exact
  map-state results, `when` fallback, non-int map fallback and interp/AOT parity.

### Optional OS-level sandbox isolation (Landlock + seccomp)
- New policy key `os: true` (alias `os_isolation`): on Linux, `sandbox_install` additionally installs
  a Landlock filesystem ruleset derived from the read/write/exec allowlists (plus minimal loader/libc
  read paths) and a seccomp-BPF filter that returns `EPERM` for privileged syscalls (`mount`, `ptrace`,
  `unshare`, `bpf`, `kexec*`, `io_uring*`, ...) and all socket syscalls when `net` is denied. This blocks
  FFI/syscall escapes that bypass the in-process capability checks.
- `sandbox_get()` reports `os`; active sandbox merges reject disabling OS isolation with `E_SANDBOX` and
  require boolean values (`E_TYPE`). Non-Linux platforms report `E_SANDBOX` (unsupported) instead of
  silently skipping. AOT runtime embeds the same module (`src/sandbox_os.rs` via codegen).
- New integration test `sandbox_os_isolation_landlock_seccomp_works_in_interp_and_aot` verifies allowed
  read/write/exec, FFI `open` denial outside the allowlist, `unshare`/`socket` EPERM, monotonic `os`
  rejection, and interp/AOT parity.

### BMP RLE4 and PNG RGBA16 encoders
- `bmp_encode_rle4(im)` (4-bit palette RLE4 absolute rows, <=16 colors, 16-entry palette, EOL/EOB; PIL-readable
  and exact via `bmp_decode`) and `png_encode_rgba16(im)` (color type 6, 16-bit big-endian channels, exact
  roundtrip through `png_decode` high-byte downconversion); `image_encode` aliases `bmp_rle4` / `png_rgba16`.
- Image integration test extended with exact pixel/header assertions; PIL interop verified.

### AI eval v6 v4-pro run
- Ran `deepseek-v4-pro` on the four v6 module tasks: m1_dataframe and m2_autodiff passed first attempt;
  m3_audio/m4_image failed with no report (each attempt hit the 8192 completion-token cap, 24576 tokens over
  3 attempts). Recorded in `experiment/eval_v6_v4pro.json` / `.log` and `RESULTS_V6.md`.

### BMP palette/RLE8 and PNG RGB/gray/palette encoders
- `std/image.ail`: `bmp_encode8(im)` (8-bit palette BI_RGB with exact first-seen palette, DWORD row padding,
  bottom-up) and `bmp_encode_rle8(im)` (RLE8 run packets + EOL/EOB); both PIL-readable and decoded exactly by
  `bmp_decode`; `image_encode` aliases `bmp8` / `bmp_rle8`.
- PNG encoders: `png_encode_rgb(im)` (color type 2), `png_encode_gray(im)` (type 0 luminance),
  `png_encode_palette(im)` (auto 1/2/4/8-bit based on color count), `png_encode_palette_bits(im, bits)`
  (type 3, PLTE, tRNS when alpha varies, MSB-first packed rows); aliases `png_rgb`/`png_gray`/`png_palette`.
- Image integration test extended with exact roundtrip assertions for BMP8/RLE8 and PNG palette bits/RGB/gray,
  header checks, too-many-colors/invalid-bits `E_IMAGE` paths (interp + AOT); PIL interop verified.

### Portable runtime tests on Windows/macOS CI
- Added `tests/portable.rs`: OS-agnostic CLI runtime tests (`ail check`/`ail run` with
  read/write_file, parse_json, upper/trim, sha256, b64_encode, sqlite_query; `AIL_WATCH_POLL=1`
  watcher create/modify event and `watch_close`). Added CI `native-portable` matrix job on
  `windows-latest` and `macos-latest` running `cargo test --release --lib --test portable`
  (real runtime execution on those OS runners, complementing the cross-check compile job).

### GUI accessibility tree
- New `gui_accessibility(app)` in `std/gui.ail`: flat pre-order list of accessibility nodes
  `{role, name, ...}` for window/group/list/heading/statictext/button/textbox/checkbox/slider/
  progressbar/img/table/separator/presentation/document, including action, checked, value/min/max,
  disabled, image alt/src, canvas dimensions/shape count, table headers/rows. Existing GUI test extended
  with role/name/action/state assertions (interp + AOT parity).

### Native X11 window backend in `std/gui`
- New `gui_native_run(app, opts)`: opens an X11 window via libX11 FFI (`XOpenDisplay`, `XCreateSimpleWindow`,
  `XStoreName`, `XSelectInput`, `XMapWindow`, `XCreateGC`, `XFillRectangle`, `XDrawString`, `XPending`/
  `XNextEvent` event loop, `XDestroyWindow`/`XCloseDisplay`), draws the widget tree with a deterministic
  vertical/horizontal layout (heading/label/button/input/checkbox/slider/progress/table/divider/panel/hbox/
  image/canvas/html), hit-tests ButtonPress against button/checkbox action rects and calls `gui_dispatch`,
  closes on Esc/DestroyNotify or timeout, returns final app; opts `{title?, width?, height?, timeout_ms?}`;
  `E_GUI` if libX11 or DISPLAY unavailable.
- Verified under Xvfb with xdotool real clicks (button -> count=1, checkbox -> flag=true) for both interpreter
  and AOT; new integration test `gui_x11_native_window_handles_clicks` (skips if xvfb-run/xdotool absent).
  Wayland/Win32/Cocoa native backends remain future work.

### WebP decode/encode via system libwebp FFI
- `std/image.ail`: `webp_decode(bytes)` (`WebPDecodeRGBA`; lossy and lossless WebP, RGBA output),
  `webp_encode(im)` (`WebPEncodeLosslessRGBA`, lossless RGBA), library lookup across libwebp names with
  clean `E_IMAGE` if unavailable; `image_encode(..., "webp")` and `image_decode` RIFF/WEBP auto-detect.
  Uses existing AIL FFI builtins plus libc `memcpy`; FFI sandbox policy applies.
- Fixtures `tests/fixtures/webp_lossless.webp`, `webp_lossy.webp` (PIL-generated); integration test asserts
  WebP magic/roundtrip exactness and fixture decode; PIL interop verified (lossy decode identical to PIL).
  No WebP animation API; no pure-AIL fallback.

### Progressive JPEG decoding
- `std/image.ail` now decodes progressive JPEG (SOF2): multi-scan marker loop, STREAMINFO-style frame/component
  grids, interleaved/non-interleaved MCU block placement, DC first/refinement scans, AC first scans (EOB runs,
  ZRL, spectral selection) and AC refinement scans (old/new coefficient correction bits, EOB run refinement),
  restart interval handling, coefficient accumulation and final quantized IDCT assembly.
- Verified against PIL on gray/RGB/4:2:2/4:2:0 progressive fixtures and non-MCU-multiple sizes; progressive and
  baseline decodes of the same source are byte-identical (`image_diff == 0`). Existing 16x16 progressive
  fixture now decodes (max diff 2 vs source) instead of returning `E_IMAGE`. Integration test extended with
  four progressive/baseline fixture pairs (`tests/fixtures/jpeg_prog_*.jpg`, `jpeg_base_*.jpg`);
  interp+AOT parity, full suite green.

### JPEG 4:2:2 and 4:2:0 baseline encoding
- `std/image.ail` JPEG encoder refactored into `_jpeg_encode_mode(im, hs, vs)`; `jpeg_encode` stays 4:4:4,
  new `jpeg_encode422(im)` (Y 2x1, chroma 1x1) and `jpeg_encode420(im)` (Y 2x2, chroma 1x1) write correct
  SOF0 sampling factors and MCU block order with box-averaged RGB→Cb/Cr chroma; `image_encode` accepts
  `jpeg422`/`jpg422`/`jpeg420`/`jpg420`.
- Verified with PIL and own decoder on 32x24 gradient (mean abs errors 0.63/0.80/0.92 for 444/422/420) and
  existing image integration test extended with 4:2:2/4:2:0 roundtrip/dimension/size/aliases (interp + AOT).

### Rice-compressed FLAC encoder
- `flac_encode` in `std/audio.ail` now encodes compressed frames: per channel it tests fixed predictors
  (orders 0–4), computes Rice param from mean zigzag residual, estimates bits and selects the best order;
  falls back to verbatim when prediction is not smaller. Bit-packed subframe writer with unary+binary Rice
  residuals, zero-padding to byte boundary, CRC-8/CRC-16 unchanged. 400-sample 440 Hz tone: 1021 bytes vs
  1653 verbatim; 5600-sample tone: 5852 bytes vs 11264; FFmpeg and `flac_decode` decode exactly within
  16-bit quantization. Integration test bound updated (400 < encoded < 850 bytes), full suite green.

### FLAC encoder in `std/audio`
- New `flac_encode(audio) -> bytes`: writes a valid fLaC stream with STREAMINFO (min/max block size, rate,
  channels, 16-bit sample size, total samples, zero MD5), 4096-sample blocks using block-size code 7,
  UTF-8 frame numbers, independent-channel verbatim subframes, CRC-8 frame headers and CRC-16 frame footers;
  samples quantized like 16-bit WAV. Output decodes exactly through `flac_decode` (within 16-bit quantization)
  and FFmpeg; encoder is uncompressed/verbatim (no LPC/Rice prediction yet).
- Extended `flac_decode_works_in_interp_and_aot` with in-memory encode/decode roundtrip, fLaC magic/length,
  400-frame/16-bit metadata checks, max-diff bound and empty-audio `E_AUDIO` path (interp + AOT parity).

### FLAC decoding in `std/audio`
- New `flac_decode(bytes)` in `std/audio.ail`: fLaC metadata/STREAMINFO parser (sample rate, channels,
  bits per sample, total samples), frame header sync/block-size/sample-rate/channel-assignment/sample-size,
  UTF-8 frame/sample number, CRC-8 and footer consumption; subframes constant, verbatim, fixed predictor
  orders 0–4, LPC (precision, quantization shift, signed coefficients), wasted-bits unary; residual coding
  Rice and Rice2 with partition orders, escape/raw partitions and zigzag signed residuals; independent,
  left-side, right-side and mid-side stereo reconstruction; 8/12/16/20/24-bit sample normalization to
  `[-1, 1]`; returns `{rate, channels, bits_per_sample, samples}`.
- Fixtures `tests/fixtures/flac_*.flac` generated by ffmpeg (fixed/LPC/24-bit/independent/left/right/mid-side);
  integration test `flac_decode_works_in_interp_and_aot` asserts exact weighted sample checksums against the
  ffmpeg reference PCM and interp+AOT parity → integration 147.

### AI eval v6 — domain modules dataset
- Added `experiment/eval_v6_modules.py` (single-file AIL-only tasks using `std/dataframe`, `std/autodiff`,
  `std/audio`, `std/image` JPEG/GIF; validator checks report.json, WAV header and PIL-readable output;
  up to 3 repair attempts with real `ail run` feedback). Results in `experiment/eval_v6_results.json`,
  summary `experiment/RESULTS_V6.md`: 8/8 passed across `deepseek-flash` and `kimi-k2.7-code`;
  first-attempt 5/8. Reference solutions pass the same validator.

### `std/autodiff` — symbolic differentiation and SGD/Adam optimizers
- New embedded module `std/autodiff` (`STD_AUTODIFF`, `use "std/autodiff" as ad`, `fail(..., "autodiff")` →
  `E_AUTODIFF`): expression trees constructed with `ad_var`, `ad_const`, `ad_add/sub/mul/div`, `ad_neg`,
  `ad_pow(a, n)`, `ad_sin/cos/tan/exp/ln/tanh/relu/sigmoid`.
- `ad_eval(expr, env)` evaluates with variable map; `ad_diff(expr, var)` returns exact symbolic derivative
  expression (sum/product/quotient/power, trig/exp/ln/tanh/relu/sigmoid rules incl. relu subgradient op);
  `ad_grads(expr, vars, env)` / `ad_grad_vector(...)` evaluate gradients.
- Optimizers: `ad_sgd(expr, vars, env, {lr?, steps?, momentum?})` and `ad_adam(expr, vars, env, {lr?,
  steps?, beta1?, beta2?, eps?})` return `{params, value, history}` (history records post-step loss).
- New integration test `autodiff_module_works_in_interp_and_aot` (derivatives, gradients, relu/sigmoid,
  quadratic minimization to (3, -1), `E_AUTODIFF` paths, interp + AOT parity) → integration 146.

### BMP palette, 16-bit and RLE decoding
- Extended `bmp_decode` in `std/image.ail`: 1/4/8-bit palette BI_RGB (BITMAPINFOHEADER `clr_used` palette
  extraction, DWORD-aligned rows, MSB-first 1-bit and nibble 4-bit unpacking), 16-bit 5-5-5 BI_RGB, existing
  24/32-bit, and RLE8/RLE4 streams (run packets, absolute runs with odd-byte padding, delta/EOL/EOB escapes,
  bottom-up/top-down row placement). BMP encoder remains 24-bit BI_RGB.
- Fixtures `tests/fixtures/bmp_1bit.bmp`, `bmp_4bit.bmp`, `bmp_8bit.bmp`, `bmp_16bit.bmp`, `bmp_rle8.bmp`,
  `bmp_rle4.bmp`, `bmp_pil8.bmp`, `bmp_pil1.bmp`; image integration test asserts exact pixels for all
  variants (interp + AOT).

### `std/dataframe` — pure-AIL table (DataFrame) toolkit
- New embedded module `std/dataframe` (`STD_DATAFRAME`, `use "std/dataframe" as df`, `fail(..., "dataframe")` →
  `E_DATAFRAME`): table value `{columns: [...], rows: [[...]]}`.
- Constructors/conversions: `df_from_rows`, `df_from_records(records, columns | nil)` (nil infers sorted
  union of keys), `df_to_records`, `df_from_csv` (builtin `csv_parse`), `df_to_csv` (local RFC-style escaping
  for commas/quotes/newlines; round-trips quoted fields).
- Row/column ops: `df_columns`, `df_len`, `df_rows`, `df_get` (name or index), `df_col`, `df_select`,
  `df_filter` (predicate gets row map), `df_map_col`, `df_add_col`, `df_drop_col`, `df_sort` asc/desc,
  `df_head`/`df_tail`/`df_slice`, `df_value_counts`, `df_describe`.
- Relational: `df_group_agg(d, group_cols, [{col, op, as?}])` (count/sum/mean/min/max/first/last; empty
  group_cols → whole-table aggregates; groups sorted by key), `df_join(left, right, left_on, right_on,
  "inner"|"left")` (right key collapsed when names match, duplicate right columns suffixed `_right`, null
  padding for unmatched left rows).
- New integration test `dataframe_module_works_in_interp_and_aot` (all above + CSV quoting + `E_DATAFRAME`
  paths, interp + AOT parity) → integration 145.

### `std/audio` — pure-AIL PCM WAV codec and DSP toolkit
- New embedded module `std/audio` (`STD_AUDIO`, `use "std/audio" as au`, `fail(..., "audio")` → `E_AUDIO`):
  audio value `{rate, channels, samples: [float...]}` interleaved normalized [-1, 1].
- `wav_decode(bytes)`: RIFF/WAVE chunk scanner (`fmt `/`data`/skip with even pad), PCM 8/16/24/32-bit signed/unsigned
  conversion and IEEE float32 (`format: "f32"`), channel/rate/bit validation with `E_AUDIO`.
- `wav_encode(audio, bits)` / `wav_encode16(audio)`: 8/16/24/32-bit PCM writer with clipping/rounding,
  correct RIFF/fmt/data headers and byte rates (verified against Python `wave` fixtures).
- DSP: `audio_from_samples`, `audio_silence`, `audio_frames`, `audio_duration`, `audio_channel`,
  `audio_mix` (zero-pad + clip), `audio_gain`, `audio_clamp`, `audio_reverse`, `audio_trim`, `audio_concat`,
  `audio_resample` (linear interpolation), `audio_rms`, `audio_peak`, `audio_fade`, `audio_tone` (sine).
- Fixtures `tests/fixtures/audio_mono16.wav`, `audio_stereo16.wav`, `audio_mono8.wav`, `audio_mono24.wav`,
  `audio_f32.wav`; new integration test `wav_audio_module_works_in_interp_and_aot` (decode/encode/ops,
  `E_AUDIO` paths, interp + AOT parity) → integration 144.

### Baseline JPEG encoder in `std/image` (pure AIL)
- `jpeg_encode(im) -> bytes`: baseline 4:4:4 JPEG writer — SOI/DQT (quant=1, quality ~lossless)/
  DHT (standard Annex-K DC and AC tables embedded and canonical symbol→(code,len) maps built at runtime)/
  SOF0/SOS/EOI; 8-bit YCbCr conversion, forward 2D DCT (precomputed cosine matrix, separable), rounding,
  zigzag reorder, DC difference + category amplitude coding, AC run-length with ZRL/EOB, MSB-first bit
  packing, byte stuffing, edge replication padding to 8×8 MCU grid. Output decodes with PIL/libjpeg
  (verified on 16×16 quadrant and 32×24 gradient: max diff ≤2, mean error ~0.3) and with our decoder.
- `image_encode` accepts `"jpeg"`/`"jpg"`; header docs/STDLIB/AI_PROMPT updated. Integration test
  `image_linalg_stats_ml_modules_work_in_interp_and_aot` encodes the 16×16 quadrant image, checks magic,
  round-trip max diff ≤3, decoder consistency interp + AOT.

### PNG palette / low-bit / 16-bit / Adam7 interlaced decoding
- Extended `png_decode` in `std/image.ail`: color types 0 gray (bit depth 1/2/4/8/16, bit unpacking and
  0..255 scaling for <8-bit, 16-bit high-byte downconversion, `tRNS` transparent gray), 2 RGB (8/16),
  3 palette (1/2/4/8-bit palette indices + `PLTE` + per-entry `tRNS` alpha), 4 gray+alpha (8/16),
  6 RGBA (8/16); `PLTE`/`tRNS` chunk parsing; Adam7 interlace with 7 passes, per-pass row lengths/filter
  byte strides and pixel placement; row filters 0–4 continue to apply per pass. PNG encoder remains
  8-bit RGBA non-interlaced.
- Integration test `image_linalg_stats_ml_modules_work_in_interp_and_aot` now covers palette 8-bit and
  2-bit, 1-bit/2-bit gray with `tRNS`, 16-bit gray and RGBA, and ImageMagick Adam7-interlaced palette/RGBA
  fixtures (exact pixel assertions) in interp + AOT.

### Baseline JPEG decoder in `std/image` (pure AIL)
- `jpeg_decode(bytes) -> image`: pure-AIL baseline JPEG decoder — marker parser (SOI/APP/DQT/DHT/SOF0/
  SOF1/DRI/SOS/EOI), 8-bit gray or 3-component YCbCr, canonical Huffman decoding (DC predictor + AC
  run/size with ZRL/EOB), zigzag dequantization, 2D separable IDCT (precomputed cosine matrix), 4:4:4
  direct sampling and bilinear chroma upsampling for 4:2:0/4:2:2, byte-stuffing removal, DRI restart
  marker handling (byte alignment + DC predictor reset), progressive/12-bit/non-interleaved multi-scan
  rejected with clear `E_IMAGE` errors.
- `image_decode` auto-detects JPEG (`FF D8 FF`); header docs/STDLIB table/AI_PROMPT updated; fixtures
  `tests/fixtures/jpeg_gray.jpg`, `jpeg_color444.jpg`, `jpeg_color420.jpg`, `jpeg_restart.jpg`,
  `jpeg_progressive.jpg` (PIL generated).
- Integration test `image_linalg_stats_ml_modules_work_in_interp_and_aot` decodes gray/4:4:4/4:2:0/restart
  fixtures (asserts known pixels, 4:4:4 max diff ≤2 vs source, restart parity, mean error threshold for
  4:2:0, progressive E_IMAGE) in interp and AOT.

### GIF87a/89a codec in `std/image` (pure AIL)
- `gif_decode(bytes) -> image` and `gif_decode_frames(bytes) -> [{image, delay_ms, disposal}]`:
  GIF87a/89a parser (global/local color tables, graphic control extension transparency/delay/disposal,
  application/comment extension skipping, interlaced row deinterlace, LZW decoder with dynamic code sizes
  2..8-bit min code size, dictionary reset, special clear/end codes), frame compositing with disposal 0/1/2/3
  and transparent pixels retaining underlying frame pixels (initial transparent pixels carry palette RGB with
  alpha 0, matching PIL).
- `gif_encode(im) -> bytes`: exact global palette when the image has ≤256 distinct RGB colors, otherwise
  fixed 3-3-2 palette quantization; 9-bit literal LZW stream with clear codes every 250 pixels (valid GIF
  accepted by PIL) and 255-byte sub-blocks.
- `image_encode`/`image_decode`/auto-detect support `"gif"`; header docs and STDLIB table updated.
- Integration test `image_linalg_stats_ml_modules_work_in_interp_and_aot` now decodes PIL/ImageMagick
  static/transparent/interlaced/animated GIF fixtures (exact RGBA pixels and delays), round-trips encoded GIFs,
  and checks 300-color quantization (interp + AOT parity).

### AOT lambda call-stack frames (error provenance parity)
- AOT-generated lambda closures are now named native functions: top-level lambda nodes carry their node
  name, nested lambdas carry `<lambda>`, and `eval::rt::native_call` pushes `name @ outer_node` frames on
  error unwinding with the same outer plan-node context as the interpreter (thread-local outer call-node
  guard, cleared when the outermost native call returns). `attempt` error maps and uncaught JSON errors
  now report identical `stack` arrays in interp and AOT (e.g. `["inner @ caught","middle @ caught",
  "<lambda> @ caught"]`).
- Extended `structured_user_errors_data_and_call_stack_work_in_interp_and_aot` to require AOT stack
  names and the direct-fail `["f @ x"]` frame.

### Nested mixed int/float/bool `loop_while` state register fast path
- `loop_while` with fixed-shape nested rows containing int/float/bool slots (`[[0.0, 1.0], [2.0, 3.0]]`,
  `[[0, true], [2.5, false]]`, up to 4×4/12 slots, row aliases `s[k]` allowed when kinds match) now runs in
  registers in both interpreter and AOT instead of allocating nested lists per iteration.
  Interpreter: `try_lw_fast_float` detects mixed nested rows and uses flattened `NVal` slots (extended
  `neval` result buffer to 12 slots, nested indexing and row-alias body compilation, typed result rows).
  AOT: `nested_slot_kinds` accepts mixed kinds and the `NcCtx` nested template emits typed
  `i128`/`f64`/`bool` registers with per-slot kind checks, alias kind checks and typed row output.
  200k-step mixed float nested loop (+ bool/int alias loop): interpreter 104 ms → ~9 ms (~11×), AOT
  53 ms → ~1 ms (~50×); output/errors identical (integration test
  `loop_while_nested_and_affine_register_fast_paths` extended with a forced-generic parity check).

### AI availability evaluation v5 (multi-file projects) + retry-helper fix
- Added `experiment/eval_v5_projects.py`: model returns a JSON object mapping relative filenames
  to AIL source; validator writes all files and runs `ail run main.ail` (up to 3 attempts).
  Tasks: `p1_project_stats` (mathutil + stats + main modules, read numbers.txt, exact report.json)
  and `p2_project_http` (handlers module imported `as h`, `h::route(req)`, task + http_serve,
  client retry loop, JSON endpoints).
- Results (`experiment/eval_v5_results.json`, `experiment/RESULTS_V5.md`): 4/6 passed.
  deepseek-flash 2/2 (p1 attempt 3, p2 attempt 1), kimi-k2.7-code 2/2 (p1 attempt 3, p2 attempt 1),
  MiniMax-M3.1-Flash 0/2 (never produced parseable filename→source JSON). Local module imports
  (`use "x.ail"` / `as h`, `h::route`) work in multi-file projects; p1 failures were ordinary
  code repairs with clear runtime errors.
- Fixed the HTTP retry helper in `eval_v4.py`/`eval_v5_projects.py`: `loop_while` body returning
  `nil` stops the loop (returns current state), so retries now use a `0` sentinel and
  `docs/AI_PROMPT.md` calls out this convention.

### Structured user errors, error data and lambda call stacks
- `fail` extended to `fail(msg, kind | opts, data?)`: category strings keep their existing mappings,
  explicit `E_*` strings define custom codes, and `{code: "E_...", data: <json>}` (or a third
  argument) attaches JSON-serializable structured data. Custom codes are validated (1..=64 ASCII
  letters/digits/`_`/`-`, `E_` prefix or uppercase; bad code/unknown option -> `E_ARGS`).
- `AilError`/JSON errors and `attempt` maps now carry `stack` (lambda call frames, innermost first,
  named `fn @ call_node`; interpreter) and `data` (decoded payload), in addition to
  `code/msg/node/line/deps`. Top-level lambdas always get their node name in frames.
- Test `structured_user_errors_data_and_call_stack_work_in_interp_and_aot` covers custom codes,
  map/third-arg data, validation errors, legacy categories, stack names, line preservation and
  interpreter/AOT code+data parity (AOT stack frames remain empty by design). Unit 16, integration 143.

### TLS 1.0 / 1.1 legacy compatibility (client + server, ECDSA certs, mTLS)
- Pure-Rust TLS now falls back to TLS 1.1/1.0 for legacy peers on both client and server
  (`net_tls_connect`, `net_tls_accept`, HTTPS/WSS servers), using ECDHE_RSA / ECDHE_ECDSA with
  `AES_128_CBC_SHA` / `AES_256_CBC_SHA` (`0xC013/0xC014/0xC009/0xC00A`), ECDHE x25519 or
  secp256r1. Legacy versions are only chosen when TLS 1.3/1.2 are absent; modern suites stay
  preferred; RC4/3DES/RSA-key-exchange suites still fail with `E_TLS`.
- Crypto/protocol details: RFC 2246/4346 PRF (P_MD5(S1) XOR P_SHA1(S2) with secret splitting),
  MAC-then-encrypt CBC records (implicit chained IV for TLS 1.0, random explicit IV for TLS 1.1),
  unpadded AES-CBC helpers (`aes_cbc_encrypt_nopad` / `aes_cbc_decrypt_nopad`), legacy
  ServerKeyExchange / CertificateVerify signatures (RSA PKCS#1 v1.5 MD5+SHA1 raw 36-byte block or
  ECDSA SHA-1 DER), secure-renegotiation extension, optional mTLS (`client_ca` +
  `cert_file`/`key_file`), session-less ServerHello. Certificate chain/hostname verification and
  `E_TLS` errors are shared with TLS 1.2/1.3.
- Tests: unit `tls10_prf_and_key_expansion_match_gnutls_vector` (Go crypto/tls GnuTLS vector);
  integration `legacy_tls10_tls11_client_server_ecdsa_and_mtls` (fixtures
  `tests/fixtures/legacy_tls_server.py` / `legacy_tls_client.py`; interpreter + AOT client parity
  against Python TLS 1.0/1.1 servers with RSA + ECDSA certs and mTLS; Python TLS 1.0/1.1 clients
  against AIL legacy servers incl. mTLS). Unit 16, integration 142.

### AI availability evaluation v4 (new capabilities) + `gui_click` alias
- New evaluation harness `experiment/eval_v4.py` (AIL-only, up to 3 repair attempts with real
  `ail run` feedback; validator checks stdout/files/SQLite DB with Python sqlite3) covering 5 new
  capability tasks: `t8_http` (http_serve task + http_get retry loop), `t9_sqlite`
  (sqlite_batch + sqlite_query in seq), `t10_image` (std/image PNG round trip), `t11_gui`
  (std/gui state + dispatch + render), `t12_regex_csv` (re_find_all + csv_write); updated compact
  system prompt for new APIs.
- Results (18 completed cases across 4 providers, `experiment/eval_v4_all.json`,
  `experiment/RESULTS_V4.md`): 12/18 passed. deepseek-flash 4/5 (3 first-attempt),
  MiniMax-M3.1-Flash 4/5, kimi-k2.7-code 2/5, deepseek-v4-pro 2/3 (t11/t12 not run: provider too
  slow / hit 600 s harness timeout). HTTP 2/3 completed models, SQLite 3/3, image 4/4,
  regex+CSV 3/3, GUI 0/4.
- GUI failure root cause: all models called `gui_dispatch(app, action)` with 2 args; AIL lambdas
  have fixed arity (`E_ARITY: lambda expects 3 args, got 2`), and a retry with an explicit prompt
  note + 2-arg alias still failed on deepseek-flash. Added `gui_click(app, action)` convenience
  alias in `std/gui.ail` and clarified `gui_dispatch` docs/AI_PROMPT. SQLite write/read ordering
  (`seq`) remains a friction point.
- Residual: sample still small/single-program; no real multi-file project eval; model API failures
  (Kimi HTTP 400 on empty assistant retry, deepseek-v4-pro timeouts) limit coverage.

### Non-Linux main paths: Windows/macOS cross-compile fixes, portable file-watch fallback, CI cross-check
- `cargo check` now passes for `x86_64-pc-windows-gnu`, `x86_64-pc-windows-msvc` and
  `aarch64-apple-darwin` (previously Windows failed with 19 errors: Linux-only inotify watcher
  helpers/consts were not cfg-gated and leaked into non-Linux builds).
- Portable polling file watcher (`PollWatchEntry`, `POLL_WATCH_TABLE`): used on non-Linux
  platforms (and forced on Linux by `AIL_WATCH_POLL=1` for tests); snapshots the directory tree
  every 40 ms and emits `create`/`modify`/`delete` (plus recursively scanned descendants) with
  handle IDs offset by `POLL_WATCH_BASE`; Linux still uses inotify by default (mask event names,
  recursive dynamic watches unchanged). `watch_dir`/`watch_next`/`watch_close` now share one
  dispatcher for both backends.
- Cross-platform fixes: `sb_expand_home` understands `USERPROFILE` and `~\` on Windows;
  `basename`/`extension` split on both `/` and `\`; `pid_alive` uses `OpenProcess` +
  `GetExitCodeProcess` (`STILL_ACTIVE`) on Windows instead of returning E_IO.
- CI: new `cross-check` job runs the three cargo check targets on ubuntu.
- Remaining non-Linux gaps: signals, `daemonize`, raw sockets, poller (epoll/poll), raw Unix
  sockets and watch_dir inotify event granularity stay Linux/Unix-only (clear E_NOTIMPL/E_NET/E_IO
  errors); Windows/macOS binaries are compile-verified, not runtime-tested here.
- Test `portable_polling_watch_fallback_works` (AIL_WATCH_POLL=1, create/modify/delete, interp +
  AOT parity) → integration 141.

### ECDSA P-521 (secp521r1): certificates, TLS 1.2/1.3 signing/verification, ECDHE, `ecdsa_p521_verify`
- New curve arithmetic in `src/stdlib.rs`: P-521 Montgomery field (17×u32 limbs), Jacobian point
  double/add, 521-bit scalar multiplication, on-curve check, ECDSA sign/verify, public key derivation,
  and reduction modulo the 521-bit group order n (generic bitwise reduction for 66-byte scalars —
  a single conditional subtract is insufficient above 521 bits). ECDSA P-521 uses SHA-512.
- TLS: `TlsHash::Sha512`; `TlsSigAlg::EcdsaP521` (scheme 0x0603, OID 1.2.840.10045.4.3.4);
  `TlsPubKey/TlsPrivKey::EcP521` parsing from X.509 SPKI (uncompressed 133-byte point) and
  PKCS#8/SEC1 keys (66-byte scalar); server/client signing + verification (P-521 with SHA-256/384/512
  schemes as TLS 1.2 peers may negotiate); supported_groups and signature_algorithms advertise P-521.
- ECDHE secp521r1: TLS 1.2 client handles ServerKeyExchange curve 0x0019 (validates point, 66-byte
  shared secret, 133-byte ClientKeyExchange); TLS 1.2 server selects 0x0019 when the client does not
  offer x25519; TLS 1.3 server accepts P-521 key shares (133-byte client share, responds with its
  own); TLS 1.3 client sends a P-521 key share when opts `curve: "p521"` / `group` / `groups`
  (`TlsOptions.offer_p521`). Default TLS 1.3 client remains x25519.
- New builtin `ecdsa_p521_verify(x, y, msg, r, s) -> bool` (66-byte coordinates, SHA-512,
  1..66-byte r/s; `E_ARGS` on bad sizes) — builtin count 357 → 358.
- Fixtures `tests/fixtures/p521_ca.pem`, `p521_srv.pem/.key`, `p521_cli.pem/.key`; unit test updated
  (replaces the old "P-521 rejected" assertion with load/sign/verify/cert-match checks).
- Integration test `p521_certificates_curves_and_builtin_verify`: OpenSSL P-521 signature vector via
  builtin, Python TLS 1.3/1.2 servers with P-521 cert (plain + mTLS with P-521 client cert, CA
  mismatch → E_TLS), AIL P-521 server against Python clients TLS 1.3/1.2 and OpenSSL clients with
  `-groups P-521` (TLS 1.3 and 1.2), AIL TLS 1.3 client with `curve: "p521"` against OpenSSL
  `-groups P-521` server; interp + AOT parity → integration 140.

### Crypto performance: AVX2 Poly1305 + optimized SHA-512
- Poly1305 (`src/chacha.rs`): added runtime-detected AVX2 8-block implementation using 26-bit limbs
  (`_mm256_mul_epu32` on 4×u64 lanes), precomputed powers r^1..r^8, two 4-lane groups per
  128-byte iteration with `h` folded into lane 0 of the first group, one horizontal sum + carry
  reduction per 128 bytes, a 4-block group for the remaining 64..127 bytes, and the existing
  44-bit donna64 scalar path for the <64-byte tail + finalization. `AIL_NO_CHACHA_AVX2=1` forces
  scalar; outputs identical. 64 × 1 MiB: Poly1305 29–31 ms → 17–20 ms (~3.6 GB/s, ~1.6×);
  AEAD encrypt/decrypt 153–159 ms → 50–54 ms (~3× vs scalar). Unit test
  `chacha::tests::poly1305_avx2_matches_scalar` (lengths 0..8999 incl. 16/64/128 boundaries and
  RFC vector).
- SHA-512 (`src/stdlib.rs`): replaced the whole-message copy + 80-word array with direct 128-byte
  chunk processing, stack padding for the 0x80 + 128-bit length suffix (handles 111/112-byte
  boundary), a 16-word ring message schedule interleaved into 8-round unrolled groups, and all 80
  rounds unrolled via rotating macro; SHA-384 uses the same `sha512_core`. 64 × 1 MiB: 141–148 ms
  → 98–109 ms (~620–680 MB/s, ~1.4–1.5×). No x86 SHA-512 instruction exists; single-stream is
  round-latency-bound.
- Integration test `poly1305_avx2_and_sha512_vectors_match_interp_and_aot`: external expected
  Poly1305 tags for lengths 0,16,63,64,65,127,128,129,255,256,1000,5000 and SHA-512 digests for
  padding-boundary lengths 111..5000, 70 KB AEAD roundtrip, interpreter + AOT parity with and
  without `AIL_NO_CHACHA_AVX2=1` → integration 139.
- Docs: `BENCH.md` (Poly1305/SHA-512 sections + numbers), `docs/STDLIB.md` crypto notes.

### GUI/desktop: `std/gui` declarative widget + event runtime (`gui_app`, `gui_serve`)
- New pure-AIL module `std/gui.ail`: app = `gui_app(title, initial_state, view_fn, update_fn)`
  where `view_fn(state) -> node` renders a widget tree and `update_fn(state, {action, payload}) ->
  new_state` handles events; `gui_dispatch`, `gui_state`, `gui_tree`.
- Widget helpers: `gui_window`, `gui_vbox`, `gui_hbox`, `gui_panel`, `gui_label`, `gui_heading`,
  `gui_button`, `gui_input`, `gui_checkbox`, `gui_slider`, `gui_progress`, `gui_image`,
  `gui_canvas` (inline SVG rect/circle/line/polyline/text), `gui_table`, `gui_list`,
  `gui_spacer`, `gui_divider`, `gui_html`; node map options `id`, `style` (CSS map, `_`→`-`),
  `disabled`, `placeholder`, `input_type`, `alt`. HTML renderer escapes text/attrs
  (`<`/`>`/`&`/quotes).
- `gui_render(app)` fragment, `gui_render_html(app)` full document (desktop-style CSS + JS
  event runtime with `guiSend`/`guiBind` POSTing `/event` and swapping `#app`), `gui_render_text(app)`
  plain-text snapshot for headless/terminal.
- `gui_serve(app, opts)` -> `http_serve` wrapper: GET `/` full HTML, GET `/state` fragment,
  POST `/event` JSON `{action, payload}` returns `{ok: true, html}` (bad JSON → 400
  `{ok: false, error}`); `opts {host?, port?, max_requests?, timeout_ms?}`; state stored in a `cell`.
- Registered embedded module `STD_GUI` (`use "std/gui" as gui` in interp + AOT); `fail(...,
  "gui")` maps to `E_GUI` (builtin count unchanged 357).
- Test `gui_app_renders_html_text_dispatches_events_and_serves` (interp + AOT parity; headless
  render/escape/dispatch/text/disabled/error checks; HTTP server GET `/`, POST `/event` inc + bad
  JSON, GET `/state`, `served: 4` shutdown) → integration 138.

### Multimedia + data-science/ML: `std/image`, `std/linalg`, `std/stats`, `std/ml` (pure AIL)
- `std/image.ail`: 8-bit RGBA image toolkit (`{w, h, pix}`), pixel get/set/fill/crop/flip/rotate90/
  resize_nearest/grayscale/blend/diff; PNG encode/decode (non-interlaced 8-bit gray/RGB/RGBA, row
  filters 0–4 incl. Paeth, CRC32 check, zlib via builtins; validated against externally generated
  filtered PNGs), BMP 24/32-bit BI_RGB (top-down/bottom-up), PPM P6 binary; `image_encode/decode`
  with format/magic detection; `E_IMAGE` errors.
- `std/linalg.ail`: dense matrices/vectors — zeros/full/identity/diag/transpose/add/sub/scale/
  hadamard/matmul/matvec/vecmat/dot/outer/norm/distance/normalize/trace/det/solve/inverse/pow
  (Gaussian elimination with partial pivoting; singular/wrong dims → `E_LINALG`).
- `std/stats.ail`: sum/mean/median/mode/quantile/percentile/variance/stddev/covariance/
  correlation/linreg/histogram/zscore/moving_average/erf/normal_pdf/normal_cdf
  (`E_STATS` on empty/constant data).
- `std/ml.ail`: sigmoid/relu/tanh/softmax, layer_forward/mlp_forward (linear/relu/sigmoid/tanh/
  softmax), knn majority vote, logistic_fit (full-batch GD with l2), kmeans (deterministic init,
  inertia/labels), confusion_matrix; `E_ML` errors.
- Registered as embedded modules in `src/main.rs` (`STD_IMAGE`/`STD_LINALG`/`STD_STATS`/`STD_ML`),
  usable as `use "std/image" as img` etc. in interpreter and AOT; new `fail` code mappings
  `"image"→E_IMAGE`, `"linalg"→E_LINALG`, `"stats"→E_STATS`, `"ml"→E_ML` (builtin count unchanged 357).
- Test `image_linalg_stats_ml_modules_work_in_interp_and_aot` (interp + AOT parity, codec roundtrips,
  filtered PNG fixtures, image ops, matrix solve/det/inverse/pow, stats/linreg/histogram/distributions,
  knn/logistic_fit/kmeans/confusion_matrix, error paths) → integration 137.

### Sandbox / capability policy (`sandbox_set`, `sandbox_get`, `--sandbox`, `AIL_SANDBOX`)
- New builtins `sandbox_set(policy) -> status` and `sandbox_get() -> status` (count 355 → 357):
  gates filesystem read/write paths (`read`/`write`, absolute + `~` normalization, existing-ancestor
  canonicalization so `..`/symlinks cannot escape, `*`/`?` patterns), `exec` (program names/paths;
  `sh`/`sh_stream` require `sh`/`cmd` or `*`, `daemonize` requires `daemonize` or `*`), `env`
  (variable globs), `ffi` (library names/paths), `net` (host patterns with optional `:port`/`:range`,
  `raw` for raw sockets, unix paths as host) and `net_ports` (port/range list). First install is
  default-deny for absent categories; later calls tighten only (absent keeps old rule, `false`/`nil`
  denies, widening fails `E_SANDBOX cannot loosen`); unknown keys `E_ARGS`, bad types `E_TYPE`.
- Enforcement wired through eval + stdlib builtins: `read_file`/`write_file`/`read_json`/`write_json`/
  `glob`/`file_exists`/`mkdir`/`sh`/`exec`/`env`, `read_bytes*`/`write_bytes*`/`append_*`/
  `read_lines`/`list_dir`/`file_size`/`file_stat`/`remove_*`/`rename`/`copy_*`/`watch_dir`, archive
  zip/tar read/extract/create, `exec_stream`/`sh_stream`, `ffi_open`/`ffi_load_header`, SQLite
  query/exec/batch, shared-state ops, `daemonize`, `net_resolve`/`net_tcp_connect`/`net_tcp_listen`/
  `net_udp_bind`/`net_udp_send`/`net_unix_*`/`raw_socket_open`, `net_tls_connect`/`net_tls_accept`
  TLS key/cert/CA reads, `http_request`/`http_get`/`http_post`/`http_download` per redirect hop +
  proxy host and URL net checks, `http_serve`/`ws_serve` bind + TLS file reads. Denials raise
  `E_SANDBOX` with the action/target; `fail("...", "sandbox")` maps to `E_SANDBOX`.
- CLI: `ail run|build|test ... --sandbox POLICY` (inline JSON, `@file`, file path, or `strict`);
  `AIL_SANDBOX` honored by interpreter and AOT binaries; `ail build --sandbox` embeds the policy in
  the generated main and env policies can only tighten it. `POLICY` parser accepts
  `read`/`fs_read`, `write`/`fs_write`, `net`/`net_hosts`, `net_ports`, `exec`, `env`, `ffi`.
- Test `sandbox_policy_enforces_fs_net_exec_env_ffi_and_cli` (interp + AOT parity, allow/deny matrix,
  `..` traversal, tightening, loosen rejection, `E_ARGS`/`E_TYPE`, CLI inline/`strict`/`@file`/path,
  env, baked AOT policy + env tightening, `ail test --sandbox`) → integration 136.

### loop_while register fast paths: scalar affine + fixed-shape nested int lists
- Interpreter `try_lw_fast_tight` (eval.rs): scalar affine int loops (`i < B`, `i ± K`, `% m`) run as a
  direct predicate + checked-affine tight loop; flat int-list slots and fixed-shape nested int list
  states (`[[a,b],[c,d]]`, 1..4 rows × 1..4 cols, ≤12 slots, body nested literals or row aliases `s[k]`)
  are flattened into i128 registers via `FOp` stack programs with zero per-iteration allocation.
  Bool-condition compiler mirrors `compile_bool_into` (only bool-valued expressions; bare numeric
  conditions keep the existing truthiness paths); pure so overflow / `% 0` / cancellation bail out and
  the generic loop replays from the initial state with identical semantics/errors.
- AOT (`codegen.rs`): `NcCtx` gains nested indexing and a fixed-shape nested int list fast path
  (`nested_slot_kinds`), flattening nested list states into `__lwv0..` i128 registers with row-alias
  support and result reconstruction as nested lists; overflow/`%0`/non-int shape falls back to the
  generic loop.
- Measured: scalar 1e6 interp 27 ms → ~2–3 ms (AOT 1–2 ms); tuple 1e6 interp 270 → 23 ms (AOT 7 ms);
  nested 2×2 state 200k interp 77 → 5–6 ms, AOT 36 → 2–4 ms.
- New test `loop_while_nested_and_affine_register_fast_paths` (interp + AOT parity, forced-generic
  comparisons, row alias, dynamic init, float/bool fallbacks, overflow-to-f64 and `% 0` errors) →
  integration 135.

### X25519 / Ed25519 field arithmetic (5×51-bit limbs)
- Replaced the TweetNaCl-style `XGf = [i64; 16]` field with five 51-bit limbs (`[u64; 5]`, `XMASK51`,
  `u128` products, loose reduction) in `src/stdlib.rs`; rewrote `x_sel25519`/`x_pack25519`/
  `x_unpack25519`/`x_add`/`x_sub`/`x_mul`/`x_sq`/`x_inv` and updated all X25519/Ed25519 callers
  (constants `a24`, `2p` limbs, subtraction/mask fixes).
- RFC 7748 X25519 and RFC 8032 Ed25519 vectors still pass (interp + AOT). Perf (interpreter):
  x25519 500 calls 138.5 s → 18.5 s (7.5×, 37 ms/call); ed25519_verify 100 calls 105.1 s → 18.1 s
  (5.8×, 181 ms/call).

### systemd unit generation (`systemd_unit` builtin, `ail service` CLI)
- New builtin `systemd_unit(opts) -> string` (count 354 → 355): builds a `.service` unit from
  `plan` (`ExecStart="<ail>" run "<plan>"`), `binary`, or raw `command`; supports `args`
  (quoted/escaped: whitespace -> double quotes, `%` -> `%%`, `$` -> `$$`), `name`, `description`,
  `after`, `wanted_by`, `workdir`, `user`, `group`, `env` (sorted `Environment="K=V"`),
  `env_file`, `type`, `restart`, `restart_sec`.
- New CLI `ail service <plan.ail|binary> [--name N] [--user|--system] [--dir DIR]
  [--workdir DIR] [--env K=V]... [--restart MODE] [--print] [--reload] [--now]` writes the unit to
  `~/.config/systemd/user` / `/etc/systemd/system` (or `--dir`), `--print` prints without writing,
  `--reload`/`--now` invoke `systemctl` and report `reloaded`/`reload_error`/`started`/`start_error`
  in the JSON output.
- Test `systemd_unit_generation_and_service_cli` (interp + AOT parity, CLI write/print/binary
  target/error paths/reload) → integration 134.

### HTTP proxy, `std/tcp_server` concurrent TCP server framework, packet codecs + raw sockets
- HTTP client proxy support in `http_request`/`http_get`/`http_post`/`http_download`:
  `proxy: "http://[user:pass@]host:port"` (plain HTTP uses absolute-form requests, HTTPS uses a
  `CONNECT` tunnel + TLS, `user:pass` adds `Proxy-Authorization: Basic ...`), `proxy: false`
  disables; when omitted, `HTTP_PROXY`/`https_proxy`/`ALL_PROXY`/`NO_PROXY` env vars are honored
  (NO_PROXY supports `*`, host/domain suffixes, optional `:port`). SOCKS/https proxies fail with a
  clear `E_HTTP`.
- New self-hosted module `std/tcp_server` (`use "std/tcp_server"`):
  `tcp_serve(port, handler, opts?) -> {host, port, connections, errors, last_error, stopped}` —
  per-connection `task(handler(conn))`, handler errors caught/counted, connection closed after
  handler, `max_connections`, `timeout_ms`, `max_workers` backpressure (oldest task awaited);
  available in interpreter and AOT.
- 11 new builtins (count 343 → 354): `checksum16`, `ipv4_packet_build`/`ipv4_packet_parse`,
  `udp_packet_build`/`udp_packet_parse`, `icmp_echo_build`/`icmp_packet_parse` (pure-Rust packet
  codecs with checksum validation) and Linux raw sockets `raw_socket_open`/`raw_send_to`/
  `raw_recv_from`/`raw_close` (permission errors surface as `E_NET ... permission denied (raw
  sockets need root or CAP_NET_RAW)`; non-Linux `E_NOTIMPL`).
- Fixture `tests/fixtures/proxy_fake.py` (absolute-form responder + CONNECT tunneler + optional
  Basic auth). New tests: `http_proxy_absolute_connect_auth_env_and_no_proxy`,
  `tcp_serve_framework_errors_workers_and_aot_parity`, `packet_codecs_and_raw_socket_support`
  (all interp + AOT parity) → integration 133.

### Cross-process shared state (`shared_state_*`, SQLite-backed, file-locked)
- 8 new builtins (count 335 → 343): `shared_state_get(path, key)`,
  `shared_state_set(path, key, value) -> {key, prev, created}`,
  `shared_state_delete(path, key) -> bool`,
  `shared_state_update(path, key, default, fn(old) => new) -> {key, prev, value}`,
  `shared_state_incr(path, key, delta?) -> number`,
  `shared_state_list(path, prefix?) -> map`,
  `shared_state_tx(path, fn(state) => ?) -> {result, written, keys}` and
  `shared_state_wait(path, key, fn(value) => bool, timeout_ms) -> {ok, value, waited_ms}`.
- Storage: SQLite database (`shared_kv(k TEXT PRIMARY KEY, v TEXT NOT NULL)`, values JSON),
  serialized by an OS file lock on `<path>.lock`; commits write
  `<path>.tmp.<pid>.<seq>` + atomic rename. Same-thread reentrant access inside a `tx`
  callback raises `E_DB` instead of deadlocking. Works in interpreter and AOT.
- Test `cross_process_shared_state_sqlite_is_atomic_and_locked`: sequential basic ops,
  SQLite file-header check, interp/AOT parity, 4 concurrent processes (20 increments +
  10 transactions each) landing exactly on 80/40, cross-process `wait` success and
  timeout, reentrant-tx error → integration 130.

### Static checks v7: inferred callback parameter types, richer `get`/`when` kinds
- Unannotated callback lambdas receive parameter types from the call context:
  `map`/`filter`/`flat_map`/`any`/`all`/`find`/`find_index`/`sort_by`/`count` (first parameter =
  source list element type), `fold`/`fold_while` (accumulator = init type, element = list
  element type), `loop_while` (both lambdas = state type); explicit annotations override hints.
  `when` dead-arm checks, `get` lookups and `map` result element kinds now work inside such bodies.
- `get(m, k)` / `get_or(m, k, d)` infer value types for any key expression via `map<string, V>`
  contracts, by literal key through `record{...}` contracts and map literals, through
  `put`/`merge`, and through nested `get(get(m, k1), k2)`; `get_or` falls back to the default's
  type. `when` joins arm-body kinds. `find_index` inferred as number.
- New test `static_checks_v7_lambda_param_hints_and_get_inference` (7 negative E_STATIC cases +
  positive interp/AOT parity) → integration 129.

### AOT compiler fuzz test (random plans interp vs AOT parity)
- New integration test `aot_compiler_fuzz_random_plans_match_interp`: deterministic LCG
  generator produces 64 random plans (6–8 nodes each) mixing int/str/bool/list/map
  expressions: arithmetic, comparisons, boolean logic, strings
  (`upper`/`lower`/`trim`/`replace`/`join`), `when` with literal arms + guard + binding,
  `let`, typed lambda params (`fn(x: number) => ...`), `loop_while` (progressing steps),
  `fold_while` (`continue`/`stop`), `map`/`filter`/`fold`/`sort`/`uniq`/`rev`/`slice`/
  `flat_map`, `put`/`merge`, and prints `json(...)` of the last node. For every seed the
  interpreter run and the AOT-built binary must produce identical stdout and exit 0.
- Integration count 127 → 128.

### Remote package registry support (`ail add` URL / registry), `ail pack`
- `ail add <alias> <source> [--sha256 HEX] [--registry URL]` now accepts:
  local file/dir (unchanged), `http(s)://` URL to a `.zip` / `.tar` / `.tar.gz`
  archive or single `.ail`, and registry names `pkg` / `pkg@version` resolved
  through `<registry>/<pkg>/<latest|version>.json`
  (`{name, version, url, sha256?, entry?}`, relative `url` under
  `<registry>/<pkg>/`). Registry base from `--registry`, `ail.json` `"registry"`,
  or `AIL_REGISTRY`. SHA-256 verified (flag/registry must agree), archives
  extracted with the builtin `zip_extract`/`tar_extract` via `stdlib::dispatch`,
  entry auto-detected (shallowest `main.ail`/`lib.ail` or single `.ail`).
- New `ail pack [out.zip] [dir]` builds a package archive (`ail.json` + `*.ail`,
  skipping `vendor/`, `target/`, `.git/`, hidden dirs; default
  `<name>-<version>.zip`) using the builtin `zip_create`.
- Test: `package_registry_pack_and_remote_add_work` (pack → sha256 → fake
  HTTP registry via `python3 -m http.server` → add by URL + by registry
  `@version` / latest / manifest registry / `AIL_REGISTRY` → `use` in a consumer
  plan; sha256 mismatch, missing registry and 404 failures) → integration 127.

### AMQP 0-9-1 and Kafka client modules, `crc32` builtin
- **New module `std/amqp.ail`** (AIL-written AMQP 0-9-1 / RabbitMQ wire protocol over `net_*` + TLS):
  handshake (PLAIN auth, Tune, Open, channel 1), field tables (nil/bool/int/double/string/bytes/list/map),
  content properties, `amqp_queue_declare/bind`, `amqp_exchange_declare` (direct/fanout/topic),
  `amqp_basic_publish` (4096-byte body chunking), `amqp_basic_get`, `amqp_basic_consume` +
  `amqp_read_delivery`, `amqp_basic_ack`/`nack`, `amqp_basic_qos`, `amqp_queue_purge/delete`, `amqp_close`.
  Broker Close frames acknowledged and raised as `E_AMQP`. Fixture: `tests/fixtures/amqp_fake.py`.
- **New module `std/kafka.ail`** (Kafka classic protocol v0 over `net_*` + TLS): Metadata, Produce
  (legacy MessageSet magic 0, key/value, acks 0/1/-1), Fetch, ListOffsets (+ earliest/latest helpers),
  CreateTopics, `kafka_error_name`; CRC-32 IEEE validated per message; errors `E_KAFKA`.
  Fixture: `tests/fixtures/kafka_fake.py`.
- **New builtin (count 334 → 335)**: `crc32(data) -> int` (CRC-32 IEEE 802.3, string or bytes; same as zlib).
- **Tests**: `self_hosted_amqp_module_interoperates` and `self_hosted_kafka_module_interoperates`
  (interp + AOT parity, dedicated fixture process per run) → integration tests 126.

### SSH-2 + SFTP v3 module (`std/ssh`), public-key builtins, `flat_map` typed-list fix
- **New module `std/ssh.ail`** (AIL-written, over `net_*` + builtin crypto; embedded via `include_str!`):
  - SSH-2 transport: ident exchange, `curve25519-sha256` / `-@libssh.org` KEX, `ssh-ed25519` host key
    (client also verifies `rsa-sha2-256` / `ecdsa-sha2-nistp256` + `known_hosts`/pin), ciphers
    `chacha20-poly1305@openssh.com`, `aes256-gcm@openssh.com`, `aes128-gcm@openssh.com`
    (RFC 4253 KDF, AEAD padding, sequence-number nonces, u32-pair GCM invocation counter),
    userauth `password` (string or `fn(user, pass) => bool`) and `publickey` (ssh-ed25519 +
    OpenSSH `openssh-key-v1` unencrypted private keys), channels (window adjust / EOF / close),
    `exec`.
  - Client: `ssh_connect(cfg)`, `ssh_exec(s, cmd) -> {status, stdout, stderr}`,
    `ssh_channel_read/write/close`, `ssh_close`.
  - Server: `ssh_serve(port, opts) -> {port, connections, errors, host, last_error}` with
    `exec: fn(cmd) => {status, stdout, stderr}` and `sftp: true` (`sftp_root` sandbox).
  - SFTP v3 client **and** server: INIT/VERSION, REALPATH, STAT/LSTAT/FSTAT, OPENDIR/READDIR,
    OPEN/READ/WRITE/CLOSE, MKDIR/RMDIR/REMOVE/RENAME (server path normalisation, 32-entry READDIR
    pages, 32 KiB chunks, `.`/`..` entries, attrs size/perm/mtime).
  - Interop verified against real OpenSSH 9.6: `ssh` client (chacha20-poly1305, aes128/256-gcm,
    password, publickey, exec exit status/stdout/stderr) and `sftp -b -` client (put/get/ls -l/
    mkdir/rm/rmdir/rename/pwd) — both exit cleanly with 0 errors.
- **New builtins (count 327 → 334)**: `x25519(priv[, peer])`, `ed25519_public(seed)`,
  `ed25519_sign(seed, msg)`, `ed25519_verify(pub, msg, sig)`, `poly1305(key, msg)`,
  `rsa_verify_sha256(n, e, msg, sig)`, `ecdsa_p256_verify(x, y, msg, r, s)` — RFC 7748/8032/8439
  and RSA/ECDSA verification vectors in tests. `fail(msg, "ssh"|"sftp")` maps to `E_SSH` / `E_SFTP`.
- **Fix**: `flat_map` now flattens typed-list results (`split`, `list_dir`, `keys`, … return
  `str_list`/`int_list` values) instead of pushing them as one element — interpreter (`eval.rs`)
  and AOT (`codegen.rs`) both; regression in the SSH integration test.
- **Test**: `self_hosted_ssh_and_sftp_module_works` (interp + AOT parity): PK vectors, `flat_map`
  typed lists, loopback SSH password+exec, ed25519 publickey + SFTP roundtrip (62 KB file),
  realpath/mkdir/stat/readdir/rename/remove/rmdir, `E_SFTP` error paths, wrong-password `E_SSH`,
  server connection/error counters.

### Small items batch: typed lambda params, wider `when` inference, cancellable sockets, `ws_serve` policy, `daemonize`, FFI header parsing, density tests
- **Typed lambda parameters**: `(x: number, y: string) => ...`, `x: number => ...`, `fn(x: number) => ...`
  (`ast::Expr::Lambda` gains `ptypes: Vec<Option<TypeExpr>>`, carried through parser/formatter/rewriters/codegen).
  Static checks at direct calls, node lambda calls, and callback sites of `map`/`filter`/`flat_map`/`any`/
  `all`/`find`/`find_index`/`sort_by`/`count`/`fold`/`fold_while`/`loop_while` (`E_STATIC`); runtime
  enforcement in `eval::call_lambda` and generated AOT closures (`E_TYPE`); annotated params become local
  contracts for body checks (e.g. `when` dead-arm detection) and feed `infer_elem_kind` for `map`.
- **Static inference (v6)**: `infer_kind` handles arithmetic (`+ - * / %` on numbers, `+` on strings) and
  `get`/`get_or` with a simple string key over a `map<string, V>` contract → `V`'s kind; `map(xs, lambda)`
  element kind inferred from the lambda body (`upper`, `len`, arithmetic, annotated params); `sort_by` inherits.
- **Cancellable blocking sockets**: `net_accept`, `net_read`, `net_read_exact`/`net_read_all`, `net_write`
  wait in ~20 ms slices, check `task_cancelled()` between slices and raise `E_CANCELLED` promptly with
  unchanged timeout semantics.
- **`ws_serve` security policy**: same `rate_limit` / `bearer_token` / `auth: fn(req)` options as
  `http_serve` (shared `http_policy_from_opts`/`HttpPolicy`; req map carries method/path/query/headers/
  remote/client_ip); rejections are HTTP 429/401/custom JSON before the 101 upgrade.
- **New builtins (count 323 → 327)**:
  - `daemonize(opts?) -> {pid, forked, respawned, setsid, stdout, stderr, pid_file}` — Unix detach;
    default `fork: true` re-execs the plan detached with `AIL_DAEMON_CHILD=1` (parent exits 0),
    `fork: false` does setsid/chdir/dup2/pid_file in-process.
  - `ffi_parse_header(src)` / `ffi_load_header(path) -> {structs, typedefs, enums, constants, functions, warnings}` —
    dependency-free C header parser (comments, preprocessor `#define` constant expressions, enums, typedefs,
    struct fields incl. arrays/bitfields, function signatures with variadic + pointer returns, inline
    function bodies skipped, export/attribute noise stripped).
  - `ffi_define_structs(parsed) -> [names]` registers all parsed structs in dependency order (pointer cycles
    fall back to `void*`). `ffi_encode_field` now accepts any list representation (`list_of`) for array fields.
- **Tests**: seven new integration tests — `typed_lambda_parameter_annotations`,
  `when_inference_map_values_and_typed_map_callback`, `blocking_net_ops_cancellable_promptly`,
  `ws_serve_policy_rate_limit_bearer_and_auth`, `daemonize_detaches_with_pidfile_interp_and_aot`,
  `ffi_header_parsing_and_define_structs`, `stateful_properties_concurrency_and_large_text` (120-state LCG
  codec/json/sort/dict/vec property checks, 24-task + channel + cancellation concurrency stress, ~1.1 MB
  text + 20k-number JSON + SHA-256; all with interp/AOT parity).

### TLS cipher suite `TLS_CHACHA20_POLY1305_SHA256` (TLS 1.3 `0x1303`, TLS 1.2 `0xCCA8`/`0xCCA9`)
- `TlsSuite::ChaCha20Poly1305Sha256` (id 0x1303, SHA-256, 32-byte key); TLS 1.3 record layer
  dispatches to `chacha20_poly1305_encrypt_raw`/`decrypt_raw` with the same iv⊕seq nonce and
  record-header AAD as AES-GCM.
- ClientHello offers 0x1303 and TLS 1.2 0xCCA8 (ECDHE_RSA) / 0xCCA9 (ECDHE_ECDSA); when the CPU
  lacks AES-NI the ChaCha suites are listed first. TLS 1.3 server accepts 0x1303 after AES-128/256;
  TLS 1.2 server picks 0xCCA8/0xCCA9 from its preference list.
- TLS 1.2 record protection: `Tls12Traffic` now stores a 12-byte `iv`; new helper
  `tls12_traffic_pair` derives keys + IVs (4-byte salt for AES-GCM, 12-byte fixed IV for RFC 7905
  ChaCha with no explicit nonce on the wire, AAD = seq||type||0303||len, nonce = iv ⊕ seq).
- Tests: integration `tls_chacha20_poly1305_suites_interoperate` — our client vs Python ssl
  pinned to TLS 1.2 `ECDHE-RSA-CHACHA20-POLY1305`, vs `openssl s_server -tls1_3 -ciphersuites
  TLS_CHACHA20_POLY1305_SHA256` (guarded on openssl availability); our TLS server vs Python ssl
  pinned TLS 1.2 ChaCha client and `openssl s_client -tls1_3 ... -brief` (asserts
  `Ciphersuite: TLS_CHACHA20_POLY1305_SHA256`). `https_server.py` gained mode `chacha12`.

### ChaCha20 + Poly1305 (RFC 8439) with AVX2 ChaCha20; new builtins `chacha20_xor`, `chacha20_poly1305_encrypt`, `chacha20_poly1305_decrypt`
- New module `src/chacha.rs` (AOT-embedded via `codegen::runtime_source()` as `pub mod chacha`):
  scalar ChaCha20 block/XOR, AVX2 8-block-parallel XOR (`is_x86_feature_detected!("avx2")`,
  `AIL_NO_CHACHA_AVX2=1` forces scalar; skips the batch near `u32::MAX` counter wrap), and
  Poly1305 (donna64, 44-bit limbs, u128 products; pads a short final block with the `0x01` byte
  and adds the second half of the one-time key as the final 128-bit pad).
- New builtins (count 320 → 323): `chacha20_xor(key, nonce, data, counter?)`, 
  `chacha20_poly1305_encrypt(key, plaintext, opts{nonce?, aad?}) -> {nonce, ciphertext, tag}`,
  `chacha20_poly1305_decrypt(key, nonce, ciphertext, tag, aad?) -> bytes` (AEAD construction:
  counter-0 block as Poly1305 one-time key, counter-1 stream, padded MAC over aad/ct/lengths;
  constant-time tag compare, failure is `E_CRYPTO`, bad sizes `E_CRYPTO`, bad counter `E_ARGS`).
  Registered in `BUILTINS`, arity table, `infer_kind` bytes list, stdlib dispatch; `mod chacha;`
  in main.rs.
- Benchmark: raw XOR 256 MiB scalar 0.46 s → AVX2 0.11 s (~3.1 GB/s, ~5×); AEAD roundtrip
  64 MiB ×2 scalar 0.29 s → 0.12 s (2.4×, now Poly1305-bound).
- Tests: `chacha::tests::rfc8439_vectors` (§2.3.2/§2.4.2/§2.5.2/§2.8.2 vectors),
  `chacha20_avx2_matches_scalar` (18 lengths, counter wrap), and integration
  `chacha20_poly1305_builtins_and_avx2_match_software` (expected hex/tag/AEAD values, roundtrips,
  tamper/wrong-aad → `E_CRYPTO`, bad counter → `E_ARGS`, 64 KiB XOR roundtrip; interp and AOT with
  `AIL_NO_CHACHA_AVX2=1` parity).

### SHA-256 SHA-NI acceleration (`src/sha256ni.rs`)
- x86_64 runtime-detected SHA-NI path (`is_x86_feature_detected!("sha"/"ssse3"/"sse4.1")`,
  `AIL_NO_SHANI=1` forces software; stubs on other architectures). State is held in the SHA-NI
  reversed-lane layout X=[F,E,B,A] / Y=[H,G,D,C] (derived and verified empirically against manual
  rounds): `rnds2(y, x, wk)` returns the next X and the next Y is the previous X; message schedule
  uses `sha256msg1(a, prev)` + `sha256msg2(next, cur)` with raw (K-free) schedule registers and
  K added only to the round-key copy; padding adds at most two tail blocks without copying the
  whole message.
- Wired at the head of `sha256_bytes` (so `sha256`, `hmac_sha256`, `pbkdf2_hmac("sha256")`, TLS
  transcript hashing all accelerate); `sha256_soft_bytes` kept as the portable fallback.
  `codegen::runtime_source()` embeds the module as `pub mod sha256ni` for AOT builds.
- Benchmark (1 GiB, 1024 × 1 MiB hashes): interpreter 3.51 s → 0.57 s (6.2×, ~290 MB/s →
  ~1.8 GB/s), AOT 5.98 s → 0.61 s (9.8×).
- Unit test `sha256ni_matches_software_sha256` (33 lengths up to 200 000 bytes + NIST CAVS
  vectors); integration test `sha256_ni_hardware_path_matches_software_vectors` (builtin + HMAC +
  `sha512` in interpreter and AOT, with and without `AIL_NO_SHANI=1`, parity checked).

### Typed `loop_while` state slots (int/float/bool) + truthiness fix
- The float fast path now compiles **typed per-slot registers**: scalar floats, all-float lists,
  and mixed lists `[1.5, 0]`, `[0.0, 0, true]` unboxed into i128 / f64 / bool slots. Interpreter:
  `NOp`/`NVal`/`NKind` register stack (`neval`), `nk_compile` mirrors `eval_binary` (mixed
  arithmetic converts ints to f64, int/int `%`/`+`/`-`/`*` stay exact i128 with i64-range checks
  that bail to generic on overflow, int/int `==`/`!=` exact, relational compares through f64, bool
  `==`/`!=`/`&&`/`||`/`!`). AOT: `NK`/`literal_slot_kinds`/`NcCtx` (`nc_num`, `nc_bool`) emit a
  typed Rust tuple loop for literal list state with at least one int/bool slot, decoding slots via
  new `eval::rt::lw_len` / `lw_slot` and bailing to generic on any mismatch. Int/int `/`, `when` in
  the body, non-literal mixed init and outer captures in mixed AOT loops stay on the generic loop.
- **Truthiness fix**: AIL `truthy()` treats every number as truthy (`!0.0` is false; a numeric
  condition loops until cancelled). The previous float-only fast path treated `0.0` as false; both
  interpreter and AOT now convert numbers in boolean position to `true` after evaluating them
  (errors still propagate via bail-to-generic).
- Exact big-int counters are preserved in mixed state: `[0.5, 9007199254740992]` with `!=
  9007199254740996` counts exactly (int/int equality stays in i128).
- Benchmark (50M iterations, `[1.5, 0]` with `p[0] + p[1] % 7 * 0.1`): interpreter 17.55 s → 2.29 s
  (7.7×), AOT 6.47 s → 0.38 s (17×).
- `float_loop_fast_path_matches_generic` extended with numeric truthiness, `!0`/`!1`, cancellation
  of a numeric-condition loop, mixed int/float state, exact big-int counter, mixed state with
  outer captures, and bool/int/float state (interp + AOT parity).

### Float `loop_while` fast path: f64 register state in interpreter + AOT
- Interpreter (`try_lw_fast_float` in `src/eval.rs`): scalar float state (`Value::Num`) or a list
  state whose slots are all floats (`Value::floats` or a list of floats) is held in an f64 register
  stack program (`FfOp`: add/sub/mul/div/rem/neg, comparisons, `&&`/`||`/`!`, truthiness). Condition
  and body must be pure arithmetic/comparison expressions over the state (scalar `x`, or tuple
  `p[k]`) plus float/int outer captures; integer literals and outer ints are folded only when
  exactly representable (`|v| <= 2^53`, checked on the integer before casting). Division/modulo by
  zero, unsupported shapes (e.g. `when` in the body, mixed int/float slots, oversized ints) and
  cancellation return `None`, so the generic loop runs or raises `E_TYPE`/`E_CANCELLED` unchanged.
- AOT (`FcCtx` / `fc_num` / `fc_bool` / `fc_ext_decls` in `src/codegen.rs`): emits a real f64 register
  loop for scalar float state (`__lw_init.as_num()?`) and fixed float-list state (`as_floats_ref`
  or a list of `as_num` slots), bailing to the generic inlined loop on any runtime mismatch. New
  runtime helpers `eval::rt::fast_fdiv` / `fast_frem` return `None` on a zero divisor so the generic
  path raises `E_TYPE`.
- Benchmark (50M-iteration float-tuple loop `[p[0] + p[1] / 7, p[1] + 1]` vs a `sqrt(p[1])` body that
  forces the generic loop): interpreter 18.05 s → 1.38 s (13×), AOT 8.41 s → 0.28 s (30×).
- Test `float_loop_fast_path_matches_generic` (interp + AOT parity): scalar loop, float tuple loop,
  `&&`/`!`/comparison conditions, `%` body, already-false condition, outer float/int captures,
  mixed int/float list fallback preserving slot kinds, outer int `9007199254740993` precision
  fallback, `x / 0` and `x % 0` → `E_TYPE`, cancellation of an infinite float loop → `E_CANCELLED`.

### Static checks v5: container element/value kinds, inferred node types, dead `when` arms
- `infer_elem_kind` / `infer_map_val_kind`: element kind of list expressions (list literals with a
  uniform element kind, `list<T>` contracts, `split`/`lines`/`keys`/`args`/`glob` → string,
  `range`/`bytes_to_ints` → number, `filter`/`sort`/`uniq`/`rev`/`slice` inherit from their input,
  `values(map<K,V>)` → V) and map value kind (`parse_query`/`parse_url` → string, `date_parts` →
  number, `put(m, k, v)` → kind of v, map literals with uniform values). Contract checks now report
  `contract list<number> wants list of number, expression yields list of string` and
  `contract map<string, number> wants map values of number, expression yields map values of string`.
- Node types are propagated for contract-less nodes (`infer_type_of` + up to 4 fixpoint passes over
  `check_map`; declared contracts always win), so `xs = ["a"]` followed by
  `ys: list<number> = filter(xs, ...)` or `when xs { 1 => ... }` is caught statically. `parse_query`,
  `parse_url`, `date_parts`, `dict_to_map` added to the map-producing builtin kinds.
- `when` dead-arm diagnostic: an arm whose pattern shape can never match the subject's known kind
  (number/string/bool/literal list/map) is `E_STATIC` (`when arm N can never match: subject is
  string, pattern is incompatible`), even when a `_ =>` catch-all is present. Typed binds
  (`n: number =>`) are runtime type tests with fallthrough semantics and stay allowed. Found and fixed
  a real dead arm in `std/regex.ail` (`rx_p_group` had `0 => fail(...)` inside a `when <bool>`; the
  NUL-byte check moved into the `when bs[i+2]` dispatch).
- `builtin_arg_accepts` extended: `len` (string/list/map/bytes), `startswith`/`endswith`
  (string, string), `zip` (list, list), `flat_map`/`uniq`/`rev`/`sort_by`/`count` (list), `slice`
  (list|string, number, number), math functions (`ln log2 log10 exp sin cos tan asin acos atan
  is_nan is_inf` number; `pow log_base atan2 hypot` number, number).
- Test `static_checks_v5_elem_kinds_map_values_and_dead_when_arms`: 10 bad plans (element/value
  kind mismatches, dead when arms, builtin arg kinds) must fail `ail check` with exit 15 and the
  expected diagnostic text; a good plan exercising typed-bind fallthrough and inferred containers
  must pass.

### gRPC + protobuf: `std/protobuf`, `std/grpc`, HTTP/2 trailers, f32 byte builtins
- `bytes_from_f32(x)` / `bytes_to_f32(b)` builtins (4-byte little-endian IEEE-754 binary32, int or
  float input) next to the f64 pair; builtin inventory 318 → 320.
- HTTP/2 trailers: `http_serve` handler responses accept `trailers: {...}` — sent as a trailing
  HEADERS frame with END_STREAM after the body (HTTP/2 only; `h2_send_server_response` gained a
  `trailers` parameter, body frames drop END_STREAM when trailers follow, empty-body responses skip
  the DATA phase). The HTTP/2 client merges trailing HEADERS (no `:status`) into `resp_headers`
  instead of failing with "missing :status" (both HEADERS and CONTINUATION paths).
- `std/protobuf.ail`: pure AIL wire codec — varint encode/decode (incl. 10-byte two's-complement
  varints and `i64::MIN`), zigzag, `pb_encode([{f, t, v}])` (varint/int32/int64/uint32/uint64/enum,
  sint*, bool, string/bytes/msg, double/float, fixed32/sfixed32/fixed64/sfixed64; nil skipped),
  `pb_fields(bs) -> [{f, w, v?, raw}]` (wire 0/1/2/5), `pb_decode(bs, spec)` with names/repeated,
  `pb_get`/`pb_all`; little-endian signed decoding exact for 8-byte values without f64 round trips.
- `std/grpc.ail`: unary gRPC client (`grpc_call` raising `E_GRPC` on non-zero status,
  `grpc_call_raw` returning the status map), 5-byte length-prefixed framing (`grpc_frame` /
  `grpc_unframe`), gRPC percent-encoding for `grpc-message`, status-name table, HTTP-status→grpc
  status inference, and server helpers `grpc_reply(msg)` / `grpc_error(code, msg)` using trailers.
- `fail` codes: `"protobuf"` → `E_PROTOBUF`, `"grpc"` → `E_GRPC`.
- Test `self_hosted_protobuf_and_grpc_modules_work` (interp + AOT): protobuf reference byte match
  (11 wire-type fields incl. nested message/bytes/negative int64/sint64/fixed/sfixed/float/double),
  decode roundtrip, repeated fields + `pb_fields` accessors + varint edges; gRPC unary echo over
  h2c (`task(fn() => http_serve(...))` server, protobuf request/response, custom `grpc_error(3, ...)`,
  unknown method → 12, `grpc_call` raising `E_GRPC`, `served == 4`) and over TLS with h2 ALPN.

### Security: `http_serve` policy — rate limiting, bearer token, auth callback
- New `HttpPolicy` enforced in both the HTTP/1.1 keep-alive loop and the HTTP/2 stream path
  (shared `check(&req, client_ip, ...) -> Option<(status, headers, body)>`), before the handler:
  - `rate_limit: N | {rate, burst}`: per-client-IP token bucket (continuous refill, capacity
    `burst`, default `max(rate, 1)`); over limit -> `429` JSON `{"error":"rate limit exceeded"}` +
    `Retry-After: ceil((1 - tokens)/rate)`; stale buckets pruned when the map exceeds 100k entries.
  - `bearer_token: "secret"`: requires `Authorization: Bearer <token>` (scheme case-insensitive,
    token compared with the constant-time `ct_equal_raw`); failure -> `401` +
    `WWW-Authenticate: Bearer realm="ail"`.
  - `auth: fn(req) => bool | map`: `true` allows; `false`/`nil` -> 401 JSON; `{allow: false,
    status?, body?, headers?}` gives a custom denial response (default JSON body
    `{"error":"forbidden"}`); an error inside the callback -> 500 with its error JSON. Callable
    values are accepted as `Lambda`, `Native` (AOT) or `Builtin` (AOT lambdas are `Native`, so the
    check must accept all three).
- Request maps now include `remote` (`ip:port`) and `client_ip` (peer address) in HTTP/1.1 and
  HTTP/2 (`http_req_with_remote`).
- Rejected requests still consume a `max_requests` slot and keep the connection alive when the
  client asked for keep-alive.
- Test `http_serve_rate_limit_bearer_and_auth_lambda` (interp + AOT parity): 401 without/with wrong
  bearer (WWW-Authenticate checked), 200 with token (body exposes client_ip/remote), custom 403
  denial with headers, auth callback error -> 500 JSON, token bucket `{rate: 1, burst: 2}` letting
  two requests through then 429 with `Retry-After: 1`.

### Protocol modules: `std/pop3`, `std/ftp`, `std/imap` (self-hosted, plain + TLS)
- `std/pop3.ail`: POP3 client — `pop3_connect` (plain / `STLS` starttls / implicit TLS;
  USER+PASS; greeting stored), `pop3_stat`, `pop3_list`, `pop3_uidl`, `pop3_retr`, `pop3_top`,
  `pop3_dele`, `pop3_rset`, `pop3_noop`, `pop3_quit`; multi-line responses read until `.` with
  dot-unstuffing; errors `fail(..., "pop3")` → `E_POP3`.
- `std/ftp.ail`: passive-mode FTP client — `ftp_connect` (USER/PASS, implicit TLS option),
  `ftp_pwd`/`ftp_cwd`/`ftp_cdup`/`ftp_mkd`/`ftp_rmd`/`ftp_dele`/`ftp_rename`/`ftp_size`,
  `ftp_list`/`ftp_nlst` (PASV data connection + Unix `ls -l` parser → `{name, size, dir, raw}`),
  `ftp_retr` (bytes), `ftp_stor` (TYPE I + bytes/string, returns `{ok, size}`), `ftp_quit`;
  multi-line replies (`250-...` / `250 ...`), `E_FTP`.
- `std/imap.ail`: IMAP4rev1 client — `imap_connect` (plain / STARTTLS / implicit TLS, auto tags
  `A<n>` in a cell), `imap_cmd`, `imap_select` (`{exists, uidnext, uidvalidity}` from untagged
  `n EXISTS` + `[UIDNEXT n]`/`[UIDVALIDITY n]`), `imap_list`, `imap_search`, `imap_fetch`
  (RFC 2060 `{N}` literals read via `net_read_exact` and inlined into `raw`), `imap_store`,
  `imap_append` (literal after `+` continuation), `imap_logout`; `E_IMAP`.
- `fail` code map extended: `"ftp"` → `E_FTP`, `"pop3"` → `E_POP3`, `"imap"` → `E_IMAP`.
- Fixtures `tests/fixtures/{pop3,ftp,imap}_fake.py` (in-memory PoP/IMAP mailboxes and FTP
  filesystem, TLS modes for the mail protocols); integration test
  `self_hosted_ftp_pop3_imap_modules_interoperate` covers FTP passive operations + error code,
  POP3 plain/starttls/tls (incl. untrusted TLS → `E_TLS`), IMAP plain/starttls/tls with
  list/select/search/fetch literal/store/append/logout, plus AOT parity against fresh servers.

### Performance: string-accumulator loop fast path (interpreter + AOT)
- `loop_while(s0, s => len(s) <|<= B, s => s + <chunk>)` where `B` and `<chunk>` depend only on
  loop-invariant outer values: the iteration count is computed arithmetically
  (`ceil/floor((B - len)/chunk_len)`) and the result is assembled in a single pre-sized `String`
  buffer, replacing the generic one-copy-per-iteration O(n²) behaviour with O(n).
- Interpreter: `try_lw_fast_string` at the head of `try_lw_fast_inner` (before the int/bool register
  path); outer-only pieces via `lf_str_pieces_outer` (string literals, outer string idents, `str(<int
  outer expr>)`, `+` concat). Bound compiled with the state parameter deliberately unmatchable, so a
  bound referencing the state falls back to the generic loop. Cancellation is checked every 256
  appends; on cancel the fast path returns `None` (pure, so replay is exact) and the generic loop
  raises `E_CANCELLED`. Results > 1 GiB fall back.
- AOT (`codegen.rs`): `string_loop_shape` + a template that evaluates init/bound/chunk once (chunk in
  a `Result` closure so nested `?` compiles), computes `k`, builds the string with the same cancel
  ticks; any runtime mismatch (non-string init/chunk, non-int bound) returns `None` and the generic
  `loop_while` code runs.
- Semantics for `<=` counts the iteration whose start length equals the bound; `"" + ...` chunk with
  a true condition delegates to the generic (possibly infinite) loop; prepend (`"z" + s`), state-
  dependent chunks and non-string states keep the generic path.
- Benchmark: 5M appends of `"x"` → **13 ms** (~380 MB/s) in both interpreter and AOT; previously
  100k appends alone took 545 ms (interp) / 723 ms (AOT) and 5M would extrapolate to >25 s.
- Test `string_accumulator_loop_fast_path_matches_generic` (interp + AOT parity): `<`/`<=`, already-
  false init, outer string chunk, prepend, `str(int)` chunk, outer int bound, 50k-append build, and
  cancellation of an infinite string loop inside a task (`E_CANCELLED`, bound > 1 GiB forces the
  generic path).

### Performance: AES-NI + PCLMULQDQ for AES-GCM / AES-CBC (TLS record layer + builtins)
- New `src/aesni.rs` (x86_64 only, runtime detected via `is_x86_feature_detected!`, cached in a
  `OnceLock`; `AIL_NO_AESNI=1` forces the software fallback; other targets compile to stubs).
- AES-CTR: round keys built from the existing `aes_key_expand` schedule, 4-way interleaved
  `_mm_aesenc_si128` blocks (full AES-NI throughput), partial block left to scalar XOR.
- GHASH: carry-less multiply (`pclmulqdq`) in the phi/bit-reversed domain (`bitrev128` is the
  field isomorphism between GHASH's reflected representation and the little-endian polynomial
  representation), reduction mod x^128+x^7+x^2+x+1 via `0x87` CLMULs, chained in phi domain so each
  block costs a single bit-reversal plus 7 CLMULs instead of a 128-iteration bit loop.
- AES-CBC: encrypt serial chain, decrypt with equivalent-inverse-cipher key schedule
  (`_mm_aesimc_si128` + `_mm_aesdec_si128`/`_mm_aesdeclast_si128`).
- Wired into `gcm_ctr_xor`, `gcm_ghash`, `aes_cbc_encrypt_raw`, `aes_cbc_decrypt_raw`, so TLS 1.3 and
  TLS 1.2 record encryption/decryption and the `aes_gcm_*`/`aes_cbc_*` builtins get the speedup.
- Benchmark (1 MiB, 16× GCM / 8× CBC, same binary): GCM enc/dec 284/285 ms → 10/10 ms (~56 MB/s →
  ~1.6 GB/s, 28×); CBC enc 63 ms → 5 ms (12×), dec 140 ms → 1 ms (>100×). Recorded in `BENCH.md`.
- Unit test `aesni_matches_software_aes_gcm_cbc`: NIST SP 800-38D vectors 1 & 3 through
  `aes_gcm_encrypt_raw/decrypt_raw`, plus bit-exact CTR/GHASH/CBC comparison against the software
  reference for key sizes 16/24/32 and lengths 0,1,15,16,17,63,64,65,100,1000.

### Plan-graph debugger: `ail run <file> --debug [--step] [--break a,b] [--no-break-on-error]`
- `DebugOpts { breaks, step, break_on_error }` added to `RunOptions`; `run_plan` stops **after each
  layer** (the parallel batch of independent units) so every node of the layer is available. Stops on:
  breakpoint hit, step mode (`--debug`/`--step`), or runtime error (`break_on_error`, default on).
- Prompt `(ail) ` on stderr, commands: enter/c continue (clears step, keeps breaks), s/step/n next
  layer, p <node> (prints `name = value` to stdout), w current layer, v all values, b/d/`b` empty =
  list breaks, q quit → `E_DEBUG` (new exit code 5), h help. Closed stdin (`< /dev/null`)
  auto-continues so non-interactive runs never hang.
- Layer output `[debug] layer N: [* ]node = value` (Value::display); errors print
  `[debug] error in `<node>`: <json>` before the prompt, then the normal error JSON on resume.
- Flags: `--debug` implies step; `--break a,b` alone stops only at breakpoints; `--no-break-on-error`.
- Test `plan_graph_debugger_steps_breaks_and_inspects`: 3-layer plan stepping, p/b/c commands and
  breakpoint marker, break-only mode, `--step` with closed stdin, break-on-error inspection (exit 13),
  `q` → exit 5. Interpreter-only; AOT binaries are for production and are not debuggable.

### Tooling: `ail lsp` language server and `ail doc` markdown generator
- `src/lsp.rs` (new module, zero dependencies): Content-Length JSON-RPC framing over stdio,
  `initialize` capabilities (full text sync, completion with `:` trigger char, hover, documentSymbol).
- Diagnostics run the real front end: lexer/parser errors (`E_PARSE`, line/col parsed from the
  message) plus a full resolve of imports/aliases/type aliases (writes the buffer to a hidden sibling
  temp file so relative and `std/` `use` paths resolve, runs `load_plan` + `eval::static_check`, then
  removes it) so `E_STATIC` diagnostics match `ail check` for unsaved buffers.
- Completion is context-aware: inside `alias::` it parses the embedded `std/<module>` source and
  offers its exported node names (deduped, internal `__` names skipped); otherwise builtins from
  `BUILTINS` with arity from `builtin_arity` plus language keywords.
- Hover: builtin arity or plan-node contract/line; documentSymbol: buffer-local nodes with contracts.
- `ail doc <file.ail> [-o out.md]`: markdown with imports, types, per-node contract/line/deps
  (lambda and `let` bindings excluded from deps) and source snippet; `-o` writes the file.
- Test `lsp_server_and_doc_generation_work`: real JSON-RPC session (initialize → didOpen clean →
  didChange E_STATIC → E_PARSE → `json::json_d` completion finds `json_decode` → builtin completion
  `len` → builtin/node hover → documentSymbol → shutdown/exit 0) plus `ail doc` stdout and `-o`.

### System integration: signals, inotify file watching, pid helpers
- `pid()`, `pid_alive(pid)` (`kill(pid, 0)`, EPERM = alive).
- Signals: `signal_subscribe(name|list|number) -> handle` installs `sigaction` handlers with `SA_RESTART`
  that only bump per-signal atomics (async-signal-safe); `signal_next(handle, timeout_ms?) -> "SIGUSR1"|nil`
  consumes a pending signal (2 ms poll slices, `-1`/`nil` blocks); `signal_send(sig, pid?) -> bool` calls
  `kill` (default self, `E_IO` on failure). `SIGKILL`/`SIGSTOP` are rejected with `E_ARGS`.
- File watching: `watch_dir(path, {recursive}) -> handle` (inotify: `create`, `modify`, `close_write`,
  `attrib`, `delete`, `moved_from`, `moved_to`, `delete_self`, `move_self`; recursive walk + dynamic
  watches for newly created subdirectories), `watch_next(handle, timeout_ms?) -> {path, events} | nil`
  (poll + queued pending events so no event is lost between calls), `watch_close(handle)`. `E_IO` on
  non-Linux.
- Builtin inventory 310 → 318. Test `signal_and_file_watch_builtins_work` (interp + AOT parity):
  self-signals USR1/INT/TERM, timeout yields nil, `sh("sleep 30 >/dev/null 2>&1 & echo $!")` +
  `signal_send("term", pid)` + `pid_alive` transition, recursive watch capturing
  `a.txt:create/modify/close_write`, `sub:create` and `sub/b.txt:close_write` (events stored in a dict
  handle so duplicates collapse).

### FFI v2: structs, callbacks, variadic and mixed arguments (libffi at runtime)
- `ffi_call` now goes through the system libffi (dlopen `libffi.so.8/.so.7/.so`, default ABI probed at
  load; closures resolved optionally) so arbitrary arg counts, mixed integer/float/pointer kinds,
  struct-by-value arguments/returns, and variadic functions (`...` with AIL-value-based type inference)
  all work; the old all-int/all-double limitation is gone. Full C type set: char/int8/uint8, short/int16,
  int/uint, long/ulong/size_t, float, double, string/char*, ptr/void*, buffer, registered structs and
  `Struct*`.
- Structs: `ffi_struct(name, fields) -> name` (spec string / [name, type] pairs / map; `T[N]` arrays,
  nested structs, pointers) computes the C layout, builds the libffi type tree and enforces the layout on
  marshal/unmarshal (maps/records in AIL ↔ C structs; arrays as lists; struct pointers from maps are
  marshalled into temporaries).
- C memory: `ffi_alloc(type_or_size, count?)`, `ffi_free(ptr)`, `ffi_get(ptr, type)`,
  `ffi_set(ptr, type, value)`; pointer arithmetic is plain int math. Strings stored via `ffi_set` are
  interned for the process lifetime.
- Callbacks: `ffi_callback(signature, fn) -> ptr` builds a libffi closure whose trampoline decodes C
  arguments to AIL values, applies the AIL function and encodes the return (including structs and
  `char*`); errors inside callbacks are captured (zero return) and read back with
  `ffi_callback_error(cb) -> nil | {code, msg, calls}`; `ffi_callback_free(cb)` releases the closure,
  cif and its argument-type array (the array lifetime was the first segfault: `ffi_prep_cif` keeps a raw
  pointer to `arg_types`, so it must outlive the cif).
- Builtin inventory 302 → 310. Test `ffi_v2_structs_callbacks_and_variadics` (interp + AOT parity):
  ldexp mixed args, div struct return, struct memory roundtrip, qsort with AIL comparator,
  `snprintf` variadic through a buffer, callback error capture, unknown-struct `E_FFI`, plus a `cc`-built
  fixture (`tests/fixtures/ffi_testlib.c`): struct-by-value, struct pointer from map, struct with
  `char*` + `int[3]` roundtrip, nested callbacks, `char*` returns, callback returning `char*`.

### Event loop: non-blocking sockets + epoll poller
- `NetSlot` now carries a non-blocking flag next to each socket; `net_tcp_listen`/`net_tcp_connect` accept
  `{nonblocking: true}` (connect uses raw `socket`/`fcntl(O_NONBLOCK)`/`connect` → `EINPROGRESS`, wrapped
  back into `TcpStream`), `net_set_nonblocking(h, flag?)` toggles any plain socket and `net_connected(h)`
  checks completion of a non-blocking connect. In non-blocking mode `net_read` returns `nil` for
  would-block (empty bytes stays EOF), `net_write` performs one write returning the count or `nil`, and
  `net_accept` returns immediately with `nil` when nothing is queued. TLS upgrades auto-switch the handle
  back to blocking; `net_read_exact`/`net_read_all` reject non-blocking handles with a clear `E_NET`.
- New poller builtins (level-triggered; `epoll` on Linux via direct libc `epoll_create1`/`epoll_ctl`/
  `epoll_wait` with a stack event buffer, `poll(2)` fallback on other Unix, `E_NET` elsewhere):
  `poll_new`, `poll_add(p, sock, events?)`, `poll_mod`, `poll_del`, `poll_wait(p, timeout_ms?) ->
  [{handle, events}]` (`events` ⊂ `["in","out","err","hup"]`, `[]` on timeout, `-1`/`nil` blocks),
  `poll_close`. Builtin inventory 294 → 302.
- Tests: `event_loop_nonblocking_sockets_and_poller` — single-threaded epoll echo server (non-blocking
  listener + `poll_add`/`poll_mod`/`poll_del`) serving 30 concurrent Python clients, plus non-blocking
  connect (`poll_add ... ["out"]`, `net_connected`, `poll_mod ["in"]`, write/read) with interp/AOT parity.
- Benchmark: 1000 concurrent connections (512-byte echo) served by one AIL thread in ~1.27 s (~785
  conn/s; AOT binary ~1.48 s; client is a Python `asyncio` gather doing the TCP setup).

### Cooperative task cancellation (`cancel` / `cancelled`)
- Task table entries now carry an `Arc<AtomicBool>` token + done flag; every task thread runs inside a
  thread-local cancel scope (`stdlib::task_cancelled` / `check_cancel` / `sleep_cancellable`).
  New builtins `cancel(h) -> bool` (false if the task already finished; `E_CHANNEL` for unknown/awaited
  handles) and `cancelled() -> bool` (`false` outside tasks); new catchable error code `E_CANCELLED`
  ("task cancelled"). Builtin inventory 292 → 294.
- Checkpoints raising `E_CANCELLED`: `loop_while` (generic loop checks every iteration; interpreter and
  AOT fast loops tick every 256 iterations and bail to the generic loop without replaying side effects),
  `fold_while`, `fold`, `sleep_ms` (10 ms slices inside tasks), blocking `recv` (15 ms slices),
  blocking `send` on a full bounded channel (2 ms `try_send` slices; the channel lock is released between
  tries so `close()` can run), and `await` (a cancelled waiter cancels the awaited task and returns its
  handle to the table so it stays awaitable).
- `await(h)` returns the task's own outcome: checkpoints yield `E_CANCELLED` (re-raised at `await`);
  a task that caught `E_CANCELLED` and returned a value delivers it. `std/async::timeout` now cancels
  the task on expiry instead of leaving it running detached.
- AOT generic `loop_while` checks cancellation per iteration; all four fast loop templates check with a
  256-iteration tick and fall back to the generic loop from the current state.
- Tests: `task_cancellation_stops_tasks` (interp + AOT parity: CPU loop, `cancelled()` inside a caught
  error, blocked recv/send unblocked within 300 ms, propagation through nested await, unknown handle).

### TLS: Ed25519 and ECDSA P-384 private keys (signing)
- New pure-Rust signers: `ed25519_sign` / `ed25519_public_from_seed` (RFC 8032 deterministic signing on
  the extended twisted-Edwards arithmetic, scalars reduced mod L with the generic `Mont`, deterministic
  RFC 8032 vector 1 checked byte-for-byte) and `ecdsa_p384_sign` / `ecdsa_p384_public_from_priv`
  (48-byte nonce, Jacobian scalar mult, DER output via shared `ecdsa_der_sig`).
- `TlsPrivKey` gained `EcP384` and `Ed25519`; PKCS#8/SEC1 parsing now accepts secp384r1 and Ed25519
  keys (P-384 SEC1 inside PKCS#8 uses the wrapper's curve OID), derives the public key and validates it
  against the certificate (`tls_server_ctx_create`); mismatched pairs are rejected. `tls_privkey_alg`
  picks `EcdsaP384(SHA-384)` / `Ed25519` (TLS 1.3 CertificateVerify, TLS 1.2 client CertificateVerify)
  and the TLS 1.2 server selects ECDSA suites + `0x0503` / `0x0807` signature schemes for those keys.
  Unsupported curves (e.g. P-521) still error with a clear message; fixture `p521.key` covers it.
- Fixtures `ed25519_cli.pem/.key` and `p384_cli.pem/.key`; unit test
  `private_key_signing_ed25519_p384_and_unsupported_curve`; integration test extended
  (`ed25519_and_p384_certificates_work_in_tls`): mTLS with Ed25519/P-384 client certificates against
  OpenSSL servers (TLS 1.3 + 1.2) and AIL TLS servers signing with Ed25519/P-384 private keys driven by
  Python/OpenSSL clients on both protocol versions.

### MongoDB client (`std/mongo.ail`) + BSON float builtins
- Self-hosted MongoDB driver in AIL over `net_*` + `net_tls_connect`: OP_MSG (2013) framing, full BSON
  encode/decode (double, string, doc, array, binary, ObjectId, bool, UTC datetime, null, regex,
  int32, timestamp, int64, decimal128), `hello`/`isMaster` handshake with `maxWireVersion >= 6` check,
  SCRAM-SHA-256 (`saslStart`/`saslContinue` with PBKDF2-HMAC-SHA256, HMAC-SHA256 proof and server
  signature verification, optional empty continuation), commands `insert`/`find`/`getMore`/`update`/
  `delete`/`count`/`aggregate`/`ping` plus raw `mongo_command`; `mongo_find`/`mongo_aggregate`
  auto-paginate cursors; `$set`/`$inc`/`$unset`/`$push` updates, upsert & multi; writeErrors
  (duplicate key 11000) and `{ok: 0}` raise `E_MONGO` (connection stays usable); socket closed on a
  failed connect before re-raising `E_NET`/`E_TLS`/`E_MONGO`.
- New builtins `bytes_from_f64(x)` (int or float → 8-byte little-endian IEEE-754 double) and
  `bytes_to_f64(b)` (exactly 8 bytes → number), registered in runtime dispatch, static arity table and
  return-kind inference (292 builtins).
- Fixture `tests/fixtures/mongo_fake.py` (Python BSON + OP_MSG server with in-memory collections,
  filters `$eq/$ne/$gt/$gte/$lt/$lte/$in/$nin/$exists/$and/$or`, sort/skip/limit/projection, cursors,
  upsert/multi updates, pipeline `$match/$sort/$limit/$skip/$count/$project/$group`, SCRAM-SHA-256 auth);
  integration test `self_hosted_mongo_module_interoperates` (interp + AOT parity, cursor pagination,
  aggregation, duplicate-key/unknown-command/unauthorized errors, auth success/wrong password).

### TLS 1.2 server side (pure Rust)
- `tls13_server_handshake` now parses the full TLS 1.2 ClientHello (supported_versions, signature_algorithms, supported_groups, ALPN, extended_master_secret, renegotiation_info/SCSV) and dispatches to the new `tls12_server_handshake` when the client does not offer 1.3.
- Server flight: ServerHello (empty session id, cipher suite, ALPN, EMS + renegotiation_info + ec_point_formats extensions), TLS 1.2 Certificate (`tls_build_cert_msg12`), ECDHE x25519 ServerKeyExchange signed with RSA-PSS or ECDSA P-256 (selected from the client's signature_algorithms), optional CertificateRequest (mTLS), ServerHelloDone.
- Client flight: Certificate / ClientKeyExchange / CertificateVerify (digest-level verification via new `tls_verify_sig_digest`, Ed25519 over raw bytes via `tls_verify_cv12`, RSA verify refactored into `rsa_verify_pkcs1_digest` / `rsa_verify_pss_digest`), ChangeCipherSpec, encrypted Finished; master secret with EMS (RFC 7627) when offered, TLS 1.2 PRF key expansion, RFC 5288 AES-GCM records (`Tls12Traffic` read/write halves in `TlsConn`), server CCS + encrypted Finished. Supported suites: `ECDHE_RSA/ECDSA` with `AES_128_GCM_SHA256` / `AES_256_GCM_SHA384`.
- Applies everywhere a TLS server is built (`net_tls_accept`, HTTPS/WSS servers).
- Test `tls12_server_serves_openssl_clients`: Python/OpenSSL TLS 1.2 clients against AIL servers (RSA AES-128 + AES-256, ECDSA P-256 AES-128 + AES-256, mTLS with client certificate, missing client certificate rejected). Tests use a stdout readiness line (`wait_ready_line`) instead of a TCP probe so bounded accept loops are not disturbed, and `ChildGuard` cleans up server processes on panic; a `BUILD_SLOTS` semaphore in `run()` caps concurrent `ail build` rustc processes at 5 so the full suite stays under the 8G memory cap.

### TLS: Ed25519 and ECDSA P-384 certificates (verification)
- New pure-Rust `ed25519_verify` (extended twisted-Edwards point arithmetic on the existing curve25519
  field ops, RFC 8032 decompress/sqrt, scalars reduced mod L with the generic `Mont`, base point
  `58 66…66`) and full P-384 field/curve arithmetic (`Mont` with 12 limbs, Jacobian double/add with
  a = −3, `ecdsa_p384_verify`).
- `X509Cert` / `TlsPubKey` now parse Ed25519 (OID 1.3.101.112) and secp384r1 (OID 1.3.132.0.34) keys;
  `TlsSigAlg` gained `Ed25519` (0x0807) and `EcdsaP384` (0x0503), with cross-digest ECDSA verification
  (P-256 key + SHA-384 / P-384 key + SHA-256, as X.509 permits). ClientHello offers 7 signature schemes
  (+Ed25519) and 3 groups (+secp384r1, which OpenSSL TLS 1.2 requires for P-384 ECDSA certs).
- Non-P-256/Ed25519 **private keys** fail early with a clear `E_TLS` instead of being misparsed as P-256.
- Fixtures `ed25519_ca.pem`/`ed25519_srv.pem`/`ed25519_srv.key` and `p384_ca.pem`/`p384_srv.pem`/
  `p384_srv.key`; unit vectors `ed25519_and_p384_verify_vectors` (RFC 8032 vectors 1–2, OpenSSL P-384
  signature), `unsupported_private_key_curves_error_clearly`; integration test
  `ed25519_and_p384_certificates_work_in_tls` (TLS 1.3 + 1.2, interp/AOT parity, mismatched CA → `E_TLS`).

### Static checks (v4) — structural contract compatibility for node references
- `contract_compat` in `src/eval.rs`: when a node contract is checked against an `Ident` whose node has
  its own declared contract, compare the shapes structurally (list element, map value with string-key
  check, record fields incl. missing-field, optional/union conservatively) instead of only primitive
  kinds. Nested mismatches now fail `ail check` with the same "at field / at key / element" paths as
  literals; compatible references (record → map<string, number>, union alternatives, optionals) still
  pass. Test `static_checks_contract_shape_through_node_references`.

### MySQL — connection pool + migrations
- `mysql_pool(cfg)` (channel-backed, `pool_size` default 4), `mysql_pool_acquire`, `mysql_pool_release`,
  `mysql_pool_with(pool, fn(h) => …)` (releases on success and failure), `mysql_pool_close`.
- `mysql_migrate(h, dir)`: sorted `*.sql`, skips versions already in `schema_migrations`, splits each
  file into statements on top-level `;` (single/double/backtick quotes + backslash escapes respected)
  and runs one COM_QUERY per statement in BEGIN/COMMIT; the version is recorded via
  `mysql_exec(..., "INSERT INTO schema_migrations (version) VALUES (?)", [version])` only after all
  statements succeed (failing file → `E_MYSQL`, not recorded, retried next call).
  Fixture `mysql_fake.py` (schema_migrations queries/insert, DDL/BEGIN/COMMIT); test
  `mysql_pool_and_migrations_work`.

### TLS 1.2 client fallback (pure Rust)
- ClientHello now offers TLS 1.3 (preferred) + TLS 1.2 (`ECDHE_RSA`/`ECDHE_ECDSA` with
  `AES_128_GCM_SHA256` / `AES_256_GCM_SHA384`), `supported_versions` [1.3, 1.2], groups x25519 +
  secp256r1, six signature schemes. When the ServerHello selects TLS 1.2 (`legacy_version` 0x0303, no
  1.3 version ext) the client runs the TLS 1.2 ECDHE handshake: Certificate (TLS 1.2 layout),
  ServerKeyExchange signature verification, ECDHE on x25519 or secp256r1 (existing P-256 arithmetic),
  TLS 1.2 PRF master secret / key block (SHA-256 or SHA-384), RFC 5288 AES-GCM record protection
  (4-byte salt + 8-byte explicit nonce, AAD with plaintext length), `ChangeCipherSpec`, Finished
  verify_data both ways, mTLS (`Certificate` → `ClientKeyExchange` → `CertificateVerify` order), same
  chain/hostname verification. `net_read` treats a clean TCP EOF at a record boundary as EOF (servers
  that skip `close_notify`).
- Fixtures extended (`https_server.py` modes `tls12`/`tls12-p256`/`tls12-aes256`,
  `pure_tls_peer.py` trailing `tls12` arg). Test `tls12_client_interoperates_with_legacy_servers`
  (RSA cert x25519 / P-256 / AES-256-GCM-SHA384, ECDSA P-256 cert, mTLS, untrusted cert → `E_TLS`).

### MySQL / MariaDB client (`std/mysql.ail`)
- Wire protocol 4.1+ in AIL over `net_*`: handshake v10 parse, HandshakeResponse41, auth
  `mysql_native_password` (SHA-1 scramble), `caching_sha2_password` (SHA-256 scramble fast path;
  full auth over TLS via `tls: true`), `mysql_clear_password`, AuthSwitchRequest re-scrambling;
  TLS via SSLRequest.
- `mysql_query(h, sql)` (COM_QUERY text resultsets) and `mysql_exec(h, sql, params)` (COM_STMT_PREPARE /
  EXECUTE binary protocol: length-encoded string params, `nil` → NULL, binary row decode for
  TINY/SHORT/LONG/INT24/LONGLONG/YEAR/FLOAT/DOUBLE/DATE/DATETIME/TIMESTAMP/TIME + all text types),
  `mysql_close(h)` (COM_QUIT). Errors → `E_MYSQL` with errno/SQLSTATE.
- Fixture `tests/fixtures/mysql_fake.py` (native / caching_sha2 / switch / caching_sha2_full ± TLS),
  test `self_hosted_mysql_module_interoperates` with interp/AOT parity.

### Performance (v6) — string-expression and pure-int args in side-effect register loops
- AOT + interpreter side-call args now accept `"k" + str(i)` (string literal / `str(<int|bool>)` / `+` concat
  pieces) and pure int expressions (`i + 1`, `s[1] * 3 + 1`); outer idents still pass their Value (handle or
  anything else) and remain snapshotted once. AOT wraps the hot call in an `Option` closure so an arg
  evaluation failure bails with `__lw_next` set to the iteration-start state (no side-effect replay).
  100k `dict_set(d, "k" + str(i), v)`: AOT 58 ms → 35–38 ms, interp 79 ms → 36 ms.
  Test `aot_loop_while_side_effect_fast_path_matches_interp` extended (tuple/scalar computed keys,
  int-expression arg).

### PostgreSQL — connection pool, migrations, error-drain fix
- `std/postgres` fix: an ErrorResponse (`E`) used to raise immediately, leaving the trailing
  `ReadyForQuery` unread so the next query on the same connection got an empty result. The loop now
  records the error body, drains to `Z`, then raises (verified by reusing a pooled connection right after
  an error).
- `pg_pool(cfg)` (channel-backed, `pool_size` default 4), `pg_pool_acquire`, `pg_pool_release`,
  `pg_pool_with(pool, fn(h) => …)` (releases on success and failure), `pg_pool_close`.
- `pg_migrate(h, dir)`: sorted `*.sql`, skips versions already in `schema_migrations`, each file in
  BEGIN/COMMIT, rollback + `E_POSTGRES` on failure (version not recorded → next call retries).
  Extended `tests/fixtures/postgres_fake.py` (schema_migrations queries, extended INSERT, BEGIN/COMMIT)
  and test `postgres_pool_migrations_and_error_drain_work`.

### Performance (v5) — interpreter side-effect hot builtin calls inside `loop_while`
- `fn try_loop_while_fast` now accepts one `when <hot builtin>(args) { _ => pure }` item per body
  (`vec_push`/`vec_set`/`dict_set`/`buf_push`/`vec_clear`/`dict_clear`) with state/tuple/outer/literal
  args. Pure items (incl. the arm body) are evaluated before the call; a bailout after side effects
  continues generically from the current state via `loop_while_finish` (shared with the generic
  `loop_while` arm) so completed iterations are never replayed. 200k `vec_push` interp: 66–74 ms → 19–21 ms.
  Extended test `aot_loop_while_side_effect_fast_path_matches_interp` with `dict_set` literal-key case.

### Networking — DNS MX / SRV / TXT records
- `net_resolve(host, {type: "MX"|"SRV"|"TXT", server, port, timeout_ms})`: structured MX
  `{preference, exchange}`, SRV `{priority, weight, port, target}` (sorted), TXT strings (multi-string
  records concatenated); CNAME followed for all types; truncation still falls back to TCP. Fixture
  `tests/fixtures/dns_fake.py` (UDP+TCP), test `dns_resolve_mx_srv_txt_records_and_tcp_fallback` with
  interp/AOT parity.

### Tooling — `ail profile` + `docs/BNF.md`
- `ail profile <trace.jsonl> [-n N] [--json]`: per-node aggregation of `--trace` / `AIL_TRACE` JSONL
  (total/max/avg ms, calls, contract failures), sorted by total time; JSON mode for tools. Test
  `profile_summarizes_trace_and_flags_bad_lines`.
- `docs/BNF.md`: normative EBNF for the parser (plan items, types/contracts, full expression precedence,
  `when` patterns/guards, `let ... in`, hole syntax, lexical rules and contextual keywords).

### Performance (v4) — side-effect hot builtin calls inside AOT `loop_while` register loops
- AOT register loop now compiles a body made of pure int expressions plus exactly one
  `when <hot builtin>(args) { _ => expr }` (`vec_push`/`vec_set`/`dict_set`/others in `hot_builtin_arity`,
  args = int state slots / scalar state / int or outer node values). Pure expressions (including the arm
  body) are evaluated before the call; on any bailout (overflow, `% 0`, call error) the generic loop resumes
  from the state at the start of the failed iteration, so completed iterations' side effects are never
  replayed and runtime errors are re-raised identically.
- 200k iterations with `vec_push`: 28–32 ms → **9–10 ms** (AOT). Test
  `aot_loop_while_side_effect_fast_path_matches_interp` covers scalar/tuple state, 3-arg `vec_set`,
  mid-loop overflow fallback without duplicate pushes, nested two-call fallback and runtime `E_CHANNEL`
  parity between interp and AOT.

### Concurrency — recv timeout + `std/async` (timer / timeout / channel select)
- `recv(ch, {timeout_ms: N})` (or bare integer) returns `{value: v}` | `{timeout: true}` | `nil` (closed)
  using `mpsc::Receiver::recv_timeout`; no busy spin.
- `use "std/async" as a`: `a::after(ms, fn)` (timer task), `a::timeout(ms, fn)` ->
  `{ok: true, value}` | `{ok: false, timeout: true}` | `{ok: false, error: e}` (returns early; task detaches),
  `a::select(channels, timeout_ms)` -> `{index, value}` | `{timeout: true}` | `nil` (all closed).
  Test `concurrency_recv_timeout_and_async_module_work` (interp + AOT parity, timing bound).

### Ecosystem — self-hosted PostgreSQL wire-protocol client (`std/postgres`)
- `use "std/postgres" as pg`: `pg_connect({host, port?, user, password?, database?, tls?, ca_file?, ca_path?, verify_tls?, timeout_ms?})`,
  `pg_connect_unix(socket_path, cfg)`, `pg_query(h, sql)`, `pg_exec(h, sql, params)`, `pg_close(h)`.
- Pure AIL on `net_*` + crypto builtins: StartupMessage, AuthenticationOk / cleartext / MD5 /
  SCRAM-SHA-256 (PBKDF2-HMAC-SHA256, ClientProof, constant-time ServerSignature check), TLS via
  SSLRequest + `net_tls_connect`; simple Query and extended Parse/Bind/Describe/Execute/Sync with text
  params (`nil` -> NULL). Results `{columns, rows, tag}` (text format); server errors -> `E_POSTGRES`
  with SQLSTATE in the message.
- Test `self_hosted_postgres_module_interoperates`: fake PostgreSQL server fixture
  (`tests/fixtures/postgres_fake.py`) covering trust/cleartext/MD5/SCRAM/TLS auth, simple + extended
  queries, NULLs, error replies and bad password, interp + AOT parity; plus a real local PostgreSQL
  16 check over the unix socket (peer auth) when available.

### Static checks (v3) — contract shapes for literal list/map expressions
- `contract_shape_check` replaces the primitive-kind-only contract check: contracts with nested
  `record` / `list<T>` / `map<K, V>` / union / optional shapes are checked statically against literal
  expressions (recursively, through type aliases). Errors are `E_STATIC` (exit 15) and pinpoint the path:
  `contract record{x: number, y: string} at field `y`: contract string wants string, expression is number`,
  `contract record{x: number, y: number}: record literal is missing field `y``,
  `contract list<number> at item 2: ...`, `contract map<string, number> at key `b`: ...`,
  `contract ... matches none of the union alternatives (...)`.
- Conservative: non-literal expressions and unknown kinds stay runtime `E_CONTRACT`; extra record fields are
  allowed (matches runtime `TypeExpr::matches`). Literal record mismatches that used to fail at runtime now
  fail in `ail check` / before execution. Test `static_checks_contract_shapes`.

### Performance (v3) — `when` pattern fast paths (VM, interpreter, AOT register loop)
- VM `Op::Pattern` and interpreter `Expr::When` skip `BTreeMap` allocation for wildcard / untyped bind /
  literal (nil/bool/num/str) arms; AOT emits allocation-free inline pattern tests (`eval::rt::pat_*`).
- AOT `loop_while` i128 register fast path now compiles `when` expressions (wildcard, untyped bind, literal
  arms, guards, nested `when`) straight into register code; 200k-iteration `when` bodies: 18–20 ms → <1 ms.
- Interpreter defers the local-frame copy until a pattern arm actually matches (no regression on failed
  literal arms): 300k-iteration literal-`when` loop 98–99 ms → 92–99 ms; bind/guard loops 10% faster.
- Test `aot_loop_while_when_register_fast_path_matches_interp` (interp vs AOT parity + fallback for typed bind
  and i64 overflow).

- Interpreter `loop_while` gets the same register-program fast path as AOT: scalar int/bool state or
  fixed-length (<=8) int tuple state, pure int/bool conditions and bodies, `when` (wildcard / untyped bind /
  literal arms + guards + nested), and outer int/bool node snapshots. 200k iterations 50–74 ms → 4–11 ms
  (~7–10x); any overflow, `% 0`, builtin call, list/map pattern, typed bind or non-int state falls back to
  the generic loop (side-effect-free, so semantics identical). Test
  `interp_loop_while_register_fast_path_and_fallbacks`.

### Static checks (v2) — builtin arity, strict argument kinds, return-kind inference
- `builtin_arity(name) -> Option<(min, max)>` for all 290 builtins, derived mechanically from the runtime
  `need`/`need_args` checks (10 manual entries: `print` 0..n, `merge` 2..n, `stop`/`continue` 1, `fold_while` 3-4,
  `bytes_to_text(_lossy)` 1, `xml_find` 2, `html_serialize`/`xml_serialize` 1). Wrong-arity builtin calls are now
  compile-time `E_STATIC` (`builtin `len` expects 1 arg, got 0`), no longer runtime `E_ARITY`.
- `builtin_arg_accepts(name, idx)`: strict argument kinds for upper/lower/trim/parse_json/read_file/write_file,
  split/contains/replace/join, int, map/filter/all/any/fold/fold_while/sort/sum/min/max, keys/entries/put/get_or/
  update/merge, range, abs/floor/ceil/round/sqrt (`values` accepts map or list). Wrong literal/known-kind argument
  becomes `E_STATIC` (`builtin `upper` argument 1 expects string, got number`; swapped `map(fn, xs)` gives
  `builtin `map` argument 1 expects list, got fn`). Lexically shadowed names (lambda params, `let`, pattern binds)
  and unknown kinds are skipped — no false positives.
- `infer_kind` now knows builtin return kinds (str/json/type/upper/... → string; len/sum/int/... → number;
  split/lines/keys/map/filter/... → list; put/merge → map), so `x: number = upper("a")` and
  `y: string = len("a")` are `E_STATIC`.
- Unit test `every_builtin_has_a_static_arity` (guards future builtins), integration test
  `static_checks_catch_builtin_arity_errors` + `static_checks_catch_builtin_argument_kinds`; updated three legacy
  tests that asserted runtime `E_TYPE`/`E_ARITY` for statically-detectable mistakes to expect `E_STATIC`.

### Performance (v2) — cached AOT runtime rlib + hot-builtin direct calls
- AOT builds no longer recompile the ~24k-line embedded runtime every time: `codegen::runtime_source()` emits it as
  crate `ailrt`, compiled once per runtime hash into a cached rlib (`librt_<hash>.rlib` in `$XDG_CACHE_HOME/ail`,
  `~/.cache/ail` or `AIL_CACHE_DIR`; temp-file + atomic rename). Generated programs are ~50 lines referencing
  `extern crate ailrt`. `ail build`: **20.9 s cold → 0.67 s warm**; AOT runtime identical; full suite 350 s → 120 s.
- AOT codegen emits direct stack-slice calls (`eval::rt::hot1/2/3`) for fixed-arity hot stdlib builtins
  (`vec_*`, `dict_*`, `buf_*`, `net_read*`, `net_write`, `net_close`, `net_peer`, `net_local`), bypassing the
  generic `Vec<Value>` + `call_builtin` dispatch.
- AOT int-state loop fast paths (`loop_while` scalar and tuple register loops) now accept outer node variables as
  bounds/constants: each is snapshotted once into an i128 register before the loop (`.as_int()`, fallback to the
  generic path when non-int), so `loop_while([0, 0], s => s[1] < n, ...)` with a node `n` runs register-fast
  (200k iterations: 24 ms → <1 ms) instead of falling back to per-iteration list allocation.
- Test fix: `builtin_tls_server_and_mutual_tls_work` retries the untrusted / missing-client-cert probe only on
  connection refused (inline in the client `seq`, keeping clients in the same AIL layer as `http_serve`);
  documented the `http_serve` layering deadlock in STDLIB/AI_PROMPT.
- Test ports: all integration tests use disjoint port windows (fixed flaky parallel overlap in the TLS mTLS test).

### Ecosystem (v1, part 3) — TLS over raw sockets, self-hosted Redis/SMTP/MQTT, property+fuzz tests
- `net_tls_connect(h, host, opts)` / `net_tls_accept(h, cert, key, {client_ca})`: upgrade an existing TCP
  `net_*` handle to pure-Rust TLS 1.3 in place (new `NetHandle::Tls` variant; read/write/read_exact/
  read_all/peer/local/close work unchanged on the handle).
- New AIL-source std modules (embedded via `include_str!`, `use "std/x"`):
  `std/redis.ail` (RESP2 client: simple/error/int/bulk/array replies, binary-safe bulks, `redis_connect`/
  `redis_connect_tls`/`redis_cmd`/`redis_close`), `std/smtp.ail` (`smtp_send`: EHLO multiline, STARTTLS +
  implicit TLS, AUTH PLAIN with NUL bytes, MAIL/RCPT/DATA, CRLF normalization + dot-stuffing, QUIT),
  `std/mqtt.ail` (MQTT 3.1.1: CONNECT with optional user/pass, QoS0 PUBLISH with retain, SUBSCRIBE/
  SUBACK, PACKET read -> `{topic, payload}` or `nil` on timeout, PINGREQ, DISCONNECT). New fail kinds
  `E_SMTP`, `E_REDIS`, `E_MQTT`, `E_NET`.
- Tests: `self_hosted_redis_smtp_mqtt_modules_interoperate` (fake python RESP/SMTP/MQTT servers, TLS paths
  via the pure-Rust TLS stack, interp + AOT, smtp transcript checked for dot-stuffing and `tls=1`),
  `property_random_program_equivalence_interp_vs_aot` (seeded random arithmetic/list/string/when/json
  programs: identical output in interp and AOT), `fuzz_std_parsers_return_structured_results_never_panic`
  (random byte strings through 12 std parsers: every failure is a structured `E_*` error map, no panics,
  interp == AOT). Total **7 unit + 83 integration**.

### Ecosystem (v1, part 2) — pure-Rust TLS 1.3 (client + server), OpenSSL removed
- New TLS 1.3 stack in `src/stdlib.rs` with zero dependencies: SHA-384, generic HMAC/HKDF (SHA-256 /
  SHA-384, HKDF-Expand-Label), X25519 (RFC 7748 ladder), a generic Montgomery bignum, ECDSA P-256
  (verify + sign + public-from-private), RSA (PKCS#1 v1.5 verify, PSS verify + sign, MGF1), PEM/DER
  readers, X.509 certificate parser (issuer/subject, validity, SPKI RSA/P-256, basicConstraints, SAN
  DNS/IP), chain verification with system CA bundle / `ca_file` / `ca_path` (parsed roots cached),
  wildcard hostname matching, private key parsing (PKCS#8, PKCS#1 RSA, SEC1 EC).
- Protocol: record layer (AES-GCM, sequence nonces, alerts, close_notify), ClientHello/ServerHello,
  EncryptedExtensions (ALPN), Certificate, CertificateRequest, CertificateVerify, Finished, key
  schedule; suites `TLS_AES_128_GCM_SHA256` / `TLS_AES_256_GCM_SHA384`; X25519 key shares; mTLS both
  directions (server sends `certificate_required` fatal alert on missing/invalid client cert).
- `TlsStream` / `TlsServerCtx` rewritten over the new stack; `https://`, `wss://`, `http_serve` TLS
  and `ws_serve` TLS all use it. Removed the OpenSSL `dlopen` block, the Windows DLL bundling
  (`vendor/windows/` 6.7 MB of DLLs deleted, `prepare_windows_openssl`/`deploy_windows_openssl_beside`
  removed); https no longer falls back to curl.
- Verified interoperable with OpenSSL via Python `ssl` and `openssl s_server`: RSA-2048 and ECDSA
  P-256 servers, TLS_AES_256_GCM_SHA384, mTLS with ECDSA client certs in both directions, hostname
  mismatch rejection, `verify_tls: false`.
- Tests: 5 new unit tests (`x25519_rfc7748_vectors`, `hkdf_sha384_and_hmac_vectors`,
  `p256_ecdsa_rfc6979_and_roundtrip`, `rsa_pkcs1_verify_openssl_vector`,
  `rsa_pss_sign_verify_and_openssl_interop`) and integration test
  `pure_rust_tls_ecdsa_mtls_and_hostname_checks` (fixtures `tests/fixtures/pure_tls_*` +
  `pure_tls_peer.py`). Total **7 unit + 80 integration**; existing `builtin_tls_*` tests pass on the
  new stack.

### Ecosystem (v1) — raw sockets, pure-Rust DNS, CI
- 16 new `net_*` builtins (stdlib.rs) on an integer handle table: TCP connect/listen/accept, stream
  read/read_exact/read_all/write/close/peer/local, UDP bind/send/recv, Unix listen/connect; IPv4 + IPv6;
  per-call `timeout_ms` (default 30s) -> `E_NET` on timeout, `nil` for accept/udp_recv timeouts.
  `E_NET` is a new error code (bad/closed handle, wrong kind, timeout, DNS failure, out-of-range port).
- Pure-Rust DNS client (RFC 1035): `/etc/hosts` first, then UDP query to the first nameserver in
  `/etc/resolv.conf` (override `{server, port}`), A + AAAA, CNAME following (up to 6), name compression,
  TCP fallback on the TC bit, per-family failure tolerated, IP-literal passthrough. No getaddrinfo/resolv
  library use.
- `.github/workflows/ci.yml`: build, `cargo test --release`, CLI smoke on ubuntu-latest.
- Docs: `docs/STDLIB.md` "Raw sockets and DNS" section, `docs/AI_PROMPT.md` builtin list.
- Test: `raw_tcp_udp_unix_sockets_and_dns_work_in_interp_and_aot` (TCP echo on an ephemeral port with
  `task`+`accept`+`net_peer`, UDP send/recv + timeout nil, a fake DNS responder written in AIL proving the
  A-record parse path, IP literal resolve, Unix socket echo; interp + AOT identical output, 0.07s).
  Total **2 unit + 79 integration**.

### Performance (v1, part 2) — AOT `loop_while` tuple-state register fast path
- `codegen.rs`: new `st_num`/`st_bool` compilers for loop states; literal-lambda `loop_while` whose state is
  a fixed-length int list (`[a, b, ...]`, 1..=8) with `s[k]` indexing is unboxed into i128 registers
  `__lwv0..`; overflow/out-of-range/non-int init/opaque shapes fall back to the generic Value loop, so
  semantics are unchanged (`stop()`/`continue()`/float promotion/nested states all take the generic path).
- AOT `loop_while([a, i], s => s[1] < 1e6, s => [s[0] + s[1] % 7, s[1] + 1])`: 110 ms → ≤5 ms (1e6 iters;
  interp unchanged 270 ms). Scalar int loop stays 1.09 ms.
- Test: `aot_loop_while_tuple_state_register_fast_path_matches_interp` — interp output == AOT output for the
  fast path (1e6 iters, equals `fold` result), 3-register tuple, and the fallbacks (float init, i64 overflow,
  string state, `stop()` body, scalar loop). Total **2 unit + 78 integration**.

### Performance (v1) — mutable `vec_*` / `dict_*` handles, copy-on-write `put`
- New handle builtins mirroring `cell` (integer id into a thread-safe table): `vec_new`/`vec_from`/`vec_push`/
  `vec_get`/`vec_set`/`vec_pop`/`vec_len`/`vec_slice`/`vec_extend`/`vec_clear`/`vec_to_list` and
  `dict_new`/`dict_from`/`dict_set`/`dict_get`/`dict_has`/`dict_del`/`dict_len`/`dict_keys`/`dict_extend`/
  `dict_clear`/`dict_to_map`. Mutators return the handle so they chain in `loop_while` state.
  Unknown handle -> `E_CHANNEL`, bad key -> `E_TYPE`, `vec_set` out of range -> `E_INDEX`; handles are
  opaque integers across interp and AOT.
- `put` is now copy-on-write: new `MapData::put_entry` clones the sorted entry vector (shared `Arc` keys and
  values) and binary-searches instead of rebuilding a `BTreeMap<String, _>` (no per-key string alloc).
  `Value::map_sorted` builds a map from already-sorted `Arc<String>` entries.
- Interp measurements (n=20000): map build loop `22.4s` (put/quadratic) -> `0.05s` (`dict_set`);
  list append loop `0.40s` (`flat_map`/quadratic) -> `0.02s` (`vec_push`); 200k `vec_push` + 100k `dict_set`
  ~0.07s in interp and ~0.07s AOT.
- Self-hosted stdlib switched to handle-based accumulation: `std/json` arrays/objects, `std/csv` rows,
  `std/regex` `rx_decode` / `re_find_all` / `re_split` (all previously O(n^2)).
  `std/json` roundtrip of 5000 records (207KB) 1.46s interp; `re_find_all` over ~26KB text 0.52s interp.
- Test: `mutable_vec_and_dict_build_large_containers_in_linear_time` (interp + AOT, 200k pushes, 100k
  inserts, all ops, error codes, `put` parity). Total **2 unit + 77 integration**.

### AI CORE M6 (v5) — self-hosted `std/regex`
- New `std/regex.ail` (~350 lines pure AIL): code-point matcher with byte offsets, recursive-descent
  pattern parser (mutually recursive lambda group), backtracking VM with explicit task/choice stacks and a
  2M-step budget → `E_REGEX`; `re_test` / `re_find` / `re_match` / `re_find_all` / `re_replace` / `re_split`
  with the builtin's arities (flat import shadows the builtins). Added `Some("regex") => "E_REGEX"` to
  `b_fail`.
- Supported: literals, `.` (not newline), classes incl. `\d \D \w \W \s \S` and ranges/negation,
  `^ $`, `\b \B`, `(...)` `(?:...)` `(?P<n>...)` `(?<n>...)`, alternation, greedy+lazy quantifiers,
  `{m} {m,} {m,n}`, backrefs `\1..\9`, `(?i)`. Not supported: lookahead/lookbehind, Unicode property
  classes, non-ASCII `\w`/case folding (use the builtin).
- Test: `self_hosted_std_regex_module_matches_builtins` (29-case corpus equal to builtin for
  match/find_all/replace/find/split, named replacement, `$$`/`${N}`, unicode offsets, malformed-pattern
  E_REGEX, lookahead-limit assertion, bulk find_all/replace, flat-import shadowing, interp + AOT).
  Total **2 unit + 75 integration**.

### AI CORE M6 (v4) — self-hosted `std/date`
- New `std/date.ail` (pure AIL, ~180 lines): `date_parse` (ISO 8601 + RFC 2822), `date_parts(_tz)`,
  `date_from_parts` (tz_offset_min + UTC/Z/GMT/UTC±N tz strings), `date_format(_fmt/_tz)` (all specifiers),
  `date_add`, `date_diff`. Embedded (`use "std/date"` / `as d`), errors `fail(..., "date")` → `E_DATE`.
- Known limit: IANA zone names stay in the builtin (no tzdata in AIL); fixed offsets fully covered.
- Test: `self_hosted_std_date_module_matches_builtins` (30 ISO/RFC strings incl. E_DATE errors, parts over
  negative timestamps and offsets, 10 formats, 9 from_parts maps, add/diff, IANA-limit assertion,
  flat-import shadowing, interp + AOT). Total **2 unit + 74 integration**.

### AI CORE M6 (v3) — self-hosted `std/ini`
- New `std/ini.ail`: `ini_parse(text)` / `ini_write(map)` in pure AIL; embodied via `include_str!`,
  `use "std/ini"` (flat shadows builtins) or `use "std/ini" as i`. Errors `fail(..., "ini")` → `E_INI`
  (added to `b_fail` kinds).
- Test: `self_hosted_std_ini_module_matches_builtins` (17-text parse corpus values + error codes equal to
  builtin, 6 writer shapes, flat import shadowing, interp + AOT). Total **2 unit + 73 integration**.

### AI CORE M6 (v2) — self-hosted `std/csv` + csv_write header:false fix
- New `std/csv.ail`: CSV reader/writer in pure AIL — `csv_parse(text)`, `csv_parse_opts(text, opts)`,
  `csv_records(text)`, `csv_records_opts(text, opts)`, `csv_write(rows)`, `csv_write_opts(rows, opts)`
  (opts `{header, delimiter, types, trim}`). Byte state machine over `buffer`/`loop_while`: quoted fields,
  doubled quotes, embedded newlines, CRLF, UTF-8 BOM, blank-line skipping, typed cells, map/list writers.
  Errors `fail(..., "csv")` → `E_CSV` (added to `b_fail`'s kind table).
- Embedded via `include_str!`; `use "std/csv"` flat import shadows builtin `csv_parse`/`csv_records`/
  `csv_write` with the AIL implementations; `use "std/csv" as c` namespaces them.
- Fixed builtin bug found by the comparison: `csv_write(map_rows, {header: false})` produced an empty
  line per row instead of the keyed cells (docs: header:false omits the header only).
- Test: `self_hosted_std_csv_module_matches_builtins` (parse corpus × options incl. error codes equal to
  builtin, records, writers, flat-import shadowing, interp + AOT). Total **2 unit + 72 integration**.

### AI CORE M3d — tail-call elimination (interp + AOT)
- Proto VM: tail position tracked by the compiler (lambda body + `when` arm bodies); `Op::TailSelf` /
  `Op::TailRec` reuse the frame (`run_proto_stack` became a restart loop swapping `cur_l`/`cur_proto`/args).
  500k-deep self tail recursion, accumulator tail recursion, and 200k-deep mutual tail recursion run in O(1)
  stack.
- AOT: recursive lambda nodes and mutually recursive groups now build VM lambdas via
  `eval::rt::make_rec_lambda` / `make_lambda_group` (AST literal codegen `expr_lit_code` /
  `pattern_lit_code` in codegen.rs; removed the old `recursive_lambda_code` / `group_lambda_code`). AOT
  therefore gets the same TCO and the same depth guard (deep non-tail recursion is a catchable `E_DEPTH`
  instead of a native stack overflow).
- Test: `tail_calls_are_eliminated_in_interp_and_aot`. Total **2 unit + 76 integration**.

### AI CORE M3c — thicker static checks (`ail check` / `E_STATIC`)
- `static_check` now also reports: **lambda-call arity** (call to a lambda node with the wrong number of
  args; param/`let`/pattern shadowing respected), **`when` on a literal with no matching arm** (e.g.
  `when 7 { 0 => 1 }`), **non-exhaustive `when` over bool** (`when b { true => 1 }` missing `false`) and
  **over nil** (needs `nil =>` or catch-all). Dynamic subjects still raise catchable runtime `E_MATCH`.
- Both interpreters (`run`) and `check`/`build` share the pass, so these fail before any node executes.
- Two old tests that used literal `when` to trigger runtime E_MATCH were updated: the static case now
  asserts `E_STATIC` (exit 15), and the runtime `E_MATCH` cases use a dynamic subject (`int("7")`).
- Test: `static_checks_catch_arity_and_when_exhaustiveness`. Total **2 unit + 71 integration**.

### AI CORE M3b — mutual recursion between lambda nodes
- Lambda nodes that reference each other now form a **mutually recursive group** (`eval::lambda_groups`,
  SCC of lambda-to-lambda references), scheduled and evaluated as one unit in both the interpreter
  (`eval_lambda_group`, shared `Lambda.group: Arc<OnceLock<Vec<(String, Arc<Lambda>)>>>`, `Op::Rec(i)`) and
  AOT (dedicated layer with one `OnceLock<Value>` cell per member, `codegen::group_lambda_code`).
  Direct self-recursion keeps the `SelfRef` path; both can be mixed. Nested lambdas inside a group member
  capture siblings through the call frame.
- A cycle containing any non-lambda node is still `E_CYCLE` (exit 13), now with an explicit message.
  Interpreter scheduling moved from node units to unit scheduling (single node or group).
- `std/json.ail` decoder refactored from one big self-recursive `json_p` into a proper mutually recursive
  `json_value` / `json_arr` / `json_obj` group — corpus + error tests unchanged.
- Test: `mutual_recursion_groups_work_in_interp_and_aot` (2-node, 3-way, nested-lambda capture, mixed
  self+mutual calls, group value used by other nodes, non-lambda cycle error). Total **2 unit + 70 integration**.

### AI CORE M6 (v1) — self-hosted stdlib: embedded `std/json` + exponent literals
- New `std/json.ail`: JSON encoder + decoder written purely in AIL (`json_encode`/`json_decode`,
  recursive-descent over bytes, buffers, `loop_while`/`stop`; escapes, `\uXXXX` + surrogate pairs,
  clean catchable `fail(..., "json")` errors with offsets). Matches builtin `json(x)` / `parse_json(s)`
  on the test corpus.
- Embedded std module loader: `use "std/json"` (or `as j` for `j::json_*`) resolves to `include_str!`
  content compiled into the binary — no files on disk, works in interp and AOT the same way. A local
  `std/json.ail` next to the plan still takes precedence; unknown `std/<name>` → `E_IMPORT`.
- Lexer: numeric literals accept exponents (`1.5e3`, `2e-3`).
- Test: `self_hosted_std_json_module_works_in_interp_and_aot` (encode == `json()`, round-trip, escapes +
  surrogate pairs, `E_USER` error paths, aliased namespace, exponent literals, `E_IMPORT` for unknown std).
  Total **2 unit + 69 integration**.

### AI CORE M5 — named types (`type Name = <type>`)
- Top-level declarative type aliases (`type Point = record{x: number, y: number}`, unions, optionals,
  `list<T>`/`map<K,V>`/`record{...}` nesting). Usable in node contracts, `when` pattern bindings (`q: Point`)
  and hole contracts. `TypeExpr::Named` + `Plan.types`; aliases are expanded after `use` merging (a module's
  types reach its importers); unknown name / cyclic alias / conflicting duplicate is `E_STATIC` (exit 15),
  contract violations stay `E_CONTRACT` (exit 10). No generics, no nominal distinct types, no methods
  (deliberately not OOP). `ail fmt` round-trips `type` lines.
- Test: `named_types_work_in_contracts_patterns_imports_and_errors` (interp + AOT, imported alias, nested
  alias in patterns, union/optional, error paths). Total **2 unit + 68 integration**.

### AI CORE perf — loop_while AOT fusion (literal lambdas)
- AOT codegen now inlines `loop_while(init, fn(s) => cond, fn(s) => body)` when both callbacks are literal
  lambdas: emits a real Rust `loop` (no per-iteration closure/Value dispatch; `stop(v)`/`continue(v)` markers
  and `nil`-as-stop handled inline, identical semantics).
- Numeric fast path: when the cond and body are pure-int arithmetic/comparisons over the state param
  (`compile_bool2`/`compile_num2`), the loop runs as an i128 register loop; non-int states, float bodies or
  overflow fall back to the generic inlined loop from `init` (same semantics as the interpreter).
- Measured (1e6 iterations, median of 7): AOT scalar `loop_while(0, i => i < 1e6, i => i + 1)` was **16.5 ms**
  after inlining, now **1.09 ms** (≈ C -O2 loop range); list-state loop 158 → 110 ms (allocation-bound: one
  state list per iteration); interpreter scalar 76 ms (VM lambda dispatch — fast paths exist only in AOT for
  this shape). Test: `loop_while_and_depth_guard_work_in_interp_and_aot` extended with scalar fast path +
  non-int fallback.

### AI CORE M4 — concurrency (tasks, channels, cells) + AOT fold-range fallback fix
- `task(fn) -> handle` (OS thread, 8 MiB stack), `await(h)` (joins, re-raises the task's error with its
  original code; double/unknown handle `E_CHANNEL`), `channel([capacity])` (unbounded or bounded mpsc),
  `send`/`recv` (`{value: v}` | `nil` when closed & drained)/`try_recv`/`close`, `cell(init)` +
  `cell_get`/`cell_set`/`cell_update(c, fn)` (lock held across the callback). Value-shaped handles, no
  statement syntax. `Value` is `Send + Sync`, so runtime threads (`http_serve`) share the same handles.
- **Fix**: AOT codegen for fused `fold(range(n), init, pure-int-lambda)` and `fold(range(a,b), ...)`
  passed shadowed i64 `__re`/`__ra`/`__rb` to the runtime `range` fallback without `Value::Int`, so the
  generated Rust failed to compile (pre-existing, hit by `fold(range(1000000), 0, (a,x) => a + x*x)`).
  Fixed 5 sites; regression test `aot_fused_fold_range_fallbacks_compile_and_run`.
- Performance check (old 1a433f9 binary vs new): interpreter numeric 3.01→2.39 ms, recursive fib(25)
  29.8→28.0 ms, generic word-fold 10.50→10.64 ms — no measurable regression from the depth guard.
- Test: `channels_tasks_and_cells_work_in_interp_and_aot` (producer task → channel → loop recv, 2 tasks
  × 500 cell_update = 1000, closed-channel semantics, bounded channel + try_recv, task error → E_USER at
  await). Total **2 unit + 67 integration**.

### AI CORE M3 — loops (`loop_while`) + recursion depth guard
- New builtin `loop_while(init, cond_fn, body_fn)`: runtime loop (no recursion) over any state value; the
  body mutates a `buffer` or returns the next `[acc, i]`/record state; `stop(v)` breaks with `v`
  immediately, `continue(v)`/plain value continues, `nil` stops with the current state (same markers as
  `fold_while`). Works in interpreter and AOT.
- **Depth guard** (`MAX_CALL_DEPTH = 1000`, `DepthGuard` around interpreter `call_lambda` and every native
  closure call): deep recursion is now a catchable `E_DEPTH` JSON error instead of a stack-overflow abort
  (`s(3000)` used to die with exit 134 / core dump). Tail-call optimization is not implemented — long
  iterations use `loop_while`.
- Test: `loop_while_and_depth_guard_work_in_interp_and_aot` (100k-iteration sum, `stop()` early exit,
  buffer mutation inside the loop body, shallow recursion, `bomb(5000) -> E_DEPTH`; interp + AOT).
  Total **2 unit + 65 integration**.

### AI CORE M2 — mutable byte buffer (`buffer`)
- New first-class contract type `buffer` (parse/type/validate/equality by handle identity; `type(b) == "buffer"`,
  `json(b)` is a base64 snapshot, `str(b)` is `buf<len>`). Implemented inside the existing 0xFFF0 matrix/bytes
  tag with a `MatrixData.buf: Option<Arc<Mutex<Vec<u8>>>>` discriminator (`as_buf_ref`), so the 8-byte NaN-boxed
  `Value` and every existing tag/dispatch path are untouched; matrix/bytes accessors exclude buffer values.
- Builtins: `buf_new(size [, fill])`, `buf_from_bytes`, `buf_to_bytes`, `buf_len`, `buf_get`, `buf_set`,
  `buf_push`, `buf_fill`, `buf_slice`, `buf_copy` (boundaries `E_INDEX`/`E_ARGS`/`E_TYPE`). Mutators return the
  buffer so nodes chain by dataflow; shared handle means every clone sees mutations; snapshot via `buf_to_bytes`.
- FFI: `buffer` (alias `buf`) parameter type in `ffi_call` signatures passes the buffer's data pointer (lock
  held during the call) — e.g. `ffi_call(h, "memcpy", "ptr(buffer, buffer, ulong)", [dst, src, 5])`. Return type
  `buffer` is rejected (`E_FFI`).
- Tests: `mutable_buffer_ops_work_in_interp_and_aot` (fill/copy/get/set/slice/len/from_bytes/push/type +
  error codes) and an FFI `memcpy`-into-buffer case in `ffi_calls_libc_symbols_in_interp_and_aot`; interp + AOT.

### AI CORE M1 — FFI (C ABI): call anything
- New builtins `ffi_open(path?)`, `ffi_call(handle, symbol, signature, args?)`, `ffi_close(handle)`:
  `dlopen`/`dlsym` on Unix (macOS-safe), `LoadLibraryA`/`GetProcAddress` on Windows — libc, system APIs and
  third-party shared libraries are callable from AIL. Signature syntax `"long(char*)"` with C types
  `void/int/uint/long/ulong/double/string(char*)/ptr(void*)`; returned `char*` is copied back as a string
  (NULL -> `nil`), pointers travel as `Int`, handles are small integers (`E_FFI` on missing library/symbol/
  bad signature/closed handle, `E_ARGS` on arity mismatch). v1: <=6 integer/pointer/string args or <=8
  doubles (no mixed int+double ABI); double/void return for the double path.
- Works in the interpreter and in AOT binaries (same embedded runtime, no extra link step; `libdl` on Linux).
- New `docs/AI_CORE.md` roadmap (kernel primitives vs self-hosted AIL stdlib; M1 FFI -> M2 mutable buffer
  -> M3 loops/recursion safety -> M4 concurrency -> M5 user types -> M6 self-hosted stdlib).
- Test: `ffi_calls_libc_symbols_in_interp_and_aot` (`getpid`, `strlen`, `abs`, `strdup`, `libm sqrt`,
  error/close semantics; interp + AOT). Total **2 unit + 63 integration**.

### Pure-Rust SQLite engine — no C compiler
- **Removed the C build dependency**: deleted `build.rs` and `vendor/sqlite3.c`; the project now has no C sources, no build script, zero Cargo dependencies, and no AOT native-library linking step. Building needs only the Rust toolchain (its standard platform linker); SQLite compiles nowhere at build time.
- **Built-in SQLite 3 file format**: pure-Rust reader/writer for ordinary rowid tables — `sqlite_master` page 1, multi-page table B-trees (leaf + interior pages with splits), overflow-page payload chains, all record serial types (NULL/int8..int64/float/text/blob/0/1), `INTEGER PRIMARY KEY` NULL-column rowid aliasing, type affinity on writes, autoindex B-trees (true B-tree splits, no duplicate separator keys) for single/composite `PRIMARY KEY` and `UNIQUE` constraints, and `AUTOINCREMENT` via persisted `sqlite_sequence`. Output passes `PRAGMA integrity_check` and interoperates bidirectionally with Python `sqlite3` (including large blobs, 12k-row multi-level indexes, composite constraints, explicit Python inserts/updates/deletes).
- **Built-in SQL engine**: tokenizer/parser/evaluator for `CREATE [TEMP] TABLE [IF NOT EXISTS]` (constraints/defaults/affinities), `DROP TABLE [IF EXISTS]`, `INSERT` (multi-row, column lists, defaults), `SELECT` (`DISTINCT`, `WHERE`, inner/left/cross joins, `GROUP BY`, `HAVING`, `ORDER BY` aliases/ordinals/ASC/DESC, `LIMIT`/`OFFSET`, `*`/`table.*`), `UPDATE`, `DELETE`, `BEGIN`/`COMMIT`/`ROLLBACK`; expressions, `?`/`?N`/`:name`/`@name`/`$name` params, three-valued NULL logic, `IS [NOT] NULL`, `IN`, `LIKE`, `BETWEEN`, `||`; aggregates `COUNT/SUM/AVG/MIN/MAX/TOTAL/GROUP_CONCAT`; scalar functions `LOWER/UPPER/LENGTH/ABS/ROUND/COALESCE/IFNULL/NULLIF/SUBSTR/TRIM/TYPEOF/HEX/INSTR/REPLACE/UNICODE/CHAR/RANDOM`; `sqlite_master`/`sqlite_schema` and `sqlite_sequence` virtual queries.
- **Same API and errors**: `sqlite_query`/`sqlite_exec`/`sqlite_batch` semantics, parameter binding (list/map/blob_base64/JSON values), transaction rollback, `:memory:`, error codes/messages preserved (`E_DB`, `E_TYPE`).
- Tests: new `builtin_sqlite_engine_sql_subset_autoindex_and_file_interop_work_in_interp_and_aot` (SQL features, constraints, rollback, joins/aggregates, Python-created DB with 300-row index + 42 KB blob, Python `PRAGMA integrity_check` validation, interp + AOT); total **2 unit + 62 integration**; Windows executable refreshed and smoke-tested.

### Remaining boundaries closed
- **HTTP/2**: native client and server. TLS ALPN `h2` (OpenSSL `SSL_set_alpn_protos` / `SSL_CTX_set_alpn_select_cb`) and cleartext `h2c` prior knowledge; full HPACK (static/dynamic tables, RFC 7541 Huffman decoder, integer/string primitives); HEADERS/CONTINUATION/DATA/SETTINGS/PING/WINDOW_UPDATE/GOAWAY/RST_STREAM framing; request/response flow control including >64 KiB bodies both directions; `http_request` opts `http2: true` (h2c or require h2) / `http2: false` (force HTTP/1.1); `https://` negotiates `h2, http/1.1` by default; `http_serve` recognizes ALPN h2 + h2c preface; interop verified with curl (HTTP/2) and nghttp2.org, plus AIL client/server.
- **ZIP64 + encrypted ZIP**: Zip64 EOCD locator/record and Zip64 extra fields on read; Zip64 EOCD/extra writing when >65535 entries or large offsets; traditional PKWARE ZipCrypto encryption (`zip_create` `{password}`; `zip_read`/`zip_extract` password opts, 12-byte header + CRC high-byte check) and WinZip AES-128/192/256 encryption (`encryption: "aes"` etc.; AE-2, PBKDF2-HMAC-SHA1 1000 iterations, AES-CTR little-endian counter, 10-byte HMAC-SHA1); wrong/missing password `E_ZIP`; `zip_list` reports `encryption`; Python `zipfile` validates ZipCrypto + 66000-entry Zip64 and pyzipper validates AES archives in both directions.
- **YAML**: anchors/aliases (`&`/`*`) in block and flow collections, merge keys (`<<`), standard tags (`!!str/int/float/bool/null/binary`), multi-document streams (`yaml_parse_all`/`yaml_write_all`), cross-checked with PyYAML.
- **WebSocket**: RFC 7692 `permessage-deflate` with `client_no_context_takeover`/`server_no_context_takeover` (stored-block stateless payloads; tolerant sync-flush inflate; fragmented compressed messages) and `Sec-WebSocket-Protocol` negotiation (`subprotocols`/`subprotocol`; result `protocol`/`permessage_deflate`; handler receives `protocol`); interop with Python `websockets` both directions; `ws_exchange`/`ws_serve` opts.
- **Windows IANA time zones**: compressed ~499-zone TZif bundle embedded in the runtime as fallback when no system tzdata/TZDIR is present (works on Windows); `AIL_TZ_BUILTIN=1` forces embedded data.
- **SQLite**: now superseded by the pure-Rust engine above (no `build.rs`, no C compiler, no vendored amalgamation; real SQLite 3 file format).
- **Windows TLS self-contained**: OpenSSL 3 DLLs vendored under `vendor/windows/` (with license), embedded into the Windows `ail.exe` and extracted to a temp dir at startup, and copied beside AOT outputs by `ail build`; loader searches bundled dir, `AIL_DLL_DIR`, exe dir, PATH, Git for Windows/MSYS2/OpenSSL/Python dirs using `LoadLibraryExA(LOAD_WITH_ALTERED_SEARCH_PATH)` so dependent `libcrypto` loads. Windows HTTPS, WSS, HTTP/2 and mTLS work with no external OpenSSL install and no PATH setup.
- **Windows server fix**: accepted sockets in `http_serve_conn`/`ws_serve_conn` are forced back to blocking (Windows nonblocking listener inheritance) so TLS handshakes, h2c and WebSocket handshakes work.
- Tests: 2 unit + 62 integration (YAML anchors/merge/tags/multi-doc, ZIP64 + encryption, WebSocket deflate/subprotocols, HTTP/2 h2c + TLS ALPN + curl interop + flow control); Windows smoke covers embedded tzdata, built-in SQLite, TLS ALPN HTTP/2, WSS deflate/subprotocol.

### Core language
- Plan-graph execution: `name [: contract] = expr` nodes, dependency inference, parallel layers on OS threads, pure dataflow effect ordering.
- Contracts: `number string bool nil list<T> map<K,V> record{...} T? T | U`, static primitive-kind checks at `ail check` time.
- Holes: `?{T}` resolved via `--holes` or `--resolve-cmd` (JSON `{value, confidence, source}` supported; provenance recorded in `--trace`).
- Pattern dispatch `when` with guards, list/map destructuring, typed bindings, nested `when`; no `if`/`while`.
- Lambdas `x => e`, `(a, b) => e`, `fn() => e`; anonymous sink nodes; `use "file.ail"` imports.
- Exact i64 integer arithmetic with checked overflow fallback to f64; JSON ints stay exact.
- Direct recursion in lambda nodes (`fact = n => ... fact(n-1)`); `attempt(thunk, handler)` error recovery with `{code, msg, node}` maps.
- `and/or/not` aliases; structured JSON errors with line/column and did-you-mean; `E_EFFECT` static checks for write/write, read/write and glob-directory conflicts.

### Performance
- **Multi-use map/fold fusion**: plan optimizer now inlines a pure `map` expression into every `fold(name, ...)` consumer even when the map node is also used by `len`/indexing, keeps the map node for those consumers, fuses the fold through the cloned map, and removes the map node only if no uses remain. 100k rows fold + len/index: 16.16→2.18 ms AOT / 22.30→3.09 ms interp; nested pairs 10.93→2.11 / 14.49→2.83 ms.
- **Contiguous string tables + `map(range, str)` builders**: `Value::Strs` now stores one `String` buffer + `Vec<usize>` offsets instead of `Arc<String>` per item, so `lines`/`split`/`glob` and string maps use two allocations per whole list. Interpreter and AOT recognize `map(range(...), i => str(expr))` (numeric/identity expressions) and fill the table directly, with fallback on overflow/non-int. 100k `map(range, i => str(i))` + len/index: 13.19→2.67 ms interp, 11.01→2.07 ms AOT (C malloc+snprintf reference 5.06 ms); concatenation templates (`"item-" + str(i)`) also build tables directly (2.60 ms AOT). AOT runtime errors now include the originating node source line (`line` field), matching the interpreter.
- Unboxed record tables and matrices: `Value::Recs` (sorted schema + flat `Vec<Value>`, one `Arc` for the whole table) and `Value::Matrix` (fixed-width nested rows flat; matrix tag uses nonzero payload under `0xFFF0`, keeping `-inf` sentinel payload 0). Interpreter/AOT `map(range, i => {fields})` and `map(range, i => [items])` build tables directly (AOT shares schema via `OnceLock`); hot builtins (`len/get/has/values/json/str/type/print`), indexing, pattern matching, equality, contracts and `validate` handle them; generic ops materialize lazily. Unfused 100k record build 18.0→3.00 ms interp / 9.71→1.80 ms AOT (C 0.99); nested pairs 11.45→2.56 / 6.73→1.49 ms (C 1.01). 49 tests.
- Unboxed `Value::Floats(Arc<Vec<f64>>)` with interpreter/AOT float fast paths (`map`/`fold`/`sum`/`min`/`max`/indexing/JSON/display/pattern/contracts), float division/modulo zero checks preserved; 200k float map+fold 11.93→1.74 ms interp, 8.37→1.30 ms AOT (C 1.12).
- Compact inline containers: `ListData` small lists (≤4) stored inline in the `Arc`; `MapData` small records (≤4) inline with `Arc<String>` keys interned once per literal (and AOT `OnceLock` statics); `Value::record1..4`/`list1..4` avoid intermediate `Vec`; AOT caches string literals and constant-key indexing (`index_str`/`index_int`); VM `Op::Map`/`Op::List` build compact values directly.
- Plan optimizer (`optimize_plan`): inline single-use pure `map` nodes, fuse `fold(map(src,f), init, g)` via capture-avoiding substitution, simplify constant list/record projections. Rows map+fold 45.4→0.67 ms AOT (C 0.99), nested pairs 13.7→0.59 ms (C 1.01), interp 2.38/0.92 ms; unfused 100k record build 29.9→9.71 ms AOT.
- **8-byte compact Value**: NaN-boxed 64-bit representation (`size_of::<Value>() == 8`, compile-time assert). f64 inline, 48-bit signed ints inline (larger boxed as `Arc<i64>`), heap values as tagged 48-bit `Arc` pointers, `Nil/Bool` tags, NaN canonicalised. All pattern matches migrated to accessor methods (`as_int/as_str/as_list/...`); AOT templates updated; generated runtime includes the same representation. Generic boxed lists halve to 8 bytes/element and inline elements drop without tag dispatch. Generic workloads improved 1.2–2.5× (rows 57→44 ms interp / 45→38 ms AOT; floats 12→7.5 / 8.4→3.3; nested 23→15 / 13.7→11.0). 46 tests.
- Interpreter specialized native loops: `map/filter/fold/all/any/find/find_index` over `range(...)` and unboxed `Ints` recognize degree-≤2 polynomials, affine/remainder comparisons and `acc ± poly(x)` shapes and execute tight `i64` checked loops (fallback to stack VM/generic on overflow/non-int/`% 0`). Fold-squares 12.46 → 1.57 ms, fold-sum 8.02 → 1.27 ms, map 1m 13.16 → 3.81 ms, filter 1m 12.48 → 3.96 ms, chain 4.04 → 1.72 ms.
- Unboxed string lists `Value::Strs(Arc<Vec<Arc<String>>>)` returned by `lines/split/glob`, with direct `len/get/has/values/json/str/type/print`, indexing, patterns, equality, contracts and `validate`; materialized lazily for generic ops.
- Unboxed int lists: `Value::Ints(Arc<Vec<i64>>)` produced by `range` (Int bounds), numeric fast `map`/`filter`, fused range paths; handled natively by hot builtins and materialized lazily for generic list ops. Materialized 1e6 int range 3.28–3.51 ms (parity with C/Rust `Vec<i64>`); AOT map+filter chain 0.87 ms (= Rust, 1.26× C).
- Flat-stack bytecode evaluator for numeric/boolean lambda fast paths (replaces recursive AST evaluation); literal range nodes inlined into fused consumers in both interpreter and AOT (non-escaping `xs = range(0,N)` disappears); unsafe preallocated fill for `range` (1e6 list build 12.8 → 6.8–7.8 ms).
- Interpreter fold-squares 11.75 ms (CPython 41.9 ms), map+filter 4.5 ms (CPython 19.2 ms); AOT fused paths 1.3–1.9× of C/Rust.
- `Value` compacted 32 → 16 bytes: Arc-shared strings/builtins, thin `Arc<NativeFn>`; list build+scan 20.6 → 13.95 ms for 1e6 ints (still ~4× native `Vec<i64>`).
- `Value::List` / `Value::Map` are `Arc`-shared (node handoff and identifier reads are pointer clones; range-node plan 51 → 18 ms, fold over list node 72 → 20 ms).
- Interpreter fast paths for pure numeric/boolean lambdas in `map/filter/fold/all/any/find/find_index`, plus closed-form `sum(range)` and direct range loops for `map/filter/fold/all/any/find/find_index(range(...))` without building the range list; safe fallback on non-int/overflow/`% 0`.
- AOT compiles pure numeric/boolean lambda bodies to raw `i128` expressions with checked fallback and fuses `map(filter(...))`; C/Rust baseline harness in `bench/native/`.

### Runtime & stdlib
- **WebSocket + TAR + TOML/YAML + math + crypto utilities**:
  - WebSocket client `ws_exchange` and server `ws_serve` (ws/wss, TLS/mTLS via dynamic OpenSSL, masking, fragmentation reassembly, ping/pong, close codes, 16 MiB cap); interop-tested against Python `websockets`.
  - TAR archives: `tar_list`/`tar_read`/`tar_extract`/`tar_create` (ustar + PAX/GNU long names, auto gzip via magic or `.tgz`/`.tar.gz`, traversal protection, symlink extraction refused).
  - TOML parser/writer `toml_parse`/`toml_write` (tables, arrays of tables, dotted/quoted keys, inline tables, arrays, multiline strings, int bases, floats, date/time literals preserved as strings).
  - YAML subset parser/writer `yaml_parse`/`yaml_write` (block mappings/sequences, compact `- key: value`, flow collections, quoted/plain scalars, block scalars `|`/`>`, comments, booleans/numbers).
  - Math builtins: `abs`, `sqrt`, `pow`, `floor`, `ceil`, `round`, `ln`, `log_base`, `log2`, `log10`, `exp`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `hypot`, `is_nan`, `is_inf`, `pi`, `e`, `random_float` (`E_MATH` on domain errors).
  - INI parser/writer `ini_parse`/`ini_write` (sections, key=value or key:value, continuations, comments).
  - Crypto/util: `pbkdf2_hmac` (sha256/sha512/sha1), `uuid` (v4), `random_int`, `url_build_query`, `html_serialize`/`xml_serialize`, `remove_dir_all`, `copy_tree`, `basename`, `extension`; additional `date_format` directives and RFC 2822 `date_parse`.
  - Interp + AOT integration tests and Python cross-validation for TAR/TOML/YAML/WebSocket.
- **REPL multi-line input**: unclosed brackets/braces/strings continue on the next line (`...>` continuation prompt; piped stdin too); `:help` updated.
- **Selectors, IANA time zones, ZIP, multipart, pure-Rust DEFLATE**:
  - `html_select`/`xml_find`: `>` direct-child combinator and attribute operators `!=`, `~=`, `^=`, `$=`, `*=` with quoted values.
  - IANA time zones through system TZif files (`TZDIR`/`/usr/share/zoneinfo`, DST-aware) for `date_format`/`date_parts`/`date_from_parts` plus `tz_offset(tz, ms)`, fixed-offset strings (`"UTC+8"`, `"+08:00"`).
  - Pure-Rust RFC 1951 DEFLATE inflate (stored/fixed/dynamic blocks) and stored-block deflate encoder; `zlib_*`/`gzip_*` fall back to it when system zlib is absent; CRC32/Adler32 validation.
  - ZIP builtins `zip_list`/`zip_read`/`zip_extract`/`zip_create` (stored + DEFLATE read; stored or zlib-deflated write; CRC checks, UTF-8 names, traversal protection, zip64/encrypted rejected, 256 MiB entry cap).
  - Hash helpers `md5`, `sha1`, `hmac_sha512` added alongside `sha256`/`sha512`/`hmac_sha256` (string or bytes input).
  - `multipart_encode`/`multipart_parse` for form-data uploads and server handlers; `http_request` option `decompress: true` for gzip/deflate responses (curl fallback uses `--compressed`).
  - Unit tests against Python zlib/gzip fixtures and Python zipfile validation; new interp+AOT integration test.
- **HTTPS server + mutual TLS**: `http_serve` accepts `{tls_cert, tls_key, tls_client_ca}` (PEM) and serves HTTPS through a shared dynamic-OpenSSL `SSL_CTX` with `SSL_accept` per connection; mTLS requires client certs verified against `tls_client_ca`; request map includes `tls` bool and result includes `tls`; client options `cert_file`/`key_file` present client certificates for mTLS (curl fallback uses `--cert`/`--key`); TLS read errors map to `E_TLS`.
- **Built-in TLS (`https://`)**: native HTTPS client via runtime-dynamic OpenSSL (`dlopen`/`LoadLibraryA`, zero Cargo deps): TLS handshake, SNI, system CA trust store (`SSL_CERT_FILE`/`SSL_CERT_DIR`), hostname + IP-SAN verification, `verify_tls` opt-out, `ca_file`/`ca_path`, `E_TLS` errors. Works for `http_request`/`http_get`/`http_post`/`http_download` and redirects in interpreter and AOT; falls back to curl only when OpenSSL is absent. Added fixture HTTPS server/cert and interp+AOT TLS integration test.
- **Modules/packages + migration suite (roadmap step 8)**: `use "mod" as alias` namespaces (`alias::name`, qualified identifiers, internal reference rewriting, multiple aliases of one module); nearest-ancestor `ail.json` manifest dependency resolution; `ail add <alias> <file-or-dir>` copies modules into `vendor/` and updates manifest; 4 Python↔AIL migration pairs in `examples/migrations/` with `compare.py` (exact JSON parity) and `docs/MIGRATION.md` reporting LOC/token counts and gaps.
- **Diagnostics/tooling (roadmap step 7)**: JSON errors include `"deps"` with transitive plan dependency names in interpreter and AOT; `ail test <file-or-dir>...` runs plans as a test suite and emits a JSON summary (recursive `*.ail` discovery); `ail fmt [--write|-w] [--check] <file>` canonical AST printer (round-trips; drops comments); `ail repl` line REPL with assignments/typed assignments/expressions/`:env`/`:plan`/`:reset`/`:quit`; AOT binaries honor `AIL_TRACE=path.jsonl` emitting per-node `{node, deps, ms}` lines. New `docs/TOOLING.md`.
- **Streaming/interactive I/O (roadmap step 6)**: random-access files (`file_stat`, `read_bytes_range`, `write_bytes_at`, `read_lines`, optional `read_stdin_bytes(max)`); process streaming `exec_stream`/`sh_stream` with piped stdin (`input` string/bytes), `env`, `cwd`, per-line `on_line` callbacks, concurrent stdout/stderr draining and binary outputs (`out_bytes`/`err_bytes`); `http_download` streams responses to disk (native plain HTTP, curl for https, redirects, 4 GiB cap); server responses accept `body_file` to stream a file with metadata `Content-Length`.
- **Crypto/compression suite (roadmap step 5)**: `sha512`; `ct_equal`; `random_bytes` (OS CSPRNG); pure-Rust AES-128/192/256 with `aes_gcm_encrypt`/`aes_gcm_decrypt` (12-byte random nonce default, AAD, 16-byte tag, auth failure `E_CRYPTO`) and `aes_cbc_encrypt`/`aes_cbc_decrypt` (PKCS#7); gzip via dynamic zlib `gzopen/gzwrite/gzread/gzclose` (`gzip_compress`/`gzip_decompress`/`gzip_compress_bytes`/`gzip_decompress_bytes`).
- **Regex/time depth (roadmap step 4)**: pure-Rust regex supports positive/negative lookahead and lookbehind (`(?=)`, `(?!)`, `(?<=)`, `(?<!)`), named groups (`(?P<name>...)`/`(?<name>...)`), named backrefs (`\k<name>`), `re_match(...).named` map, and `${name}` in `re_replace`. Dates accept fixed timezone offsets: `date_format(ms, fmt, tz_offset_min)` yields local fields and `%z`/`%:z`; `date_parts(ms, offset)` adds `tz_offset_min`; `date_from_parts` accepts `tz_offset_min`.
- **Production HTTP (roadmap step 3)**: native std HTTP/1.1 client for plain `http://` (`http_request`/`http_get`/`http_post`; no curl/process; Content-Length + chunked responses, binary `body_bytes`, lowercased response `headers`, relative/dot-segment redirect resolution, `follow_redirects`/`max_redirects`, timeouts; `https://` still delegates to curl). `http_serve` rewritten as thread-per-connection concurrent server with HTTP/1.1 keep-alive, pipelined request buffering, chunked request bodies (extensions/trailers), idle timeout, 16 MB body cap, `Connection` handling, and request `version`; response build skips user Connection/Transfer-Encoding headers.
- **HTML/XML DOM parsing (roadmap step 2)**: `html_parse` (lenient HTML with void tags, auto-close, comments, raw script/style, entity decoding, lowercased names) and `xml_parse` (strict `E_XML` errors, CDATA, duplicate-attribute checks) return `{tag, attrs, children}` trees; `html_select`/`xml_find` support comma alternatives and descendant compound selectors (`tag`, `*`, `#id`, `.class`, `[attr]`, `[attr=value]`); `node_text` and `node_attr` helpers.
- **Binary data support (roadmap step 1)**: new `bytes` value/contract type sharing the `0xFFF0` tag via a `MatrixData.bytes` discriminator (no tag-space cost); `len/get/has/index/equality/validate/json(base64)/str/type/print` support. Builtins: `bytes_from_text`, `bytes_to_text`, `bytes_to_text_lossy`, `bytes_from_ints`, `bytes_to_ints`, `bytes_slice`, `bytes_concat`, `read_bytes`, `write_bytes`, `append_bytes`, `read_stdin_bytes`, `b64_decode_bytes`, `hex_decode_bytes`, `zlib_compress_bytes`, `zlib_decompress_bytes`; `b64_encode`/`hex_encode`/`sha256`/`hmac_sha256`/`zlib_compress` accept bytes or strings; SQLite binds/queries BLOB as bytes; HTTP req/resp carry raw `body_bytes` with binary response support. Roadmap table in `docs/ROADMAP.md`.
- **Stdlib expansion (`src/stdlib.rs`, embedded in AOT, shared by interpreter and AOT)**: pure-Rust regex engine (`re_test/re_find/re_find_all/re_match/re_replace/re_split`, groups/backrefs/lazy quantifiers/2M-step budget); UTC dates (`date_parse/date_format/date_parts/date_from_parts/date_add/date_diff/now_ms`); CSV (`csv_parse/csv_records/csv_write`, quoted/multiline/typed fields); SQLite via runtime dynamic loading (`sqlite_query/sqlite_exec/sqlite_batch`, positional/named params, JSON binding, BLOB base64, transactions/rollback); HTTP server (`http_serve`, request maps, JSON responses, 404/500 handling, `max_requests`) and configurable client `http_request`; zlib compression via runtime dynamic loading; SHA-256/HMAC-SHA256/base64/hex; URL/query parsing; HTML text/escape/links helpers; CLI (`args/cli/arg`, `read_stdin/read_line`), structured `log/debug/fail/exit`, file utilities (`append_file/list_dir/remove_file/rename/copy_file/temp_dir/file_size`); explicit sequencing `seq([fn() => ...])`. `ail run` forwards script args after `--`; AOT binaries receive argv. `use` resolves relative + `AIL_PATH` with `.ail` auto-extension and diamond dedup; SQLite effects join `E_EFFECT` checks. 51 integration tests.
- AI-proposed features: `verify_eq(actual, expected, opts?)` with expected/got JSON in errors; `validate(value, schema)` returning `{ok, errors}` with JSON-ish paths; parallel `gather([fn() => ...], {on_error: "fail"|"collect"})`; sequential `transaction([fn() => ...], {rollback: fn})`; hole annotations `?{T, hint: "...", must: expr}` (hint via `AIL_HINT`, must checked at runtime/AOT/resolution).
- Collection builtins: `put(m, k, v)`, `merge(m1, m2, ...)`, `entries(m)` (sorted `[k, v]` pairs), `values(m)` (values in key order, also accepts lists), `get_or(m, k, default)`, `update(m, k, default, fn)`, `stop(value)` / `continue(value)` markers for `fold_while` (bare `nil` still stops keeping previous acc), and 4-arg predicate form `fold_while(xs, init, pred, fn)`.
- Local expression bindings: `let x = expr in body`.
- Rust implementation, zero third-party deps, bytecode VM for lambdas/`when`/holes, persistent `fold` numeric specialization.
- Builtins: strings/lists/maps/JSON/files/glob/mkdir/parent/env/cwd/sh/exec/http_get/http_post/sort/sort_by/find/find_index/flat_map/zip/uniq/slice/contains/... .
- Cross-platform shell (cmd /C on Windows), Windows cross-build (`x86_64-pc-windows-gnu`), verified on Windows 11.

### AOT
- `ail build plan.ail -o out [--holes h.json]` compiles plans to standalone native binaries via rustc backend with embedded runtime.
- Inline loops for literal callbacks (`map/filter/fold/all/any/find/find_index/flat_map`), integer fast paths, fused `sum(range)` / `fold(range)` / `map(range)` / `filter(range)` with checked overflow fallback, parallel layers via scoped threads.

### Verification
- 39 integration tests (`cargo test --release`).
- Benchmarks in `BENCH.md`; token comparison in `experiment/RESULTS.md`; multi-model experiment in `experiment/RESULTS_MULTIMODEL.md` and `experiment/multi_model*.json`.
