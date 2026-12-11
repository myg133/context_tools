# 独立验收报告：REQ-002「Agent 会话 token 用量分析（含外部 agent 日志导入）」

- 验证者：QA Agent（Verifier，Pre-merge 独立验证）
- 时间：2026-12-11
- 被测对象：`feature-REQ-002/`，分支 `feature/REQ-002`，HEAD `2a8f3b8`（`e85028b` 功能提交 + `2a8f3b8` 夹具清理提交）
- 基线：`develop`（REQ-001 合并后）
- 验收口径：`BA/demands/REQ-002-token-usage/acceptance.md`（AC-001~AC-013 + 门禁 6 条）
- 原则：不采信 Dev 自报；每条结论均有本次实测命令与输出支撑；未修改任何被测代码

> 说明：本报告中的所有数字都是**本次实测**。Dev 报告中途出现的 "106 tests / +22 new" 与最终 "107 / +23" 不一致，**正确值是 107 = 84 + 23**（见门禁 2）。

---

## 1. 逐条 AC 结论表

| AC | 结论 | 关键证据（本次实测） |
|---|---|---|
| AC-001 Usage 六字段 + wire 兼容 | **通过** | `cargo build --all-targets --offline` 告警 0；`cargo test` 107 passed；探针 crate 反序列化 OpenAI 形状 usage → `input 200 / cache_read 800 / cache_write None / output 100 / reasoning 20`，`prompt_tokens=1000 total_tokens=1100` 保留；自身序列化→反序列化 `roundtrip_equal = true`（cache 拆分不丢）；非流式与流式同源（均走 `Usage::from_json`/`UsageWire`），`ac001_streaming_and_non_streaming_paths_report_the_same_six_values` 断言两者 `==` |
| AC-002 归一化模型 + trait | **通过** | `UsageRecord`/`SessionRecord`/`UsageSource` 三类型齐备（`src/usage/mod.rs:79,160,177`）；`UsageSource` 有 `MCodeRuntimeDb` 与 `SelfRuns` 两实现；`ac002_two_sources_produce_the_same_record_shape` 断言两者 JSON 键集相同；`grep 'cost' src/` = **0 命中**（模块名为 `usage`） |
| AC-003 只读 + 解析正确 | **通过** | 真库（784,769,024 B）导入前后 **size 与 mtime 完全一致**（`784769024 -> 784769024 equal=True`，`07:07:47.9625052Z -> 同值`）；首次导入 11,685 行 = 当时源表 11,685 行；`ac003_import_is_read_only_and_complete` 在原连接上 `INSERT` 报错；缺列夹具不 panic 且字段 `None`；SELECT 白名单 `USAGE_COLUMNS`（`src/usage/mcode.rs:51-63`）不含 `raw`、不含金额列；真库交叉核对 `model IS NULL` = **968 == 968** |
| AC-004 纯 token 口径 | **通过** | 递归 ripgrep `cost_usd|costUsd|pricing|price|usd|单价|金额|成本` 于 `src/**.rs` + `ui/src/**.{ts,svelte}` = **0 命中**（`**` 不递归的坑已避开，改用 ripgrep/Get-ChildItem 递归）；`src/` 对 `cost` = **0 命中**；`trace.rs`/`tokenize.rs` 仅改注释措辞（未改代码） |
| AC-005 供应商映射 | **通过** | 7 个值实测：input=**200**、cache_read=**800**、cache_write=**None**、output=**100**、reasoning=**20**、派生 prompt=**1000**、派生 total=**1120**（`ac008` 用例端到端断言 `prompt_tokens 1000 / total_tokens 1120`）；缺 `prompt_tokens_details` → `cache_read None`（探针 `plain->` 输出）；分母 0 → ratio `None`（`ac007_a_group_without_prompt_has_no_ratio`） |
| AC-006 幂等且不丢行 | **通过** | 真库：首次 `inserted 11,685 / skipped 0`，二次 `inserted 0 / skipped 11,685`；夹具：`first.inserted==12` 且 `count_usage_records()==source_rows`（12），二次 `inserted==0`；`source_key` 实测为 `row:4242`（`ac006_idempotency_key_is_source_plus_row_id`），未退化为 `session|turn|ts` |
| AC-007 SQL 聚合 + 性能 | **部分通过**（见 F-02 / B-02） | 聚合确在 SQL 层（`AGG_EXPR`，`src/usage/db.rs:166-179`），不解析 JSON；10 万行聚合 release **0.334s** / debug **0.755s** < 1s ✅；但「**导入 + 聚合** < 1s」release 实测 **1.288 + 0.334 = 1.62s**，debug 3.56 + 0.755 = 4.3s ❌ |
| AC-008 同表可比 | **通过** | `ac008_...` 一次 `usage_sessions` 同时返回 `self` 与 `mcode_runtime`；自工具六字段 200/100/20/800/0 + prompt 1000 + total 1120；`runs` 表 10 列与基线完全一致（断言 + `store.rs` DDL 零改动）；运行时直写路径在 `src/tool_loop.rs`（运行结束即写 `usage_records`，非事后解析 `trace_json`） |
| AC-009 缓存命中占比 | **通过** | 夹具：导入侧 vs 源表直算 `assert_eq!` 相等；真数据交叉核对 source 0.9790279 vs imported 0.9790257（期间源表从 11,685 涨到 11,688 的实时漂移所致） |
| AC-010 CLI 入口 | **通过**（空库路径除外，见 F-01） | `ct usage --help` 退出码 0，列出 `import`/`sessions`/`summary`；`import --source/--db` 可用且默认指向真库（`MCodeRuntimeDb::default_path`）；`sessions`/`summary` 输出仅 token 指标；测试断言输出不含 usd/price/cost/单价/金额/成本 |
| AC-011 用量视图 | **通过（静态 + 自动化）**，视觉未验收 | `npm run check` → **0 errors / 5 warnings**，退出码 0；`npm run build` → 成功（128 modules，1.95s）；`ui/package.json` 与 `package-lock.json` 相对 develop **零 diff**；图表为手写 `<svg><rect>`，无图表库；全局卡片 8 项含独立 **cache hit** 块 + 独立占比条（`UsageView.svelte:261-282`）；每行五段堆叠 + 行内 `cache hit` 标签 |
| AC-012 上下文结构视图 + Compare | **通过（可自动化部分）** | `DiffSummary` 新增 `prompt_tokens`/`completion_tokens` 元组与 `slot_usage`（`left_tokens/right_tokens/left_budget/right_budget/token_delta`）；`ac012_diff_summary_carries_the_token_dimension` 全量断言；`CompareView.svelte` 渲染 `budget {left} → {right}`；视觉未验收 |
| AC-013 旧 trace JSON 兼容 | **通过** | `ac013_old_trace_json_still_deserializes`：旧格式字面量反序列化成功，新字段全为 `None`（非 0）；旧 run 存库后仍能 `get_run` + 反序列化 |

