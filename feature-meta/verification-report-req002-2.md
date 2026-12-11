# 独立验收报告（第二轮 / Pre-merge 复验）：REQ-002「Agent 会话 token 用量分析」

- 验证者：QA Agent（Verifier，独立复验）
- 时间：2026-12-11 15:59 起
- 被测对象：`feature-REQ-002/`，分支 `feature/REQ-002`，HEAD **`bfa98a7`**
- 提交序列：`e85028b`（主体） → `2a8f3b8`（夹具清理） → `e6b77b1`（F-01/F-05/F-04 + 新测试） → `bfa98a7`（去 v0.7.0）
- 验收口径：`BA/demands/REQ-002-token-usage/acceptance.md`（**BA 第二轮修订版**，含门禁 7 与 AC-003/005/007/011 的新表述）
- 上一轮结论：`feature-meta/verification-report-req002.md`（判「需修改后重新验证」，报 F-01【高】+ F-02~F-07 + B-01~B-06）
- 原则：不采信 Dev 自报；每条结论都有本轮实测命令输出；**未修改被测代码**（变异测试全部在 `%TEMP%` 的 `git archive` 副本上做）

---

## 1. 结论摘要

| 项 | 结果 |
|---|---|
| 上一轮阻塞项 F-01（空表崩溃） | **已闭环**（我自己重跑命令 + 变异回退验证，见 §3.1） |
| F-05 / F-04 / F-02 / F-03 | **已闭环**（F-05 附一条新发现 N-02：无测试守护） |
| B-01 / B-02 / B-03 / B-04 / B-05 / B-06 / B-08 | **已闭环**（AC 修订 + 用例实际能因实现写错而转红） |
| B-07 / B-09 | **部分**（B-09 未修订；UI 仍无 E2E） |
| 新增回归 | 无阻塞；2 条低severity 新发现（N-01 语义陷阱、N-02 无回归测试） |
| 门禁 1~7 | **全过**（含 release 性能实测与桌面端 crate 编译） |
| 最终建议 | **可提交 PR**（PR 描述须按 AC 要求单独登记 4 处 REQ-001 遗留前端修复） |

---

## 2. 上一轮发现逐条闭环状态

### 2.1 实现缺陷

| 编号 | 上轮severity | 状态 | 本轮取证 |
|---|---|---|---|
| **F-01** 空 `usage_records` 表上 `ct usage summary` / 桌面端 `usage_totals` 报错退出码 1 | 高 | **已闭环** | 见 §3.1：空库上 `summary` 与 `sessions` 均 EXIT=0，`cache hit ratio` 打印 `—`（不是 `0%`）；SQL 为双层 `COALESCE(SUM(COALESCE(x,0)),0)`，分母仍 `NULLIF(...,0)`；GROUP BY 两条查询在零行时返回**空集**；变异回退成单层 COALESCE 后两条新用例**双双转红** |
| **F-02** AC-007「导入 + 聚合 < 1s」未达标 | 中 | **已闭环（经 AC 修订）** | AC-007 已把两类耗时拆开并指定 release 口径；本轮 release 实测：**导入 1.2837s（预算 2s）/ 聚合 260.2ms（预算 1s）**，用例内断言为 `import < 2s` 且 `aggregate < 1s`，两者是**分别**断言（`tests/usage.rs:810`、`:821`） |
| **F-03** 范围蔓延自报清单不全（`CompareView.svelte`） | 中 | **已闭环（文档层面）** | AC 的「明确不在本需求范围」段现已写明 **4 处**并点名 `App.svelte` + `App/ChatView/CompareView` 三处 `extractFinalResponse`；`status.md:36` 也登记「4 处…须在 PR 单独登记」。**残余**：PR 尚不存在，登记动作待提交时执行 |
| **F-04** `#[serde(from)]` 下字段级 `#[serde(default)]` 不生效 | 低 | **已闭环** | `src/llm/types.rs:221-229` 新增注释，内容与事实相符：明确「字段级 `#[serde(default)]` 不参与反序列化」「真正保证 wire 兼容的是 `UsageWire`」「在此加字段不够，wire 类型也要加」。注：注释说属性保留「for the serialization direction」也**正确**——`Usage` 的 5 个 Option 字段确有 `#[serde(default, skip_serializing_if = "Option::is_none")]`（`types.rs:236-256`），对序列化方向有效 |
| **F-05** `INSERT OR IGNORE` 吞所有约束冲突 | 低 | **代码已闭环 / 无测试守护（N-02）** | 语句已是 `ON CONFLICT(source, source_key) DO NOTHING`（`src/usage/db.rs:240-246`）。我用**同一 SQLite 引擎**在真 DDL 上实测：`OR IGNORE` 对 `session_id NULL` **静默丢弃**（无报错），`ON CONFLICT(...) DO NOTHING` 则报 `NOT NULL constraint failed: usage_records.session_id`，同时对 UNIQUE 重复仍安静跳过（1 行→1 行）。**但**把语句回退成 `OR IGNORE` 后 23 条用例**全绿**（见 §3.2 M5）——修复无回归保护 |
| **F-06** 无增量导入 | 低 | **已闭环（决议为范围外）** | AC「明确不在本需求范围」已列「增量导入（按 id/ts 游标）——另开需求」 |
| **F-07** 流式 usage 解析变严格（缺 `total_tokens` 整条丢弃） | 低 | **未变（知情项）** | 行为与上轮一致，已由 AC-001「未知不得记 0」覆盖，`from_json` 有 doc comment 说明。不阻塞 |

