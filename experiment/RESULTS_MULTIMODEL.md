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

## 最终全量复测（全部语言修复后，修复前记录之后的版本）

原始数据：`multi_model_results_final.json`（4 模型 × 5 任务 × 2 语言 = 40 组，全部 40/40 通过）。这轮跑在 9a5506b 版本（已含 `and/or/not`、`E_EFFECT` 读写冲突检查、行号/列号错误、map `=` 提示、递归 lambda、`attempt`、AOT 全套）。

| 模型 | 语言 | 通过 | 一次通过 | 尝试次数 | completion tokens | 最终代码 token |
|---|---|---|---|---|---|---|
| deepseek-flash | AIL-2 | 5/5 | 3/5 | 7 | 2589 | 580 |
| deepseek-flash | Python | 5/5 | 5/5 | 5 | 2387 | 805 |
| deepseek-v4-pro | AIL-2 | 5/5 | 2/5 | 9 | 19909 | 494 |
| deepseek-v4-pro | Python | 5/5 | 5/5 | 5 | 5013 | 753 |
| kimi-k2.7-code | AIL-2 | 5/5 | 2/5 | 9 | 4648 | 498 |
| kimi-k2.7-code | Python | 5/5 | 5/5 | 5 | 2822 | 862 |
| MiniMax-M3.1-Flash | AIL-2 | 5/5 | 4/5 | 6 | 5116 | 515 |
| MiniMax-M3.1-Flash | Python | 5/5 | 5/5 | 5 | 2164 | 749 |
| **合计** | AIL-2 | 20/20 | 11/20 | 31 | 32262 | **2087** |
| **合计** | Python | 20/20 | 20/20 | 20 | 12386 | **3169** |

- 最终代码长度：AIL-2 **2087** vs Python **3169**（**0.659×**，达到 ≤0.70 目标）。
- 模型输出 token（含推理/返工）：AIL-2 32262 vs Python 12386（**2.60×**，未达目标；大头是 deepseek-v4-pro 首次失败后重推 2 次，单个模型 19909 tokens）。
- 一次通过率：AIL-2 11/20 vs Python 20/20；所有 AIL-2 失败均为 1–2 次重试后通过。

### 这轮仍暴露的摩擦（按出现次数）

| 次数 | 现象 | 处理 |
|---|---|---|
| 3 | t2_file：写完文件后仍用原路径 `read_file(p)` → `E_EFFECT`，模型第二轮会改用 `write_file` 返回值 | 提示改为具体修法（`w = write_file(...)` 再读 `w`）；已提交 |
| 2 | `{a = 1}` map 写法 | 解析器直接接受 `=` 作为 map 分隔符（与 `:` 等价）；已提交并测 |
| 5 | `unexpected character: '.'`（模型在代码里写 Markdown 列表/省略号/`.d` 之类，非语法盲区） | 词法错误已带行列；未改语言 |
| 1 | 顶层匿名 lambda 行（`expected Eq, got Arrow`） | 未改（匿名 sink 表达式暂不支持裸 lambda 开头） |
| 1 | 模型输出无代码块（推理长度截断） | max_tokens=4096 已设；属于模型侧 |

## 定向复测 v2 / v3（修复 E_EFFECT 提示 + map `=` + prompt 补数据流说明 + max_tokens 8192）

原始数据：`targeted_v2_*.json`、`targeted_v3_*.json`。

### v2：重跑上一轮 9 个首轮失败的 AIL-2 用例（旧 prompt，4096 max_tokens）

| 模型 | 任务 | 旧尝试 | v2 尝试 | 说明 |
|---|---|---|---|---|
| deepseek-flash | t2_file | 2 | **1** | E_EFFECT 提示清晰后一次过 |
| deepseek-flash | t3_classify | 2 | **1** | |
| deepseek-v4-pro | t1_primes | 2 | 2 | 仍是 4096 截断无代码块 |
| deepseek-v4-pro | t4_scan | 3 | 2 | 一次 `.` 词法错 |
| deepseek-v4-pro | t5_glob | 2 | 2 | 仍是 4096 截断无代码块 |
| kimi-k2.7-code | t2_file | 2 | 2 | 首轮仍写 `_1 = write_file(path, ...)` 后 `read_file(path)` |
| kimi-k2.7-code | t4_scan | 2 | 2 | 一次 `.` 词法错 |
| kimi-k2.7-code | t5_glob | 3 | **2** | |
| MiniMax-M3.1-Flash | t2_file | 2 | 2 | 同 kimi，首轮仍直接读原路径 |

### v3：把数据流 effect 规则写进系统提示 + 读返回值示例 + max_tokens 8192

| 模型 | 任务 | v2 尝试 | v3 尝试 | completion tokens |
|---|---|---|---|---|
| deepseek-flash | t2_file | 1 | **1** | 167 |
| deepseek-v4-pro | t2_file | 1 | **1** | 395 |
| kimi-k2.7-code | t2_file | 2 | **1** | 203 |
| MiniMax-M3.1-Flash | t2_file | 2 | **1** | 549 |
| deepseek-v4-pro | t1_primes | 2 | **1** | 4627（原 6584） |
| deepseek-v4-pro | t5_glob | 2 | **1** | 2854（原 6675） |

结论：
- `t2_file` 的 E_EFFECT 返工 4/4 消除（把“写后读必须用返回值”明确写进 cheat sheet）。
- v4-pro 的“无代码块”返工 2/2 消除（4096 → 8192 max_tokens 后推理+代码不再被截断，tokens 还降了）。
- 剩余偶发：模型自己输出里的 `.` 词法错误（kimi/v4-pro 的扫描任务各一次），重试即过，属于模型侧生成噪声，未改语言。