### 门禁

| # | 项 | 结论 | 证据 |
|---|---|---|---|
| 1 | `cargo build --all-targets --offline` 零告警 | **通过** | 排除汇总行后 `Count : 0` |
| 2 | `cargo test` 既有 84 + 新增全绿 | **通过** | 45 + 11 + 12 + 7 + 12 + 20 = **107 passed, 0 failed**（lib 42→45 为新增 3 条 metrics 单测，原 84 条无删改：`git diff` 中无 `-#[test]`） |
| 3 | `validate examples/weather-agent.yaml` 退出码 0 | **通过** | `EXIT=0` |
| 4 | 金额关键词 0 命中 | **通过** | 递归扫描 0 命中；`src/` 对 `cost` 0 命中 |
| 5 | `ui/package.json` 依赖未变 | **通过** | `git diff develop...HEAD -- ui/package.json ui/package-lock.json` 输出为空 |
| 6 | 仓库零污染 | **通过** | `git status --porcelain` 为空；`%TEMP%` 中 `ct-usage-test-*` 残留目录 = **0** |

---

## 2. 发现清单

### F-01【高】空用量表上 `ct usage summary`（及桌面端全局用量）直接报错

- **位置**：`src/usage/db.rs:365-391`（`global_totals`，具体 `row.get::<i64>` 在 371-377 行）；影响面 `src/main.rs:cmd_usage_summary` 与 `ui/src-tauri/src/commands.rs:usage_totals` → `UsageView.svelte:100`
- **触发条件**：`usage_records` 表存在但**零行** —— 即全新用户、或从未跑过 turn / 从未导入过的默认状态（本机 `~/.ct/runs.db` 当前正是该状态）
- **观察到的冲击**：命令直接失败，退出码 1；桌面端 `usage_totals` 返回 `Err`，`UsageView.load()` 第一句即抛错 → 整个用量视图（含会话列表）不渲染，只显示 `⚠ usage query failed: ...`
- **证据**：
  ```
  > ct usage summary --db <空库>
  Error: Invalid column type Null at index: 1, name: input_tokens
  EXIT=1
  ```
  ```
  > ct usage sessions --db <空库>      # 同一空库，走的是另一条 SQL
  0 session(s)   EXIT=0               # ← 只有 global_totals 出错
  ```
  根因复现（空表聚合）：`SELECT COUNT(*), SUM(COALESCE(input_tokens,0)), ... FROM usage_records` → `(0, None, None)`，即零行时 `SUM()` 返回 **NULL 而非 0**，而代码按 `i64` 读取
