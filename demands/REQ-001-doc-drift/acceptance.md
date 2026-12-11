# 验收标准：修正文档漂移与编译告警

> 修订记录（BA）：2026-12-11 12:35 —— AC-001/005 的测试数由 82 改为 84（新增 AC-006 的 2 条 SSE 回归测试，lib 单测 40 → 42）；
> AC-003 / AC-005 的"最便宜的验证"命令经实测存在假通过与误计数，已换成本机验证过的可移植写法（附反向验证结论）；
> AC-002 扩充为覆盖 Tauri 打包版本；AC-004 依据 QA 实跑证据补充 `summary` 策略的两种 note 变体。
> 全部改动基于 QA 的 `BA/demands/REQ-001-doc-drift/test-cases/REQ-001-test-cases.md`（21 条用例 + 盲区 B-1~B-8）。

### AC-001: README 状态与实现一致
- **前置条件**: 位于 `feature-REQ-001/`（分支 `feature/REQ-001`）
- **测试步骤**: 1. 打开 `README.md` 的 Status 段 2. 对照 `DEVELOPMENT.md` §1 状态表与 `src/` 实际模块 3. 逐项核对 5 个历史 ⏳ 项 4. 核对测试数口径
- **预期结果**: tiktoken 分词、SSE 流式、多轮 REPL、SQLite 持久化、A/B 对比 5 项均为 ✅；测试数写 **84** 且标注口径（lib 42 + assembler 11 + executor 12 + loop 7 + openai_compat 12）
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 必须（文本断言脚本或 grep 校验 ⏳ 数量为 0）
- **最便宜的验证**: `Select-String -Path README.md -Pattern '⏳' | Measure-Object` 输出 Count = 0
- **注意**: "executor" 在新旧口径中含义不同（旧口径指 executor 集成+单元共 25 条，新口径拆为 executor 12 + lib 40），断言须按新口径逐项匹配，不能对整个数字串做子串匹配

### AC-002: 版本号单一化
- **前置条件**: 位于 `feature-REQ-001/`
- **测试步骤**: 1. 读根 `Cargo.toml` 的 `version` 2. 读 `ui/package.json` 的 `version` 3. 读 `ui/src-tauri/Cargo.toml` 的 `version` 4. 读 `ui/src-tauri/tauri.conf.json` 的 `"version"` 5. 读 README/DEVELOPMENT 中的版本表述
- **预期结果**: 全部为 `0.6.0`；Tauri 打包产物名随之变为 `Context Tools_0.6.0_x64_*`（`tauri.conf.json` 是 Tauri v2 取版本的实际来源，优先于 crate 版本）；`productName` 与 `identifier` 不改（后者是 bundle ID，改动会破坏升级连续性）
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 必须（grep 四处版本号）
- **最便宜的验证**: `Select-String -Path Cargo.toml,ui/package.json,ui/src-tauri/Cargo.toml,ui/src-tauri/tauri.conf.json -Pattern '^\s*"?version'` → 4 处命中且均为 `0.6.0`（依赖行不匹配该正则）

### AC-003: 路径引用有效
- **前置条件**: 位于 `feature-REQ-001/`
- **测试步骤**: 1. 搜索 `E:\Workspaces`、`myg13`、`C:\Users` 2. 检查 §8/§9 的命令路径表述
- **预期结果**: 无失效路径；构建命令以仓库根相对路径表述（`cd code` 后执行）
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 必须（grep 断言 0 命中）
- **最便宜的验证**: `Select-String -Path README.md,DEVELOPMENT.md -Pattern 'E:\\Workspaces','myg13','C:\\Users'` 无输出
  - **该写法已做反向验证**：对 baseline `develop` 的旧 DEVELOPMENT.md 能命中 3 处（`E:\Workspaces\context_tools`、`C:\Users\myg13\...`），确认不是假通过；旧写法 `grep -rn "E:\\Workspaces\|myg13"` 在本机 PowerShell 下会漏掉 `E:\Workspaces`，不可用

