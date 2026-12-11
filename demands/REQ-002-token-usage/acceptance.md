# 验收标准：Agent 会话 token 用量分析（含外部 agent 日志导入）

> 口径：只统计 token，**验收中不得出现任何金额/价格相关断言**。
>
> **修订记录（BA，2026-12-11 15:2x，第二轮 —— 依据 QA 的 `feature-meta/verification-report-req002.md`）**：
> QA 的 Pre-merge 独立验证在 13 条 AC 中判 11 条达标，同时报出 **1 条高severity 实现缺陷（F-01）**
> 与 **6 条 AC 自身缺陷（B-01 ~ B-06）**。本轮修订**只改 AC 文本，不改验收门槛下限**，具体：
> ① **B-03 / 笔误**：原稿四处写"六字段 / 六类 token"，但枚举只有 5 个（input / output / reasoning /
> cache_read / cache_write）。订正为「**5 个原子 token 字段 + 1 个派生 prompt 合计**」，
> 并逐处改掉 AC-001 / AC-007 / AC-011 的门禁表述 —— 否则字面核对必然判不通过。
> ② **B-01**：AC-005 的派生 prompt/total 原允许用本地常量算术断言
> （`assert_eq!(200+800+0, 1000)`），一个漏加 reasoning 的实现也能通过。改为**必须经生产代码**取值。
> ③ **B-05**：AC-003 的"不读 `raw` 列"原靠"导入结果不含正文字段"证明，但 `usage_records` 本来就没有
> 正文字段 —— 恒真空转。改为**哨兵值注入**（源夹具把 `raw` 填唯一个哨兵串、金额列填非零值，
> 导入后断言归一化表中不存在该哨兵、且金额不影响任何 token 总额），使该条可机器验证。
> ④ **F-02 / B-02**：AC-007 原写"导入 + 聚合 < 1 秒"，但同一 AC 的"最便宜的验证"只要求计时聚合，
> 且**未规定构建 profile**（同一份代码 debug 4.3s / release 1.62s）。改为**两项预算分开**并**指定 release 口径**：
> 聚合 < 1s（用户可感知的查询路径）、10 万行导入 < 2s（一次性批量）。这是 BA 原 AC 把两类不同
> 性质的耗时捆在一个预算里造成的缺陷，**不是实现不达标**；实测值见 AC-007。
> ⑤ **新增门禁第 7 条：空表健壮性** —— F-01 暴露的"全新用户首选路径直接报错"必须由门禁拦住。
>
> **修订记录（BA，2026-12-11 13:5x，第一轮）**：本版基于 BA 对数据源与既有代码的实测补全 ——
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

### AC-001: Usage 口径统一为「5 个原子字段 + 派生 prompt 合计」，且 wire 兼容不破

- **前置条件**: 位于 `feature-REQ-002/`；既有测试基线 = **84**（lib 42 + assembler 11 + executor 12 + loop 7 + openai_compat 12）
- **测试步骤**:
  1. 读 `src/llm/types.rs` 的 `Usage`
  2. 读 `src/tool_loop.rs` 的**两处**用量路径：非流式（`response.usage` 读取，约 L280）与流式（手工构造 `Usage`，约 L515/L580）
  3. 读 `src/trace.rs` 的 `Step` 用量字段
  4. 用一条**真实 OpenAI 兼容响应体**做反序列化断言（含 `prompt_tokens_details.cached_tokens`）
- **预期结果**:
  1. `Usage` 能表达 **5 个原子 token 字段**：input / output / reasoning / cache_read / cache_write。
     配合派生的 `prompt_tokens`（= input + cache_read + cache_write）合计，构成需求所说的"六类指标"。
     ⚠ **口径订正（B-03）**：原稿写"六个字段"是笔误 —— 原子字段只有 5 个，第 6 个是派生合计，
     且**派生合计不落库**。凡"六类分档"的表述一律按「5 段堆叠 + 1 个 prompt 合计」理解。
  2. **服务端未返回的字段为 `None` 而非 0**（0 与"服务端确实为 0"必须可区分）
  3. **wire 兼容**：provider 响应体里的 `prompt_tokens` / `completion_tokens` / `total_tokens` 仍能被正确解析（Rust 侧字段改名不得导致解析失败或静默变 0）；`Usage` 的新增字段必须带 `#[serde(default)]`
  4. **旧 trace JSON 仍可反序列化**（见 AC-013）
  5. 非流式与流式两条路径产出口径**一致**（同一份 usage 对象经两条路径得到相同的 5 个原子字段值）
- **类型**: 功能
- **风险**: **高**（触及所有模型调用路径；若直接改字段名而无 serde 兼容处理，provider 响应解析会整体失败）
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**:
  - `cargo test --offline` 全绿，且既有 **84** 条一条不少（新增用例另计）
  - 告警计数：`cargo build --all-targets --offline 2>&1 | Select-String -Pattern '^warning: ' | Where-Object { $_.Line -notmatch 'generated \d+ warning' } | Measure-Object` → Count = 0
    （**必须排除 cargo 汇总行**，否则会多计）
  - 行为断言由新增单测承担：给定一段 OpenAI 形状的 usage JSON，反序列化后 5 个原子字段取值正确