- **建议**：改为 `COALESCE(SUM(...), 0)`，或把这几列读成 `Option<i64>` 再 `unwrap_or(0)`；并补一条「空表 → 全零 totals」单测（这是当前测试套件完全没覆盖的第一现场）

### F-02【中】AC-007 的「导入 + 聚合 < 1 秒」未达标（聚合单独达标）

- **位置**：`tests/usage.rs:579-583`（只对聚合计时）；实现侧无增量导入
- **触发条件**：10 万行合成夹具
- **观察到的冲击**：release 实测 import **1.288s** + aggregate **0.334s** = **1.62s**；debug 下 import **3.56s** + aggregate **0.755s** = 4.3s。AC 期望结果写的是「10 万条记录导入 + 聚合 < 1 秒」，但同一 AC 的「最便宜的验证」只要求计时聚合 SQL，实现只遵循了后者
- **证据**：
  ```
  release: import = 1.288s | sessions = 0.334s | summary = 0.166s | re-import = 0.685s (100,000 rows)
  debug  : import = 3.560s | sessions = 0.755s | summary = 0.269s | re-import = 2.446s
  ```
- **建议**：要么把 AC 明确为「聚合 < 1s」（则现状达标，建议改 AC 措辞 + 记录 release 口径），要么做批量 `INSERT` 单语句 / 事务批提交 + `PRAGMA journal_mode` 调整以把 10 万行导入压进 1s。**不建议**只看 Dev 的"通过"结论——他并未测量导入耗时

### F-03【中】范围蔓延自报清单不完整：`CompareView.svelte` 也改了 `extractFinalResponse`

- **位置**：`ui/src/lib/components/CompareView.svelte:314-318`（本次提交内修改）
- **问题**：Dev 自报「3 处 REQ-001 遗留前端 bug 修复」，实际是 **3 个文件里的同一处死逻辑修复**（App / ChatView / **CompareView**）+ 2 处删除（`loadTraceByPath`、未用 `Trace` 导入）
- **证据**：`git diff develop...HEAD -- ui/src/lib/components/CompareView.svelte` 显示
  ```
  -        s.details?.details_kind === "model_synthesis"
  -        return s.details.content;
  +      if (s.kind === "model_synthesis" && s.details_kind === "model_synthesis") {
  +        return s.content ?? null;
  ```
- **冲击**：改动本身正确（见 §3），但**变更清单不准**会让 reviewer 漏审、也会让回滚边界不清
- **建议**：报告里补上第 4 处，或把这类修复单独拆成一个 issue/commit

### F-04【低】`Usage` 新增字段的 `#[serde(default)]` 在 `#[serde(from = "UsageWire")]` 下不生效（仅字面满足 AC）

- **位置**：`src/llm/types.rs:221-249`（属性存在）vs `:164-188`（真正生效的 `UsageWire`）
- **问题**：`#[serde(from = ...)]` 会生成 `Deserialize` 实现去解析 `UsageWire`，`Usage` 自身的字段级 `serde` 属性**不参与反序列化**。AC-001 字面要求"新增字段必须带 `#[serde(default)]`"，此要求在此结构下不可falsify
- **行为是否正确**：**正确**。真实解析走 `UsageWire`，其可选字段均带 `#[serde(default)]`；探针实测缺 `prompt_tokens_details` 时不报错且 `cache_read_tokens = None`
- **建议**：无需改代码；建议在 `Usage` 上加一行注释说明"字段级 serde 属性对反序列化无作用，真正的 wire 兼容由 `UsageWire` 保证"，避免后人误以为加字段只要贴属性

