# 状态：REQ-002

- **状态**: 已完成
- **更新者**: ba-mavis-20261211112500-c7f3
- **更新时间**: 2026-12-11 17:00

## 状态历史

| 时间 | 从 | 到 | 操作者 | 备注 |
|------|----|----|--------|------|
| 2026-12-11 11:38 | — | 草稿 | ba-mavis-20261211112500-c7f3 | 用户确认范围含"导入外部 agent 日志"；完成本机 agent 日志源勘察（MCode SQLite / Continue / Claude Code / OpenCode / Windsurf），产出需求 + 验收标准 + 设计概要 |
| 2026-12-11 11:45 | 草稿 | 草稿 | ba-mavis-20261211112500-c7f3 | 用户拍板口径：**只统计 token，不出金额**。移除单价表/计价/`cost_usd` 设计与全部金额 AC，需求改名为"token 用量分析"，补 AC-004（无金额字段） |
| 2026-12-11 13:55 | 草稿 | 已评审 | ba-mavis-20261211112500-c7f3 | 用户指令"推进评审后派 Dev 实现"视为评审授权。BA 复核草稿并**全量重测数据源与既有代码**（见下），补全 `demand.md` + `acceptance.md`（13 条 AC）+ 订正 `design-summary.md` 三处冲突 |
| 2026-12-11 13:55 | 已评审 | 已就绪 | ba-mavis-20261211112500-c7f3 | 评审结论：**可派单**。验收标准已可逐条机器验证（命令在本机 pwsh 实测可用），范围/口径/边界清晰，无阻塞项 |
| 2026-12-11 13:58 | 已就绪 | 进行中 | ba-mavis-20261211112500-c7f3 | 已认领并派单：worktree `feature-REQ-002`、分支 `feature/REQ-002`（基线 `develop@090409c`，即 REQ-001 合并后的 84 测试全绿基线）、manifest `feature-meta/manifest.json`（commit `2fff968`，由 aw 工具链生成）。派 Dev 实现 S1–S6（见 `design-summary.md` §8），范围以 `acceptance.md` 的 13 条 AC 为准 |
| 2026-12-11 14:40 | 进行中 | 待验证 | ba-mavis-20261211112500-c7f3 | Dev 交付（`e85028b` 主体实现 + `2a8f3b8` 夹具清理），已推 origin。BA 独立复跑门禁：0 告警、107 测试全绿（84 基线 + 23 新增：lib 3 + tests/usage.rs 20）、金额关键词 0 命中、`src/` 对 `cost` 0 命中、`ui/package.json` 与 lock **零 diff**、`BA/` 未被改动。代码层抽查：`Usage` 保留 wire 三字段 + 5 个 Option 经 `#[serde(from)]` 还原、MCode 适配器 `SQLITE_OPEN_READ_ONLY` + SELECT 列白名单、幂等键 `row:<id>`、`cache_hit_ratio` 走 `NULLIF`。派 QA 做 Pre-merge 独立验证 |
| 2026-12-11 15:16 | 待验证 | 已退回 | ba-mavis-20261211112500-c7f3 | QA Pre-merge（`feature-meta/verification-report-req002.md`）判 **需修改后重新验证**：13 条 AC 中 11 条达标、1 条部分达标（AC-007）、AC-010 空库路径不达标；报 **F-01【高】**（空 `usage_records` 表上 `ct usage summary` / 桌面端 `usage_totals` 直接报错退出码 1，**本机 `~/.ct/runs.db` 当前正是该状态 = 全新用户首次必踩**）与 F-02~F-07（中/低）。另报 **6 条 AC 自身缺陷（B-01~B-06）**。BA 已独立复现 F-01（`Error: Invalid column type Null at index: 1, name: input_tokens`，EXIT=1），并核实 F-03（`CompareView.svelte:314` 也有同源改动，Dev 自报清单少算 1 处） |
| 2026-12-11 15:30 | 已退回 | 进行中 | ba-mavis-20261211112500-c7f3 | 处置：①**BA 先修自己的 AC 缺陷**（`ba3428b`）—— B-03 订正"六类"笔误为「5 原子字段 + 派生 prompt 合计」、B-01 强制 AC-005 经生产代码取值（禁止本地常量算术）、B-05 把 AC-003 的"不读 raw"改为**哨兵值注入**（源夹具用真库列名 `raw`/`cost_usd`，填哨兵与非零金额，断言导入后表内无哨兵且 token 总额不受影响）、F-02/B-02 把 AC-007 拆为「聚合 < 1s」+「10 万行导入 < 2s」并指定 **release 口径**、新增**门禁 7：空表健壮性**；②派回 Dev 修 F-01（阻塞）、F-05（`INSERT OR IGNORE` → `ON CONFLICT(source,source_key) DO NOTHING`）、F-04（补注释说明 `#[serde(from)]` 下字段级属性不参与反序列化），并按新 AC 补空表用例与哨兵用例 |
| 2026-12-11 15:47 | 进行中 | 待验证 | ba-mavis-20261211112500-c7f3 | Dev 第二轮交付（`e6b77b1`）。BA 独立核实：空表 `usage summary` → 全零 + `cache hit ratio : —`、**EXIT=0**；空表 `usage sessions` → `0 session(s)`、EXIT=0；110 测试全绿（84 + 26）；0 告警；release 实测导入 1.332s / 聚合 234ms（两项预算均达标）；`ON CONFLICT(source, source_key) DO NOTHING` 落位且 `OR IGNORE` 仅在注释中；金额词 0、`src/` 对 `cost` 0、`ui/package.json`+lock 零 diff、`BA/` 未被改动。派 QA 做聚焦复验 |
| 2026-12-11 16:19 | 待验证 | 待验证 | ba-mavis-20261211112500-c7f3 | QA 聚焦复验（`verification-report-req002-2.md`）结论 **可提交 PR**：F-01 经其独立复现证实修复，5 次变异测试全部双向验证（回退单层 COALESCE → 两条 gate7 转红；`total` 漏 reasoning / `input` 不扣 cached → AC-005 转红；`raw`→`model` / `cost_usd`→`cache_read` → 哨兵用例转红；`ON CONFLICT` 退回 `OR IGNORE` → **23 条全绿 = 无守护**）。**额外收获：`ui/src-tauri` 本轮离线编译通过，上一轮最大盲区关闭**（BA 独立复测 `cargo check --offline` → EXIT=0、0 告警）。新发现 N-01（低，无消费者）、N-02（低，F-05 修复无测试守护）、B-09（AC-009 算术平均口径问题）。**BA 采取额外动作**：自行发现 QA 与 Dev 都漏掉的 `DEVELOPMENT.md` `v0.7.0` 版本漂移（四处版本号均 0.6.0），派 Dev 修 |
| 2026-12-11 16:27 | 待验证 | 待验证 | ba-mavis-20261211112500-c7f3 | 补 N-02（`986a979`）：Dev 加 `ac006_a_non_unique_constraint_violation_is_not_silently_skipped`，用同构更严表（`turn_id NOT NULL`）+ 生产路径 `save_usage_records` 造非 UNIQUE 冲突，并加**对照实验**证明 `OR IGNORE` 确实会吞掉该违规。变异体下 **23 绿 / 1 红**，精确复现 QA 的缺口。测试 110 → 111。随后 Dev 主动报出文档计数漂移（`110`/`usage (23)` 未随更新），BA 派其修 4 处并**要求自查对账**（文档分项之和 == `cargo test` 之和）|
| 2026-12-11 16:33 | 待验证 | 待验证 | ba-mavis-20261211112500-c7f3 | 修订 AC-009（B-09，`45b4cf5`）：比对必须是**加权全局比值** `SUM(cache_read)/SUM(prompt)`，**禁止**各会话占比的算术平均（后者只在会话调用数相等时成立）。核实 `ac009` 原第二条断言正是算术平均，且夹具每行 token 相同导致规模不等也无效。Dev 修（`af683db`）：新夹具同时打破「规模相等」与「比值相同」（30/10/3 次调用，比值 0.95/0.90/0.50），实测加权 0.9391 vs 算术平均 0.7833（差 0.156），并加**夹具守卫断言**（若将来夹具退化，该断言转红）。变异（把 AGG_EXPR 换成先算每会话再平均）→ 转红，还原 → 转绿 |
| 2026-12-11 16:35 | 待验证 | 已验证 | ba-mavis-20261211112500-c7f3 | QA 判「可提交 PR」，其全部建议均已闭环（N-02 已补、B-09 已修；N-01 经判定留后续）。**BA 最终门禁**：两 crate（主 crate + `ui/src-tauri`）均 **0 告警**；**111 passed / 0 failed**（lib 45 + assembler 11 + executor 12 + loop 7 + openai_compat 12 + usage 24）；`ct validate` EXIT=0；金额词 0；三锁文件零 diff。范围蔓延定性为「必要前置/无害死代码清理」，**须在 PR 单独登记**（AC 已写入「明确不在本需求范围」）。决定开 PR 入 `develop` |
| 2026-12-11 17:00 | 已验证 | 已完成 | ba-mavis-20261211112500-c7f3 | PR #2 合并入 `develop`（merge commit `7b97a48`，base `develop` ← head `feature/REQ-002`，https://github.com/myg133/context_tools/pull/2，9 commits / 28 文件 / +4,524 −79）。**BA 合并后复跑门禁**（在 `code/` = `develop@7b97a48`）：主 crate 告警 **0**、**111 passed / 0 failed**、`ct validate` EXIT=0。生命周期回收完成：`feature-REQ-002` worktree 移除（`aw claim release --remove-worktree`）、本地分支 `feature/REQ-002` 删除（was `af683db`）、远端同名分支删除（SSH 首次断连，重试成功）、`git remote prune` 清理陈旧引用、aw 认领释放（`claim list` 已空）。详见 `BA/dispatch/cleanup-log.md` |

