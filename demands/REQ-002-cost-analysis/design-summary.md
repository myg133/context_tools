# 设计概要：Agent 会话成本分析（含外部 agent 日志导入）

- 需求编号：REQ-002
- 状态：草稿（待评审）
- 作者：ba-mavis-20261211112500-c7f3

## 1. 分层架构

```
外部源（只读）                 归一化层                  存储与计算            展示
─────────────────────────     ─────────────────────     ──────────────     ────────────
MCode runtime-state.sqlite  ┐
  local_runtime_token_usage  │                        ┌─ usage_records  ┐
  local_runtime_sessions     ├─► UsageSource trait ──►│  (归一化用量)   ├─► 成本视图
MCode 会话导出目录            │   (实现一个=一个适配器) │  sessions       │   缓存命中视图
Continue sessions/*.json     ┘                        └─ pricing.json  ┘   上下文结构视图
自工具 runs 表 ──────────────┘                             单价表          Compare 扩展
```

**核心决策**：把"自己跑的"和"导入的"收敛到**同一套归一化记录**上，
而不是给外部源另开一套表。自工具的 `runs` 只是一个 `UsageSource` 实现。

## 2. 归一化数据模型

```rust
// code/src/cost/mod.rs（新增模块）
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentSource { McCodeRuntimeDb, McCodeSessionFiles, ContinueSessions, SelfRuns }

/// 一次 LLM 调用的用量（归一化后的最小单元）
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
    /// 源自带成本（若有且可信）；否则由单价表计算；都没有则 None
    pub cost_usd: Option<f64>,
    /// 计价来源标记：Source / PricingTable / Unpriced
    pub cost_origin: CostOrigin,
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

### 与现有 `Usage` 的关系

`code/src/llm/types.rs` 的 `Usage`（provider 账单值）扩为六字段，
与 `UsageRecord` 同构命名（input/output/reasoning/cache_read/cache_write），
由 `UsageRecord::from_llm_usage(...)` 单向转换。
服务端未返回的字段用 `Option`，**不用 0**——0 与"服务端确实为 0"必须可区分。

## 3. 适配器清单（按优先级）

| 适配器 | 源 | 分级 | 只读保证 |
|---|---|---|---|
| `McCodeRuntimeDb` | `~/.minimax/v2/sqlite/runtime-state.sqlite` | Tier 1 账单级 | `sqlite3.connect("file:...?mode=ro", uri=True)` |
| `SelfRuns` | 本工具 `~/.ct/runs.db` 的 runs + trace_json | Tier 1 账单级 | 自己的库 |
| `ContinueSessions` | `~/.continue/sessions/*.json` | Tier 2 估算级（无 usage → tiktoken 估算 + 标 `Estimated`） | 文件只读 |
| `McCodeSessionFiles` | `~/.minimax/v2/sessions/.../` | Tier 1 补充（会话元数据与消息关联） | 文件只读 |

`McCodeRuntimeDb` 的取数 SQL（示意）：

```sql
SELECT u.session_id, u.agent_name, u.turn_id, u.model, u.ts,
       u.input_tokens, u.output_tokens, u.reasoning_tokens,
       u.cache_read_tokens, u.cache_write_tokens, u.cost_usd
FROM local_runtime_token_usage u;
-- 会话元数据另查 local_runtime_sessions(session_id, title, workspace_dir, ...)
```

**注意**：源表的 `cost_usd` 对 `minimax/*` 与 `custom_provider:*` 全为 0，
因此 `cost_origin` 判定规则是：**源值 > 0 才采信源值，否则回落到单价表**。

## 4. 单价表

默认 `~/.ct/pricing.json`（用户可改路径）：

```json
{
  "default": { "input": 0, "output": 0, "cache_read": 0, "cache_write": 0 },
  "models": [
    { "match": "minimax/MiniMax-M3.1-Flash", "input": 0.3, "output": 1.2,
      "cache_read": 0.03, "cache_write": 0.3, "unit": "usd_per_1m_tokens" },
    { "match": "custom_provider:*", "input": 0.28, "output": 1.1,
      "cache_read": 0.028, "cache_write": 0.28 }
  ]
}
```

匹配规则：精确 → 前缀（`minimax/*`）→ 通配（`custom_provider:*`）→ `default`。
四档缺任一项时该档按 0 计并在视图上标注，避免"看起来算全了"。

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
  cost_usd REAL,
  cost_origin TEXT NOT NULL,       -- source | pricing_table | unpriced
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

聚合查询（SQL 层，不解析 JSON）：
会话成本、缓存命中占比（cache_read / (input + cache_read)）、按天/模型/agent 分组。

## 6. 可视化落点

| 视图 | 内容 | 复用 |
|---|---|---|
| 会话成本 | 按会话/时间/模型/agent 的 USD + token 堆叠（input/output/cache_read/cache_write） | 新增 |
| 缓存命中 | cache_read 占比、每会话调用次数、重复前缀规模 | 新增 |
| 上下文结构 | slot 级 token 占比、budget 超限告警 | 复用 TraceView 的 slot 数据 |
| A/B 成本对比 | 改 budget/strategy 前后：成本差 + 最终响应是否变化 | 扩展现有 CompareView |

**未计价项必须有独立视觉标记**，不能与 0 成本混为一谈——
本机现状正是"全 0"，这正是要解决的核心问题。

## 7. 反哺 context 逻辑（回到原始目标）

97.4% 的 token 是 cache_read，说明 agent 会话里**前缀重复是主要成本项**。
对本工具自己的 context 组装有三条可直接落地的推论：

1. **稳定 slot 靠前**：rules / skills 等不随轮次变化的 slot 放在最前，最大化缓存命中；
   易变 slot（http-api / tool 输出 / user）靠后。
2. **策略会击穿缓存**：`rolling` / `summary` 每轮改写前缀 → 缓存全部失效。
   → 需要"内容稳定化"策略（同义改写/去抖动/分块缓存）。
3. **工具结果是隐藏的大户**：http-api 槽内容逐轮增长 → 应有独立的预算与稳定性处理。

这三条正好是"分析 → 调整 context 逻辑 → 再验证"的闭环，且可用本工具自己的
Compare 模式做前后验证。

## 8. 实施顺序

| 步骤 | 内容 | 对应 AC |
|---|---|---|
| S1 | `Usage` 扩六字段 + 归一化模型 + `UsageSource` trait | AC-001 / AC-002 |
| S2 | 单价表 + 计价逻辑（含未计价标记） | AC-004 |
| S3 | `McCodeRuntimeDb` + `SelfRuns` 适配器 + 落库 | AC-003 / AC-006 / AC-007 |
| S4 | 聚合查询 + 成本视图 + 缓存命中视图 | AC-005 / AC-008 |
| S5 | 上下文结构视图 + Compare 成本对比 | AC-009 |
| S6 | `ContinueSessions` 估算级适配器（可选） | AC-002 |

## 9. 风险与约束

| 风险 | 缓解 |
|---|---|
| 误写运行中的 app 数据库 | 一律 `mode=ro`；AC-003 用 mtime 不变做只读证明 |
| 源库结构随 MCode 版本变化 | 适配器对缺列容错（缺列 → 0 且标记 `Estimated`），不 panic |
| 数据量增长（10k → 100k+ 行） | 增量导入（按 ts 游标）+ SQL 聚合，AC-006 设 1 秒预算 |
| 导入内容泄密 | 默认只落用量与元数据，不落消息正文 |
| 单价表过期 | 视图显示"单价表版本/更新时间"，由用户维护 |