### F-05【低】`INSERT OR IGNORE` 会把任何约束冲突都算成 "skipped"，可能掩盖丢行

- **位置**：`src/usage/db.rs:224-256`
- **问题**：`OR IGNORE` 不只忽略 `UNIQUE(source, source_key)` 冲突，也忽略 `NOT NULL` 等约束失败；若将来新增非空列而调用方漏填，行会被静默丢弃，`stats.skipped` 还会把它统计成"已存在"，与 AC-006「不静默丢行」的初衷相悖
- **现状**：当前不可触发（`session_id` 用 `unwrap_or_default()` 兜底为空串、其余 NOT NULL 均由代码保证），故列为低
- **建议**：改成 `ON CONFLICT(source, source_key) DO NOTHING`，让其它约束冲突照常报错

### F-06【低】全量扫描 + 全量重导，无增量

- **位置**：`src/usage/mcode.rs:158-190`（一次 `SELECT` 全表进 `Vec`）、`src/main.rs:cmd_usage_import`
- **观察**：目前 11,744 行 ~0.4s、10 万行 release 1.29s，可接受；但每次导入都重扫全表，源表按 ~430 行/小时增长（本次两小时内 11,259→11,744），长期会线性变慢
- **建议**：后续按 `id`/`ts` 游标做增量（设计文档 §9 已提到），本需求内不阻塞

### F-07【低】流式路径的 usage 解析变严格：缺 `total_tokens` 的 chunk 会整体丢弃 usage

- **位置**：`src/llm/types.rs:288-291`（`from_json` 要求 `prompt/completion/total` 三者齐备，否则 `None`）；`src/tool_loop.rs` 流式分支
- **变化**：旧代码 `usage_obj["total_tokens"].as_u64().unwrap_or(0)` 会记 0；新代码整条 `usage = None`。对缺 `total_tokens` 的 OpenAI 兼容后端，该次调用不再计入 `llm_total_tokens`
- **评价**：与 AC-001「未知不得记 0」一致，且属于文档中声明的取舍（`from_json` doc comment），但这是一处**行为变化**，reviewer 应知情
- **建议**：若要更稳，可让三个主计数也走 `Option`，只丢缺失字段而非整条 usage

---

## 3. 范围蔓延审查结论（逐条定性）

| # | 改动 | 定性 | 证据与理由 |
|---|---|---|---|
| 1 | `ui/src/App.svelte:2` `"../lib/types"` → `"./lib/types"` | **必要** | `App.svelte` 位于 `ui/src/`，`types.ts` 位于 `ui/src/lib/`；`ui/lib/` 目录**不存在**（`Test-Path ui\lib` = False）。原路径必然解析失败，这是拦死整个前端构建的硬错误 |
| 2 | `extractFinalResponse`：`s.details?.details_kind` → `s.details_kind`、`s.details.content` → `s.content`（**App / ChatView / CompareView 三处**） | **必要**（原写法是死逻辑） | 探针 crate 反序列化-序列化真实 `Step` 得到：`{"step_index":1,"kind":"model_synthesis",...,"details_kind":"model_synthesis","content":"hello","finish_reason":"stop"}` —— `details_kind`/`content` **确实在 Step 顶层**，JSON 里根本没有 `details` 对象，故旧写法 `s.details?.details_kind` 恒为 `undefined`，函数恒返回空串。旁证：**未改动**的 `ui/src/lib/components/StepRow.svelte:47,63,85` 一直用顶层 `step.details_kind`，说明顶层形状才是事实。结论：**Dev 的修复是对的，原代码才是 bug**；不是引入回归 |
| 2b | 上述第 3 处 `CompareView.svelte` 未被 Dev 自报 | **越界但无害 + 报告不全** | 改动正确且同源；但属于同一 bug 的第 3 个修复点，Dev 只报了 2 个（见 F-03） |
| 3 | 删除 `loadTraceByPath` | **越界但无害** | `grep loadTraceByPath ui/src/App.svelte` = 0 处引用，纯死代码；删除不影响行为 |
| 4 | 删除 `HistoryPanel.svelte` 未用的 `import type { Trace }` | **越界但无害** | 文件内 `Trace` 仅出现在 `trace_json: string` 字段名中，类型本身无引用 |