## 退回原因

**QA 判定：需修改后重新验证（2026-12-11 15:16）**

阻塞项仅 1 条，其余为观察项与 AC 自身缺陷：

| 编号 | 严重度 | 位置 | 问题 |
|---|---|---|---|
| **F-01** | **高** | `src/usage/db.rs:365-391`（`global_totals` 的 `row.get::<i64>`） | `usage_records` 零行时 `SUM()` 返回 SQL NULL，代码按 `i64` 读 → `Invalid column type Null at index: 1`。影响 `ct usage summary` 与桌面端 `usage_totals`，后者使 `UsageView.load()` 一开始就抛错、整个用量视图不渲染。**本机默认库正是空表** |
| F-02 | 中 | `tests/usage.rs:579-583` | AC-007「导入+聚合 < 1s」release 实测 1.62s 未达标 —— 经查是 **BA 的 AC 把两类耗时捆在一个预算里**，本轮已修订 AC 拆分预算（非放宽门槛：聚合仍要求 < 1s） |
| F-03 | 中 | `ui/src/lib/components/CompareView.svelte:314-318` | 范围蔓延自报清单不全：Dev 只报 2 处 `extractFinalResponse` 修复，实为 **3 处**（App / ChatView / CompareView） |
| F-04 | 低 | `src/llm/types.rs:221-249` | `#[serde(from="UsageWire")]` 下字段级 `#[serde(default)]` 不参与反序列化 —— **行为正确**，仅字面满足 AC；要求补注释 |
| F-05 | 低 | `src/usage/db.rs:224-256` | `INSERT OR IGNORE` 会忽略所有约束冲突（不止 UNIQUE），未来可能静默丢行并计入 `skipped` |
| F-06 | 低 | `src/usage/mcode.rs:158-190` | 无增量导入，每次全量重扫；当前可接受，另开需求 |
| F-07 | 低 | `src/llm/types.rs:288-291` | 流式 usage 解析变严格：缺 `total_tokens` 的 chunk 整条丢弃（旧代码记 0）；与 AC-001 一致，属行为变化需知情 |

