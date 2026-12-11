# 需求：Agent 会话 token 用量分析（含外部 agent 日志导入）

- **需求编号**: REQ-002
- **优先级**: P1
- **状态**: 已评审
- **提出人**: 用户（2026-12-11；方向确认两次：①"也要导入外部 agent 日志" ②"只统计 token 不出金额"）
- **来源**: 分析稿 `.local/analysis/agent-session-token-usage-analysis.md`（仓库根 `.local/`，本地暂存不跟踪；2026-12-11）
- **BA 补全**: 2026-12-11 13:5x —— 补齐口径映射表、供应商语义差异、幂等键与夹具策略、既有代码事实（`Usage` 是 provider wire 类型）、可验证的验收命令

## 需求描述

工具要具备 **agent 会话用量分析**能力：把"这个 agent 会话消耗了多少 token、token 花在哪"讲清楚，
并据此**可视化地调整 context 逻辑**（slot 预算、策略、位置）。

> **口径确认（2026-12-11，用户拍板）：只统计 token，不出金额。**
> 本需求**不引入单价表**、**不落任何金额字段**、**不在视图里出现价格/成本金额**。
> 因此文档与实现中一律用 "token 用量" 表述，不再使用"成本/金额/单价"口径；
> 新增模块命名为 `src/usage/`（**不叫 `cost`**），避免与金额口径混淆。

范围包含两部分：

1. **本工具自己产生的会话**（`runs` / `conversations` / `turns`）
2. **外部 agent 框架的会话日志**（导入归一化）

### 为什么必须做外部导入：本机实测数据

MCode 运行时库 `~/.minimax/v2/sqlite/runtime-state.sqlite`（**784 MB**）有一张现成的用量表
`local_runtime_token_usage`，实测 schema（`PRAGMA table_info`）：

```
id (INTEGER PK), session_id, agent_name, framework_type, turn_id, model, ts,
input_tokens, output_tokens, reasoning_tokens,
cache_read_tokens, cache_write_tokens, cost_usd (REAL), raw (TEXT)
```

全量实测（**2026-12-11 13:49，只读查询 `mode=ro`**；该表实时增长，行数会漂移）：

| 指标 | 实测值 |
|---|---|
| LLM 调用数 | **11,259** |
| input tokens | 58,258,591 |
| output tokens | 9,179,429 |
| reasoning tokens | 0 |
| **cache_read tokens** | **2,664,502,112** |
| cache_write tokens | 0 |
| prompt token 合计（input+cache_read+cache_write） | 2,722,760,703 |
| token 总量（+output+reasoning） | 2,731,940,132 |
| **cache_read 占总量** | **97.53%** |
| cache_read 占 prompt | 97.86% |
| 有用量的会话 | 76 |
| 最大单会话 | 3,337 次调用、1,303,877,620 cache_read token |
| `cost_usd != 0` 的行 | **0**（全表恒为 0） |
| `model` 为 NULL 的行 | 968 |
| `turn_id` / `agent_name` / `framework_type` 为 NULL 或空的行 | 0 |
| `framework_type` 取值 | 仅 `pi-agent` |
| `id` 唯一性 | 11,259 distinct = 11,259 行（min 3035 / max 33018，存在删除空洞） |

> 同一张表在 11:40 测得 10,399 行，13:49 测得 11,259 行 —— **约 2 小时涨 860 行**。
> 验收标准**不得锁死具体行数与占比数值**，只能锁"导入条数 = 源表行数"这类不变量。

两个决定性事实：

- **agent 会话的 token 消耗主体是"重复前缀"（cache read），不是输入 token。**
  97.5% 的 token 是缓存读取。按"输入 token 占比"来优化 context 会完全优化错方向。
- **源表的 `cost_usd` 对本机模型 100% 为 0**（`minimax/*`、`custom_provider:*` 没有内置单价）。
  这与"只统计 token"的决定一致：与其挂一个恒为 0 的金额字段，不如**彻底不落金额**，
  避免"看起来算过金额、其实全是 0"的误导。