### 2.2 AC 自身缺陷（盲区）

| 编号 | 状态 | 本轮取证 |
|---|---|---|
| **B-01** AC-005 可用本地常量算术蒙过 | **已闭环** | 旧的两行 `let prompt = 200+800+0; assert_eq!(prompt, 1000);` 已删除。新用例走「响应 JSON → `ChatResponse` → `Usage` → `SelfRuns::record_from_usage` → `record.prompt_tokens()/total_tokens()` → 落库 → `store.usage_sessions()` 生产聚合」。变异验证见 §3.2 M2/M3（均转红） |
| **B-02** AC-007 自相矛盾且未定 profile | **已闭环** | AC 拆成「聚合 < 1s」「10 万行导入 < 2s」并指定 release；用例预算按 profile 条件编译（`tests/usage.rs:780-789`，`cfg!(debug_assertions)` → 4s/10s，否则 1s/2s），**不是无条件放宽** |
| **B-03** 「六类 token」名不符实 | **已闭环** | AC 四处订正为「5 个原子字段 + 派生 prompt 合计」；UI 侧 `UsageView.svelte` 的 `SEGMENTS` 恰为 5 项（input / cache read / cache write / output / reasoning） |
| **B-04** AC-001 的 serde 断言是语法级 | **已闭环** | AC-001 增「实现方式不限」条款，只约束行为；实现已按 AC 要求写明（F-04 注释） |
| **B-05** AC-003「不读 raw」证明空转 | **已闭环** | 哨兵夹具已用**真库列名** `raw TEXT` / `cost_usd REAL`（`tests/usage.rs:94-95`）；`raw` 每行 `SENTINEL-RAW-<id>`、`cost_usd` 每行 `999.5`；三条断言齐备（:543-552 遍历所有 TEXT 列查哨兵、:556-563 token 总额、:566-583 两表列名集合不含 `raw`/`cost_usd`）。变异验证见 §3.2 M4a/M4b（均转红）。**夹具列名与真库一致**已由我直接查真库 `PRAGMA table_info` 确认：`cost_usd REAL`、`raw TEXT` 存在 |
| **B-06** AC-006 夹具无法区分幂等键 | **已闭环** | AC-006 明确「必须同时断言首次 == 源表行数」；用例断言 `first.inserted == 12` 且 `count_usage_records() == source_rows`（`tests/usage.rs:712-719`），二次 `inserted 0 / skipped 12` |
| **B-07** AC-011/012 无自动化 | **部分** | AC-011 新增第 6 条「空数据不崩」，但仍是 E2E 层级；**仍无**「空库渲染非空视图」的自动化用例（B-07 残留，本轮只能静态核实，见 §6-2） |
| **B-08** AC 集合缺「首次运行」路径 | **已闭环** | 新增**门禁 7**（空表健壮性）并落成两条用例（`tests/usage.rs:642-696`），CLI 用例同时覆盖 `summary` 与 `sessions` |
| **B-09** AC-009 的「误差 0」建立在匀速夹具上 | **未修订** | `ac009` 仍用 40 行 / 4 会话（每会话等调用数）的夹具，`每会话占比算术平均 == 全局占比` 依旧只在等规模下成立。属口径盲区，不阻塞（真实比值口径由 `store.usage_totals()` 与源表直算的 `assert_eq!` 兜住） |