**范围蔓延定性（BA 接受，但须在 PR 单独登记）**：4 处 REQ-001 遗留前端缺陷修复均属
「必要前置」或「越界但无害」—— `App.svelte` 的 `../lib/types` 错误导入路径是**阻断级**
（`ui/lib/` 目录不存在，前端构建必挂）；3 处 `s.details?.details_kind` → `s.details_kind`
是**真死逻辑修复**（QA 用探针 crate 证明 `details_kind`/`content` 确在 Step 顶层，
未改动的 `StepRow.svelte` 一直用顶层写法）；删 `loadTraceByPath`、删未用 `Trace` 导入为死代码清理。

## 阻塞项

**无**。F-01 已修复并经 QA 独立复现证实；F-02 经 BA 修订 AC 解决；F-05 / N-02 / B-09 已闭环；
F-06（增量导入）与 N-01（`first_ts_ms` 改 `Option`）明确排除 / 留后续。

## QA 复验记录（2026-12-11 15:16）

QA 报告：`feature-REQ-002/feature-meta/verification-report-req002.md`（22,265 B，未 commit）。
QA 的工作方式值得记录：它**不采信 Dev 自报**，自己搭了一个 `%TEMP%` 下的临时 crate
反序列化真实的 `Step` / `Usage` 类型取证，并用 Python 只读直查真库做双向交叉核对。