- **源表自带唯一 `id`** —— 幂等键直接用它，不必用 `session_id + ts` 拼（后者今天恰好唯一，
  但不保证长期唯一，见功能要求 7）。

### 本机其他 agent 源的可用性（2026-12-11 13:49 重新实测）

| 源 | 会话数据 | 是否含 token 用量 | 适配器分级 |
|---|---|---|---|
| MCode 运行时 SQLite | `local_runtime_token_usage`（11,259 行）+ `local_runtime_sessions`（含 title / workspace_dir / agent_name / created_at_ms） | **有（账单级，含 cache 拆分）** | **Tier 1 优先** |
| MCode 会话导出目录 | `~/.minimax/v2/sessions/YYYY/MM/DD/<ts>-session_*/`（manifest.json / messages.jsonl / ledger.jsonl） | 无 usage（`llm-call.json` 只是请求规格） | Tier 1 补充（会话元数据） |
| Continue.dev | `~/.continue/sessions/*.json`，共 **5 个文件**，结构为 `{sessionId, title, workspaceDirectory, history}` | **无** —— 全文检索 `token`/`usage`/`cache_read`/`prompt_tokens` **零命中** | Tier 2（需 tiktoken 估算）——**BA 决定单独排期** |
| Claude Code | `~/.claude` = 2 个配置文件（`keybindings.json`、`orca-agent-view.json`）+ `skills/` 下的技能文档；**无 `projects/`、无 `*.jsonl`** | — | 本机无会话数据，暂不需要 |
| OpenCode | `~/.config/opencode` = 配置 / 插件 / `node_modules`；检索 `session`/`message`/`storage`/`history` **零命中** | — | 本机无会话数据，暂不需要 |
| Windsurf | `~/.windsurf` = 37 个文件，全为扩展与配置 | — | 本机无会话数据，暂不需要 |

> 补充说明：`.claude` 递归可见 553 个文件，其中 551 个是 `skills/**/SKILL.md`；
> 会话日志类文件一个都没有 —— 结论与草稿一致，此处给出可复核的精确口径。

### 既有代码事实（BA 实测，Dev 必须在此基础上改）

| 事实 | 位置 | 影响 |
|---|---|---|
| `Usage { prompt_tokens: u32, completion_tokens: u32, total_tokens: u32 }` | `code/src/llm/types.rs:137-141` | 这是**反序列化 provider 响应的 wire 类型**，字段名直接对应 OpenAI 规范。直接改名会让 provider 响应解析失败 |
| `Usage` 无 `#[serde(default)]`，三个字段都是非 `Option` | 同上 | 加字段必须补 `#[serde(default)]`，否则旧响应缺字段会整体解析失败 |
| 第二处手工构造 `Usage` | `code/src/tool_loop.rs:513-520`（流式路径） | 与非流式路径（`tool_loop.rs:280-286`）**必须同步改**，否则两条路径口径分叉 |
| `Step` 是扁平三字段 + `#[serde(default)]` | `code/src/trace.rs:120-126` | `~/.ct/runs.db` 的 `runs.trace_json` 里存的是**旧格式**，改动后旧数据必须仍能反序列化 |
| 自工具用量只以聚合列落库 | `runs` 表列：`total_tokens` / `llm_total_tokens` / `trace_json`（`code/src/store.rs:161-172`） | 六字段明细只存在于 `trace_json` 里；要做到"SQL 层聚合"，自工具侧必须**新写一张表**（见功能要求 8） |
| 自工具库当前为空 | `~/.ct/runs.db` 存在（32 KB），`runs` / `conversations` / `turns` **均 0 行** | 双来源断言只能用**合成夹具**，不能用真库 |
| `rusqlite 0.32` 已是依赖（`bundled`） | `code/Cargo.toml:30` | 读外部 SQLite **无需新增 Rust 依赖** |
| 前端无图表库 | `ui/package.json` 依赖仅 `@tauri-apps/*` + `svelte` | 图表须**手写 SVG**，不新增 npm 依赖 |
| `ui/node_modules` 缺失，但 npm registry 实测可达 | `npm view svelte version` → 5.60.2 | 前端可构建，但 `npm install` 需联网 |
| CLI 子命令现有 `validate` / `trace` / `run` | `code/src/main.rs:36-98` | 用量导入需新增 CLI 入口，便于无 UI 验证 |

