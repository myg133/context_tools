# REQ-001 Pre-merge 代码级验证报告

> 验证者：QA Agent（Verifier）　验证日期：2026-12-11　验证阶段：**Pre-merge**
> 判定依据：BA 修订版 `BA/demands/REQ-001-doc-drift/acceptance.md`（含新增 AC-006，测试数口径 84 / lib 42）
> 用例来源：`BA/demands/REQ-001-doc-drift/test-cases/REQ-001-test-cases.md`（21 条）
> 本报告只报不改；未修改任何 `src/`、`tests/`、`ui/`、`demand.md`、`acceptance.md`、`status.md`。

---

## 1. 基本信息

| 项 | 值 |
|----|----|
| 需求编号 | REQ-001（修正文档漂移与编译告警） |
| 验证阶段 | Pre-merge（合并前代码级验证） |
| 被审分支 | `feature/REQ-001` |
| 被审 HEAD | `81dfac7`（`[Dev] 修正 summary stub 策略描述并补 SSE 边界回归测试`） |
| 远程一致性 | `origin/feature/REQ-001` = `81dfac7` ✅ 与远程一致 |
| 基线分支 | `develop` |
| 基线 commit | `20be021`（`[Init] 忽略 .local/（agent-workspace 本地暂存）`） |
| 被审代码树 | `D:\MyCodes\Rust\context_tools\feature-REQ-001\` |
| 分支包含的 commit | `752e11e` → `7e6890f` → `81dfac7`（相对 `develop` 共 3 个） |
| 验证时间 | 2026-12-11 12:38–13:10 (+08:00) |
| 工具链 | cargo/rustc 1.96.0，PowerShell 7.5.4，win32 10.0.19045 |
| 构建方式 | `cargo build --all-targets --offline`（本机 crates.io 直连失败，必须 `--offline`） |

**验证环境说明**：所有构建/测试在独立 `CARGO_TARGET_DIR`（`%TEMP%\ct-req001-verify` / `ct-req001-fresh`）执行，**未污染** Dev 的 `target/`。工作树在验证前后 `git status --short` 均为空。

---

## 2. 追溯性检查表（AC → 实现位置 → 结论）

| AC | 预期要点 | 实现位置 | 证据 | 结论 |
|----|---------|---------|------|------|
| **AC-001** | README ⏳ 数为 0；5 个功能项为 ✅；测试数 **84** 且口径完整（lib 42 + assembler 11 + executor 12 + loop 7 + openai_compat 12） | `README.md:15-34`（状态段）、`README.md:118-133`（Strategies 段） | TC-001~TC-005 实测：`⏳` 计数 = 0；`README.md:32` = `✅ **84 tests** — lib unit (42) + assembler (11) + executor (12) + loop (7) + openai_compat (12)`；口径配对断言 `PASS 口径完整`；`cargo test` 实测分项 42/0/11/12/7/12/0 → sum **84**，与文档逐项吻合 | ✅ **通过** |
| **AC-002** | 4 处版本声明均 `0.6.0`（`Cargo.toml` / `ui/package.json` / `ui/src-tauri/Cargo.toml` / `ui/src-tauri/tauri.conf.json`）；README/DEVELOPMENT 版本表述 = 0.6.0；无 0.1.0–0.5.0 残留；`Cargo.lock` 同步；`productName`/`identifier` 不改 | `Cargo.toml:3`、`ui/package.json:4`、`ui/src-tauri/Cargo.toml:3`、`ui/src-tauri/tauri.conf.json:4`、`Cargo.lock:256-257`、`ui/src-tauri/Cargo.lock:521-522`、`README.md:11`、`DEVELOPMENT.md:7,411-412` | TC-006~TC-009 实测：4 处各命中恰好 1 行且均为 `0.6.0`；5 文件扩展范围 `grep -rnF '0.1.0'...` 退出码 1（0 残留）；全仓（排除 node_modules/target/锁文件第三方项）`0.1.0` 0 命中；`productName: "Context Tools"` 与 `identifier: "com.context-tools.app"` 未变 | ✅ **通过** |
| **AC-003** | 无失效路径（`E:\Workspaces` / `myg13` / `C:\Users`）；§8 以仓库根为基准（`cd code`）且无绝对路径；§9 不指向已不存在的用户 profile | `DEVELOPMENT.md:373-404`（§8）、`DEVELOPMENT.md:406-413`（§9） | TC-010：`grep -rnF -e 'E:\Workspaces' -e 'myg13' README.md DEVELOPMENT.md` 退出码 1；TC-011 人工核对：§8 引导语 "All commands below run from the **repository root** — the directory that holds `Cargo.toml`. Inside the agent workspace that is `code/`"，代码块首行 `cd code`，半自动断言 `PASS: §8 无绝对路径`；TC-012 人工核对：§9 保留仓库级参考（Repository root / Build artifacts / Tauri 打包版本说明），无个人 profile 路径 | ✅ **通过** |
| **AC-004** | 区分 fixed/rolling（真实）与 priority/summary（stub）；**`summary` 两种行为分别写清**；不笼统声称"两 stub 都带 truncated to budget"；示例 YAML 行内注释与真实 note 一致 | `README.md:118-133`、`DEVELOPMENT.md:16,151`、`examples/weather-agent.yaml:17-21,59-64`、`src/assembler.rs:231-260,264-347` | TC-013/TC-014/TC-016 全部通过（见 §3）；**TC-015 部分通过**，见发现 F-01 / F-02 | ⚠️ **部分通过**（2 处文档措辞与运行时不符，见 §5 F-01/F-02） |
| **AC-005** | `cargo build --all-targets` 真实告警 **0**；`cargo test` **84 passed / 0 failed** | `src/compare.rs:32`（删未用 import）、`src/tool_loop.rs:427`（删死赋值）、`src/llm/sse.rs`（移除 `done` 标志状态机） | TC-017 实测：**全新 target 目录**（`ct-req001-fresh`）从零重建 → `real warnings = 0`（剔除 `generated N warnings` 汇总行；朴素口径同为 0），exit 0；TC-018 实测：分项 42/0/11/12/7/12/0 → **84 passed / 0 failed**，无 FAILED / panicked | ✅ **通过** |
| **AC-006** | `src/llm/sse.rs` 新增 **2 条** 边界单测（`[DONE]` 后仍有数据 / `[DONE]` 在流末无尾换行）；lib 单测 40 → 42 | `src/llm/sse.rs:288-301`（`done_sentinel_does_not_stop_parsing`）、`src/llm/sse.rs:303-313`（`done_sentinel_at_eof_without_trailing_newline`） | AC-006 最便宜验证 `Select-String -Path src/llm/sse.rs -Pattern '#\[tokio::test\]' \| Measure-Object` → **Count = 9**（7 旧 + 2 新）；lib 实测 42 条；**变异探针证实两条新测试各自具备鉴别力**（见 §3 TC-019 补充证据） | ✅ **通过** |

**追溯性小结**：6 条 AC 中 5 条完全通过，AC-004 存在 2 处文档与运行时措辞不一致（F-01 / F-02），均为**文档措辞层面**，不涉及代码行为变更。

---

## 3. 用例执行结果表（TC-001 ~ TC-021）

> 执行约定：全部命令在 `feature-REQ-001/` 工作树执行；`$grep = 'D:\msys64\usr\bin\grep.exe'`；`cargo` 一律带 `--offline`。

| TC | 关联 AC | 执行命令 / 方法 | 实际结果 | 通过 |
|----|---------|----------------|---------|------|
| TC-001 | AC-001 | `grep -o '⏳' README.md \| Measure-Object -Line` | `count=0` | ✅ |
| TC-002 | AC-001 | `grep -nE '^\- .*\*\*[0-9]+ tests?\*\*' README.md` | `README.md:32: - ✅ **84 tests** — lib unit (42) + assembler (11) + executor (12) + loop (7) + openai_compat (12)`（BA 修订口径 = 84） | ✅ |
| TC-003 | AC-001 | 按修订口径（lib 42 / assembler 11 / executor 12 / loop 7 / openai_compat 12）逐对断言 | `PASS 口径完整 (84: lib42+asm11+exec12+loop7+oai12)` | ✅ |
| TC-004 | AC-001 | `cargo test --offline` 分项求和 | lib=42 assembler=11 executor=12 loop=7 openai_compat=12（另 main=0 / doc=0），**sum=84**，与 README 口径逐项吻合 | ✅ |
| TC-005 | AC-001 | `grep -cE '^.*✅.*$kw' README.md`（tokeniz/SSE/REPL/SQLite/Compare） | tokeniz=1 SSE=1 REPL=1 SQLite=2 Compare=1，全部 ≥1 | ✅ |
| TC-006 | AC-002 | 4 个版本文件各 1 条正则 | `Cargo.toml:3`、`ui/package.json:4`、`ui/src-tauri/Cargo.toml:3`、`ui/src-tauri/tauri.conf.json:4` 各命中恰好 1 行，均 `0.6.0` | ✅ |
| TC-007 | AC-002 | `grep -nE 'v?0[.]6[.]0' README.md DEVELOPMENT.md` | README `README.md:11` 命中 1 处；DEVELOPMENT 命中 8 处（含 §1 标题、产物名 `Context Tools_0.6.0_x64_*`） | ✅ |
| TC-008 | AC-002 | `grep -rnF -e '0.1.0'..'0.5.0'` 扩展至 5 个版本文件 | 退出码 1（无输出）；全仓扩展扫描同样 0 命中 | ✅ |
| TC-009 | AC-002 | `grep -A 1 'name = "context-tools"' Cargo.lock` | `Cargo.lock:257` = `0.6.0`；`ui/src-tauri/Cargo.lock:522` = `0.6.0`（两条锁文件均同步） | ✅ |
| TC-010 | AC-003 | `grep -rnF -e 'E:\Workspaces' -e 'myg13' README.md DEVELOPMENT.md` | 退出码 1（0 命中）；全仓 `*.md` 扩展扫描亦 0 命中 | ✅ |
| TC-011 | AC-003 | **人工**核对 `DEVELOPMENT.md:373-404`（§8）+ 半自动断言 | 引导语指向仓库根 / `code/`；代码块首行 `cd code`；所有命令相对路径；半自动断言 `PASS: §8 无绝对路径` | ✅ |
| TC-012 | AC-003 | **人工**核对 `DEVELOPMENT.md:406-413`（§9） | §9 无 `C:\Users\<用户名>` profile 路径；仍保留仓库级实质内容（Repository root / Build artifacts / Tauri 打包版本说明），非整段删除 | ✅ |
| TC-013 | AC-004 | 按 `### Strategies` 段落作用域断言（区分大小写） | 段落起始 118；`fixed` / `rolling` 均 `in-real-group=True`，落在 `**Real implementations:**` 分组内且无 stub 标记 | ✅ |
| TC-014 | AC-004 | `grep -nE '^- .*`(priority\|summary)' README.md` + 夸大描述检查 | `README.md:128/129` 两条均含 stub 标记；夸大串 `LLM-summarize` / `drop content by slot priority` 退出码 1（已消失） | ✅ |
| TC-015 | AC-004 | **人工**对照 `src/assembler.rs` 3 条提示串 ↔ README/DEVELOPMENT/YAML | 3 条源码提示串 ↔ 文档逐条对应、无杜撰；**但** README 缺 `summary (stub: truncate)` label、且"预算内无 note"表述与运行时矛盾 → 见 F-01/F-02 | ⚠️ **部分通过** |
| TC-016 | AC-004 | `grep -nE 'kind: (priority\|summary\|fixed\|rolling)'` + 上下文 `STUB` 断言 | `kind: priority`(23) / `kind: summary`(66) 均有 `# STUB STRATEGY:` 注释（17-21 / 59-64）；`kind: fixed`(9) / `kind: rolling`(48) 附近**无** stub 标注（未过度标注） | ✅ |
| TC-017 | AC-005 | **全新 target 目录** `cargo build --all-targets --offline`，剔除 `generated \d+ warning` 汇总行 | `real warnings = 0`（朴素口径同为 0）；`Finished dev profile in 51.07s`；exit 0 | ✅ |
| TC-018 | AC-005 | `cargo test --offline` 分目标求和 | 42 + 0 + 11 + 12 + 7 + 12 + 0 = **84 passed / 0 failed**；无 FAILED / panicked | ✅ |
| TC-019 | AC-005 / AC-006 | `cargo test --offline --lib sse::` | `test result: ok. 9 passed; 0 failed; ... 33 filtered out`（7 旧 + 2 新，9 个用例名全部 ok） | ✅ |
| TC-020 | 回归 | `ct validate examples/weather-agent.yaml` + `ct trace` 实跑 | `ct validate` exit 0，6 槽全部解析正常（含 YAML 注释未破坏解析）；`ct trace` 仍输出 `summary strategy stub: keeping all turns; LLM compression not yet implemented`，stub 提示串未被误删 | ✅ |
| TC-021 | 回归 | `git diff develop..HEAD --stat -- src` + 逐行 review | `src/` 恰好 3 个文件：`compare.rs`(-1)、`tool_loop.rs`(-1)、`llm/sse.rs`(+106/-48)。**无业务逻辑文件（`assembler.rs`/`types.rs`/`executor/*`）被触碰** ✅ | ✅ |