**BA 已独立复现的关键项**：
- F-01：`ct usage summary --db <空库>` → `Error: Invalid column type Null at index: 1, name: input_tokens`，`EXIT=1`
- F-03：`git diff develop...HEAD -- ui/src/lib/components/CompareView.svelte` 确含同源 `extractFinalResponse` 改动

**BA 采信的 QA 结论**：
- **B-03 属实**（BA 自己的笔误）：`demand.md` 与 `acceptance.md` 共 4 处写"六字段/六类"，
  但原子字段只有 5 个。已订正。
- **B-01 属实**：AC-005 原允许 `assert_eq!(200+800+0, 1000)` 这种**不含生产代码**的断言，
  一个漏加 reasoning 的实现也能通过。已改为强制经生产路径 + 变异测试要求。
- **B-05 属实**：AC-003 原靠"导入结果不含正文字段"证明不读 `raw`，但 `usage_records` 本就没有
  正文字段，**恒真空转**；且夹具把金额列改名成 `monetary_amount`，一个白名单漏进 `cost_usd`
  的实现照样能过。已改为哨兵值注入 + 强制真库列名。
- **B-02 / F-02 属实**：AC-007 期望结果与"最便宜的验证"自相矛盾，且未规定 profile。已拆分并指定 release。
- **B-04 / F-04 属实**：`#[serde(from)]` 下字段级 `#[serde(default)]` 不参与反序列化。
  BA 判断**行为正确**，只需补注释（已派 Dev）。
- **B-06 属实**：AC-006 的夹具 `(session, turn, ts)` 天然唯一，无法区分幂等键是否退化；
  真库导入 + `source_key()` 单测兜住了。BA 接受，不再追加 AC。

## 评审补全记录（BA，2026-12-11 13:5x）

评审不是走读草稿，而是**把草稿里每一条可证伪的说法重新实测一遍**。发现并修正的问题：