---

## 3. 核心复现与变异测试（本轮亲自执行）

### 3.1 F-01 复现（不采信 Dev 自报）

```
$db = $env:TEMP\qa-empty-check.db   # 全新空库
ct usage summary --db $db   → llm calls 0 / 各 token 0 / prompt 0 / total 0 / cache hit ratio : —     EXIT=0
ct usage sessions --db $db  → 表头 + "0 session(s)"                                                   EXIT=0
```

修法核查（`src/usage/db.rs:173-186`）：
- 五个 token 列 = **`COALESCE(SUM(COALESCE(u.x, 0)), 0)`**（两层，正是 A 项要求的形式）
- `cache_hit_ratio` = `CAST(COALESCE(SUM(...),0) AS REAL) / NULLIF(COALESCE(SUM(...),0), 0)` → 零行时分子 0、分母 `NULLIF(0,0)=NULL` → Rust `None`（不是 `Some(0.0)`），与"不显示 0%"一致
- 没有改成 Rust 侧 `Option<i64>`（两种写法都可，这里选了 SQL 侧，合理）

GROUP BY 路径未被改坏：`session_totals` / `dimension_totals` 复用同一 `AGG_EXPR` 且都带 `GROUP BY`，零行时**无分组行 → 空集**。实证：`gate7_an_empty_usage_table_is_usable` 断言 `usage_sessions()` 与三个维度的 `usage_by_dimension()` 全为空且通过；CLI 输出 `0 session(s)`。

"不是把错误藏起来"（A4）：自建夹具「3 行有数据、`reasoning_tokens` 全 NULL、`input_tokens` 两行 NULL、`cache_read_tokens` 一行 NULL」，导入后 summary 实测：

```
input tokens 100 | output 30 | reasoning 0 | cache read 500 | cache write 0 | prompt 600 | total 630 | ratio 83.3%
```

与手算完全一致（100 + 500 = 600；500/600 = 83.3%；全 NULL 列贡献 0 且不污染其他列）→ 修复是"外层兜零行"，不是"任何 NULL 一律当 0 视为正常"。

### 3.2 变异测试记录（在 `%TEMP%` 的 `git archive` 副本上做，仓库源码零改动）

副本基线：`cargo test --offline --test usage` → `23 passed`。

