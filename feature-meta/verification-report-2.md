# REQ-001 Pre-merge 复验报告（第二轮）

> 上轮（Pre-merge 审核，commit `1be4782`）结论为「需修改后重新验证」，报出 F-01/F-02/F-03 三条发现。
> Dev 已修正并提交 `b49a52a`（声明：只改文案，改动 `README.md` / `DEVELOPMENT.md` / `examples/weather-agent.yaml` 三个文件）。
> 本轮为**复审**，非修复；QA 未改动 `src/` / `tests/` / `ui/` 下任何文件，未改 `demand.md` / `acceptance.md` / `status.md`。

---

## 1. 基本信息

| 项 | 值 |
|---|---|
| 需求编号 | REQ-001（修正文档漂移与编译告警） |
| 需求目录 | `BA/demands/REQ-001-doc-drift`（`acceptance.md` 6 条 AC） |
| 验证阶段 | **Pre-merge 复审（第二轮）** |
| 被审工作区 / 分支 | `D:\MyCodes\Rust\context_tools\feature-REQ-001` @ `feature/REQ-001` |
| 被审 HEAD | `b49a52a` |
| 基线 commit（上轮报告） | `1be4782` |
| 远端一致性 | `git rev-parse HEAD` = `git rev-parse origin/feature/REQ-001` = `b49a52ad66f806b212338a93fc48bc144f0c47c6` ✅ |
| 验证时间 | 2026-12-11 13:04 – 13:10 (+08:00) |
| 工具链 | cargo/rustc 1.96，全部命令带 `--offline`（crates.io 直连不可用） |
| 验证人 | QA Agent（Verifier） |
| **结论** | ✅ **可提交 PR**（详见 §6） |

---

## 2. 三条原发现的闭环核对

| 编号 | 原严重度 | 原问题 | 验证方法 | 实际结果 | 闭环 |
|---|---|---|---|---|---|
| **F-01** | 中 | `README.md` / `DEVELOPMENT.md` 未写出 `summary` 文本槽情形的 label `summary (stub: truncate)`；`summary` 两种行为未分别写清 | ①精确检索 label 字面量；②对照 `src/assembler.rs:337-345` 源码字面量；③实跑 5 组 trace（§2.1）确认文本槽行为 | 两文件均含 `summary (stub: truncate)`（README 3 处 / DEVELOPMENT 3 处，上轮为 0）；两文件各新增一张 5 列表格分列「Slot kind / Strategy / History-level note / Text-level note / `strategy_applied` label」，文本槽与 history 槽两种行为分别写清；实跑文本槽 + summary 超预算 → label = `summary (stub: truncate)`，notes 仅 `summary strategy stub: truncated to budget`（**无** `keeping all turns`），与表格第 2 行逐字吻合 | ✅ **已闭环** |
| **F-02** | 中 | 「槽在预算内 → 不产生任何 strategy note」与运行时矛盾（被示例设计自身证伪） | ①检索被证伪句是否残留；②实跑预算内/超预算组合（含真实示例设计）；③源码交叉印证 `assembler.rs:251-256` 与 `:271-273` | 被证伪句已从两文件删除（现为 `README.md:139` / `DEVELOPMENT.md:151` 的新表述）；全仓 `*.md` 检索 `no strategy note` / `within its budget` / `within budget records` 仅命中上轮报告自身，无残留；6 组 trace（§2.1 表）实测结果与新表述**逐条吻合**，含"历史级 note 无条件产生、文本级 note 与 label 仅超预算时产生"这条核心断言 | ✅ **已闭环** |
| **F-03** | 低 | `DEVELOPMENT.md` 的 "7 SSE unit tests" 计数错误 | ①按 `#[tokio::test]` 计数 `src/llm/sse.rs`；②逐条比对文档列出的用例名与源码函数名；③全仓检索 "7 SSE" 残留 | `DEVELOPMENT.md:257` 现为「**9** SSE unit tests covering: … done-sentinel-does-not-stop-parsing, done-sentinel-at-eof-without-trailing-newline.」；源码实测 **9** 条 `#[tokio::test]`，文档列出的 9 个用例名与源码函数名一一对应；无 "7 SSE" 残留 | ✅ **已闭环** |

