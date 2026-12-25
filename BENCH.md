# AIL-2 benchmark (WSL2 Linux, release build)

All numbers: median of 5 runs unless noted; scripts in `bench/` and `experiment/`.

## Compute (interpreter vs v0 vs Python)

| case | AIL-2 interpreter | Python 3 | v0 AIL |
|---|---|---|---|
| `sum(range(0, 1000000))` | 28–32 ms | 9 ms (`sum`), 44 ms (`for`) | 2.51 s (fold) |
| `fold(range(1e6), 0, (acc, x) => acc + x * x)` (exact) | 95–99 ms | 29 ms (generator) | — |
| empty plan startup | < 10 ms | ~10 ms | — |
| two independent `sleep_ms(250)` nodes | ~252 ms | — | — |

## AOT native build (`ail2 build plan.ail2 -o out`)

| case | interpreter (`ail2 run`) | AOT native binary | speedup |
|---|---|---|---|
| `sum(range(0, 1000000))` | 30.3 ms | **0.9 ms** (fused closed-form series) | ~33× |
| `fold(range(1e6), 0, (acc, x) => acc + x * x)` | 95.2 ms | **0.7 ms** (fused i128 loop) | ~136× |
| `map`/`filter`/`fold` with literal lambda over a list (generic inline loop) | 98.8 ms | 51.5 ms | ~1.9× |
| File-IO: 200 txt files × 50 lines → JSON report | 4.0 ms | **2.7 ms** | 1.5× |
| two independent `sleep_ms(220)` nodes | ~252 ms | 252 ms | — |
| build time (`rustc -O --edition 2021`, generated Rust + embedded runtime) | — | ~2.5 s | — |

AOT optimizations:
- plan nodes / lambdas / `when` / contracts / parallel layers compiled to native Rust code; lambdas become `Value::Native` closures;
- literal lambda callbacks for `map`, `filter`, `fold`, `all`, `any`, `find`, `find_index`, `flat_map` are inlined into native `for` loops (no closure call per element);
- integer fast paths: inline `fold` over an Int list accumulates in `i128` and falls back to the generic loop on non-Int items **or on i64 overflow** (keeps interpreter semantics);
- fusion: `sum(range(a,b))` → checked closed-form arithmetic series; `fold(range(a,b), init, pure-int lambda)` → direct range loop; `map(range(...), f)` / `filter(range(...), f)` → direct range loops;
- parallel layers become `std::thread::scope` blocks.

Notes:
- Fusion requires Int range args at runtime; non-Int args (e.g. `range(0.5, 3)`) fall back to the generic runtime path with identical results (`sum(range(0.5,3)) == 4.5` is tested both interpreter and AOT).
- Very large fused range sums/maps with args near i64 limits fall back when checked arithmetic overflows.

## File-IO benchmark (200 txt files × 50 lines → JSON report)

| runtime | median | relative |
|---|---|---|
| AIL-2 AOT binary | 2.7 ms | 1× |
| AIL-2 interpreter | 4.0 ms | 1.5× slower |
| Python 3 | 24.6 ms | 9.1× slower |
| v0 AIL (Python tree-walk) | 88.3 ms | 33× slower |

Outputs compared equal (same JSON rows).

## Known limits

- Integer overflow and non-exact division fall back to f64 silently (like JS number); exactness is guaranteed for i64-range integer arithmetic.
- Value enum is 32 bytes; strings/lists are cloned on read paths. Next: compact values / `Arc<str>` / zero-copy.
- Non-fused generic callbacks run inlined loops but still box values per operation; no LLVM-level type specialization yet.