### TC-019 补充证据：两条新 SSE 测试确实具备鉴别力（AC-006 的核心价值）

AC-006 的立论是"既有 7 条测试无法区分'Done 后继续解析'与'Done 后立即 break'"。为验证新测试真能钉住该边界，我在 **`%TEMP%` 中的副本**（不触碰仓库）做了两次变异测试：

| 变异 | 注入的缺陷 | 结果 |
|------|-----------|------|
| 变异 1 | 在 `yield delta_result;` 后插入 `if is_done { break; }`（yield Done 后立即 break） | `done_sentinel_does_not_stop_parsing` **FAILED**（`left: 2, right: 3`），其余 8 条仍 ok → **新测试成功捕获该缺陷** ✅ |
| 变异 2 | 把 EOF flush 的 `Some(d) => yield d` 改为 `{ let _ = d; break; }`（流末无尾换行的 Done 不被 yield） | `done_sentinel_at_eof_without_trailing_newline` **FAILED**（`left: 1, right: 2`），其余 8 条仍 ok → **新测试成功捕获该缺陷** ✅ |

**结论**：两条新测试各自针对不同分支（"Done 后继续解析" / "EOF flush 路径"），且**能独立捕获**对应的行为退化。AC-006 的立论成立、实现有效。

### 附加验证：SSE 生产代码改动的行为等价性（独立取证）