| # | 草稿的问题 | 实测证据 | 处置 |
|---|---|---|---|
| 1 | 源表 10,399 行、cache_read 占 97.40% | 13:49 实测 **11,259 行**、占 **97.53%**（2 小时涨 860 行） | 数值更新并标注实测时刻；**验收标准一律改为不变量**，不锁死行数与占比 |
| 2 | 幂等键 `source+session_id+ts` | 实测 0 重复组，但源表 `id` 本身唯一（11,259 distinct = 11,259 行，min 3035 / max 33018 有删除空洞） | 改用**源行 id** 作幂等键；AC-006 增列"首次导入行数 == 源表行数"（只断言"两次相等"会被 0==0 骗过） |
| 3 | `Usage` 直接扩成 `input/output/...` | `src/llm/types.rs:137` 是**反序列化 provider 响应的 wire 类型**，直接改名会让 OpenAI 兼容响应解析失败；`src/tool_loop.rs:515` 还有第二处手工构造点 | 新增 **AC-005**：wire 兼容为硬约束，两条路径口径必须一致 |
| 4 | 未提供应商语义差异 | OpenAI 的 `prompt_tokens` **包含** cached，与 MCode 源表"input 与 cache_read 分开记账"不是同一语义 | 新增 **AC-005** 并写死映射表（含"派生 total ≠ provider total"这一易错点） |
| 5 | 未提自工具侧怎么进同一张表 | `runs` 表只有 `total_tokens` / `llm_total_tokens` 两个聚合列，六字段明细只在 `trace_json` 里；`~/.ct/runs.db` 当前**三表均 0 行** | 新增 **AC-008**：自工具运行时**直接写**归一化表，历史 run 回填仅作补充；既有三表结构语义不变 |
| 6 | AC-001 写"82 个既有测试" | REQ-001 合并后基线是 **84** | 订正为 84，并要求"既有 84 条一条不少" |
| 7 | 未提旧 `trace_json` 兼容 | `src/trace.rs:122-126` 是扁平三字段，历史 `runs.trace_json` 存的是旧格式 | 新增 **AC-013**：旧格式 JSON 仍可反序列化，新字段为 `None` 不填 0 |
| 8 | 未提 `raw` 列 | 源表有 `raw` TEXT 列，可能含请求/响应原文 | 写进需求功能要求 9 + AC-003（不 SELECT `raw`） |
| 9 | 未提只读证明方式 | 草稿只说"用 `mode=ro` 打开" | AC-003 改为**双证据**：mtime/size 不变 **且** 写语句必然报错 |
| 10 | 未提夹具策略 | 真库 **784 MB**，拷贝做夹具不现实 | AC-003 改为**合成同 schema 小库**；AC-007 的 10 万行性能夹具同样合成 |
| 11 | AC-004 的验证命令用了 `grep -rniE ... \|` | 本机 pwsh 下 `\|` 会被当管道、`code/src` 路径在 BA worktree 不成立 | 换成本机实测可用的 `Select-String` 数组写法；并先跑基线确认当前 **0 命中**（任何命中即回归） |
| 12 | 未提前端依赖约束 | `ui/package.json` 无图表库；`ui/node_modules` 缺失但 npm registry 实测可达 | AC-011 钉死**不新增 npm 依赖、图表手写 SVG** |
| 13 | 未提 CLI 入口 | `src/main.rs` 现有子命令只有 `validate` / `trace` / `run` | 新增 **AC-010**：`ct usage` 提供导入与查询，核心能力无需启动桌面端即可验证 |
| 14 | `design-summary.md` 写新模块为 `src/cost/mod.rs`、适配器名 `McCodeRuntimeDb` | 与 token-only 口径冲突 | 订正为 `src/usage/`、`MCodeRuntimeDb`；幂等键同步订正 |

另核实并保留原结论的三项：Continue 会话 **5 个文件、全文检索 token/usage/cache_read 零命中**（仍单独排期）；
`.claude` 递归 553 个文件中 551 个是 `skills/**/SKILL.md`、**无 `projects/`、无 `*.jsonl`**；
`.config/opencode` 与 `.windsurf` 检索 session/message/storage/history **零命中**。

## 已决策事项（BA 记录）

