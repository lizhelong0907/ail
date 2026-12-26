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
| M2 | **Mutable buffer** | in-place work: parsers, state machines, hash maps, encoders | todo |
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

## Acceptance for the program

An AI, given only this repo's docs, should be able to write in AIL without leaving the language:

1. a sorting/parsing algorithm with in-place buffers, a hash map, a state machine (M2, M3, M5);
2. a raw-socket HTTP client, a small service with in-memory state (M1, M4);
3. a call into any system library / platform API (M1);
4. a library written in AIL and reused via `use` — the standard library itself is the existence proof (M6).

Eval target: a cross-domain task suite where **every task is solved in AIL with zero `sh`/python
fallbacks**, first-try pass rate >= Python, output tokens <= Python.
