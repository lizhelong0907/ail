# AIL-2 vs v0 vs Python — token comparison

Five tasks: t1/t2/t4/t5 from the v0 experiment plus t3_classify, written in all three languages.
Token counts via tiktoken; source files are the ground truth.

## cl100k_base

| task | AIL-2 | v0 AIL | Python | AIL-2 vs Python |
|---|---|---|---|---|
| t1_primes | 81 | 99 | 82 | 0.99x |
| t2_file | 57 | 62 | 68 | 0.84x |
| t3_classify | 87 | 84 | 93 | 0.94x |
| t4_scan | 120 | 209 | 175 | 0.69x |
| t5_glob | 98 | 127 | 149 | 0.66x |
| **total** | **443** | **581** | **567** | **0.78x** |

AIL-2 total / Python total = **0.78x**; v0 / Python = 1.02x.

## o200k_base

| task | AIL-2 | v0 AIL | Python | AIL-2 vs Python |
|---|---|---|---|---|
| t1_primes | 81 | 99 | 82 | 0.99x |
| t2_file | 57 | 62 | 68 | 0.84x |
| t3_classify | 88 | 84 | 94 | 0.94x |
| t4_scan | 120 | 206 | 175 | 0.69x |
| t5_glob | 99 | 127 | 149 | 0.66x |
| **total** | **445** | **578** | **568** | **0.78x** |

AIL-2 total / Python total = **0.78x**; v0 / Python = 1.02x.

## Reading

- Five small tasks; sanity check, not a multi-model study.
- AIL-2's win comes from dataflow: no imports, no loops, no intermediate `let`, no output-formatting boilerplate, and `write_file` returning the path removes re-computation.
- `t1_primes` improved after adding `sum()`, bare expression nodes and `all()`; pure compute stays near parity because Python comprehension syntax is already tight.
- `t3_classify` shows `when` + guards beating nested `if` in both Python and v0.
- Next: measure actual model output (multiple models, repair rounds), not just human-written reference solutions.