### AC-004: 策略能力描述准确
- **前置条件**: 位于 `feature-REQ-001/`
- **测试步骤**: 1. 读 README 的 Strategies 段与 DEVELOPMENT 的对应描述 2. 对照 `src/assembler.rs` 中 `filter_history_turns` 与 `apply_overflow_strategy` 两处 3. 实跑 `ct trace --design examples/weather-agent.yaml` 观察真实 note
- **预期结果**:
  1. 明确区分"fixed / rolling 为真实实现"与"priority / summary 为 stub"
  2. **`summary` 的两种行为必须分别写清**（QA 实跑证据 B-1）：
     - `summary` 用在**文本槽** → label `"summary (stub: truncate)"` + note `summary strategy stub: truncated to budget`
     - `summary` 用在**history 槽** → 先触发历史级过滤 note `summary strategy stub: keeping all turns; LLM compression not yet implemented`；仅当装配后文本超预算，才叠加 `truncated to budget` 那条
  3. 不得笼统声称"两个 stub 都携带 truncated to budget"
  4. 示例设计的 `conversation` 槽是 **history + summary**，其真实 note 是 `keeping all turns` → 示例 YAML 的行内注释必须与之一致
- **类型**: 功能
- **风险**: 中（AC-004 的初版实现正是栽在这里：README 声称的 note 与示例实际触发的不是同一条）
- **验证层级**: 快速门禁
- **自动化**: 部分（TC-013 文本断言可自动化；note 变体对照需人工或实跑 trace）
- **最便宜的验证**: 实跑 `cargo run -- trace --design examples/weather-agent.yaml --turn "x" --history '[{"user":"hi","assistant":"hello"}]'`，检查 `conversation` 槽的 `notes` 包含 `keeping all turns`

### AC-005: 编译零告警且测试全绿
- **前置条件**: Rust 工具链可用（cargo 1.96 / rustc 1.96）；工作区位于 `feature-REQ-001/`
- **测试步骤**: 1. `cargo build --all-targets` 2. `cargo test`
- **预期结果**: 构建 **0 条 warning**；测试 **84 passed / 0 failed**（lib 42 + assembler 11 + executor 12 + loop 7 + openai_compat 12）
- **类型**: 功能
- **风险**: 中（涉及 `src/llm/sse.rs` 流式解析的状态机清理，需确保不改变 SSE 边界行为）
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**:
  - 告警计数：`cargo build --all-targets 2>&1 | Select-String -Pattern '^warning: ' | Where-Object { $_.Line -notmatch 'generated \d+ warning' } | Measure-Object` → Count = 0
    （**必须排除 cargo 的汇总行**：`warning: `context-tools` (lib) generated 4 warnings` 也以 `warning: ` 开头，直接 `grep -c "^warning: "` 会得到 6 而非 4 —— QA 盲区 B-4）
  - 测试：`cargo test` 各目标全绿且求和为 84（`cargo test` 从不输出单行 "84 passed"，须按目标求和）

### AC-006: SSE 边界行为有回归测试钉住（新增）
- **前置条件**: 位于 `feature-REQ-001/`
- **测试步骤**: 1. 读 `src/llm/sse.rs` 的 `#[cfg(test)] mod tests` 2. 确认存在覆盖以下两个边界的用例 3. `cargo test` 全绿
- **预期结果**: 新增 **2 条** 单测（lib 单测数 40 → 42）：
  1. **`[DONE]` 之后仍有数据**：body 为 `[DONE]` + 后续 `data:` 行 → 断言 `[DONE]` 之后的 chunk **仍被转发**（钉住"Done 不是提前终止"的现有语义）
  2. **`[DONE]` 位于流末且无尾换行**：断言 `Done` 被正确 yield（钉住 EOF flush 路径）
- **类型**: 功能
- **风险**: 低（只增测试，不改生产代码）
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**: `Select-String -Path src/llm/sse.rs -Pattern '#\[tokio::test\]' | Measure-Object` → Count = 9（7 旧 + 2 新）
- **依据（QA 盲区 B-2）**: 既有 7 条 SSE 单测**全部以 `[DONE]` 结尾**，无法区分"Done 后仍继续解析"与"Done 后立即 break"两种实现——QA 用独立探针证明把状态机改成"yield Done 后 break"时 7 条旧测试仍全绿但行为已变。AC-005 的"不改变运行时行为"目前**不可被现有测试证明**，本 AC 用于补上这条防线