| ID | 变异内容 | 目标用例 | 实际结果 |
|---|---|---|---|
| **M1** | `AGG_EXPR` 还原为单层 `SUM(COALESCE(x,0))` + `MIN/MAX` 去 COALESCE（即 `2a8f3b8` 原样） | `gate7_an_empty_usage_table_is_usable`、`gate7_the_cli_works_on_a_fresh_empty_database` | **双双转红**：`panicked at tests\usage.rs:651: global totals on an empty table: Invalid column type Null at index: 1, name: input_tokens`；CLI 用例 `exit 0 ... got ExitStatus(1)`。`test result: FAILED. 0 passed; 2 failed` |
| **M2** | `metrics::total_tokens` 改成 `prompt + output`（漏 reasoning） | `ac005_provider_mapping_matches_the_documented_table` | **转红**：`left 1100 / right 1120`（`prompt + output + reasoning`） |
| **M3** | `From<UsageWire>` 的 `input` 不扣 cached（`unwrap_or(w.prompt_tokens)`） | 同上 | **转红**：`prompt - cached  left Some(1000) / right Some(200)` |
| **M4a** | `USAGE_COLUMNS` 把 `model` 换成 `raw`（模拟把 raw 读进归一化层） | `ac003_the_sensitive_source_columns_never_reach_the_normalized_layer` | **转红**：`the sentinel leaked into usage_records.model` |
| **M4b** | `USAGE_COLUMNS` 把 `cache_read_tokens` 换成 `cost_usd`（模拟金额列参与 token） | 同上 | **转红**：`left 11988 / right 10800`（金额被当成 token 累加） |
| **M5** | `INSERT ... ON CONFLICT(source, source_key) DO NOTHING` 退回 `INSERT OR IGNORE` | 全部 23 条 usage 用例 | **全绿**（`23 passed`）→ F-05 修复**无任何用例守护**（见 N-02） |

结论：F-01、AC-005、AC-003 哨兵三条门槛都是**真门槛**（能因实现写错而失败），不是空转。F-05 是唯一"修对了但锁不住"的点。

---

## 4. 新发现

### N-01【低】`COALESCE(MIN/MAX(ts_ms), 0)` 把"无时间"编码成 epoch 0

- **位置**：`src/usage/db.rs:180-181`（`COALESCE(MIN(u.ts_ms), 0) AS first_ts_ms` / `MAX` 同理）；类型声明 `src/usage/db.rs:127-128`（`pub first_ts_ms: i64`）
- **触发条件**：`usage_records` 零行（全新用户）时该聚合行返回 `first_ts_ms = 0, last_ts_ms = 0`，语义上等于 `1970-01-01T00:00:00Z`，而非"未知"
- **实际冲击**：**当前为零**（我已逐个排查消费者）：
  - `ui/src/lib/types.ts:213-214` 只是声明了这两个字段，**没有任何 `.svelte` 读取**（`Select-String -Path ui\src\**\*.svelte -Pattern 'first_ts','last_ts','toLocale','new Date','1970'` 无命中）
  - CLI `summary` 不打印这两个字段；`global_totals` / `dimension_totals` 根本不读第 7/8 列（只读 ratio 在索引 8 / 9）
  - 唯一读它的 `session_totals` 走 `GROUP BY`，分组内 `ts_ms` 是 `NOT NULL` 列，故实际不可能为 NULL —— **这两个 COALESCE 在现有代码里是纯防御性、无行为影响**
- **残余风险**：一旦将来 UI 显示"会话时间区间"（很自然的下一步），零行或缺失时间会渲染成 `1970-01-01`
- **建议**：把这两个字段改成 `Option<i64>` 并去掉外层 `COALESCE`（与 `cache_hit_ratio` 的 `None` 口径一致）。不阻塞合并

### N-02【低】F-05 的修复没有任何测试守护

- **位置**：`src/usage/db.rs:240-246`；测试侧无对应用例（`tests/usage.rs` 中检索 `NOT NULL`/`constraint`/`OR IGNORE` 无命中）
- **触发条件**：任何人（或未来重构/lint 自动改写）把语句改回 `INSERT OR IGNORE`
- **实际证据**：变异 M5 回退后 `23 passed; 0 failed` —— 现有套件完全感知不到
- **为什么定为低**：该缺陷**今天不可触发** —— `usage_records` 的 4 个 `NOT NULL` 列（`source` / `source_key` / `session_id` / `ts_ms`）在 Rust 侧全部由非 `Option` 字段喂入（`rec.source.as_str()` / `rec.source_key()` / `rec.session_id: String` / `rec.ts_ms: i64`），公开 API 无法构造出 NOT NULL 违规；`INSERT OR IGNORE` 与目标化 `ON CONFLICT` 在当前输入集合上行为等价
- **建议**（约 10 行）：在 `tests/usage.rs` 里直接对 `store.path()` 开一个连接，执行一条 `session_id = NULL` 的 `INSERT`，断言**返回 Err**。这样把"只忽略幂等键冲突"这条承诺变成可回归的门槛

