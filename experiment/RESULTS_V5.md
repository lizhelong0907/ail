# AI availability evaluation v5 — multi-file AIL-2 projects

Date: 2026-12-27. Script: `experiment/eval_v5_projects.py`; raw records: `experiment/eval_v5_results.json`.

Models reply with one fenced ```json block mapping relative filenames to complete AIL-2 source; the validator writes every file into a fresh workspace, adds `numbers.txt`, runs the real `ail2 run main.ail2`, and checks exit status, stdout and `report.json` / live HTTP responses. Up to 3 repair attempts with real runtime feedback; AIL only.

| task | files | what it exercises |
|---|---|---|
| p1_project_stats | mathutil.ail2, stats.ail2, main.ail2 | local module imports (flat), prime sieve/sum, mean/median, read lines → ints, write report.json, print JSON; validator compares exact report.json |
| p2_project_http | handlers.ail2, main.ail2 | aliased module import `as h`, cross-module route handler, task + http_serve, client retry loop, JSON endpoints, verify + await |

| model | passed | first-attempt | completion tokens | notes |
|---|---|---|---|---|
| deepseek-flash | 2/2 | 1/2 | 16387 | p1 passed on attempt 3 (local module/JSON fixups), p2 passed attempt 1 |
| kimi-k2.7-code | 2/2 | 1/2 | 6463 | p1 passed on attempt 3, p2 passed attempt 1 |
| MiniMax-M3.1-Flash | 0/2 | 0/2 | 43039 | both tasks: 3 attempts produced no parseable filename→source JSON object |

Total: 4/6 passed (67%). deepseek-v4-pro was not run in this pass (previous v4 run showed very slow/no-code-block provider behaviour).

## Findings

- Multi-file projects are solvable in AIL when the output contract (JSON filename→source) is followed: 4/4 completed project cases passed for deepseek-flash and kimi-k2.7-code, including module aliasing (`use "handlers.ail2" as h`, `h::route(req)`), cross-module data + filesystem/JSON, and HTTP server/client retry.
- `p1_project_stats` needed 3 attempts for both models: failures were ordinary code repairs (module/export or JSON shape) with useful runtime errors; `p2_project_http` passed first attempt for both, including the retry loop.
- MiniMax-M3.1-Flash ignored the filename→source JSON object requirement on all attempts (no parseable JSON), so its failures are output-contract/model behaviour, not AIL runtime defects.
- Evaluation-side discovery: the retry helper previously suggested in `eval_v4.py` used `loop_while(nil, r => r == nil, ...)`, but AIL `loop_while` treats a nil body result as "stop and return current state" (`docs/STDLIB.md`), so it could exit after the first failed connect. Corrected the helper to use a `0` sentinel (`loop_while(0, r => r == 0, ... { nil => ... 0, v => stop(v) })`) in `eval_v4.py` / `eval_v5_projects.py` and documented the convention in `docs/AI_PROMPT.md`. Historical v4 results remain as recorded; deepseek-flash/kimi still passed p2 first-attempt with the corrected contract.
- Residual: still a small 2-task sample; output-contract compliance varies by model; deepseek-v4-pro not covered in v5.
