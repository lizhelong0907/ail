# AIL-2 多模型实测（AIL-2 vs Python）

模型：deepseek-flash、deepseek-v4-pro、kimi-k2.7-code、MiniMax-M3.1-Flash（用桌面配置里的 deepseek/kimi/minimax key；硅基流动 key 返回 401 无效；GLM 余额不足未跑）。
任务：t1_primes、t2_file、t3_classify、t4_scan、t5_glob；每个模型每个任务分别让模型写 AIL-2 和 Python，运行验证，失败最多返工 2 次（共 3 次尝试）。
脚本：`experiment/multi_model.py`；原始记录：`multi_model_results.json`（全量第一轮）、`multi_model_ail2_after_fixes.json`（修复后 AIL-2 重测）、`multi_model_targeted_after_fixes.json`（针对失败用例复测）。

## 第一轮全量（40 组）

| 模型 | 语言 | 最终通过 | 一次通过 | 尝试次数合计 | completion tokens 合计 | 生成代码 token（cl100k） |
|---|---|---|---|---|---|---|
| deepseek-flash | AIL-2 | 5/5 | 5/5 | 5 | 3546 | 537 |
| deepseek-flash | Python | 5/5 | 5/5 | 5 | 1761 | 943 |
| deepseek-v4-pro | AIL-2 | 5/5 | 3/5 | 7 | 11713 | 543 |
| deepseek-v4-pro | Python | 5/5 | 5/5 | 5 | 4566 | 732 |
| kimi-k2.7-code | AIL-2 | 5/5 | 1/5 | 9 | 6559 | 541 |
| kimi-k2.7-code | Python | 5/5 | 5/5 | 5 | 2422 | 790 |
| MiniMax-M3.1-Flash | AIL-2 | 5/5 | 5/5 | 5 | 4466 | 703 |
| MiniMax-M3.1-Flash | Python | 5/5 | 5/5 | 5 | 3448 | 760 |

- 最终代码长度：AIL-2 **2324** vs Python **3225**（**0.72×**）。
- 模型输出 token 总量（含推理/返工）：AIL-2 26284 vs Python 12197（2.15×）。
- prompt token 总量：AIL-2 16861 vs Python 3358（AIL-2 需要语法速查表，约 5×）。

## 第一轮暴露的语言摩擦（已修）

| 现象 | 修复 |
|---|---|
| kimi 写 `and` | 词法支持 `and/or/not` 别名 |
| 写完文件后直接按路径 `read_file(p)` 产生数据流竞争 | 静态 `E_EFFECT` 覆盖 read/write 同一路径表达式（字面量/节点变量/同构 `join_path(...)`），嵌套 read 也查；提示改用 `write_file` 返回的路径 |
| `{a = 1}` 映射写法 | 解析错误带行号并提示 `map entries use key: value` |
| `.` 等词法错误没行列 | 词法错误带 `line L col C`；解析错误带行号 |
| 写到文件后读，没接返回值 | 同 E_EFFECT 提示（模型改用 `w = write_file(...); read_file(w)`） |

## 修复后 AIL-2 重测（20 组）

| 模型 | 通过 | 尝试次数 | completion tokens |
|---|---|---|---|
| deepseek-flash | 5/5 | 5 | 2351 |
| deepseek-v4-pro | 4/5 | 9 | 23731 |
| kimi-k2.7-code | 4/5 | 8 | 7531 |
| MiniMax-M3.1-Flash | 5/5 | 7 | 8661 |

注：这轮重测中 v4-pro 的失败含 API 侧截断（`no fenced code block`）和一次仍走旧路径的读写竞争；kimi 的 t4_scan 出现一次 `unexpected character: .`。之后又补了“路径表达式同构也算同一路径”的 E_EFFECT 和词法列号，目标复测见 `multi_model_targeted_after_fixes.json`。

## 结论

- 代码长度：AIL-2 最终生成代码为 Python 的 **0.72×**，语法更短。
- 模型成本：新语言有学习税——语法速查表 prompt 约 5×，模型推理 token 更多，首轮 6/20 需返工（Python 0）。
- 返工原因基本是语法细节和副作用顺序，不是任务逻辑写不出来；修完这些语言摩擦后模型能靠结构化报错自修。
- 运行时性能：文件 IO 任务比 Python 快 ~8×、`sum(range(1e6))` 0.02s。

## 定向复测（最终修复后，6 组）

| 模型 | 任务 | 通过 | 尝试次数 | completion tokens | 首次失败原因 |
|---|---|---|---|---|---|
| deepseek-v4-pro | t2_file | True | 2 | 996 | "effect conflict: `content` reads `path` and is not ordered  |
| deepseek-v4-pro | t4_scan | True | 3 | 9206 | no fenced code block in response |
| kimi-k2.7-code | t2_file | True | 1 | 257 |  |
| kimi-k2.7-code | t4_scan | True | 2 | 1227 | "/tmp/ail-exp/work/plan.ail2: line 8 col 4: unexpected chara |
| MiniMax-M3.1-Flash | t2_file | True | 2 | 587 | "effect conflict: `text` reads `path` and is not ordered aft |
| MiniMax-M3.1-Flash | t4_scan | True | 1 | 714 |  |

6/6 通过；其中 3 组第一轮就过，另 3 组在 `E_EFFECT`（提示用 write 返回值）或解析报错（带行号）后一次改对；v4-pro 的 t4_scan 一次截断（API 侧无代码块），第三次通过。

## 紧凑 prompt 实验（deepseek-flash，5 个任务）

把语法速查表从 456 token 压到 222 token（去掉内置函数签名）。结果：只完成 5 组，**3/5 通过**（完整版同一模型 5/5 一次通过）；失败集中在 t4_scan/t5_glob（模型按 Python 习惯猜成 `map(f, xs)`/`filter(f, xs)` 参数顺序）。
结论：速查表不能只砍字，签名信息是可靠性的关键；保留完整版 `docs/AI_PROMPT.md`，同时给高阶内置函数的类型错误加了签名提示（`map: expects map(xs, fn) ...`），让模型即使猜错也能靠报错一次改对。