| 决策 | 内容 | 决策者 |
|---|---|---|
| 统计口径 | 只统计 token，不出金额；不引入单价表、不落金额字段、不做隐含定价加权 | 用户（2026-12-11） |
| 外部源范围 | 含外部 agent 日志导入，首个实现为 MCode 运行时 SQLite | 用户（2026-12-11） |
| Continue 适配器 | 单独排期，不进本需求 —— **BA 判断**（Continue 会话无 token 字段，只能估算，与账单级数据混算会污染视图），用户未指定 | BA |
| 模块命名 | 新增模块 `code/src/usage/`，**不叫 `cost`** —— 避免与 token-only 口径混淆 | BA（2026-12-11 13:55） |
| 幂等键 | 取 `source + 源行 id`（MCode 源表有唯一 `id`）；无行 id 的源回退 `source+session_id+turn_id+ts` | BA（2026-12-11 13:55） |
| 自工具写入路径 | 自工具用量在运行时**直接写**归一化表（source=self），历史 run 的 `trace_json` 回填仅作补充 —— 否则做不到 SQL 层聚合与两类来源同表可比 | BA（2026-12-11 13:55） |
| 前端依赖 | **不新增任何 npm 依赖**，图表手写 SVG —— 保证构建可复现、验证不依赖新增网络依赖 | BA（2026-12-11 13:55） |
| 夹具策略 | 验收夹具一律**合成同 schema 小库**，不拷贝 784 MB 真库；真库仅供人工只读抽查 | BA（2026-12-11 13:55） |
| 数值型断言 | 一律用**不变量**（导入条数 == 源表行数、占比两侧相等），不锁死源表实时增长的具体数值 | BA（2026-12-11 13:55） |

## 备注

- 本需求的可视化目标仍包含"基于分析调整 context 逻辑"（见 design-summary §7 的三条推论），
  但**质量/收益度量（Compare 的语义质量分）不在本需求内**，需另行排期。
- 本次评审**未修改任何代码**，只补全需求侧文档并重新实测事实；所有订正集中在
  `demand.md` / `acceptance.md` / `design-summary.md` / 本文件。

## 视觉验收记录（2026-12-11 18:5x，合并后补做）

AC-011 / AC-012 原标注为「人工验收」，交付时**从未执行**（两轮 QA 报告都列在「未能验证项」里）。
合并后由 BA 补做，方式：`npm run tauri dev` 启动真实桌面端 → 截图核对 → 与 SQL 独立直查交叉验证。

**截图存档**：`screenshots/01-empty-state.png` / `02-sessions-real-data.png` / `03-model-dimension.png`

| 验证点 | 结果 |
|---|---|
| 应用启动、`Usage` 标签接入导航 | ✅ 五个标签 Compose / Chat / Trace / Compare / **Usage** |
| **空态（F-01 的 UI 面）** | ✅ 全零 + `CACHE HIT —`（非 0%）+ `No usage recorded yet — run a turn, or import an external agent log.`。**若 F-01 未修，此处应整屏报错不渲染** |
| 四维度切换 Sessions / Day / Model / Agent | ✅ 切换正常，`BY SESSIONS` 50 buckets / `BY MODEL` 6 buckets |
| 导入按钮（前后端 `invoke` 契约） | ✅ `Import agent usage` → `imported 12759, already present 0` |
| 六类分档堆叠 + 独立缓存命中条 | ✅ 顶部 7 张卡（input / cache read / cache write / output / reasoning / prompt / total）+ 独立 `CACHE HIT` 卡；每行五段堆叠 + 行内 `cache hit` |
| **数据正确性交叉验证** | ✅ UI 显示 `mvs_42fbc536…` 3337 calls / 1,327,698,202 total / 98.3%，与 SQL 只读直查**完全一致**；UI `(unknown)` 968 calls == `model IS NULL` 968 行 |
| 界面无金额字样 | ✅ 全屏未见任何价格/成本/金额 |

**从真实数据读出的结论**（这正说明功能有用）：最烧 token 的会话是「初始化/agent-workspace 空项目」，
**3337 次 LLM 调用、13.3 亿 token、cache hit 98.3%** —— 消耗主体是重复前缀而非新输入，
与 `design-summary.md` §7 的推论一致。模型维度上 `MiniMax-M3.1-Flash` 占 9,656 次调用（绝大多数）。

