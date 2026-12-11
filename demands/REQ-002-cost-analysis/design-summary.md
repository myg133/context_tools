# 设计概要：Agent 会话 token 用量分析（含外部 agent 日志导入）

- 需求编号：REQ-002
- 状态：草稿（待评审）
- 作者：ba-mavis-20261211112500-c7f3
- 口径：**只统计 token，不出金额**（用户 2026-12-11 拍板）

## 0. 口径决策记录

| 决策 | 结论 | 理由 |
|---|---|---|
| D1 统计口径 | **纯 token**：input / output / reasoning / cache_read / cache_write + 缓存命中占比 | 用户拍板；且源表 `cost_usd` 对本机模型 100% 为 0，挂一个恒 0 的金额字段只会误导 |
| D2 金额字段 | **不落库、不展示、不折算**（含"等价 input token"这类隐含定价的加权也禁止） | 一旦引入权重就等于偷偷引入了价格假设，违反 D1 |
| D3 外部源 | MCode 运行时 SQLite 为首个 Tier 1 实现 | 本机唯一有账单级 token 拆分的源（10,399 行，含 cache 拆分） |
| D4 Continue | **单独排期**（BA 决定，非用户指定） | Continue 会话无 token 字段，只能 tiktoken 估算，估算值与账单级混算会污染视图 |
| D5 统一模型 | 自工具与外部源收敛到同一套 `UsageRecord` | 否则要维护两套聚合、两套视图，"自己的会话"和"导入的会话"无法直接对比 |

## 1. 分层架构

```
外部源（只读）                 归一化层                  存储与计算            展示
─────────────────────────     ─────────────────────     ──────────────     ────────────
MCode runtime-state.sqlite  ┐
  local_runtime_token_usage  │                        ┌─ usage_records  ┐
  local_runtime_sessions     ├─► UsageSource trait ──►│  (归一化用量)   ├─► 用量视图
MCode 会话导出目录            │   (实现一个=一个适配器) │  sessions       │   缓存命中视图
自工具 runs 表 ──────────────┘                        └────────────────┘   上下文结构视图
                                                                      Compare 扩展
```

## 2. 归一化数据模型

```rust
// code/src/cost/mod.rs（新增模块）
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentSource { McCodeRuntimeDb, McCodeSessionFiles, SelfRuns, ContinueSessions }

/// 一次 LLM 调用的用量（归一化后的最小单元）—— 纯 token，无金额字段
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UsageRecord {
    pub source: AgentSource,
    pub session_id: String,
    pub turn_id: Option<String>,
    pub agent_name: Option<String>,
    pub model: Option<String>,          // 外部源可能为 NULL
    pub ts_ms: i64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub latency_ms: Option<u64>,
}

/// 一个会话的元数据（用量由 usage_records 聚合而来，不重复存）
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionRecord {
    pub source: AgentSource,
    pub session_id: String,
    pub title: Option<String>,
    pub workspace_dir: Option<String>,
    pub agent_name: Option<String>,
    pub started_at_ms: i64,
}

pub trait UsageSource {
    fn id(&self) -> AgentSource;
    /// 扫描并产出归一化记录。必须只读，不得写入源目录。
    fn scan(&self) -> Result<Vec<UsageRecord>>;
    /// 可选的会话元数据。
    fn sessions(&self) -> Result<Vec<SessionRecord>> { Ok(Vec::new()) }
}
```

### 派生指标（计算层，不落库）

```
prompt_tokens    = input_tokens + cache_read_tokens + cache_write_tokens
total_tokens     = prompt_tokens + output_tokens + reasoning_tokens
cache_hit_ratio  = cache_read_tokens / prompt_tokens      // 分母为 0 时记为 None
```

**不定义任何金额字段，也不做 token 之间的价格加权。**

### 与现有 `Usage` 的关系

`code/src/llm/types.rs` 的 `Usage`（provider 返回值）扩为六字段，
与 `UsageRecord` 同构命名，由 `UsageRecord::from_llm_usage(...)` 单向转换。
服务端未返回的字段用 `Option`，**不用 0**——0 与"服务端确实为 0"必须可区分。

## 3. 适配器清单

| 适配器 | 源 | 分级 | 只读保证 |
|---|---|---|---|
| `McCodeRuntimeDb` | `~/.minimax/v2/sqlite/runtime-state.sqlite` | Tier 1 账单级 | `sqlite3.connect("file:...?mode=ro", uri=True)` |
| `SelfRuns` | 本工具 `~/.ct/runs.db` 的 runs + trace_json | Tier 1 账单级 | 自己的库 |
| `McCodeSessionFiles` | `~/.minimax/v2/sessions/.../` | Tier 1 补充（会话元数据） | 文件只读 |
| `ContinueSessions` | `~/.continue/sessions/*.json` | Tier 2 估算级 —— **单独排期** | 文件只读 |

`McCodeRuntimeDb` 的取数 SQL：

```sql
SELECT u.session_id, u.agent_name, u.turn_id, u.model, u.ts,
       u.input_tokens, u.output_tokens, u.reasoning_tokens,
       u.cache_read_tokens, u.cache_write_tokens
FROM local_runtime_token_usage u;
-- 会话元数据另查 local_runtime_sessions(session_id, title, workspace_dir, agent_name, ...)
```

**源表的 `cost_usd` 一列不读入**——本机该列 100% 为 0，读进来只会污染模型。

## 4. 指标集（口径定义）