AC-005 要求"清零告警但**不改变运行时行为**"。Dev 采用的是"整体移除 `done` 标志 + 重写状态机循环"（79 行 diff），非"删 2 行死赋值"。QA#1 曾用 9 组输入探针证明等价，**本轮独立复核**：我把 `develop@20be021` 的 `src/llm/sse.rs` 还原到 `%TEMP%` 的副本树，与当前实现跑同一套 **17 组输入 × 2 种分片模式 = 34 组**探针（含 Done 后有 frame、同 chunk 内 Done+frame、无 Done、CRLF、末尾不完整行、空 body、仅 DONE、注释+DONE、Done 后畸形、多次 Done、EOF 无换行等）：

```
baseline lines=34  current lines=34
NO DIFFERENCES: baseline(develop) and current produce identical output for all 34 probe cases
```

**34/34 完全一致**（含 chunk 顺序、Done 位置、Err 内容与顺序）→ 生产代码重构**行为等价**，AC-005 的"不改变运行时行为"约束成立。

---

## 4. 代码审查清单

| # | 检查项 | 结果 | 依据 |
|---|--------|------|------|
| 1 | 无 `TODO` / `FIXME` / `XXX` / `HACK` | ✅ | `grep -rnE 'TODO\|FIXME\|XXX\|HACK' src/` → 0 命中；且分支新增行中也 0 命中 |
| 2 | 无被注释掉的代码 | ✅ | 分支新增行正则 `^\+\s*//\s*(let\|fn\|if\|match\|use)` → 0 命中；`src/` 三个文件的改动全部为删除 2 行 / 新增测试 + 注释说明 |
| 3 | 无调试残留（`println!` / `dbg!` / `print!`） | ✅ | `grep -rn 'dbg!' src/` → 0 命中；`src/main.rs` 中的 `println!` 全部是 CLI 正常输出（`ct validate` / `ct trace` 的用户可见输出），**非本分支新增**，且 `src/main.rs` 未被本分支修改 |
| 4 | 无不必要的依赖变更 | ✅ | `git diff develop..HEAD -- Cargo.toml` 仅 `version` 一行（`[dependencies]` 段未动）；`ui/package.json` 仅 `version`；`ui/src-tauri/Cargo.toml` 仅 `version`；3 个锁文件的 diff 也**只含 version 行**（`Cargo.lock:257`、`ui/package-lock.json:2,9`、`ui/src-tauri/Cargo.lock:498,522`），无任何 dependency 版本变动 |
| 5 | API key 安全未被破坏 | ✅ | `src/llm/openai_compat.rs:57` 仍为 `.field("api_key", &self.api_key.as_ref().map(\|_\| "<redacted>"))` → Debug 输出 `api_key: Some("<redacted>")`；`openai_compat.rs` **本分支未修改**。错误路径（`openai_compat.rs:115-121,125`）只输出 `status / elapsed_ms / body 前 500(200) 字符`，不含 header；全 `src/` 无 `tracing`/`log` 输出 key（3 处 `tracing::warn!` 均为 store/multi-turn/tool-loop 无关内容） |
| 6 | `src/llm/sse.rs` 生产代码零改动 | ✅ | `git show 81dfac7 -- src/llm/sse.rs` → 仅 **27 行新增**，全部落在 `#[cfg(test)] mod tests`（`src/llm/sse.rs:166` 起）内，**无任何生产代码行被增删**。生产代码的状态机重写来自**更早的 `752e11e`**（属 AC-005 告警清理范围），已由 §3 的 34/34 差分探针独立证明行为等价 |
| 7 | 范围蔓延检查（每个文件都能对应到某条 AC） | ✅ | 14 个改动文件逐一对号：`Cargo.lock`/`Cargo.toml`/`ui/package.json`/`ui/package-lock.json`/`ui/src-tauri/Cargo.{toml,lock}`/`ui/src-tauri/tauri.conf.json` → **AC-002**；`README.md` → **AC-001/002/004**；`DEVELOPMENT.md` → **AC-001/002/003/004**；`examples/weather-agent.yaml` → **AC-004**；`src/compare.rs`/`src/tool_loop.rs`/`src/llm/sse.rs` → **AC-005**（+`sse.rs` 测试 → **AC-006**）；`feature-meta/manifest.json` → agent-workspace 工作流元数据（分支/需求映射，非产品代码，见 F-04 说明）。**无任何无法对应 AC 的产品代码改动** |
| 8 | `src/` 改动集合符合 TC-021 预期 | ✅ | `git diff develop..HEAD --stat -- src` → 恰好 3 个文件，无 `assembler.rs`/`types.rs`/`executor/*` 越界（`assembler.rs` 作为 AC-004 的对照基准未被触碰 ✅） |
| 9 | 示例 YAML 注释未破坏解析 | ✅ | `ct validate examples/weather-agent.yaml` exit 0，6 槽全部正确解析；`ct trace` 实跑正常 |

