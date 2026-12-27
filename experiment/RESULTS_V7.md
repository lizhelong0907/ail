# AI availability evaluation v7 — new capabilities (FFI, media, system, GUI, tensor, TLS, algorithm, multi-file)

Date: 2026-12-27. Harness: `experiment/eval_v7.py` (real release `ail2 run`, local deterministic verifier,
up to 3 repair attempts with real stdout/stderr feedback; 8 programs/files in a temp workspace).
System prompt includes the new APIs; keys are read by `experiment/eval_v4.py` from `~/.config/ail2/keys.json` and never printed.
Raw results: `experiment/eval_v7_results.json`; log: `experiment/eval_v7.log`.

| task | capability | deepseek-flash | kimi-k2.7-code |
|---|---|---|---|
| `f1_ffi` | FFI: ffi_open/ffi_call strlen+strcmp, verify results, report.json | pass (1 attempt, first) | pass (1 attempt, first) |
| `m1_media` | Media: AAC tone encode/decode, video probe/decode max_frames, extract audio | pass (1 attempt, first) | pass (1 attempt, first) |
| `s1_system` | System: signal_subscribe/send/next SIGUSR1, watch_dir create/close_write event | pass (3 attempts) | fail (3 attempts) |
| `g1_gui` | GUI: select/textarea/radio/tabs/modal/tooltip, dispatch/click, HTML local state, text/a11y | fail (3 attempts) | fail (3 attempts) |
| `t1_tensor` | Tensor: 200-step SGD linear fit y=2x+1 with tensor_backward/mse, OpenCL probe | pass (2 attempts) | fail (3 attempts) |
| `n1_tls` | TLS: local HTTPS server start task + client ca_file verify/retry, JSON report | pass (2 attempts) | pass (3 attempts) |
| `a1_algorithm` | Algorithm: Dijkstra distances from 0 on weighted graph with loop_while/fold | pass (2 attempts) | pass (3 attempts) |
| `p1_multifile` | Multi-file project: mathutil.ail2 + stats.ail2 + main.ail2 reading numbers.txt | pass (1 attempt, first) | pass (1 attempt, first) |

Totals: **12/16 passed** (75%); first-attempt success 6/16 (37.5%).
- `deepseek-flash`: 7/8 passed, first-attempt 3/8, completion tokens 49233, prompt tokens 47154.
- `kimi-k2.7-code`: 5/8 passed, first-attempt 3/8, completion tokens 30241, prompt tokens 52414.

## Failures (recorded as-is)
- `deepseek-flash` / `g1_gui`: attempt 1 failed `E_ARITY` at node `a1` (`lambda expects 3 args, got 2`, inside `gui_click`/`gui_dispatch`); attempts 2–3 exited 0 with empty stdout (`stdout missing DONE: `) — same GUI fixed-arity friction seen in v4 (models call `gui_dispatch` with 2 args even when the prompt shows the 3-arg call).
- `kimi-k2.7-code` / `s1_system`: attempts failed `E_PARSE` (newline), `E_TYPE` (`contains: string expected, got list`), and `E_STATIC` (`builtin any expects 2 args, got 1`); it did not produce a valid program in 3 tries.
- `kimi-k2.7-code` / `g1_gui`: 3 attempts failed `E_ARITY` at node `a1` (same 2-arg `gui_dispatch`/`gui_click` call shape).
- `kimi-k2.7-code` / `t1_tensor`: 3 attempts failed `E_INDEX` at node `final` (line 9) while reading the loop state after `tensor_backward`; tensor API/shape handling not repaired.

## Friction observed
- FFI, media, and multi-file projects passed first attempt for both models.
- System/watch and TLS tasks needed retries (side-effect ordering inside one node; HTTPS server max_requests=1 so await(srv) returns promptly; client retry loop must not return nil).
- GUI remains the hardest interface for both models: `gui_dispatch(app, action, payload)` is a 3-arg AIL function (lambdas have fixed arity) and models repeatedly emit 2-arg calls; the prompt includes an explicit 3-arg example and still failed. This is a model-adherence issue, not a harness/API mismatch (the reference solution passes).
- Tensor task failures were shape/index handling in model code around `tensor_backward`/state unpacking, not missing module support.

## Reference self-tests
`python3 experiment/eval_v7.py --selftest` runs the reference solution for all 8 tasks through the same
local workspace/validator and passed **8/8** before the model run (FFI report, AAC/video probe+decode+audio,
signal+watcher, GUI local state/a11y, tensor fit, local HTTPS with ca_file, exact Dijkstra report, 3-file project).
All model results are real API runs; no results were fabricated or edited.