| 指标 | 定义 | 用途 |
|---|---|---|
| `input_tokens` | 供应商计费的新输入 token | 与 cache_read 对比看前缀复用效果 |
| `cache_read_tokens` | 缓存命中 token | **agent 场景首要指标** |
| `cache_write_tokens` | 缓存写入 token | 首次写入量 |
| `output_tokens` | 模型输出 token | |
| `reasoning_tokens` | 推理 token | |
| `prompt_tokens` | input + cache_read + cache_write | 分母 |
| `total_tokens` | prompt + output + reasoning | 会话总量 |
| `cache_hit_ratio` | cache_read / prompt_tokens | **核心看板指标** |
| `llm_calls` | 该会话的 LLM 调用次数 | 发现失控的 agent 循环（实测最大会话 3,337 次） |

## 5. 落库（新增，不动既有表）

```sql
CREATE TABLE usage_records (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  source TEXT NOT NULL,
  source_key TEXT NOT NULL,        -- 幂等键：source|session_id|ts_ms
  session_id TEXT NOT NULL,
  turn_id TEXT,
  agent_name TEXT,
  model TEXT,
  ts_ms INTEGER NOT NULL,
  input_tokens INTEGER NOT NULL DEFAULT 0,
  output_tokens INTEGER NOT NULL DEFAULT 0,
  reasoning_tokens INTEGER NOT NULL DEFAULT 0,
  cache_read_tokens INTEGER NOT NULL DEFAULT 0,
  cache_write_tokens INTEGER NOT NULL DEFAULT 0,
  latency_ms INTEGER,
  UNIQUE(source, source_key)
);
CREATE INDEX idx_usage_session ON usage_records(session_id);
CREATE INDEX idx_usage_ts ON usage_records(ts_ms);
CREATE INDEX idx_usage_model ON usage_records(model);

CREATE TABLE imported_sessions (
  source TEXT NOT NULL,
  session_id TEXT NOT NULL,
  title TEXT,
  workspace_dir TEXT,
  agent_name TEXT,
  started_at_ms INTEGER,
  imported_at_ms INTEGER NOT NULL,
  PRIMARY KEY (source, session_id)
);
```

聚合查询（SQL 层，不解析 JSON）：会话用量、缓存命中占比、按天/模型/agent 分组。
`cache_hit_ratio` 在 SQL 里用 `CAST(cache_read_tokens AS REAL) / NULLIF(prompt_tokens, 0)`，
分母为 0 时得到 NULL（前端显示"—"，不显示 0）。

## 6. 可视化落点

| 视图 | 内容 | 复用 |
|---|---|---|
| 会话用量 | 按会话/时间/模型/agent 的 token 汇总，六类 token 分档堆叠 | 新增 |
| 缓存命中 | cache_hit_ratio、cache_read 绝对值、每会话调用次数 | 新增 |
| 上下文结构 | slot 级 token 占比、budget 超限告警 | 复用 TraceView 的 slot 数据 |
| A/B 对比 | 改 budget/strategy 前后的 token 差 + 最终响应是否变化 | 扩展现有 CompareView |

**界面上不出现任何金额/价格字样**（AC-004）。

## 7. 反哺 context 逻辑（回到原始目标）

97.40% 的 token 是 cache_read，说明 agent 会话里**前缀重复是主要 token 消耗项**。
对本工具自己的 context 组装有三条可直接落地的推论：

1. **稳定 slot 靠前**：rules / skills 等不随轮次变化的 slot 放在最前，最大化缓存命中；
   易变 slot（http-api / tool 输出 / user）靠后。
2. **策略会击穿缓存**：`rolling` / `summary` 每轮改写前缀 → 缓存全部失效。
   → 需要"内容稳定化"策略（同义改写 / 去抖动 / 分块缓存）。
3. **工具结果是隐藏的大户**：http-api 槽内容逐轮增长 → 应有独立的预算与稳定性处理。

这三条正好构成"分析 → 调整 context 逻辑 → 再验证"的闭环，且可用本工具自己的
Compare 模式做前后验证。

## 8. 实施顺序

| 步骤 | 内容 | 对应 AC |
|---|---|---|
| S1 | `Usage` 扩六字段 + 归一化模型 + `UsageSource` trait | AC-001 / AC-002 |
| S2 | 指标集与派生计算（prompt/total/cache_hit_ratio），口径落地 | AC-004 / AC-005 |
| S3 | `McCodeRuntimeDb` + `SelfRuns` 适配器 + 落库 | AC-003 / AC-006 / AC-007 |
| S4 | 聚合查询 + 用量视图 + 缓存命中视图 | AC-005 / AC-008 |
| S5 | 上下文结构视图 + Compare token 对比 | AC-009 |
| （另期） | `ContinueSessions` 估算级适配器 | AC-002 |

## 9. 风险与约束

| 风险 | 缓解 |
|---|---|
| 误写运行中的 app 数据库 | 一律 `mode=ro`；AC-003 用 mtime 不变做只读证明 |
| 源库结构随 MCode 版本变化 | 适配器对缺列容错（缺列 → 0 且标记来源），不 panic |
| 数据量增长（10k → 100k+ 行） | 增量导入（按 ts 游标）+ SQL 聚合，AC-006 设 1 秒预算 |
| 导入内容泄密 | 默认只落用量与元数据，不落消息正文 |
| 未来若要出金额 | 需另开需求 + schema 迁移；本需求刻意不预留金额字段，避免"恒 0 金额"污染 |
| 口径漂移 | 指标定义集中在 §4 一处，代码与文档同源更新 |