---

## 5. 发现

> 只报不改。以下均为**文档措辞层面**问题，不影响代码行为与构建结果。

### F-01 —— 中：`README.md` / `DEVELOPMENT.md` 未写出 `summary` 文本槽情形的 label `summary (stub: truncate)`

- **位置**：`README.md:129`、`DEVELOPMENT.md:151`
- **问题**：
  - BA 修订后的 AC-004 预期结果第 2 条要求 **`summary` 的两种行为分别写清**，其中"文本槽"情形明确要求写明 **label `"summary (stub: truncate)"`** + note `summary strategy stub: truncated to budget`。
  - 实测：README 全文 **不含** 字符串 `summary (stub: truncate)`（`grep -F` 退出码 1）；只出现 `priority (stub: truncate)`。README:129 仅描述了 history 槽路径（`keeping all turns` → 超预算再叠加 `truncated to budget`），**未提及 summary 用于文本槽时会产生的 label**。
  - 运行时实证（我用临时设计实跑）：`summary` 用于**文本槽**（budget 5，超预算）→ `"strategy_applied": "summary (stub: truncate)"`，notes 仅 `summary strategy stub: truncated to budget`（**无** `keeping all turns`）；`summary` 用于**history 槽**且超预算 → label 同为 `summary (stub: truncate)`，notes 两条（`keeping all turns` + `truncated to budget`）。
  - 即：**同一 label 对应两种不同的 note 组合**，README 只写了其中一种，读者无法从文档推出另一种的完整输出。
  - 对照之下 AC-004 的第 3 条（"不得笼统声称两个 stub 都携带 truncated to budget"）已满足，缺口仅在 label 侧。
