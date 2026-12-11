# 需求：修正文档漂移与编译告警

- **需求编号**: REQ-001
- **优先级**: P2
- **状态**: 草稿
- **提出人**: 用户（项目分析轮次，2026-12-11）
- **来源**: workspace 迁移前的项目分析（`cargo test` / `cargo build` 实测 + 文档比对）

## 需求描述

v0.6.0 的功能实现是完整的（实测 82 个测试全绿、`ct validate` 正常），但**文档与实现严重脱节**，会持续误导后续接手的 Agent 与开发者：

1. **README 停留在 v0.4 之前的状态**：把已完成的功能（tiktoken 分词、SSE 流式、多轮 REPL、SQLite 持久化、A/B 对比）仍标为 ⏳；测试数写 53（实测 82）。
2. **版本号分裂**：`Cargo.toml` 是 `0.1.0`，提交信息与文档是 `v0.6.0`，`ui/package.json` 又是 `0.1.0`。
3. **路径失效**：`DEVELOPMENT.md` §8/§9 指向 `E:\Workspaces\context_tools` 与 `C:\Users\myg13\...`（项目已迁到 `D:\MyCodes\Rust\context_tools`，用户名也不同）。
4. **策略能力被夸大**：文档称"4 种策略"，实际 `priority` / `summary` 是 stub；且 `summary` 有**两种行为**——文本槽走"按预算截断"，history 槽走"保留全部轮次"（`assembler.rs` 的 `filter_history_turns` 与 `apply_overflow_strategy` 两处），而示例设计 `examples/weather-agent.yaml` 恰好用了这两个 stub 策略。
5. **4 条编译告警**：`cargo build --all-targets` 报 `compare.rs:32` 未用 import、`sse.rs:101/133` 赋值未读、`tool_loop.rs:427` 赋值未读。
6. **SSE 边界无可证明的回归防线**：既有 7 条 SSE 单测全部以 `[DONE]` 结尾，无法区分"Done 后继续解析"与"Done 后立即 break"两种实现——`sse.rs` 的状态机清理因此缺少可证明的"行为未变"证据。

## 功能要求

1. README 的状态表与"What's next"与实现对齐（5 项已完成项改为 ✅，测试数改为实测并标注口径）。
2. 版本号单一化：`Cargo.toml`、`ui/package.json`、`ui/src-tauri/Cargo.toml`、`ui/src-tauri/tauri.conf.json` 与文档统一到 `0.6.0`（Tauri 打包产物版本取自 `tauri.conf.json`，必须一并改，否则安装包仍叫 0.1.0）。
3. `DEVELOPMENT.md` 中的失效路径全部替换为当前真实路径；删除指向已不存在的用户 profile 文件的引用。
4. 策略描述改为"2 真实（fixed / rolling）+ 2 stub（priority / summary）"，**并分别写清 `summary` 在文本槽与 history 槽的两种行为**；示例设计的行内标注必须与其真实触发的 note 一致。
5. 清零 4 条编译告警（不改变运行时行为）。
6. 为 `src/llm/sse.rs` 补 2 条边界回归测试（`[DONE]` 之后仍有数据、`[DONE]` 位于流末且无尾换行），使"运行时行为未变"可被测试证明。

## 非功能要求

- 性能：无影响（纯文档 + 告警清理 + 2 条单测）。
- 安全：无涉及。
- 兼容性：`cargo test` 全绿且总数为 **84**（lib 42 + assembler 11 + executor 12 + loop 7 + openai_compat 12）；`cargo build --all-targets` 零告警。
