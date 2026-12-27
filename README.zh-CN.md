# AIL

**一种“程序自己会说话”的语言——既能给人用，也能给 AI 用。**

[English README](README.md)

AIL 把程序写成一幅 **plan graph（计划图）**：节点是有名字的值，依赖来自表达式里引用的名字，就绪的节点默认并行执行。每个契约同时就是 JSON Schema，所以**同一份源码**可以同时产出：

- 给**人**用的 CLI 或原生 GUI；
- 给 **AI/机器**直接调用的 JSON 接口、manifest、stdio MCP 服务；
- 一个**独立的原生二进制**（AOT，运行时不需要 `ail`/解释器）。

没有语句顺序，没有 `if`/`while`，没有单独的类型标注体系；只有节点、数据流、契约和洞。编译器/运行时是零 Cargo 依赖的 Rust。

## 为什么是 AIL？

主流语言先为人写代码设计，再补工具链；AIL 直接面向“**AI 写程序，人和另一个 AI 都要操作它**”：

|  | **AIL** | Python | Rust | Go |
|---|---|---|---|---|
| 程序模型 | 命名值组成的计划图，依赖自动推导，就绪节点并行 | 语句 + 显式控制流 | 语句 + 所有权/并发 | 语句 + goroutine |
| 自描述接口 | 契约即接口：`ail manifest` / `ail doc --json` / `ail mcp` 内置 | 自己拼 Pydantic/FastAPI/Typer/argparse + MCP SDK | serde/OpenAPI/clap + MCP SDK | structs/OpenAPI/clap + MCP SDK |
| 机器接口 | 一个 `dispatch` → 人类 CLI、`--json`、stdio MCP、HTTP JSON state | 每个入口重写一遍 | 每个入口重写一遍 | 每个入口重写一遍 |
| 部署 | `ail build` → 单文件原生程序，内嵌运行时 | CPython 或打包器 | 原生二进制 | 原生二进制 |
| 适合 | AI 生成的可验证工具/自动化/数据计划/自描述本地应用 | 胶水脚本、ML/数据、Web 生态 | 系统、性能、安全 | 服务、CLI、并发 |
| 成熟度 | 0.1.0 原型 | 巨大 | 巨大 | 大 |

AIL **不是**要替代 Python/Rust/Go，而是补一个空位：**可验证、默认并行、方便模型生成、人和 AI 拿到就能用**的小语言。

## 快速开始

Linux/macOS 一键安装：

```bash
curl -fsSL https://raw.githubusercontent.com/lizhelong0907/ail/master/install.sh | sh -s -- --version 0.1.0
ail --version
```

