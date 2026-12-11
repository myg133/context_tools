# 验收标准：修正文档漂移与编译告警

### AC-001: README 状态与实现一致
- **前置条件**: 位于 `code/`（develop 分支）
- **测试步骤**: 1. 打开 `README.md` 的 Status 段 2. 对照 `DEVELOPMENT.md` §1 状态表与 `src/` 实际模块 3. 逐项核对 5 个历史 ⏳ 项
- **预期结果**: tiktoken 分词、SSE 流式、多轮 REPL、SQLite 持久化、A/B 对比 5 项均为 ✅；测试数写 82 且标注口径（lib 40 + assembler 11 + executor 12 + loop 7 + openai_compat 12）
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 必须（文本断言脚本或 grep 校验 ⏳ 数量为 0）
- **最便宜的验证**: `grep -c "⏳" README.md` 应为 0

### AC-002: 版本号单一化
- **前置条件**: 位于 `code/`
- **测试步骤**: 1. 读根 `Cargo.toml` 的 `version` 2. 读 `ui/package.json` 的 `version` 3. 读 `ui/src-tauri/Cargo.toml` 的 `version` 4. 读 `ui/src-tauri/tauri.conf.json` 的 `"version"` 5. 读 README/DEVELOPMENT 中的版本表述
- **预期结果**: 全部为 `0.6.0`；Tauri 打包产物名随之变为 `Context Tools_0.6.0_x64_*`（`tauri.conf.json` 是 Tauri v2 取版本的实际来源，优先于 crate 版本）
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 必须（grep 四处版本号）
- **最便宜的验证**: `grep -n 'version' Cargo.toml ui/package.json ui/src-tauri/Cargo.toml ui/src-tauri/tauri.conf.json` 命中处均为 `0.6.0`（依赖行除外）

### AC-003: 路径引用有效
- **前置条件**: 位于 `code/`
- **测试步骤**: 1. 在 `DEVELOPMENT.md` 中搜索 `E:\Workspaces` 与 `myg13` 2. 检查 §8/§9 的命令路径
- **预期结果**: 无失效路径；构建命令以仓库根相对路径表述（`cd code` 后执行）
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 必须（grep 断言 0 命中）
- **最便宜的验证**: `grep -rn "E:\\\\Workspaces\|myg13" DEVELOPMENT.md README.md` 无输出

### AC-004: 策略能力描述准确
- **前置条件**: 位于 `code/`
- **测试步骤**: 1. 读 README 的 Strategies 段与 DEVELOPMENT 的对应描述 2. 对照 `src/assembler.rs:328-345`
- **预期结果**: 明确区分"fixed / rolling 为真实实现"与"priority / summary 为截断 stub"；示例设计所用 stub 策略有显式标注
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 可选（人工核对 `assembler.rs` 的 stub 提示串）
- **最便宜的验证**: grep `assembler.rs` 中的 `strategy stub` 字符串，与文档表述逐条对齐

### AC-005: 编译零告警且测试全绿
- **前置条件**: Rust 工具链可用（cargo 1.96 / rustc 1.96）
- **测试步骤**: 1. `cargo build --all-targets` 2. `cargo test`
- **预期结果**: 构建 0 条 warning；测试 82 passed / 0 failed
- **类型**: 功能
- **风险**: 中（涉及 `src/llm/sse.rs` 流式解析的状态机清理，需确保不改变 SSE 边界行为）
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**: `cargo build --all-targets 2>&1 | grep -c "^warning: "` 输出 0；`cargo test` 全绿