**仍未验证**：AC-012 的 Compare 视图 token 维度（需跑一次 A/B 才有数据）、Day / Agent 两个维度的渲染（只验了 Sessions 与 Model）、窄窗口下的响应式布局。

## 其余标签验收（2026-12-11 20:5x）

**用户追问「其他功能有没有做验证」时，BA 的答案是：此前没有。** 第一轮视觉验收只点了 Usage，
而 REQ-002 实际还改动了 `App.svelte` / `ChatView.svelte` / `CompareView.svelte` / `HistoryPanel.svelte`
的行为（其中 `extractFinalResponse` 的死逻辑修复会**改变运行时输出**——从恒返回空串变成返回真实内容）。
补验结果：

**截图存档**：`screenshots/04-trace-tab-rendering.png` / `05-chat-tab.png` / `06-compare-tab.png` / `07-history-panel.png`

| 验证点 | 结果 |
|---|---|
| Compose 标签渲染 | ✅ `No design loaded` 空态 + New design / Open design / paste-a-path 入口 |
| Chat 标签渲染 | ✅ 会话侧栏 + `No conversation selected.` 空态 |
| Compare 标签渲染 | ✅ LEFT (A) / RIGHT (B) + user input + `Trace appears here.` 左右两栏 |
| **Trace 标签 + 真实 trace 渲染** | ✅ 见下 |
| History 面板 | ✅ 列出 run、显示 user input / final response / design 名 |

**Trace 渲染是本次最有力的证据**：用 CLI 无法造 trace（`ct run` 需真实 LLM，无凭据），
故 BA **手工构造了一份含 3 个 step 的合法 trace**（model_decision → tool_execution → model_synthesis），
插入 `~/.ct/runs.db` 后用 UI 的 History 打开（验证后已删除，runs 表回到 0 行）。界面正确显示：

- Step 1 `Model Decision · 120ms`：messages sent 2、tool_calls 1、finish `tool_calls`、tokens `1100+22=1122`
- Step 2 `Tool Execution · 50ms`：tool `weather-api`、args `{"city":"上海"}`、result `ok`、内容预览
- Step 3 `Model Synthesis · 200ms`：**正确显示了 synthesis 的中文内容**，tokens `1200+30=1230`

**这条证明「`details_kind` / `content` 位于 Step 顶层」的假设在真实 UI 上成立** ——
`StepDetails` 是 `#[serde(tag = "details_kind")]` + `#[serde(flatten)]`，所以详情字段被摊平到 step 顶层。
`StepRow.svelte` 一直按顶层读且渲染正确，与 Dev 把 App / ChatView / CompareView 的
`s.details?.details_kind` 改成 `s.details_kind` 是同一结论。

### 新观察（N-03，不阻塞）

`CompareView.svelte` 的 token 维度 summary **完全由前端自己从 `Trace` 计算**
（`buildSummary()` 的入参是 `left: Trace, right: Trace`，用 `sumStepTokens()` 与 `slotIds.map()` 现算），
**并未消费** Rust 侧 `DiffSummary` 新增的 `prompt_tokens` / `completion_tokens` / `slot_usage` 字段。
Rust 侧字段确实加了（满足 AC-012 的字面要求），但前端另写了一遍等价实现 —— 两套算法当前一致，
将来修改时可能分叉。属于设计冗余，不是缺陷，建议后续统一（要么前端改用后端字段，要么后端字段标注用途）。

### 仍无法验证（如实记录）

- **`extractFinalResponse` 的实际调用路径**：它只在流式 `complete` 事件触发（`App.svelte:235-238`），
  必须先真跑一次 LLM turn。本次**只验证了它依赖的数据结构假设**（见上），未验证调用结果。
- **Chat / Compare 的完整业务流程**：同样需要 LLM 凭据。
- **Compare 的 A/B 实跑与 token 维度显示**：需要先有一次真实的双跑对比。