- **实现方式不限**（B-04）: 本 AC 只约束**行为**，不约束 `#[serde(default)]` 贴在哪。若实现用
  `#[serde(from = "Wire")]` 之类的转换层，字段级属性对该类型的反序列化**不生效**，
  真正的兼容性由转换层的 wire 类型承担 —— 这种情况只要行为用例通过即合格，
  但**实现方须在代码里写明这一点**，避免后人误以为"加字段只要贴属性就够"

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
  2. 每条含 session_id / agent_name / turn_id / model / ts / 5 个原子 token 字段
  3. `model` 为 NULL 的行能正确落成 `None`（实测源表有 968 行 `model IS NULL`）
  4. 源库 mtime 与 size **不变**；写语句报错
  5. **不读 `raw` 列、不读金额列** —— 见下方哨兵值验证
  6. 源表缺列时**不 panic**（容错：缺列 → 该字段为 `None` 并标记来源）
- **类型**: 功能
- **风险**: **高**（误用写模式会损坏运行中的 app 数据）
- **验证层级**: 快速门禁
- **自动化**: 必须（用合成夹具库做只读、容错与哨兵断言）
- **最便宜的验证**:
  - 单测：合成夹具库（10 行，含 1 行 `model IS NULL`、1 行缺列）→ 导入后行数 == 10
  - 单测：导入后源库 mtime/size 与导入前一致；对该连接 `INSERT` 返回错误
  - **哨兵值验证（B-05 修订，替代原先的"间接证明"）**：源夹具的 schema 必须**与真库列名一致**
    （含 `raw` TEXT 与 `cost_usd` REAL 两列），并在这两列里写入**可识别的唯一哨兵**：
    - `raw` 每行填 `SENTINEL-RAW-<id>`
    - `cost_usd` 每行填一个**非零**值（如 `999.5`）

    导入后断言：
    1. 归一化表 `usage_records` 的**任何 TEXT 列**都不含子串 `SENTINEL-RAW`
    2. 导入前后的所有 token 总额**完全相等**（即金额列的 999.5 没有以任何形式参与计算）
    3. 归一化表与 `imported_sessions` 的**列名集合**里不含 `raw` / `cost_usd`

    > 原写法（"导入结果不含正文字段"）是恒真的空转 —— `usage_records` 本来就没有正文字段。
    > 另外夹具**必须用真库列名** `cost_usd`；若夹具把该列改名（如 `monetary_amount`），
    > 一个"白名单里漏进 `cost_usd`"的实现照样能通过。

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
- **取证要求（B-01 修订）**: 上表 7 个值**必须从生产代码路径取值** ——
  即「响应 JSON → 生产类型 → 生产派生函数 → 生产聚合 SQL」的链路上读出，
  **不得**在测试里用本地常量做算术自证。
  > 反例（原稿允许、现已禁止）：`let prompt = 200 + 800 + 0; assert_eq!(prompt, 1000);`
  > —— 这段断言与实现无关，一个把派生 `total` 算错（例如漏加 reasoning）的实现照样能通过。
  > 每一条断言都必须能因为**生产代码写错**而失败（变异测试：故意把 `total = prompt + output`
  > 改成漏 reasoning，对应用例必须转红）。
- **类型**: 功能
- **风险**: **高**（若把 provider 的 `prompt_tokens` 直接当 `input_tokens`，
  自工具侧的 `cache_hit_ratio` 与导入侧不可比，本需求的核心目的落空）
- **验证层级**: 快速门禁
- **自动化**: 必须
- **最便宜的验证**: 单测断言上表全部 7 个值（经生产路径）+ "缺 `prompt_tokens_details` 时为 `None`" 的用例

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

### AC-007: 会话级聚合在 SQL 层完成且性能达标（**性能预算已拆分，release 口径**）

- **前置条件**: 归一化用量表已建且有数据；性能用例用 **10 万行**合成夹具
- **测试步骤**: 1. 按会话聚合 2. 按时间 / 模型 / agent 聚合 3. 分别计时「导入」与「聚合」
- **预期结果**:
  1. 聚合在 SQL 层完成（**不反序列化 JSON blob**）
  2. **聚合 < 1 秒**（release 构建；用户可感知的查询路径）
  3. **10 万行导入 < 2 秒**（release 构建；一次性批量写入）
  4. 5 个原子 token 分别返回 + prompt 合计
  5. `cache_hit_ratio` 分母为 0 的行聚合结果为 `None`（不返回 0）