### 观察项（非缺陷，不计入 finding）

1. `DEVELOPMENT.md:26` 的 usage 行现在没有版本标注，而上下几行都是 `vX.Y.Z — …` 格式；可读性略不一致（`bfa98a7` 选择"删标注"而非"改 0.7.0"，与当前四处版本号 0.6.0 一致，正确）
2. `gate7_the_cli_works_on_a_fresh_empty_database` 只断言退出码 0，未断言输出里含 `—`（"不显示 0%"由库层用例 `assert_eq!(totals.cache_hit_ratio, None)` 兜住）；我已人工核对 CLI 输出为 `—`
3. 哨兵夹具的 `local_runtime_sessions` 是少列子集（真库该表还有 `record_json NOT NULL` 等 20 余列），但适配器只读 5 列，可接受

---

## 5. 门禁结果（本轮实测）

| # | 项 | 结果 | 证据 |
|---|---|---|---|
| 1 | `cargo build --all-targets --offline` 零告警 | **通过** | 排除汇总行后 `Count = 0` |
| 2 | `cargo test --offline` 全绿 | **通过** | 45 + 11 + 12 + 7 + 12 + 23 = **110 passed, 0 failed**（令牌 0-count 的 2 个目标忽略）。测试函数清单对比 `2a8f3b8`：20 → 23，**只会新增 3 条、改名 1 条（ac007），无一条被删除** |
| 3 | `validate examples/weather-agent.yaml` | **通过** | `EXIT=0`，模型 / 6 slots 正常输出 |
| 4 | 金额关键词 0 命中 | **通过** | `Select-String … -Pattern 'cost_usd','costUsd','pricing','price','usd','单价','金额','成本'` → `count=0`；`src\**\*.rs` 对 `cost` → `0` |
| 5 | `ui/package.json` 依赖未变 | **通过** | `git diff develop...HEAD -- ui/package.json ui/package-lock.json ui/src-tauri/Cargo.lock` 输出为空 |
| 6 | 仓库零污染 | **通过** | `git status --short` 空；`%TEMP%` 中 `ct-usage-test-*` 残留 **0**（夹具用自带 `Drop` 的 `TempDir`，`tests/usage.rs:46-49` 自动 `remove_dir_all`） |
| 7 | 空表健壮性 | **通过** | `summary` / `sessions` 在全新空库上均 **EXIT=0**，ratio `—` |
| — | **AC-007 release 性能（实测数字）** | **通过** | `cargo test --release --offline --test usage -- --nocapture` → `AC-007 timings (release): import 1.2837448s (scan 235.487ms + insert 1.0482578s), aggregate 260.2116ms`；`23 passed`。预算：聚合 < 1s ✅、导入 < 2s ✅ |
| — | **桌面端 crate `ui/src-tauri` 编译** | **通过（修正上轮未验证项）** | `cargo check --offline --manifest-path ui/src-tauri/Cargo.toml` → `Checking context-tools-ui v0.6.0 … Finished dev profile in 1m39s`，**exit 0、警告 0**；二次运行 2.75s。上轮因 `alloc-no-stdlib` 离线缓存缺失而无法验证，**本轮环境已可编译，该项盲区关闭**（`#[tauri::command]` 宏与 `generate_handler!` 注册因此被真正编译过） |
| — | **真库只读导入重验**（INSERT 语句改过） | **通过** | 真库 12,112 行 → `inserted 12112 / already present 0`；源库 `size 784,769,024` 与 `mtime 2026-12-11T08:06:23.3804246Z` **导入前后完全一致**；二次导入 `inserted 0 / already present 12112` |
| — | 版本漂移 | **通过** | 四处版本号 `Cargo.toml:3` / `ui/package.json:4` / `ui/src-tauri/Cargo.toml:3` / `ui/src-tauri/tauri.conf.json:4` **全为 `0.6.0`**；全工作区（排除 target/node_modules/.git）正则扫 `v0\.7\.\d+` → **0 命中**；`bfa98a7` 只改 `DEVELOPMENT.md` 1 行、代码零改动（`--stat` 1 file, 1 insertion, 1 deletion） |
| — | 修复提交范围 | **通过** | `e6b77b1` 触及 6 个文件：`DEVELOPMENT.md`、`README.md`、`src/llm/types.rs`、`src/usage/db.rs`、`tests/usage.rs`、`feature-meta/`（归档上轮报告）。**未触及 `ui/`**，故上轮 AC-011/AC-012 的静态结论与 `npm run check/build` 结果继续有效 |