Windows PowerShell 下载 [install.ps1](https://raw.githubusercontent.com/lizhelong0907/ail/master/install.ps1) 后运行：
`powershell -ExecutionPolicy Bypass -File .\install.ps1 -Version 0.1.0`

或者从源码构建（只需要 Rust 工具链，零 Cargo 依赖）：

```bash
git clone https://github.com/lizhelong0907/ail.git
cd ail
cargo build --release
./target/release/ail --version
```

跑起来：

```bash
ail run examples/scan_report.ail --show

# 一份 spec，人和 AI 共用
ail run examples/dual_use.ail -- stats '{"text":"one two\nthree"}'
ail run examples/dual_use.ail -- --json stats '{"text":"one two\nthree"}'
ail run examples/dual_use.ail -- --describe
ail run examples/dual_use.ail -- --mcp

# AOT 生成独立原生二进制
ail build examples/dual_use.ail -o textkit
./textkit --json slug '{"text":"Hello AIL"}'
```

## 人机双用：一份契约，两种入口

```ail
use "std/app" as app

spec = {
  name: "textkit",
  version: "0.1.0",
  description: "Tiny text toolkit",
  actions: [
    {name: "stats", description: "Count lines, words and characters",
     inputSchema: {type: "object", properties: {text: {type: "string"}}, required: ["text"]}}
  ]
}

dispatch = (action, payload) => when action {
  "stats" => {lines: len(split(payload["text"], "\n")), chars: len(payload["text"])},
  _ => fail("unknown action: " + str(action), "args")
}

app::app_main(spec, dispatch)
```

同一个二进制：

```bash
textkit stats '{"text":"hello"}'          # 人类 CLI
textkit --json stats '{"text":"hello"}'   # JSON 信封 {ok,result}
textkit --describe                        # manifest（每个 action 的 JSON Schema）
textkit --mcp                             # stdio MCP：每个 action 都是工具
```

普通 `.ail` 文件不需要 `std/app` 也能导出：

```bash
ail manifest tool.ail             # 顶层 fn(...) => ... 节点自动成为 actions
ail doc tool.ail --json           # 类型、节点契约、依赖、源码、schema、$defs
ail mcp tool.ail                  # stdio MCP (JSON-RPC 2.0) 服务
```

- **`std/gui`**：`gui_manifest(app)`；`gui_serve` 提供 `GET /manifest`、`GET /state.json`、`POST /event`（保留人类 HTML 界面）；`gui_native_run(app, {bridge_port: 8080})` 让原生窗口和 HTTP 桥共享同一份状态。
- **结构化错误**：一行 JSON `{code,node,line,msg,deps?,hint?}`，退出码分类固定（10 verify/contract、13 运行时/解析/IO、15 静态/effect）；`ail errors --json` 列出 70 个错误码。
- **洞**：`?{Type, hint?, must?}` 显式表示“还不知道”，可由 `--resolve-cmd` 让模型/脚本补全，值先过契约再使用，并写入 trace。
- **静态检查**：未绑定/重复名、effect 冲突、契约类型不匹配、内建参数、即时/`let` lambda 元数、interface 字段调用、`gui_dispatch` 元数等，错误 JSON 可带 `hint`。

详见 [`docs/DUAL_USE.md`](docs/DUAL_USE.md)。

## 语言速览

```ail
dir = "/tmp/demo"
files: list<string> = glob("**/*.txt", {root: dir})
rows = map(files, fn(f) => {file: f, lines: len(lines(read_file(f)))})
report = write_file(join_path(dir, "report.json"), json(rows))
back = parse_json(read_file(report))
total: number = fold(map(back, fn(r) => r["lines"]), 0, fn(acc, x) => acc + x)
ok = verify(total == 3, "expected 3 lines")
```

- **节点不是语句**：`name [: Contract] = expr`；文件顺序无关，依赖由名字推导，就绪节点并行。
- **没有 `if`/`while`**：`when` 是带 guard 和类型绑定的模式分派；递归用自引用 lambda。
- **契约**：`record{...}`、`interface{...}`（可嵌入组合）、`list<T>`、`map<K,V>`、`T?`、`T | U`、`fn(...) => ...`；违反契约 `E_CONTRACT`（退出码 10），静态不匹配 `ail check` 报 `E_STATIC`（15）。
- **错误即值**：`attempt(fn() => expr, e => fallback)` 捕获运行时/校验/契约/IO/match 错误。
- **数据流决定副作用顺序**：`write_file` 返回路径，下游 `read_file` 自然依赖；`seq` 显式排序，`transaction` 支持回滚；静态检查 `E_EFFECT` 拦截同路径无序写。
- **Provenance**：`--trace trace.jsonl` 每个节点记录 `{node, deps, ms, contract}`。
- **模块**：`use "lib"` 相对导入 + `AIL_PATH`，菱形去重、循环报 `E_IMPORT`，不强制中央仓库。

## 给 AI / 模型作者

- [`docs/AI_PROMPT.md`](docs/AI_PROMPT.md)：模型系统提示/速查表。
- [`docs/AI_MANUAL.md`](docs/AI_MANUAL.md)：面向任务的已验证菜谱。
- [`docs/STDLIB.md`](docs/STDLIB.md)：内建与 `std/*` 模块精确签名和错误。
- [`docs/TOOLING.md`](docs/TOOLING.md)：CLI、JSON 错误、测试、trace、GUI、MCP。
- [`llms.txt`](llms.txt)：给 agent/爬虫的入口索引。

推荐流程：写 plan → `ail check`（JSON 错误/退出码）→ `ail run` 或 `ail test` → `ail manifest`/`ail mcp` 暴露接口。`ail errors CODE` 解释错误码，`ail fmt --write` 统一格式，`ail lsp` 提供编辑器诊断/补全。

早期评测（v7，8 任务 × 2 模型，`experiment/RESULTS_V7.md`）：**12/16 通过，6/16 首次通过**。这组数据早于最新的静态元数检查/hint 改进；我们如实报告，后续会更新而不是挑好看的数字。

## 性能

开发机实测，方法见 [`BENCH.md`](BENCH.md)：

- 解释器启动约 0.6 ms，CPython 约 12.9 ms；文件 IO 任务约快 8 倍。
- AOT 数值内核接近 C/Rust：`sum(range(0, 1_000_000))` **0.58 ms**（C 0.70 / Rust 0.58 / Python 等效 26.9 ms）；`fold(range, x*x)` **1.02 ms**（C 0.78 / Rust 0.54）。
- 解释器 lambda 循环优于 CPython（fold 平方和 16.2 vs 41.9 ms；map+filter 7.3 vs 19.2 ms）。
- AOT 编译：小 plan 热构建约 0.7 s；120 节点依赖 plan 冷编译约 44.6 s / 热约 14.3 s（仅构建期，产物运行时不需要 rustc 或 AIL）。
- 编译器/运行时零 Cargo 依赖；产物是内嵌运行时的单文件原生程序（典型约 12 MB）。

## 工具链

`ail check/run/build/test/fmt/repl/profile/errors/lsp/doc/manifest/mcp/add/pack/service`；原生 GUI 后端有 X11、Win32、Wayland、Cocoa，`ail build --gui --icon app.ico` 可生成 Windows GUI 子系统 PE。

## 状态与边界

0.1.0 是**可工作的原型**，不是成熟 1.0：

- 标准库很广（regex、日期/时区、CSV/TOML/YAML/INI、纯 Rust SQLite、HTTP/1.1+2、TLS/mTLS、WebSocket、zlib/ZIP/TAR、哈希/加密、DOM、SSH/SFTP、SMTP/IMAP/POP3、AMQP/Kafka/Redis/Postgres/MySQL/Mongo、protobuf/gRPC、image/audio/video、dataframe/linalg/stats/ml/tensor、GUI 等），详见 [`docs/STDLIB.md`](docs/STDLIB.md)。
- 已知限制：原生 GUI 自动测试只在 Linux/X11（Xvfb）跑过；Win32/Wayland/Cocoa 已实现但未实机验证；AOT 编译时间随 plan 规模增长；没有第三方安全审计；生态和包仓库很小。
- 路线图 [`docs/ROADMAP.md`](docs/ROADMAP.md)，设计 [`docs/DESIGN.md`](docs/DESIGN.md)，变更 [`CHANGELOG.md`](CHANGELOG.md)。

## 开发与测试

```bash
cargo build --release
cargo test --release
./install.sh --local
```

编译器没有 Cargo 依赖、没有 `build.rs`、没有 C 源码。CI 在 Ubuntu 跑完整测试，在 Windows/macOS 跑 portable 测试；推送 `v*` tag 触发 release 构建。

## License

MIT，见 [`LICENSE`](LICENSE)。