> **F-01 复核注记**：本轮计数必须用 `#[tokio::test]`。`src/llm/sse.rs` 的 9 条测试**全部**是 `#[tokio::test]`，按 `#[test]` 计会得到 0 —— 这正是上轮报告未踩到的坑（`#[test]` 不匹配 `#[tokio::test]`）。
>
> **F-03 复核注记**：`src/llm/sse.rs` 在 `1be4782..b49a52a` 之间**逐字节未变**（`git diff --stat -- src/llm/sse.rs` 输出为空），故上轮针对那 2 条新边界测试所做的变异探针证据在本轮继续有效，无需重做。

### 2.1 F-02 详证 —— 文档新表述 vs 运行时实测

| # | 组合 | 文档新表述的预期 | 实测 trace | 吻合 |
|---|---|---|---|---|
| 1 | history 槽 + `summary`，**预算内**（est 40 / budget 100000） | 有 `keeping all turns`；**无** label；**无** `truncated to budget` | label = `<none>`；notes 仅 `summary strategy stub: keeping all turns; LLM compression not yet implemented` | ✅ |
| 2 | 文本槽 + `priority`，**预算内**（est 10 / budget 100000） | 无 label、无 note | label = `<none>`；notes = `<none>` | ✅ |
| 3 | 真实示例 `examples/weather-agent.yaml` 的 `conversation` 槽（est 60 / budget 2000） | 有 `keeping all turns`、无 label | label = `<none>`；notes 仅 `keeping all turns` | ✅ |
| 4 | history 槽 + `summary`，**超预算**（est 7 > budget 5） | `keeping all turns` + `truncated to budget` + label `summary (stub: truncate)` | 两条 note + label 齐全 | ✅ |
| 5 | 文本槽 + `summary`，**超预算**（est 5 > budget 5） | label `summary (stub: truncate)` + note `truncated to budget`，**无** `keeping all turns` | 一致 | ✅ |
| 6 | 文本槽 + `priority`，**超预算** | label `priority (stub: truncate)` + note `priority strategy stub: truncated to budget` | 一致 | ✅ |

源码侧交叉印证：`src/assembler.rs:251-256` 的 `Strategy::Summary` 分支**无条件** push `keeping all turns`（历史级，与预算无关）；`src/assembler.rs:271-273` 的 `if tokens <= slot.budget { return (content.to_string(), None, vec![]) }` 短路**只**作用于文本级 note 与 label → 文档新表述与运行时逐字对应，**AC-004 第 2/3/4 条预期全部满足**。

---

## 3. 第 4 处（Dev 自查）的独立核对

**Dev 自查内容**：`DEVELOPMENT.md:222` 原引用的 3 个 `store.rs` 单测名在源码中不存在，已订正为 `migrate_is_idempotent` / `delete_run_removes_row` / `list_runs_respects_limit`（现位于 `DEVELOPMENT.md:230`）。

**独立核对结论：订正准确 —— 引用与计数均属实，未发现新的错误。**

| 核对项 | 方法 | 实测 | 结论 |
|---|---|---|---|
| 3 个订正后函数名是否真的存在 | 独立枚举 `src/store.rs` 内 `fn` 定义 | `migrate_is_idempotent`、`delete_run_removes_row`、`list_runs_respects_limit` **均存在** | ✅ |
| 计数 "7 unit tests" 是否与实际 `#[test]` 数一致 | `Select-String -Path src\store.rs -Pattern '^\s*#\[test\]'` | Count = **7**，与文档 "7 unit tests in `store.rs`" 一致 | ✅ |
| 被点名的另外 2 个函数是否存在 | 同上 | `open_creates_db_and_parent_dir`、`save_and_count_and_list_round_trip` 均存在（文档另 2 条以 "etc." 概括：`get_run_returns_none_for_missing_id`、`default_db_path_lives_under_home`） | ✅ |
| 这 7 条是否都是「单元测试」而非集成测试 | `src/store.rs` 内 `#[cfg(test)] mod tests` 起于 `:595-596`；`tests/` 下 4 个集成测试文件检索 `store` | 7 条 `#[test]` 全在 `#[cfg(test)] mod tests` 内；`tests/` 中 store 相关引用 = 0，无重复计数 | ✅ |
| 被替换掉的旧名是否确不存在 | 检索 `duplicate_idempotent` / `delete_round_trip` / `count_after_many_writes` | 在 `src/store.rs` 中**均不存在** → Dev 的自查属实，非误报 | ✅ |

