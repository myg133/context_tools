# 验收标准：Agent 会话 token 用量分析（含外部 agent 日志导入）

> 口径：只统计 token，**验收中不得出现任何金额/价格相关断言**。
>
> **修订记录（BA，2026-12-11 13:5x）**：本版基于 BA 对数据源与既有代码的实测补全 ——
> ① 新增 AC-005（供应商语义映射）、AC-006（幂等键与不丢行）、AC-008（自工具同表）、
> AC-010（CLI 入口）、AC-013（旧 trace JSON 兼容）五条 AC；
> ② AC-001 的"既有 82 个测试"订正为 **84**（REQ-001 合并后的实际基线）；
> ③ AC-001 增列 **wire 兼容**硬约束（`Usage` 是 provider 响应反序列化类型，直接改字段名会打挂解析）；
> ④ AC-003 的夹具策略由"复制真库"改为"**合成同 schema 小库**"（真库 784 MB）；
> ⑤ AC-004 / AC-008 / AC-011 的验证命令换成本机实测可用的 `Select-String` 写法与本机路径；
> ⑥ 全部数值型断言改为**不变量**表述（源表行数实时增长，11:40 为 10,399 行、13:49 为 11,259 行）。

**执行位置**：本需求的全部实现在 `feature-REQ-002/` worktree（分支 `feature/REQ-002`，基线 `develop`）。
下面的命令默认在 `feature-REQ-002/` 目录下执行；标注「绝对路径」的除外。

**本机环境事实（BA 实测，2026-12-11）**：

| 项 | 值 |
|---|---|
| shell | PowerShell 7（pwsh），**不是 bash**；`grep` 式 `\|` 转义会被破坏，用 `Select-String` |
| Rust | cargo / rustc 1.96；**必须带 `--offline`**（crates.io 直连失败） |
| 前端 | node v22.22.2 / npm 12.0.1，registry 可达（`npm view svelte version` → 5.60.2）；`ui/node_modules` 当前缺失，需先 `npm install` |
| 真实 MCode 库 | `C:\Users\myg133\.minimax\v2\sqlite\runtime-state.sqlite`（784 MB，**只读**） |
| 自工具库 | `C:\Users\myg133\.ct\runs.db`（32 KB，runs/conversations/turns **均 0 行** → 自工具侧只能用合成夹具） |

---

### AC-001: Usage 口径统一为六字段，且 wire 兼容不破

- **前置条件**: 位于 `feature-REQ-002/`；既有测试基线 = **84**（lib 42 + assembler 11 + executor 12 + loop 7 + openai_compat 12）
- **测试步骤**:
  1. 读 `src/llm/types.rs` 的 `Usage`
  2. 读 `src/tool_loop.rs` 的**两处**用量路径：非流式（`response.usage` 读取，约 L280）与流式（手工构造 `Usage`，约 L515）
  3. 读 `src/trace.rs` 的 `Step` 用量字段
  4. 用一条**真实 OpenAI 兼容响应体**做反序列化断言（含 `prompt_tokens_details.cached_tokens`）
- **预期结果**:
  1. `Usage` 能表达六类 token：input / output / reasoning / cache_read / cache_write
  2. **服务端未返回的字段为 `None` 而非 0**（0 与"服务端确实为 0"必须可区分）
  3. **wire 兼容**：provider 响应体里的 `prompt_tokens` / `completion_tokens` / `total_tokens` 仍能被正确解析（Rust 侧字段改名不得导致解析失败或静默变 0）；`Usage` 的新增字段必须带 `#[serde(default)]`
  4. **旧 trace JSON 仍可反序列化**（见 AC-013）
  5. 非流式与流式两条路径产出口径**一致**（同一份 usage 对象经两条路径得到相同的六字段值）
