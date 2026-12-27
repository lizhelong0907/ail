# AI availability evaluation v6 — domain modules (std/dataframe, std/autodiff, std/audio, std/image)

Date: 2026-12-26. Harness: `experiment/eval_v6_modules.py` (real release `ail2 run`, up to 3 repair attempts with
real stdout/stderr feedback, validator checks files/report.json/WAV/PIL-readable JPEG+GIF). Single-file AIL-2
programs only; no Python/shell escapes. Models: `deepseek-flash`, `kimi-k2.7-code`. Results raw:
`experiment/eval_v6_results.json`, log `experiment/eval_v6.log`.

| task | capability | deepseek-flash | kimi-k2.7-code |
|---|---|---|---|
| `m1_dataframe` | CSV → DataFrame, map_col int, filter, group_agg count/sum/mean, write report.json | pass (1 attempt) | pass (1 attempt) |
| `m2_autodiff` | build squared-error expression over points, `ad_adam` fit line y=2x+1, write report.json | pass (2 attempts) | pass (1 attempt) |
| `m3_audio` | `audio_tone` 440 Hz, `wav_encode16` + write `tone.wav`, decode, rms/peak/duration, reverse+trim | pass (1 attempt) | pass (1 attempt) |
| `m4_image` | build 16×16 four-quadrant image, encode/write JPEG+GIF, decode, pixel diff | pass (3 attempts) | pass (2 attempts) |

Extra run: `deepseek-v4-pro` on the same 4 tasks (script `--models deepseek-v4-pro --out eval_v6_v4pro.json`):
`m1_dataframe` pass (1 attempt), `m2_autodiff` pass (1 attempt), `m3_audio` fail, `m4_image` fail — both failed
with `report.json was not written` and each attempt hit the 8192 completion-token cap (24576 total tokens across
3 attempts; likely reasoning-only/truncated output for this provider), recorded in `experiment/eval_v6_v4pro.json`.

Totals (flash+kimi): **8/8 passed**, first-attempt success 5/8 (deepseek-flash 2/4, kimi-k2.7-code 3/4). All four domain
modules are usable by models with the module summaries added to the system prompt; repairs converged quickly.

## Friction observed
- `m4_image` needed retries for both models: ambiguity in pixel-list construction (row-major 16×16 index math)
  and image_diff/encoding call shape; final programs passed validator (`gif_diff == 0`, `jpeg_diff <= 3`).
- `m2_autodiff` needed one retry (deepseek-flash) to build the loss expression with the right `ad_add` fold and
  `ad_adam` opts map; kimi passed first attempt.
- `m1_dataframe` and `m3_audio` passed first attempt for both models; report contract and WAV bytes matched.

## Reference self-tests
Reference programs for all 4 tasks pass the same validator (`experiment/eval_v6_modules.py` validator):
dataframe report exact, autodiff w≈1.987 b≈1.029 loss≈3.6e-4 (tol 0.05/0.01), WAV header (1ch, 8000 Hz,
16-bit, 800 frames, 1644 bytes), JPEG diff 1 / GIF diff 0.