---

## 4. 回归门禁结果表

### 4.1 编译与测试

| 门禁 | 命令 | 期望 | 实测 | 结论 |
|---|---|---|---|---|
| 零告警 | `cargo clean -p context-tools --offline` → `cargo build --all-targets --offline` | 排除 cargo 汇总行后告警 = 0 | **真实重编译**（`Compiling context-tools v0.6.0` → `Finished dev profile in 13.97s`，exit 0）；以 `^warning` 行计 = 0，`generated \d+ warning` 汇总行 = 0 → **有效告警 = 0** | ✅ |
| 测试全绿 | `cargo test --offline` | 84 passed / 0 failed | lib **42** + main 0 + assembler **11** + executor **12** + loop **7** + openai_compat **12** + doc 0 → **84 passed, 0 failed**，无 FAILED / panicked | ✅ |

> **告警计数说明（避免假通过）**：直接跑 `cargo build --all-targets --offline` 会命中 cargo 缓存（`Finished in 1.00s`，不重新编译），告警数因此毫无意义。本轮先用 `cargo clean -p context-tools` 强制重编译再计数；计数口径为「以 `^warning` 开头的行数」减「`generated \d+ warning` 汇总行数」——本轮两者皆 0，有效告警 **0**。

### 4.2 范围蔓延

| 门禁 | 命令 | 期望 | 实测 | 结论 |
|---|---|---|---|---|
| 改动文件范围 | `git diff --name-only 1be4782..b49a52a` | 仅 3 个文案文件 | `DEVELOPMENT.md`、`README.md`、`examples/weather-agent.yaml`（+35 / −15 行） | ✅ |
| 源码未动 | `git diff --stat 1be4782..b49a52a -- src/ tests/ ui/` | 空 | 空 | ✅ 无范围蔓延 |
| 工作区干净 | `git status --short` | 空 | 空 | ✅ |
| 仓库零污染 | 临时设计文件位置 | 建在仓库外 | 5 个场景设计建在 `%TEMP%\req001_verify\`，验证后整目录删除；仓库内无残留 | ✅ |
| 远端一致 | `git rev-parse HEAD` / `origin/feature/REQ-001` | 一致 | 均为 `b49a52ad66f806b212338a93fc48bc144f0c47c6` | ✅ |

### 4.3 快速门禁复查

| 门禁 | 期望 | 实测 | 结论 |
|---|---|---|---|
| README `⏳` | 0 | `Select-String -Path README.md -SimpleMatch '⏳'` → Count = **0** | ✅ |
| 失效路径 | `E:\Workspaces` / `myg13` / `C:\Users` = 0 命中 | 三者对 `README.md` + `DEVELOPMENT.md` + `examples/weather-agent.yaml` 均 **0 命中** | ✅ |
| 四处版本号 | 全为 `0.6.0` | `Cargo.toml:3` = `0.6.0`；`ui/package.json:4` = `0.6.0`；`ui/src-tauri/Cargo.toml:3` = `0.6.0`；`ui/src-tauri/tauri.conf.json:4` = `0.6.0` | ✅ |
| `productName` / `identifier` | 不改 | `tauri.conf.json:3` = `"Context Tools"`；`:5` = `"com.context-tools.app"` | ✅ |
| README 测试数口径 | 84 且分解完整 | `README.md:32` = "**84 tests** — lib unit (42) + assembler (11) + executor (12) + loop (7) + openai_compat (12)"，与 cargo 实测分项逐项吻合 | ✅ |
| §8 / §9 路径表述 | 仓库根相对、无个人 profile | `DEVELOPMENT.md:382-413`（§8）全部相对路径（`cd code` / `cd ui`）；§9（`:415-422`）仅仓库级参考，无 `C:\Users\<用户名>` | ✅ |

### 4.4 回归观察（非阻塞，供 BA 知悉）

`0.1.0`–`0.5.0` 在仓库内的命中经逐条核验**全部为良性**：命中集中在 `Cargo.lock` / `ui/src-tauri/Cargo.lock` 的**第三方依赖版本**（如 `heck 0.5.0`），以及 `DEVELOPMENT.md:198/199/200/201/202/206/232/269` 的**按特性版本历史标注**（"Real tokenization … Done (v0.2.0)"、"SSE streaming … Done (v0.4.0)" 等）。这些**不是**项目版本声明，故 AC-002 的「版本号单一化」不受影响；且相关行在本轮 diff 中**未被触及**（改动仅限 3 个文案文件的策略段落）。注：上轮报告 TC-008 表述为「全仓扩展扫描 0 命中」，与本轮实测口径（会命中锁文件与特性历史标注）存在测量口径差异，但结论方向一致、无产品缺陷。

---

## 5. 新发现

### N-01（低 / 非阻塞）：「The history-level note is unconditional」的作用域只对 `summary` stub 成立

- **触发条件**：读者把 `README.md:139` / `DEVELOPMENT.md:151` 的「The history-level note is unconditional — a `history` slot carries it even when it sits far inside its budget」当成对**所有**策略的通用断言。
- **实测证据**：history 槽 + `rolling`（`n: 3`，2 轮对话，预算内）→ `notes` 为 **空**。源码依据 `src/assembler.rs:242-248`：rolling 的历史级 note 仅在**实际丢弃了旧轮次**时才 push（`kept.len() < history.len()`），并非无条件。故 "unconditional" 对 `rolling` **不成立**。
- **影响**：低。两句话都紧跟在**只含 stub 行**的表格之后（`README.md:133-137` / `DEVELOPMENT.md:156-160`），在 stub 语境下语义正确，且 AC-004 六条预期已全部满足；但 `### Strategies` 段内该句不在显式的 "stubs only" 小标题之下，泛化解读会失准。
- **建议（可选，不阻塞）**：把该句限定到 `summary` stub，例如「The `summary` stub's history-level note is unconditional — …」，或在该表格上方补一句作用域说明。
- **状态**：**不阻塞放行**。QA 未改动任何文件（只审不改）。