## 功能要求

> **口径订正（2026-12-11 15:2x，依据 QA 的 B-03）**：原稿多处写"六字段 / 六类 token"，
> 但原子字段只有 **5 个**（input / output / reasoning / cache_read / cache_write），
> 第 6 个是**派生的 prompt 合计**且不落库。以下一律按「**5 个原子字段 + 1 个派生合计**」表述。

1. **统一用量口径**：把 context_tools 自身的 `Usage` 扩展为 **5 个原子 token 字段**
   `input / output / reasoning / cache_read / cache_write`，与外部源同构 ——
   自己跑的与导入的走同一张表、同一套聚合、同一个视图。
   **wire 兼容是硬约束**：`Usage` 继续反序列化 provider 响应，provider 字段名
   （`prompt_tokens` / `completion_tokens` / `total_tokens`）不得因 Rust 侧改名而失效。
2. **供应商语义映射写死**（见下节映射表）：OpenAI 的 `prompt_tokens` **包含** cached 部分，
   与 MCode 源表"input 与 cache_read 分开记账"不是同一语义。必须显式换算，
   否则自工具侧与导入侧的 `cache_hit_ratio` 不可比。
3. **归一化数据模型 + 适配器接口**：定义 `UsageRecord` / `SessionRecord` / `UsageSource` trait，
   每个外部 agent 框架一个适配器；解析、聚合与可视化全部在归一化层之后。
   新增模块位于 `code/src/usage/`。
4. **纯 token 口径**：归一化模型、新建表、聚合结果与视图**一律不含金额字段**；
   指标集合固定为：
   - **5 类原子 token 绝对值**（input / output / reasoning / cache_read / cache_write）
   - **prompt token 合计**（= input + cache_read + cache_write）—— 派生量，不落库
   - **cache 命中占比**（cache_read / prompt token）——agent 场景的首要指标
   - 每会话 LLM 调用次数、总 token 总量（= prompt + output + reasoning）
   **禁止**任何形式的金额折算（包括"等价 input token"这类隐含定价假设的加权）。
5. **可导入**：MCode 运行时 SQLite（只读）为首个实现。
6. **导入落库**：新增归一化的用量表与会话表，**不改动**现有 `runs`/`conversations`/`turns` 表结构语义。
7. **幂等键用源行 id**：MCode 源表有唯一 `id`（实测 distinct = 行数）。幂等键取
   `source + 源行 id`；无行 id 的源才回退到 `source + session_id + turn_id + ts`。
   **硬约束**：重复导入后表内行数不变，且**首次导入的行数必须等于源表行数**（不静默丢行）。
8. **自工具侧写同一张表**：本工具自己跑出来的用量，在运行时**直接写入归一化用量表**
   （source = self），而不是只靠 `trace_json` 事后解析 —— 这样"自己的会话"与"导入的会话"
   真正同表可比、聚合全部在 SQL 层。历史 run 可由适配器从 `trace_json` 回填（允许）。
9. **不读 raw 列**：适配器**不得** SELECT 源表的 `raw` 列（该列可能含请求/响应原文）。
10. **可导入即不落消息正文**：默认只落用量与元数据，`usage_records` 无正文字段。
11. **用量聚合与可视化**：
    - 会话 / 时间 / 模型 / agent 维度的 token 汇总，**5 类原子 token 分档堆叠 + prompt 合计**
    - **缓存命中占比**视图（cache_read / prompt token）
    - 本工具自身的 slot 级 token 占比 + budget 调整前后对比