- **复现方式**：
  ```powershell
  # 文档侧
  Select-String -Path README.md,DEVELOPMENT.md -SimpleMatch 'summary (stub: truncate)'   # → 0 命中
  # 运行时侧（文本槽 + summary + 超预算）
  ct trace --design <临时设计: rules 槽 budget=5, strategy.kind=summary> --turn x
  # → "strategy_applied": "summary (stub: truncate)"
  #    "notes": ["summary strategy stub: truncated to budget"]
  ```
- **建议改法**：在 `README.md:129` 的 `summary` 条目中补一句，明确"用于文本槽时：label `summary (stub: truncate)`、note `summary strategy stub: truncated to budget`（无 `keeping all turns`）"，并同步 `DEVELOPMENT.md:151`。

### F-02 —— 中：`README.md:131` / `DEVELOPMENT.md:151` 的"预算内不产生任何 strategy note"与运行时矛盾

- **位置**：`README.md:131`、`DEVELOPMENT.md:151`
- **问题**：两处都写着 "A slot whose content is within its budget records no strategy note at all" / "A slot whose content is within budget records no strategy note at all."。
  - **实测反例**：本任务指定的 `ct trace` 实跑中，`conversation` 槽（history + summary）的 `token_estimate = 7`、`budget = 2000`（**远在预算内**），却**依然带 note** `summary strategy stub: keeping all turns; LLM compression not yet implemented`。
  - **根因**（`src/assembler.rs`）：history 槽的 `keeping all turns` note 来自 `filter_history_turns`（`assembler.rs:251-256`），在**历史级过滤阶段无条件产生**，与预算无关；预算短路（`assembler.rs:271-273`）只作用于 `apply_overflow_strategy` 的**文本级** note。因此该断言只对"文本级 note"成立，对"history 级 note"不成立。
  - **影响**：文档给出的判定规则（"没有 note ⇒ 未超预算"）会让读者对 `conversation` 槽产生误判——它明明在预算内却有 note，且这正是示例设计的 `conversation` 槽（`examples/weather-agent.yaml:66` 用 `summary`），**示例本身即构成该断言的反例**。