**措辞类改动核查**（`src/trace.rs:1-4`、`src/tokenize.rs:8-11`）：仅注释文本改动（`token cost` → `token 用量`、`cost calculation` → `provider's own token accounting`），无任何代码/行为变化。`git diff` 中这些文件的删除行全部落在 `//!` 注释内。

**综合判断**：4 个修复点 + 2 处删除都属于"必要前置修复"或"无害死代码清理"。其中 #1 是**阻断级**（不修则前端构建不通过），#2 是**功能级**（不修则"最终响应"一直显示空）。它们严格来说不属于 REQ-002 范围，属于把 REQ-001 的遗留缺陷顺带修掉——建议在 PR 描述中显式登记，别让 reviewer 以为这是 REQ-002 的必要组成。

---

## 4. 与设计文档的偏离核查

**偏离：`UsageRecord` 的五个 token 字段用 `Option<u64>`，DB 列可空；设计写 `u64` / `NOT NULL DEFAULT 0`。**

- **是否由 AC 强制**：**是**。AC-005 要求 `cache_write_tokens = None`；AC-001/AC-005 均要求"0 与服务端确实为 0 必须可区分"。若按设计用 `u64 NOT NULL DEFAULT 0`，`None` 会在落库时退化成 `0`，直接违反两条 AC。故该偏离是 AC 强制的正确取舍，**不算缺陷**
- **副作用（可接受，需知情）**：聚合时 `COALESCE(col, 0)`（`src/usage/db.rs:168-178`）把 `None` 当 0 求和，会**丢失"该行此字段未知"的语义**。具体后果：
  - 求和总额：可接受（未知项对和贡献 0，不会伪造非零）
  - `cache_hit_ratio`：仅在 `prompt` 求和为 0 时返回 `None`；若某组里部分行 `input` 未知、`cache_read` 已知，分母会偏小、占比会偏高。当前两个真实来源都填满字段（真库该表对应列 `NOT NULL`；OpenAI 映射下 `input` 恒为 `Some`），实测导入 11,685 行中 **5 个 token 列的 NULL 数均为 0**，故现在不可触发
- **建议**：在 `db.rs` 聚合注释里点明"求和会吞掉未知"，或未来引入 `SUM` 之外的"未知计数"列

---

## 5. 盲区清单（**验收标准本身的缺陷**）

- **B-01（AC-005 断言可被绕过）**：`tests/usage.rs:290-293` 的派生 prompt/total 是用**本地常量算术**断言的（`let prompt = 200+800+0; assert_eq!(prompt,1000)`），并未经过生产代码。一个把派生 total 算错（例如漏加 reasoning）的实现，仍能通过 AC-005 的这条用例。真正拦住它的是 AC-008 的端到端断言（`prompt_tokens 1000 / total_tokens 1120`），属于**偶然覆盖**
- **B-02（AC-007 自相矛盾且不可falsify）**：期望结果写"导入 + 聚合 < 1 秒"，"最便宜的验证"却只要求计时聚合；且**未规定构建 profile**。同一份代码 debug 4.3s / release 1.62s，读者可以各取所需
- **B-03（"六类 token"名不符实）**：demand 功能要求 1 与 AC-011 都说"六类 token"，但枚举只有 5 个（input / output / reasoning / cache_read / cache_write）。UI 也因此只有 5 段堆叠 + 独立的 prompt 合计。字面核对"六类分档可见"无法通过，只能按 5 类解释
- **B-04（AC-001 的 serde(default) 断言是语法级）**：在 `#[serde(from = ...)]` 结构下，该属性对反序列化无效（F-04）。AC 无法区分"实现真的做了 wire 兼容"与"只是把属性抄上去了"，必须靠行为用例（本实现有两处，恰好做到了）
- **B-05（AC-003 的"不读 raw"证明是空转）**：AC 建议"由导入结果不含正文字段间接证明"，但 `usage_records` 本来就**没有**正文字段，这个证明恒真。另外测试夹具把敏感列命名为 `monetary_amount` 而非真库的 `cost_usd`（`tests/usage.rs:85`），因此一个"白名单里漏进 `cost_usd`"的实现也能通过夹具。本次只能靠人工审阅 `USAGE_COLUMNS`（`mcode.rs:51-63`）确认——**该 AC 无法机器验证**
- **B-06（AC-006 的夹具无法区分幂等键）**：夹具每行的 `(session, turn, ts)` 天然唯一，所以"退化成 `session|turn|ts`"的错误键在夹具上照样通过。只有真库导入（11,685 == 11,685）和 `source_key()` 单测能兜住
- **B-07（AC-011/AC-012 无自动化）**：视图正确性完全靠人工肉眼，没有"有数据时渲染非空"的 E2E/DOM 断言。**F-01 正是因此漏网**——没有任何用例走"空库 → 打开用量视图"这条第一现场
- **B-08（AC 集合里没有"首次运行"路径）**：AC-010 只要求"导入后"查询退出码 0；空表状态不被任何 AC 覆盖，于是高严重度的 F-01 落在验收口径之外
- **B-09（AC-009 的"误差 0"建立在匀速夹具上）**：`ac009` 用等调用数的 4 个会话，所以"每会话占比的算术平均 == 全局占比"成立；真实数据里该等式不成立。该断言只验证了巧合，不验证口径

