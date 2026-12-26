# AI availability evaluation v4 — new capabilities (AIL-2 only)

Date: 2026-12-27. Script: `experiment/eval_v4.py`; raw records: `experiment/eval_v4_all.json`.

Prompt: updated compact AIL-2 cheat sheet (`SYSTEM` in `eval_v4.py`) covering plan-graph syntax, HTTP server/client + task/await retry, SQLite, std/image, std/gui, regex, CSV. Each case allows up to 3 attempts with real `ail2 run` feedback; validator runs the real release binary and inspects stdout / files / SQLite DB.

| model | passed | completed tasks | first-attempt | completion tokens | notes |
|---|---|---|---|---|---|
| deepseek-flash | 4/5 | 5/5 | 3/5 | 12838 | all 5 tasks run; GUI failed all 3 attempts (2-arg gui_dispatch) |
| deepseek-v4-pro | 2/3 | 3/5 | 0/3 | 49741 | t11/t12 not run (eval timed out; t8 failed: no code block + timeout) |
| kimi-k2.7-code | 2/5 | 5/5 | 0/5 | 27989 | t8 API HTTP 400 (empty assistant retry); t9 sqlite E_TYPE; GUI failed |
| MiniMax-M3.1-Flash | 4/5 | 5/5 | 0/5 | 52028 | all 5 tasks run (t11/t12 in split run); GUI failed/no code block |

Total completed cases: 18, passed: 12 (67%).

## Per-task results

| task | what it exercises | results |
|---|---|---|
| t8_http | http_serve in task + http_get client retry loop, JSON responses | deepseek-flash:ok(1); deepseek-v4-pro:fail(3); kimi-k2.7-code:fail(3); MiniMax-M3.1-Flash:ok(2) |
| t9_sqlite | sqlite_batch + sqlite_query in seq, DB verified by Python sqlite3 | deepseek-flash:ok(2); deepseek-v4-pro:ok(2); kimi-k2.7-code:fail(3); MiniMax-M3.1-Flash:ok(2) |
| t10_image | std/image image_new/set_pixel/png_encode/png_decode round trip | deepseek-flash:ok(1); deepseek-v4-pro:ok(2); kimi-k2.7-code:ok(2); MiniMax-M3.1-Flash:ok(2) |
| t11_gui | std/gui app + gui_dispatch x2 + gui_render/gui_render_text | deepseek-flash:fail(3); kimi-k2.7-code:fail(3); MiniMax-M3.1-Flash:fail(3) |
| t12_regex_csv | re_find_all + csv_write | deepseek-flash:ok(1); kimi-k2.7-code:ok(2); MiniMax-M3.1-Flash:ok(2) |

## Findings

- New-capability tasks are mostly solvable in AIL with a cheat sheet: HTTP server/client (`t8_http`) 2/3 completed models, SQLite (`t9_sqlite`) 3/3, PNG image (`t10_image`) 4/4, regex+CSV (`t12_regex_csv`) 3/3. The existing 7 basic tasks were 20/20 AIL across the same four models in `multi_model_final_ail2_v3.json`.
- `std/gui` (`t11_gui`) failed for all four models: the shared root cause is `gui_dispatch(app, action, payload)` requiring an explicit third `nil` argument — models naturally call it with 2 args (`E_ARITY: lambda expects 3 args, got 2`). Error messages are clear/self-repairable, but 3 attempts were not enough in this prompt setup. Candidate fixes: arity-tolerant `gui_dispatch` AIL wrapper (e.g., a builtin or a 2-arg alias `gui_dispatch1`/`gui_click`), or a one-line prompt example "(always pass nil payload)". AIL has no optional lambda parameters by design.
- SQLite effect ordering is still a friction point: models must put write+read on the same path in one node via `seq([...])` or hit `E_EFFECT`; the static error text points to the fix, one deepseek-flash attempt recovered after retry (`t9_sqlite` passed on attempt 2).
- Completion-token cost varies widely by model/provider on these multi-step API tasks (~2.6k/task deepseek-flash vs 10–16k/task for some models), and two providers returned API-level failures (Kimi HTTP 400 on an empty assistant retry message; deepseek-v4-pro very slow/no code block). This is provider behaviour, not AIL runtime failure.
- Sample is still small and single-program; a real multi-file project evaluation and a GUI-prompt retry remain follow-ups.

## GUI prompt-fix retry (deepseek-flash, t11_gui only)

After adding the 2-arg alias `gui_click(app, action)` and the system-prompt note "gui_dispatch(app,
action, payload) — ALWAYS 3 arguments, pass nil when there is no payload", a single retry of
`t11_gui` on deepseek-flash still failed (`experiment/eval_v4_gui_promptfix.json`): attempt 1 had a
parse error (`use "std/gui"` written as a dotted call), attempt 2 used unqualified `gui_button`,
attempt 3 again called `gui_dispatch(app0, "inc")` with 2 args (`E_ARITY: lambda expects 3 args,
got 2`). The task prompt itself already contained `gui_dispatch(app, "inc", nil)`, so this is
model-side, not an AIL error-message defect; candidate fix is a variadic builtin `gui_dispatch`
if fixed-arity module functions remain a recurring AI failure mode. The retry used 5,352
completion tokens.