- **复现方式**：
  ```powershell
  ct trace --design examples/weather-agent.yaml --turn "x" --history '[{"user":"hi","assistant":"hello"}]'
  # → conversation 槽: "token_estimate": 7, "budget": 2000,
  #   "notes": ["summary strategy stub: keeping all turns; LLM compression not yet implemented"]
  ```
- **建议改法**：把该句限定为"**文本级**（截断类）note：槽内容在预算内时不产生截断类 note；但 history 槽的 `summary` stub 在 history 级会始终记录 `keeping all turns`"。建议在 `README.md:131` 与 `DEVELOPMENT.md:151` 同步。

### F-03 —— 低：`DEVELOPMENT.md:249` 仍写"7 SSE unit tests"，未随 AC-006 更新为 9

- **位置**：`DEVELOPMENT.md:249-251`
- **问题**：AC-006 新增 2 条 SSE 单测后，SSE 单测实为 **9** 条（`cargo test --lib sse::` → `9 passed`），但该行仍写 `7 SSE unit tests covering: 3-chunks-then-done, fragmented bytes, comments + unknown fields, CRLF, malformed JSON, empty data: lines, mid-payload chunk splits.`，且未提及新增的两条边界用例。这与 AC-001 的"文档与实现对齐"精神相悖（同一文件的 `DEVELOPMENT.md:29/31` 已正确更新为 84，属同文件内自相矛盾）。
- **复现方式**：`Select-String -Path DEVELOPMENT.md -Pattern 'SSE unit tests'` → 命中 `DEVELOPMENT.md:249`；`cargo test --offline --lib sse::` → `9 passed`。
- **建议改法**：改为 `9 SSE unit tests covering: ... , plus two [DONE] boundary guards (data after [DONE], [DONE] at EOF without trailing newline)`。

### F-04 —— 低（说明性）：`feature-meta/manifest.json` 不对应任何 AC