12. **口径一致性**：同一份外部日志重复导入结果一致（幂等）；导入的记录与自工具产生的记录
    在同一张表里可直接对比。
13. **CLI 入口**：新增 `ct usage` 子命令（导入 / 查询），使全部核心能力**无需启动桌面端**即可验证。

### 供应商 → 归一化 映射表（写死，实现必须一致）

OpenAI 兼容响应体：

```json
"usage": {
  "prompt_tokens": 1000, "completion_tokens": 100, "total_tokens": 1100,
  "prompt_tokens_details": { "cached_tokens": 800 },
  "completion_tokens_details": { "reasoning_tokens": 20 }
}
```

| 归一化字段 | 取值 | 说明 |
|---|---|---|
| `input_tokens` | `prompt_tokens − cached_tokens` = 200 | **未命中缓存的新输入**；provider 未报 cached 时 = `prompt_tokens` |
| `cache_read_tokens` | `prompt_tokens_details.cached_tokens` = 800 | provider 未报该结构时 = `None`（**不是 0**） |
| `cache_write_tokens` | `None` | OpenAI 协议不报缓存写入；Anthropic 风格后端可映射 `cache_creation_input_tokens` |
| `output_tokens` | `completion_tokens` = 100 | |
| `reasoning_tokens` | `completion_tokens_details.reasoning_tokens` = 20 | 缺失时 = `None` |
| `prompt_tokens`（派生） | `input + cache_read + cache_write` = 1000 | 与 provider 的 `prompt_tokens` 一致（OpenAI 语义下） |
| `total_tokens`（派生） | `prompt + output + reasoning` = **1120** | ⚠ **≠ provider 的 `total_tokens`=1100**（provider 的 total 不含 reasoning）。两者语义不同，不可直接互换 |

MCode 源表 → 归一化：**一一对应，无需换算**（`input_tokens` / `output_tokens` /
`reasoning_tokens` / `cache_read_tokens` / `cache_write_tokens` 直接取列值）。
这是"自工具侧与导入侧可比"的前提。

> **未命中缓存 vs 零**：provider 未返回某字段时一律记 `None`，不得记 0 ——
> 0 与"服务端确实为 0"必须可区分，否则 `cache_hit_ratio` 会被算成 0% 而不是"未知"。

## 非功能要求

- **只读安全**：导入外部库一律以只读模式打开（`SQLITE_OPEN_READ_ONLY` 或 `file:...?mode=ro`），
  禁止写入 `~/.minimax` 下任何文件。需**双证据**证明只读：源库 mtime 与 size 不变，
  且对同一连接执行写语句必然报错。
- **性能**（口径订正，见 AC-007）：**release 构建**下 ——
  - **聚合 < 1 秒**（用户可感知的查询路径）
  - **10 万行导入 < 2 秒**（一次性批量写入）

  原稿写"导入 + 聚合 < 1 秒"，把两类不同性质的耗时捆在一个预算里，实测 release 为
  1.288s + 0.334s = 1.62s；BA 已将其拆为两项独立预算（**不是放宽门槛**：聚合仍要求 < 1s）。
  SQL 聚合，不做全量 JSON 解析。
- **空表健壮性**：用量表零行时必须正常工作（返回全零 totals），**不得报错** ——
  这是全新用户的首次路径。首版实现正是在此处失败（零行 `SUM()` 返 NULL 被当整数读）。
- **可重放**：同一份外部日志重复导入结果一致（幂等）。
- **不泄密**：导入内容只保留用量与元数据，默认不落消息正文；不读源表 `raw` 列，不读金额列。
- **不新增依赖**：Rust 侧复用已有的 `rusqlite`；前端**不新增 npm 依赖**，图表用手写 SVG。
- **向后兼容**：既有 `runs.trace_json`（旧三字段格式）必须仍能反序列化，历史会话不因本次改动打不开。
- **门禁**：`cargo build --all-targets` 零告警；`cargo test` 全绿（既有 **84** 条 + 新增用例）。
