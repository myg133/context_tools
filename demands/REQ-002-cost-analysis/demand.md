# 需求：Agent 会话 token 用量分析（含外部 agent 日志导入）

- **需求编号**: REQ-002
- **优先级**: P1
- **状态**: 草稿
- **提出人**: 用户（2026-12-11；方向确认两次：①"也要导入外部 agent 日志" ②"只统计 token 不出金额"）
- **来源**: 分析稿 `.local/analysis/agent-session-cost-analysis.md`（2026-12-11）

## 需求描述

工具要具备 **agent 会话用量分析**能力：把"这个 agent 会话消耗了多少 token、token 花在哪"讲清楚，
并据此**可视化地调整 context 逻辑**（slot 预算、策略、位置）。

> **口径确认（2026-12-11，用户拍板）：只统计 token，不出金额。**
> 本需求**不引入单价表**、**不落任何金额字段**、**不在视图里出现价格/成本金额**。
> 因此文档与实现中一律用 "token 用量" 表述，不再使用"成本/金额/单价"口径。

范围包含两部分：
1. **本工具自己产生的会话**（`runs` / `conversations` / `turns`）
2. **外部 agent 框架的会话日志**（导入归一化）

### 为什么必须做外部导入：本机实测数据

MCode 运行时库 `~/.minimax/v2/sqlite/runtime-state.sqlite` 有一张现成的用量表
`local_runtime_token_usage`，字段：

```
session_id, agent_name, framework_type, turn_id, model, ts,
input_tokens, output_tokens, reasoning_tokens,
cache_read_tokens, cache_write_tokens, cost_usd, raw
```

全量实测（2026-12-11 11:40，只读查询；该表实时增长，行数会漂移）：

| 指标 | 实测值 |
|---|---|
| LLM 调用数 | 10,399 |
| input tokens | 56,380,614 |
| output tokens | 8,464,380 |
| reasoning tokens | 0 |
| **cache_read tokens** | **2,427,489,069** |
| cache_write tokens | 0 |
| token 总量 | 2,492,334,063 |
| **cache_read 占总量** | **97.40%** |
| cache_read 占 prompt（input+cache_read+cache_write） | 97.73% |
| 有用量的会话 | 72 |
| 最大单会话 | 3,337 次调用、约 13 亿 cache_read token |

两个决定性事实：

- **agent 会话的 token 消耗主体是"重复前缀"（cache read），不是输入 token。**
  97.4% 的 token 是缓存读取。按"输入 token 占比"来优化 context 会完全优化错方向。
- **源表的 `cost_usd` 对本机模型 100% 为 0**（`minimax/*`、`custom_provider:*` 没有内置单价）。
  这与"只统计 token"的决定一致：与其挂一个恒为 0 的金额字段，不如**彻底不落金额**，
  避免"看起来算过金额、其实全是 0"的误导。

### 本机其他 agent 源的可用性（已探明）

| 源 | 会话数据 | 是否含 token 用量 | 适配器分级 |
|---|---|---|---|
| MCode 运行时 SQLite | `local_runtime_token_usage` + `local_runtime_sessions` | **有（账单级，含 cache 拆分）** | **Tier 1 优先** |
| MCode 会话导出目录 | `~/.minimax/v2/sessions/YYYY/MM/DD/<ts>-session_*/`（manifest.json / messages.jsonl / ledger.jsonl） | 无 usage（`llm-call.json` 只是请求规格） | Tier 1 补充（会话元数据） |
| Continue.dev | `~/.continue/sessions/*.json`（history 项只有 message/contextItems/editorState/appliedRules） | **无** | Tier 2（需 tiktoken 估算）——**BA 决定单独排期** |
| Claude Code | `~/.claude` 仅 2 个配置文件，无会话日志 | — | 本机无数据，暂不需要 |
| OpenCode | `~/.config/opencode` 仅配置，无本地会话存储 | — | 本机无数据，暂不需要 |
| Windsurf | 仅 extensions，无会话数据 | — | 本机无数据，暂不需要 |

## 功能要求

1. **统一用量口径**：把 context_tools 自身的 `Usage`（当前只有 prompt/completion/total）扩展为
   `input / output / reasoning / cache_read / cache_write` 六个 token 字段，与外部源同构 ——
   自己跑的与导入的走同一张表、同一套聚合、同一个视图。
2. **归一化数据模型 + 适配器接口**：定义 `UsageRecord` / `SessionRecord` / `UsageSource` trait，
   每个外部 agent 框架一个适配器；解析、聚合与可视化全部在归一化层之后。
3. **纯 token 口径**：归一化模型、新建表、聚合结果与视图**一律不含金额字段**；
   指标集合固定为：
   - 六类 token 绝对值（input / output / reasoning / cache_read / cache_write）
   - prompt token 合计（= input + cache_read + cache_write）
   - **cache 命中占比**（cache_read / prompt token）——agent 场景的首要指标
   - 每会话 LLM 调用次数、总 token 总量
   **禁止**任何形式的金额折算（包括"等价 input token"这类隐含定价假设的加权）。
4. **可导入**：MCode 运行时 SQLite（只读）为首个实现。
5. **导入落库**：新增归一化的用量表与会话表，**不改动**现有 `runs`/`conversations`/`turns` 表结构语义。
6. **用量聚合与可视化**：
   - 会话 / 时间 / 模型 / agent 维度的 token 汇总，六类 token 分档堆叠
   - **缓存命中占比**视图（cache_read / prompt token）
   - 本工具自身的 slot 级 token 占比 + budget 调整前后对比
7. **口径一致性**：同一份外部日志重复导入结果一致（幂等）；导入的记录与自工具产生的记录
   在同一张表里可直接对比。

## 非功能要求

- **只读安全**：导入外部库一律 `mode=ro` 打开，禁止写入 `~/.minimax` 下任何文件。
- **性能**：10 万条用量记录的导入 + 聚合在 1 秒内完成（SQL 聚合，不做全量 JSON 解析）。
- **可重放**：同一份外部日志重复导入结果一致（幂等，按 source + session + ts 去重）。
- **不泄密**：导入内容只保留用量与元数据，默认不落消息正文；如需保留须显式开关。