- **类型**: 功能
- **风险**: **高**（触及所有模型调用路径；若直接改字段名而无 serde 兼容处理，provider 响应解析会整体失败）
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**:
  - `cargo test --offline` 全绿，且既有 **84** 条一条不少（新增用例另计）
  - 告警计数：`cargo build --all-targets --offline 2>&1 | Select-String -Pattern '^warning: ' | Where-Object { $_.Line -notmatch 'generated \d+ warning' } | Measure-Object` → Count = 0
    （**必须排除 cargo 汇总行**，否则会多计）
  - 行为断言由新增单测承担：给定一段 OpenAI 形状的 usage JSON，反序列化后六字段取值正确

### AC-002: 归一化模型与适配器 trait

- **前置条件**: 位于 `feature-REQ-002/`
- **测试步骤**:
  1. 存在 `UsageRecord` / `SessionRecord` / `UsageSource` 三个类型（模块位于 `code/src/usage/`）
  2. `UsageSource` 至少有 **MCode SQLite** 与 **自工具** 两个实现
  3. 两个来源各能产出一条 `UsageRecord`
- **预期结果**:
  1. 两种来源产出**字段集相同**的记录（结构同构，可直接进同一张表）
  2. 适配器之间**无类型泄漏**（源库的行类型不出现在归一化层的公开接口上）
  3. 新模块命名为 `usage`，**不得**命名为 `cost`（与 token-only 口径冲突）
- **类型**: 功能
- **风险**: 中
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**: 单测断言两种来源各产出一条 `UsageRecord`，字段集相同；`Select-String -Path src\usage\*.rs -Pattern 'cost'` 无命中

### AC-003: MCode SQLite 适配器只读且解析正确

- **前置条件**: 存在一个**合成的同 schema 小库**（本机真库 784 MB，**不做拷贝**）；真库路径仅用于人工只读抽查
- **测试步骤**:
  1. 用只读方式打开源库（`SQLITE_OPEN_READ_ONLY` 或 `file:...?mode=ro`）
  2. 读 `local_runtime_token_usage`
  3. 关联 `local_runtime_sessions` 取会话元数据（title / workspace_dir / agent_name / created_at_ms）
  4. 导入后校验条数与源表一致
  5. **双证据只读证明**：源库 mtime 与 size 不变；且对同一连接执行写语句**必然报错**
- **预期结果**:
  1. 导入条数 **= 源表行数**（不丢行、不静默去重）
  2. 每条含 session_id / agent_name / turn_id / model / ts / 六个 token 字段
  3. `model` 为 NULL 的行能正确落成 `None`（实测源表有 968 行 `model IS NULL`）
  4. 源库 mtime 与 size **不变**；写语句报错
  5. **不读 `raw` 列**（源表 `raw` 可能含请求/响应原文）
  6. 源表缺列时**不 panic**（容错：缺列 → 该字段为 `None` 并标记来源）
- **类型**: 功能
- **风险**: **高**（误用写模式会损坏运行中的 app 数据）
- **验证层级**: 快速门禁
- **自动化**: 必须（用合成夹具库做只读与容错断言）
- **最便宜的验证**:
  - 单测：合成夹具库（10 行，含 1 行 `model IS NULL`、1 行缺列）→ 导入后行数 == 10
  - 单测：导入后源库 mtime/size 与导入前一致；对该连接 `INSERT` 返回错误
  - 断言不读 `raw`：实现中该表的 SELECT 语句中不出现 `raw` 列（由单测覆盖导入结果不含正文字段间接证明）

### AC-004: 纯 token 口径，代码与界面无金额字段

- **前置条件**: 位于 `feature-REQ-002/`
- **测试步骤**:
  1. 在 `src/` 与 `ui/src/` 检索金额类标识符与用户可见文案
  2. 检查归一化模型字段集
  3. 检查新建表 schema
  4. 检查前端视图文案
- **预期结果**:
  1. **无任何金额/价格字段或用户可见文案**（`cost_usd` / `costUsd` / `pricing` / `price` / `usd` / 单价 / 金额 / 成本）
  2. 归一化模型与新表只有 token 字段
  3. 聚合结果只有 token 指标
  4. **不存在"等价 input token"之类的隐含定价加权**
  5. 源表那一列 `cost_usd` **不被 SELECT 进归一化层**
