# AIL-2 AI CORE — "AI can solve anything in AIL"

Goal: an AI should be able to solve any problem in AIL alone — no `sh("python3 ...")` or `sh("curl ...")`
escapes, no waiting for the author to add another builtin. Capability must come from primitives the AI
can compose itself, not from a fixed builtin list.

## Two layers

- **Kernel (Rust, small)**: only what must touch the machine: memory/bytes, files, sockets, threads,
  crypto primitives, FFI, the compiler/AOT/linker, error mechanics. Target: a few dozen primitives.
- **AIL stdlib (AIL source, readable)**: everything algorithmic — JSON, CSV, TOML/YAML/INI, regex, date,
  DOM, HTTP/WebSocket, ZIP/TAR. The AI can read it, copy it, patch it. **This is the end state; the
  current `src/stdlib.rs` is the bootstrap implementation until the primitives below exist.**

Rule of thumb: if a builtin can be written in AIL on top of the kernel, it should be (eventually).

## Milestones

| # | Milestone | What it gives | Status |
|---|---|---|---|
| M1 | **FFI (C ABI)** | call any shared library: libc, syscalls, system & third-party APIs | **Done (v1)** — `ffi_open`/`ffi_call`/`ffi_close`, interp + AOT |
| M2 | **Mutable buffer** | in-place work: parsers, state machines, hash maps, encoders | **Done (v1)** — `buffer` type + `buf_*` builtins, FFI `buffer` arg |
| M3 | **Loops + recursion safety** | `while`/`break`/`continue`; TCO or depth guard (today `s(100000)` stack-overflows) | todo |
| M4 | **Concurrency primitives** | threads, mutex/atomic, channels; stateful servers | todo |
| M5 | **User-defined types** | struct with layout, interfaces, generics | todo |
| M6 | **Self-hosted stdlib** | migrate builtins to AIL files, shrink the kernel | todo |

M1–M5 are the precondition for M6: you cannot write an AIL stdlib without loops, mutable state,
types and FFI.

## M1: FFI (C ABI) — implemented

```
h = ffi_open("")                                  # nil/"" = current process (libc); or a library path / soname
pid = ffi_call(h, "getpid", "int()", [])          # 0-6 int/pointer/string args, or up to 8 doubles
n = ffi_call(h, "strlen", "long(char*)", ["hello"])
ffi_close(h)
```

- Signature string: `"<ret>(<arg>, ...)"` with C types `void`, `int` (i32), `uint`, `long` (i64),
  `ulong` (size_t/u64), `double`, `string`/`char*` (NUL-terminated copy; returned `char*` is copied back,
  NULL -> `nil`), `ptr`/`void*` (address carried as `Int`).
- Handles are small integers from `ffi_open`; unknown/closed handles are `E_FFI`. Missing library or
  symbol is `E_FFI`, wrong argument count `E_ARGS`, wrong argument type `E_TYPE`.
- v1 limits: integer/pointer/string arguments (<= 6) **or** all-double arguments (<= 8) — mixed int+doubles
  are rejected (ABI); variadic functions (printf family) are not guaranteed.
- Effects still follow dataflow: `ffi_call` nodes are pure-looking, so two calls that must be ordered
  need a data dependency or `seq([...])`. A `ffi_close` in the same layer as its `ffi_call` can win the
  race — chain it (e.g. `when gate { _ => h }`) or use `seq`.
- Pointers-as-`Int` means an AI can hand result buffers to libc (`malloc`/`memcpy`) — but without a
  mutable buffer type (M2) the bytes are opaque. That is why M2 comes next.

## M2: Mutable byte buffer — implemented

A `buffer` is a shared mutable handle (`Arc<Mutex<Vec<u8>>>`, contract type `buffer`): every clone of the
value sees the same bytes. Mutating ops return the buffer so nodes chain by dataflow; snapshots copy.

```
b: buffer = buf_new(4, 1)          # size, optional fill byte
buf_copy(b, 1, bytes_from_text("Hi"), 0, 2)
g = buf_get(b, 1)                  # 72 (u8 0..255)
buf_set(b, 0, 255) | buf_push(b, 67) | buf_fill(b, 7)
bytes = buf_to_bytes(b)            # immutable snapshot (bytes)
buf_slice(b, 1, 3) | buf_len(b) | bytes_from_text -> buf_from_bytes(bytes_)
```

- Errors: `E_INDEX` for out-of-range offsets (also `buf_slice` clamps like `bytes_slice`), `E_ARGS` for
  byte values outside 0..255 or bad sizes, `E_TYPE` when an argument is not a buffer.
- Ordering: mutation is visible through all handles immediately. Two nodes that mutate the same buffer
  with no data path between them can run in the same parallel layer (last writer wins — deterministic
  only if you chain the returned value or use `seq([...])`).
- FFI interop: a `buffer` parameter in a `ffi_call` signature passes the buffer's data pointer (the lock
  is held for the duration of the call), e.g. `ffi_call(h, "memcpy", "ptr(buffer, buffer, ulong)", [dst, src, 5])`
  or libc `read(fd, buffer, n)`. `buf_to_bytes` is the snapshot boundary for passing data into pure code.

## Acceptance for the program

An AI, given only this repo's docs, should be able to write in AIL without leaving the language:

1. a sorting/parsing algorithm with in-place buffers, a hash map, a state machine (M2, M3, M5);
2. a raw-socket HTTP client, a small service with in-memory state (M1, M4);
3. a call into any system library / platform API (M1);
4. a library written in AIL and reused via `use` — the standard library itself is the existence proof (M6).

Eval target: a cross-domain task suite where **every task is solved in AIL with zero `sh`/python
fallbacks**, first-try pass rate >= Python, output tokens <= Python.