---

## 6. 未能验证项（明确列出）

1. **桌面端 crate `ui/src-tauri` 未过编译器**（Dev 自报的盲区，我独立复核后确认**在本机无法验证**）：
   - `cargo check --offline --manifest-path ui/src-tauri/Cargo.toml` → `error: failed to download 'alloc-no-stdlib v2.0.4'`（本地 registry 缓存缺该 crate）
   - 去掉 `--offline` 重试 → 拉到的镜源源码损坏：`fallible-iterator-0.3.0` 报 883 个错误（`E0207 the type parameter T is not constrained ...`），属环境问题
   - **缓解证据（非编译验证）**：① 4 个命令调用的库 API 全部被 `tests/usage.rs::the_api_the_desktop_commands_use_is_covered` 覆盖且通过；② `ui/src-tauri/src/commands.rs:15` 有 `use tauri::command;`，`#[command]` 宏可解析；③ 前端 `invoke` 与命令签名逐一对齐（`usage_totals()` 无参、`usage_sessions {limit}`、`usage_by_dimension {dimension}` 传 `"day"/"model"/"agent"` 与 Rust `match` 分支一致、`usage_import {source: null}` 对应 `Option<String>`）；④ 返回类型 `TokenTotals`/`SessionUsage[]`/`DimensionUsage[]`/`ImportStats` 均由 `lib.rs` 导出且 `Serialize`
   - **残余风险**：`#[tauri::command]` 宏展开或 `generate_handler!` 注册若有笔误，桌面端整体编译失败 —— 这类错误**只有编译能发现**，本次未排除
2. **AC-011 / AC-012 的视觉验收未做**：仅做静态源码审阅（渲染逻辑、分档、独立占比块、SVG 手写），未启动桌面端、未截图、未声称做过 E2E
3. **release profile 的测试套件未跑**：`cargo test` 只跑了默认 debug；release 仅用于 CLI 性能复测
4. **源库内容哈希未取**：`Get-FileHash` 因运行中的 app 独占该文件而失败；只读证明改用 AC 要求的 size + mtime（导入前后完全一致）
5. **幂等性未覆盖"源表写入并发"场景**（导入途中 app 追加行）：本次两次导入行数分别 11,685 / 11,685（源表在两次之间从 11,685 涨到 11,688），未构造并发写入夹具

---

## 7. 最终建议

**需修改后重新验证** —— 阻塞项只有一个但性质明确：空用量表上 `ct usage summary` 与桌面端 `usage_totals` 直接报错（F-01），而本机 `~/.ct/runs.db` 当前正是空表状态，等于**全新用户/首次打开用量视图必踩**，且违反"查询输出退出码 0"的可用性预期；修掉（一条 `COALESCE(SUM(...),0)` 或 `Option<i64>`）并补一条空表用例即可放行，其余 AC 均已实测达标。

**放行后的跟进（不阻塞合并）**：F-02 的 AC-007 口径需 BA 明确（改 AC 措辞或做增量导入）；F-03 把第 4 处前端修复补进变更清单；B-05/B-06/B-07 三条盲区建议在 REQ-002 之后顺手加固测试（空表、真实列名 `cost_usd`、视图非空渲染）。