- **口径说明**: 英文注释中的 "cost" 一词不单独构成违规，但本需求触及的模块
  （`llm/types.rs` / `tool_loop.rs` / `trace.rs` / 新增的 `usage/`）须把 "token cost" 一类措辞改为
  "token 用量 / 消耗"，避免与金额口径混淆
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 必须（文本断言 + 单元测试断言结构体字段集）
- **最便宜的验证**:
  - `Select-String -Path src\*.rs,src\**\*.rs,ui\src\*.ts,ui\src\**\*.ts,ui\src\**\*.svelte -Pattern 'cost_usd','costUsd','pricing','price','usd','单价','金额','成本' | Measure-Object` → Count = 0
    （**基线已确认当前为 0 命中**，任何命中都是回归；`-Pattern` 用逗号数组，**不要**用 `\|`）
  - `Select-String -Path src\**\*.rs -Pattern 'cost' -AllMatches` → 无命中（`src/` 当前对 "cost" 零命中，可作更严的基线）

### AC-005: 供应商语义映射正确（跨来源可比的前提）

- **前置条件**: 位于 `feature-REQ-002/`
- **测试步骤**: 用给定响应体做映射断言
  ```json
  "usage": {
    "prompt_tokens": 1000, "completion_tokens": 100, "total_tokens": 1100,
    "prompt_tokens_details": { "cached_tokens": 800 },
    "completion_tokens_details": { "reasoning_tokens": 20 }
  }
  ```
- **预期结果**:
  | 归一化字段 | 期望值 |
  |---|---|
  | `input_tokens` | **200**（= `prompt_tokens − cached_tokens`，不是 1000） |
  | `cache_read_tokens` | **800** |
  | `cache_write_tokens` | **`None`**（provider 未报，不得记 0） |
  | `output_tokens` | **100** |
  | `reasoning_tokens` | **20** |
  | 派生 `prompt_tokens` | **1000** |
  | 派生 `total_tokens` | **1120**（prompt + output + reasoning；⚠ **≠ provider 的 1100**，provider 的 total 不含 reasoning，两者语义不同不可互换） |
- **附加断言**: provider 未返回 `prompt_tokens_details` 时，`cache_read_tokens` 为 `None`（**不是 0**），
  且 `cache_hit_ratio` 的分母为 0 时结果为 `None`（前端显示"—"，不显示 0%）
- **类型**: 功能
- **风险**: **高**（若把 provider 的 `prompt_tokens` 直接当 `input_tokens`，
  自工具侧的 `cache_hit_ratio` 与导入侧不可比，本需求的核心目的落空）
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**: 单测断言上表全部 7 个值 + "缺 `prompt_tokens_details` 时为 `None`" 的用例

### AC-006: 导入幂等且不丢行

- **前置条件**: 同一来源重复导入两次；夹具为合成库
- **测试步骤**: 1. 首次导入 2. 记录行数 3. 再次导入 4. 比对两次行数与内容
- **预期结果**:
  1. 首次导入行数 **= 源表行数**（不静默丢行）
  2. 第二次导入后行数**不增长**
  3. 幂等键取 `source + 源行 id`（MCode 源表有唯一 `id`）；无行 id 的源回退 `source + session_id + turn_id + ts`
  4. 导入后表内**无正文字段**（不落消息正文）
- **类型**: 功能
- **风险**: 中
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**: 单测：导入两次后 `count` 相等；且首次导入行数 == 夹具源表行数
  （⚠ 只断言"两次相等"不够 —— 键设计错误时两次都等于 0，**必须同时断言首次 == 源表行数**）

### AC-007: 会话级聚合在 SQL 层完成且性能达标