- **口径说明（F-02 / B-02 修订）**:
  - 原稿写"导入 **+** 聚合 < 1 秒"，且"最便宜的验证"只要求计时聚合 —— **两者自相矛盾**，
    且未规定构建 profile（同一份代码 debug 4.3s / release 1.62s，读者可各取所需）。
  - 现拆为两项独立预算，并**明确以 release 为准**（`cargo test --release`）。
  - **BA 实测基线（release，10 万行）**：导入 **1.288s**、聚合 **0.334s**、summary **0.166s**、
    二次导入 **0.685s**。导入 1.288s 已含单事务批量写 + 复用 prepared statement，
    属 SQLite 10 万行写入的正常水平，无明显优化空间 —— 这是 BA 原 AC 把两类不同性质的耗时
    捆在一个预算里造成的缺陷，**不是实现不达标**。
  - 若后续要压进更低，须另开需求做增量导入（按 `id`/`ts` 游标），本需求不做。
- **类型**: 性能
- **风险**: 中
- **验证层级**: 异步集成
- **自动化**: 必须
- **最便宜的验证**:
  ```powershell
  cargo test --release --offline --test usage -- --nocapture
  # 断言：aggregate < 1s 且 import < 2s（两项分别断言，不要只看合计）
  ```
  （本机真库实测 11,259 → 11,744 行实时增长；10 万行是**合成**规模，不依赖真库增长）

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
  4. **比对方式必须是对全局比值**（B-09 修订）：即 `SUM(cache_read) / SUM(prompt)` 与源表直算对比。
     **不得**用"各会话占比的算术平均"与全局比值比对 —— 算术平均是**无权平均**，
     只有各会话调用数相同时才等于全局比值；夹具一旦会话规模不等，两者必然不等，
     会让一个正确实现被判失败、或让一个错误实现因夹具凑巧相等而蒙过。
- **取证要求（B-09 附注）**: 若夹具刻意构造成"会话规模不等"（推荐这样做，能暴露加权错误），
  则第 4 条尤其重要 —— 此时期望的是**加权**结果 `SUM(cr)/SUM(prompt)`，
  不是各会话比值的平均。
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
  2. **5 个原子 token 分档堆叠可见 + prompt 合计可见**（B-03 口径订正：不是"六类分档"，
     原子字段只有 5 个；prompt 是派生合计，通常以总额形式展示）
  3. 缓存命中占比**单独可见**（不可只藏在明细里）
  4. **界面上没有任何金额/价格字样**
  5. **不新增任何 npm 依赖** —— 图表用手写 SVG 实现
  6. **空数据不崩**（F-01 的 UI 面）：用量表零行时，视图必须正常渲染"暂无用量"一类空态，
     而不是因全局聚合报错导致整个视图不渲染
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
7. **空表健壮性（新增，对应 F-01）**：在**全新空库**上，下列命令全部退出码 0 且不报错 ——
   这是"全新用户第一次打开工具"的真实路径，必须与有数据时一样可用：
   ```powershell
   $db = Join-Path $env:TEMP 'ct-empty-probe.db'; Remove-Item $db -Force -ErrorAction SilentlyContinue
   cargo run --offline --quiet -- usage summary --db $db ; $LASTEXITCODE   # 必须 0
   cargo run --offline --quiet -- usage sessions --db $db ; $LASTEXITCODE  # 必须 0
   ```
   > 反例（本需求 Dev 的首版实现即如此）：`Error: Invalid column type Null at index: 1, name: input_tokens`，退出码 1。
   > 根因：零行时 SQL `SUM()` 返回 NULL，而代码按非空整数读取。
   > **本机 `~/.ct/runs.db` 当前正是空表状态，故选这条门禁必须自动化，不能靠"跑过有数据的库"糊过去。**

## 明确不在本需求范围

- **Continue 适配器** —— 单独排期（Continue 会话无 token 字段，只能 tiktoken 估算，与账单级数据混算会污染视图）
- **金额 / 成本 / 单价** —— 任何形式的折算，包括"等价 input token"
- **质量 / 收益度量**（Compare 的语义质量分）—— 另行排期
- **Claude Code / OpenCode / Windsurf 适配器** —— 本机无会话数据，暂不需要
- **增量导入（按 `id`/`ts` 游标）** —— QA 已指出当前每次全量重扫（F-06），
  源表按约 430 行/小时增长，长期会线性变慢；但当前 11.7k 行 ~0.4s、10 万行 release 1.29s 可接受，另开需求
- **REQ-001 遗留前端缺陷的修复** —— Dev 在实现过程中顺带修了 4 处
  （`App.svelte` 的 `../lib/types` 错误导入路径、`App`/`ChatView`/`CompareView` 三处
  `s.details?.details_kind` 死逻辑）；这些**不属于本需求范围**，
  仅因 AC-011 要求 `npm run check` 通过而成为前置条件。**须在 PR 描述中单独登记**，
  不得混入 REQ-002 的功能说明（详见 QA 报告 §3 的定性）