> 无中 / 高严重度新发现。

---

## 6. 结论

- [x] **可提交 PR**
- [ ] 需修改后重新验证

**一句话理由**：三条原发现 F-01 / F-02 / F-03 全部闭环，且经 6 组实跑 trace 与源码逐条印证确认文档新表述与运行时一致；Dev 自查的第 4 处订正经独立核对**准确属实**（引用名称与「7 unit tests」计数均对得上）；回归门禁全绿（真实重编译 **0 告警**、`cargo test` **84/84 全绿**、改动**仅 3 个文案文件**、`src/`/`tests/`/`ui/` 未被触及、仓库零污染）；仅余 1 条**低严重度、非阻塞**的作用域表述观察（N-01），不影响 AC 全部满足。

---

## 7. 本轮未验证项（沿用上轮已声明盲区，且本轮 diff 未触及）

| 项 | 原因 |
|----|------|
| `ui/src-tauri` crate 的编译告警数 | 独立 workspace，依赖 `alloc-no-stdlib v2.0.4` 无法离线获取（`cargo check --offline` 失败）。**不在 AC-005 范围内**（AC-005 只要求 `cargo build --all-targets`）。本分支改过该 crate 的 `Cargo.toml`/`Cargo.lock` 版本号，但**其编译告警状况未验证** —— 若 CI 覆盖 Tauri crate，需补跑。 |
| `ui/` 前端构建（`npm run build` / `svelte-check`） | 本需求未改前端逻辑，仅改 `ui/package.json` 的 `version` 字段。未执行。 |
| 真实 LLM 端到端联调 | 需真实 API Key 与网络，超出 Pre-merge 范围。策略行为由 `ct trace`（无需 LLM）覆盖 —— 见 §2.1 的 6 组实测。 |
| `npm` 依赖安装完整性 | `ui/package-lock.json` 未在本需求中变动，未做 `npm ci` 验证。 |