- **前置条件**: 归一化用量表已建且有数据；性能用例用 **10 万行**合成夹具
- **测试步骤**: 1. 按会话聚合 2. 按时间 / 模型 / agent 聚合 3. 计时
- **预期结果**:
  1. 聚合在 SQL 层完成（**不反序列化 JSON blob**）
  2. **10 万条**记录导入 + 聚合 **< 1 秒**
  3. 六类 token 分别返回
  4. `cache_hit_ratio` 分母为 0 的行聚合结果为 `None`（不返回 0）
- **类型**: 性能
- **风险**: 中
- **验证层级**: 异步集成
- **自动化**: 必须
- **最便宜的验证**: 单测：造 10 万行夹具入库，计时聚合 SQL，断言 < 1s
  （本机真库实测 11,259 行；10 万行是**合成**规模，不依赖真库增长）

### AC-008: 自工具来源与导入来源同表可比

- **前置条件**: 位于 `feature-REQ-002/`；**自工具真库当前为空**（`~/.ct/runs.db` 三个表均 0 行），故用合成夹具
- **测试步骤**:
  1. 用 `Store::open(<临时路径>)` 造一条含用量的 run（`save_run` / `save_trace`）
  2. 走"自工具写入归一化用量表"的路径
  3. 再从合成 MCode 夹具库导入一条外部记录
  4. 在**同一张** `usage_records` 表上做会话级聚合
- **预期结果**:
  1. 两条记录（source = self / source = mcode_runtime）在同一张表里，**字段集相同、可直接聚合对比**
  2. 自工具侧的六字段明细在运行时**直接写入**该表（不是只靠事后解析 `trace_json`）
  3. **既有 `runs` / `conversations` / `turns` 表结构语义不变**（不新增列、不改列语义；只允许新建表）
  4. 历史 run 的回填（从 `trace_json` 解析）作为**允许的补充路径**，不是唯一路径
- **类型**: 功能
- **风险**: 中
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**: 单测：合成 store + 合成外部库 → 一次聚合查询返回两类来源的记录；断言 `runs` 表的列集合与改动前一致

### AC-009: 缓存命中占比可算且量级正确

- **前置条件**: 至少导入一个 MCode 会话（用合成夹具）
- **测试步骤**: 1. 导入 2. 计算 `cache_read / (input + cache_read + cache_write)` 3. 与只读直查源表的结果对比
- **预期结果**:
  1. 导入侧的占比与源表直算结果**一致（误差 0）**
  2. 夹具若按真库比例构造，比值落在 **90%–99%** 区间（不锁死具体数值）
  3. 真库实测参考值（2026-12-11 13:49）：cache_read 占总量 **97.53%**、占 prompt **97.86%**
     —— 源表实时增长，**验收不得锁死该数值**，只锁"导入侧 == 源表直算"
- **类型**: 功能
- **风险**: 低
- **验证层级**: 异步集成
- **自动化**: 必须（用夹具，比对直查值）
- **最便宜的验证**: 对同一份夹具分别用 SQL 直算与导入后聚合，比对两者比例相等

### AC-010: CLI 入口可用（无需启动桌面端）

- **前置条件**: 位于 `feature-REQ-002/`
- **测试步骤**: 1. `cargo run --offline -- usage --help` 2. 用子命令完成一次导入 3. 用子命令查询会话级汇总
- **预期结果**:
  1. `ct usage` 具备**导入**与**查询**两个能力（子命令名由 Dev 定，但两类能力都必须有）
  2. 导入可指定源库路径（便于用合成夹具验证），默认指向真实 MCode 库
  3. 查询输出**只有 token 指标**，无任何金额字样
  4. 输出可供人工核对（JSON 或表格均可），退出码 0
- **类型**: 功能
- **风险**: 低
- **验证层级**: 快速门禁
- **自动化**: 必须（CLI 退出码 + 输出内容断言）
- **最便宜的验证**: `cargo run --offline -- usage --help` 退出码 0 且列出导入 / 查询子命令

### AC-011: 用量视图接入 UI