## 最终可比值：同一 harness（max_tokens 8192、更新后的系统提示）重跑 AIL-2 20 组 + Python 20 组

原始数据：`multi_model_final_ail2_v3.json`、`multi_model_final_python_v3.json`。

| 模型 | 语言 | 通过 | 一次通过 | 尝试次数 | completion tokens | 最终代码 token |
|---|---|---|---|---|---|---|
| deepseek-flash | AIL-2 | 5/5 | 4/5 | 6 | 4318 | 487 |
| deepseek-flash | Python | 5/5 | 5/5 | 5 | 2250 | 1049 |
| deepseek-v4-pro | AIL-2 | 5/5 | 4/5 | 6 | 20568 | 516 |
| deepseek-v4-pro | Python | 5/5 | 5/5 | 5 | 4677 | 698 |
| kimi-k2.7-code | AIL-2 | 5/5 | 3/5 | 7 | 8474 | 509 |
| kimi-k2.7-code | Python | 5/5 | 5/5 | 5 | 2661 | 845 |
| MiniMax-M3.1-Flash | AIL-2 | 5/5 | 4/5 | 6 | 8015 | 527 |
| MiniMax-M3.1-Flash | Python | 5/5 | 5/5 | 5 | 2415 | 751 |
| **合计** | AIL-2 | 20/20 | **15/20** | **25** | **41375** | **2039** |
| **合计** | Python | 20/20 | 20/20 | 20 | 12003 | 3343 |

- 最终代码长度：AIL-2 **2039** vs Python **3343** = **0.610×**（目标 ≤0.70 达成）。
- 一次通过：AIL-2 **15/20** vs Python 20/20（修复前 11/20）；尝试 25 vs 20（修复前 31 vs 20）。
- completion tokens（含推理/返工）：AIL-2 41375 vs Python 12003 = 3.45×（受 v4-pro 单次推理 9815 tokens 与 5 次重试波动影响，未达目标）。
- 剩余 5 次重试：3 次模型输出里出现 `.` 字符（词法错，重试即过）、1 次 `{{` 嵌套 map 键（`expected map key, got LBrace`）、1 次 v4-pro 又返回无代码块。均属模型生成噪声/推理长度，非语言语义缺口。

## 新增内置定向验证（只用 deepseek-flash，快）

任务加进 `TASKS`：`t6_map_counts`（词频统计，需要 map 更新）、`t7_early_stop`（累加超过 100 立刻停）。分别用新 prompt（含 `put/merge/entries/values/fold_while`）和 `--prompt oldbuiltins`（旧 prompt，不含这几个内置）跑 AIL-2，再跑 Python 对照。原始数据：`flash_new_ail2.json`、`flash_old_ail2.json`、`flash_new_py.json`。

| 任务 | AIL-2 旧 prompt | AIL-2 新内置 | Python |
|---|---|---|---|
| t6_map_counts | 1 次过，1213 tokens（用 3 个 `filter` 硬算每个词） | **1 次过，502 tokens**（`fold + put + has/get` 自然写法，-59%） | 1 次过，171 tokens |
| t7_early_stop | 2 次过，1462 tokens（首次输出里混了 `.` 词法错） | **1 次过，1392 tokens**（`fold_while` + `nil` 提前停） | 1 次过，178 tokens |

结论：在这两个真正用得上 map 增改/提前停的任务上，新内置有实测收益（t6 token 降 59%，t7 返工 1→0）；但 AIL-2 总输出 token 仍明显高于 Python（502 vs 171、1392 vs 178），因为缺省没有命令式循环/字典原语，模型要写较长的 `fold`/状态 map。

## 让 AI 自己提需求：deepseek-flash 反馈 → 补 `get_or` / `update` / `let` / `stop` / `continue`

直接问 deepseek-flash（用 t6/t7 代码做上下文，让它骂 AIL-2 哪里别扭），它的原话（节选）：

- 想 `update(acc, w, 0, (v) => v + 1)` / `get_or(acc, w, 0)`，别每次 `has`+`get`+两个 `put` 分支；
- 想 `let next = s + x in ...`，别在两个分支里重复写 `s + x`；
- `fold_while` 别用 `nil` 当哨兵，想显式 `stop(...)` / `continue(...)`；
- 布尔条件只能写 `when cond { true => ..., _ => ... }` 太啰嗦，想要 `if cond then ... else ...`（暂时没加，保留 when 哲学）。

已实现前三条（`get_or`、`update`、`let ... in`、`fold_while` 的 `stop(v)`/`continue(v)`，兼容旧的 `nil` 早停），41 个测试通过。再测 deepseek-flash 同两个任务：

| 任务 | 旧 prompt 代码 token | 加 put/merge 等 | 再加 AI 点名功能 |
|---|---|---|---|
| t6_map_counts | 192 | 173 | **164**（`fold + put + get_or`，1 次过） |
| t7_early_stop | 145（2 次过） | 132（1 次过） | **94**（`fold_while + stop/continue`，2 次过） |

注：deepseek-flash 实际是推理模型（单次 completion_tokens 里约 3000 是 `reasoning_tokens`），所以 completion token 波动大（t6 新 502 → v2 693 是推理长度波动），代码 token 更能反映写法好坏：t7 代码从 145 降到 94（-35%），t6 从 192 降到 164。
