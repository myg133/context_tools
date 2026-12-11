# 状态：REQ-002

- **状态**: 进行中
- **更新者**: ba-mavis-20261211112500-c7f3
- **更新时间**: 2026-12-11 13:58

## 状态历史

| 时间 | 从 | 到 | 操作者 | 备注 |
|------|----|----|--------|------|
| 2026-12-11 11:38 | — | 草稿 | ba-mavis-20261211112500-c7f3 | 用户确认范围含"导入外部 agent 日志"；完成本机 agent 日志源勘察（MCode SQLite / Continue / Claude Code / OpenCode / Windsurf），产出需求 + 验收标准 + 设计概要 |
| 2026-12-11 11:45 | 草稿 | 草稿 | ba-mavis-20261211112500-c7f3 | 用户拍板口径：**只统计 token，不出金额**。移除单价表/计价/`cost_usd` 设计与全部金额 AC，需求改名为"token 用量分析"，补 AC-004（无金额字段） |
| 2026-12-11 13:55 | 草稿 | 已评审 | ba-mavis-20261211112500-c7f3 | 用户指令"推进评审后派 Dev 实现"视为评审授权。BA 复核草稿并**全量重测数据源与既有代码**（见下），补全 `demand.md` + `acceptance.md`（13 条 AC）+ 订正 `design-summary.md` 三处冲突 |
| 2026-12-11 13:55 | 已评审 | 已就绪 | ba-mavis-20261211112500-c7f3 | 评审结论：**可派单**。验收标准已可逐条机器验证（命令在本机 pwsh 实测可用），范围/口径/边界清晰，无阻塞项 |
| 2026-12-11 13:58 | 已就绪 | 进行中 | ba-mavis-20261211112500-c7f3 | 已认领并派单：worktree `feature-REQ-002`、分支 `feature/REQ-002`（基线 `develop@090409c`，即 REQ-001 合并后的 84 测试全绿基线）、manifest `feature-meta/manifest.json`（commit `2fff968`，由 aw 工具链生成）。派 Dev 实现 S1–S6（见 `design-summary.md` §8），范围以 `acceptance.md` 的 13 条 AC 为准 |

## 退回原因

（仅 `已退回` 时填写）

## 阻塞项

无。可派单。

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