- **前置条件**: 聚合查询可用；前端 `npm install` 已执行
- **测试步骤**: 1. 打开用量视图 2. 切换会话 / 时间 / 模型维度 3. 查看缓存命中占比
- **预期结果**:
  1. 有会话级与全局两级视图
  2. 六类 token 分档堆叠可见
  3. 缓存命中占比**单独可见**（不可只藏在明细里）
  4. **界面上没有任何金额/价格字样**
  5. **不新增任何 npm 依赖** —— 图表用手写 SVG 实现
- **类型**: 功能
- **风险**: 中
- **验证层级**: E2E
- **自动化**: 部分（`npm run check` / `npm run build` 可自动化；视图内容人工验收）
- **最便宜的验证**:
  - `ui\package.json` 的 `dependencies` / `devDependencies` 与改动前**完全一致**（新增依赖即判不通过）
  - `npm run check` 与 `npm run build` 均通过
  - 文本断言：UI 文案中金额类关键词 0 命中（见 AC-004）

### AC-012: 上下文结构视图（slot token 占比 + budget 调整对比）

- **前置条件**: 本工具自身的 trace 数据可用
- **测试步骤**: 1. 跑一次带多 slot 的设计 2. 打开上下文用量视图 3. 改一个 slot 的 budget 再跑一次 4. 对比
- **预期结果**:
  1. slot 级 token 占比可见（复用 `assembler` 的 `token_estimate` 与 `budget`）
  2. budget 调整前后的 token 差异可见
  3. 与现有 Compare 模式衔接（`compare.rs` 的 `DiffSummary` 增加 token 维度对比）
- **类型**: 功能
- **风险**: 中
- **验证层级**: E2E
- **自动化**: 可选（对比表可由单测覆盖，视图人工验收）
- **最便宜的验证**: 两次运行的 slot token 对比表人工核对；`compare.rs` 的 `DiffSummary` 有 token 维度字段的单测

### AC-013: 旧 trace JSON 兼容（回归防线）

- **前置条件**: 位于 `feature-REQ-002/`
- **测试步骤**: 1. 取一条**改动前格式**的 `trace_json` 字面量 2. 反序列化 3. 断言关键字段齐全
- **预期结果**:
  1. 旧格式（`Step` 只有 `prompt_tokens` / `completion_tokens` / `total_tokens`）仍能反序列化成功
  2. 缺失的新字段为 `None`，**不报错**、**不填 0**
  3. 旧 run 的会话在 UI 历史面板中**仍能打开**
- **类型**: 功能
- **风险**: 中（`~/.ct/runs.db` 里已有历史 `trace_json`，打挂即等于历史会话不可读）
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**: 单测：内联一条旧格式 JSON 字符串，断言反序列化成功且新字段为 `None`
  （可复用 `store.rs:627` 里已有的那条旧格式 `trace_json` 字面量作为夹具原型）

---

## 门禁（Dev 自验 + QA 复验共用）

1. `cargo build --all-targets --offline` → **0 条告警**（用 AC-001 的计数命令，排除 cargo 汇总行）
2. `cargo test --offline` → **既有 84 条全绿 + 新增用例全绿**（`cargo test` 不输出单行总数，须按目标求和）
3. `cargo run --offline -- validate examples/weather-agent.yaml` → 退出码 0
4. 金额类关键词 0 命中（AC-004）
5. `ui\package.json` 依赖集合未变（AC-011）
6. 仓库零污染：无临时脚本、无夹具文件残留（夹具必须在 `%TEMP%` 或运行时生成并清理）

## 明确不在本需求范围

- **Continue 适配器** —— 单独排期（Continue 会话无 token 字段，只能 tiktoken 估算，与账单级数据混算会污染视图）
- **金额 / 成本 / 单价** —— 任何形式的折算，包括"等价 input token"
- **质量 / 收益度量**（Compare 的语义质量分）—— 另行排期
- **Claude Code / OpenCode / Windsurf 适配器** —— 本机无会话数据，暂不需要