---

## 6. 未能验证项

1. **AC-011 / AC-012 的视觉验收**：未启动桌面端、未截图。空数据路径（AC-011 第 6 条）本轮做了**静态核实**：`UsageView.svelte:293-298` 在 `rows.length === 0` 时渲染 `No usage recorded yet — run a turn, or import an external agent log.`，且 `usage_totals` 不再抛错（门禁 7 用例证明底层命令返回 Ok）——但"打开视图看到它"这件事仍无 E2E 自动化（B-07 残留）
2. **UI 空态的自动化 E2E**：无 DOM/E2E 断言，仍靠人工
3. **Rust 侧 `~/.ct/runs.db` 空表下的桌面端实跑**：`~/.ct/runs.db` 仍为三表 0 行，但我没有启动 Tauri 应用去点开用量视图（只证明了其调用的同一库函数在空库上返回 Ok）
4. **release profile 的全套 110 条测试**：只跑了 `tests/usage.rs`（改动面仅 usage 路径 + 两处注释），其余目标仍只跑过 debug
5. **源库内容哈希**：运行中的 app 独占该 784 MB 文件，`Get-FileHash` 仍不可用；只读性沿用 AC 要求的 size + mtime 双证据
6. **导入并发写入场景**（导入途中 app 追加行）：未构造

---

## 7. 最终建议

**可提交 PR。**

理由：上一轮唯一的阻塞项 F-01 已被我独立复现证实修复（空库两条命令退出码 0、ratio 显示 `—`），且修复方式正确（两层 COALESCE + 分母 NULLIF），并用变异测试证明两条新用例真的会拦回落回；BA 的 AC 修订解决了 B-01/B-02/B-03/B-04/B-05/B-06/B-08 七条盲区，新增的哨兵用例与 AC-005 生产路径断言都经过我的变异验证（能因实现写错而转红）；门禁 1~7 全过，release 性能两项目标分别为 1.284s / 0.260s，桌面端 crate 也已在本机编译通过（0 告警）。

**提交时须做（非阻塞）**：PR 描述按 AC 要求单独登记 4 处 REQ-001 遗留前端修复（`App.svelte` 导入路径 + `App`/`ChatView`/`CompareView` 三处 `extractFinalResponse`），不要混入 REQ-002 功能说明。

**建议随本 PR 或紧随其后处理（不阻塞）**：
- N-02：给 F-05 补一条"`session_id = NULL` 的 INSERT 必须报错"的断言（约 10 行），否则"只忽略幂等键冲突"这条承诺无回归保护
- N-01：`first_ts_ms`/`last_ts_ms` 改 `Option<i64>`，避免未来时间显示出现 `1970-01-01`
- B-09：AC-009 的"算术平均 == 全局占比"只在等调用数夹具下成立，建议改成直接比对全局比值（实现已正确，是 AC 口径问题）