- **位置**：`feature-meta/manifest.json`
- **问题**：该文件是 agent-workspace 工作流的**分支元数据**（`req` / `branch` / `agent_id` / `session_id` / `base_branch` / `demand_dir`），不对应 AC-001~AC-006 中任何一条。严格按"每个改动文件都要能对应到某条 AC"的字面标准，它属于**流程产物而非产品改动**。
- **判定**：**不视为范围蔓延缺陷**。理由：它是 agent-workspace 规范要求的 feature 分支元数据（用于把分支映射到需求），且不携带任何产品逻辑；删除它会破坏工作流的可追溯性。
- **建议**：无需改动。若希望严格对齐 AC 范围，可考虑将 `feature-meta/` 纳入 `.gitignore`（工作区本地暂存），但这属于流程约定调整，超出本需求范围，交 BA 决策。

### 补充说明（非缺陷，供 BA 参考）

- **AC-006 的"最便宜的验证"在 pwsh 下的一个陷阱**：BA 写的 `Select-String -Path src/llm/sse.rs -Pattern '#\[tokio::test\]' | Measure-Object` 实测 **Count = 9** ✅ 可用。但若换成 MSYS2 grep 写法 `grep -c '#\[tokio::test\]'` 则返回 **0**（pwsh 吞掉反斜杠，退化成通配）——与 QA#1 盲区 B-4 同源。**AC-006 原文的写法本身是安全的**，此处仅作提醒，避免后续误用。
- **AC-001/AC-005 的测试数口径**已按 BA 修订版执行（84 / lib 42），**未**使用旧版判据（82 / lib 40）。

---

## 6. 未验证 / 超出范围

| 项 | 原因 |
|----|------|
| `ui/src-tauri` crate 的编译告警数 | 独立 workspace，依赖 `alloc-no-stdlib v2.0.4` 无法离线获取（实测 `cargo check --offline` 失败：`failed to download alloc-no-stdlib v2.0.4`，exit 101）。**不在 AC-005 范围内**（AC-005 只要求 `cargo build --all-targets`）。本分支改动了该 crate 的 `Cargo.toml` / `Cargo.lock` 版本号，但**其编译与告警状况未验证**——若有 CI 覆盖 Tauri crate，需补跑。 |
| `ui/` 前端构建（`npm run build` / `svelte-check`） | 本需求未改前端逻辑，仅改 `ui/package.json` 的 `version` 字段，不影响构建产物正确性。未执行。 |
| 真实 LLM 端到端联调 | 需真实 API Key 与网络，超出 Pre-merge 范围。TC-020 用 `ct trace`（无需 LLM）覆盖 assembler 侧行为。 |
| `npm` 依赖安装完整性 | `ui/package-lock.json` 的 diff 仅 2 行 version 字段，未做 `npm ci` 验证。 |

---

## 7. 结论

- [ ] **可提交 PR**
- [x] **需修改后重新验证**

**一句话理由**：AC-001/002/003/005/006 五条全部通过（0 告警、84/84 绿、SSE 两条新测试经变异探针证明具备鉴别力、SSE 生产重构经 34/34 差分探针证明行为等价、无范围蔓延、无 API key 破坏），但 **AC-004 存在 2 处文档措辞与运行时不一致**（F-01 缺 `summary (stub: truncate)` label、F-02 "预算内无 note" 断言被示例设计自身证伪）——这两处恰是 AC-004 立题要治的"文档说了一套、运行时是另一套"，建议修正后放行；修正仅涉及 `README.md` / `DEVELOPMENT.md` 文案，**不需改代码**，F-03 可一并顺手修正。

---

## 附：验证产物清单

| 类别 | 内容 |
|------|------|
| 构建日志 | `%TEMP%\ct-req001-build.log`（增量）、`%TEMP%\ct-req001-build-fresh.log`（全新 target，real warnings = 0） |
| 测试日志 | `%TEMP%\ct-req001-test.log` |
| SSE 差分探针 | `%TEMP%\probe-baseline.txt` vs `%TEMP%\probe-current.txt`（各 34 行，零差异） |
| 变异探针 | `%TEMP%\ct-req001-mutant-124314`（变异 1）、`%TEMP%\ct-req001-mutant2-124458`（变异 2） |
| 探针用例 | `%TEMP%\sse_behavior_probe.rs`、`%TEMP%\ct-req001-designs\*.yaml`（4 个临时设计） |

> 所有临时产物均在 `%TEMP%`，**仓库工作树零污染**（验证前后 `git status --short` 均为空）。
