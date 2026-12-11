# 验收标准：Provider 配置（持久化配置文件 + UI 配置页面）

> 口径：本需求**不涉及金额**；凭据相关断言一律只验证"是否解析正确 / 是否泄漏"，
> **不得**在测试输出、日志、错误信息里出现真实 key 字符串。

**执行位置**：全部实现在 `feature-REQ-003/` worktree（分支 `feature/REQ-003`，基线 `develop@7b97a48`）。
下列命令默认在该 worktree 内执行。

**本机环境事实（BA 实测，2026-12-11 21:1x）**：

| 项 | 值 |
|---|---|
| shell | PowerShell 7（pwsh）；`Select-String` 多模式用数组 `-Pattern 'a','b'`，不要 `\|`；⚠ `-SimpleMatch` 与正则互斥 |
| Rust | cargo 1.96；**必须 `--offline`** |
| `toml` 依赖 | 离线缓存有 `toml-0.8.23.crate` / `0.9.12` / `1.1.2` → 可离线引入，**推荐 0.8** |
| `keyring` / `secrecy` | **不在缓存**，需联网 → 本需求不采用 |
| 配置文件目标路径 | `C:\Users\myg133\.ct\config.toml`（与 `runs.db` 同目录，**该目录当前只有 runs.db**） |
| 本机 env | `CT_BASE_URL` / `CT_API_KEY` / `CT_MODEL` **均未设置**；11434 端口**未监听**（无 Ollama） |
| 基线 | `develop@7b97a48`，**111** tests / 0 告警 |
| 前端 | node v22.22.2 / npm 12.0.1；`ui/node_modules` 已存在；`npm install` 需 `--replace-registry-host=always` |

---

### AC-001: 配置文件可读，缺省时零影响

- **前置条件**: 位于 `feature-REQ-003/`
- **测试步骤**:
  1. 在**不存在** `~/.ct/config.toml` 的状态下跑 `ct run`（或用临时 HOME 目录）
  2. 再放入一份合法配置，再跑
  3. 观察两次行为差异
- **预期结果**:
  1. **无配置文件**：base_url 回退 `http://localhost:11434/v1`、无 key、model 回退 design 的 `model:` ——
     **与当前行为逐字段一致**；**不报错、不自动创建空文件**
  2. **有配置文件**：选中 provider 的 base_url / key / model 生效
  3. 配置加载是**显式**的：能通过某种方式（日志/`--print-config` 调试输出或单测）看出"配置已加载/未加载"
- **类型**: 功能 | **风险**: 高（兼容性）
- **验证层级**: 快速门禁 | **自动化**: 必须
- **最便宜的验证**: 单测用两个临时目录（一个无配置、一个有配置）分别解析，断言解析结果字段值

### AC-002: 优先级 = 显式 CLI > 配置文件 > 环境变量 > 内置默认

- **前置条件**: 存在一份配置了 provider `A`（base_url = `http://cfg-a/v1`）的文件
- **测试步骤**: 构造四组输入，逐组断言最终生效的 base_url
  1. `--base-url http://cli/v1` + 配置文件 + env `CT_BASE_URL=http://env/v1`
  2. 无 CLI 参数 + 配置文件 + env `CT_BASE_URL=http://env/v1`
  3. 无 CLI 参数 + 无配置 + env `CT_BASE_URL=http://env/v1`
  4. 三者都没有
- **预期结果**:
  | 场景 | 生效值 |
  |---|---|
  | 1 | `http://cli/v1` |
  | 2 | `http://cfg-a/v1`（配置文件**赢过** env） |
  | 3 | `http://env/v1` |
  | 4 | `http://localhost:11434/v1` |
- **类型**: 功能 | **风险**: 高（现实现的 clap `env =` 无法区分 CLI 与 env，需重写解析链）
- **验证层级**: 快速门禁 | **自动化**: 必须
- **最便宜的验证**: 单测直接调用解析函数，传入四个来源的不同组合，断言返回值

### AC-003: api key 三种情形与互斥规则

- **前置条件**: 构造三个 provider
- **测试步骤**: 分别断言解析结果
  1. provider 只设 `api_key = "sk-plain"`
  2. provider 只设 `api_key_env = "TEST_CT_KEY"`，且该环境变量存在
  3. provider 两者都不设
  4. provider **同时**设 `api_key` 与 `api_key_env`
  5. provider 设 `api_key_env = "MISSING_VAR"`，该变量不存在
- **预期结果**:
  1. 解析出 `sk-plain`
  2. 解析出环境变量的值
  3. 解析出 `None`（无 key，合法，用于 Ollama）
  4. **配置错误**（明确指出该 provider 同时设置了两种，行为上不可判定哪个生效）
  5. **配置错误**，错误信息包含 provider 名与变量名 `MISSING_VAR`，**但不包含 key 内容**
- **类型**: 功能 | **风险**: 中
- **验证层级**: 快速门禁 | **自动化**: 必须
- **最便宜的验证**: 单测覆盖 5 种情形，第 4/5 断言 `Err` 且错误消息含关键字段名

### AC-004: 多 provider / 多模型建模正确

- **前置条件**: 一份含 **3 个 provider**（各带 2 个 model）的配置
- **测试步骤**:
  1. 断言 provider 数量与顺序
  2. 断言每个 provider 的 name / base_url / models
  3. 断言 `default_provider` 解析
  4. 制造 `name` 重复 → 断言配置错误
  5. `default_provider` 指向不存在的 provider → 断言配置错误
  6. 某 provider 无 `models`、无 `default_model` → 断言 model 回退到 design 的 `model:`
- **预期结果**:
  1–3 全部与文件内容一致，顺序保留（有序数组，不排序）
  4–5 明确报错并指明是哪个 name
  6 回退链正确（provider.default_model → models[0] → design.model → env → 报错）
- **类型**: 功能 | **风险**: 中
- **验证层级**: 快速门禁 | **自动化**: 必须
- **最便宜的验证**: 单测 + 一份 3 provider 的夹具 TOML

### AC-005: 配置文件损坏时友好报错（不 panic、不静默）

- **前置条件**: 三个损坏的夹具
- **测试步骤**: 分别加载
  1. 非法 TOML 语法（如缺 `]`）
  2. TOML 合法但缺必填字段（如 provider 无 `name`）
  3. 类型错误（`base_url = 123`）
- **预期结果**: 三种情况均返回 `Err`，错误信息包含**文件路径**，语法错误还应包含**行号**
- **反面要求（关键）**: **不得**出现以下任一行为 ——
  - panic / 进程退出
  - 静默把损坏配置当作空配置继续跑（这会让用户以为配置生效了）
  - 自动覆盖/清空用户的配置文件
- **类型**: 功能 | **风险**: 中 | **验证层级**: 快速门禁 | **自动化**: 必须
- **最便宜的验证**: 单测三个坏夹具，断言 `Err` 且消息含路径；并断言文件内容**未被修改**（读回比对）

### AC-006: 无配置时行为与当前完全一致（**向后兼容硬要求**）

- **前置条件**: 无 `~/.ct/config.toml`
- **测试步骤**:
  1. 跑既有 111 条测试
  2. `ct validate examples/weather-agent.yaml`
  3. `ct trace --design examples/weather-agent.yaml --turn "x" --history '[...]'`
  4. 启动 UI，看 Compose 是否仍可用（回退到手填框并提示未配置）
- **预期结果**:
  1. 111 条全绿，**一条不少、一条不弱化**
  2. 退出码 0
  3. 输出与改动前**逐字段一致**（可先存基线 JSON 再 diff）
  4. UI 不崩溃；未配置 provider 时给出明确提示且仍可手填运行
- **类型**: 功能 | **风险**: 高 | **验证层级**: 快速门禁 | **自动化**: 必须
- **最便宜的验证**: 在 `develop` 与分支上分别跑 trace 存 JSON，做 diff 为空

### AC-007: 保存配置是原子的且不破坏原文件

- **前置条件**: 已有一份合法配置文件
- **测试步骤**:
  1. 调用保存 API 写入新内容
  2. 断言写入结果
  3. 让保存过程**在校验阶段失败**（如 name 重复），断言原文件**逐字节未变**
- **预期结果**:
  1. 新内容正确落盘、可被重新解析（round-trip）
  2. 临时文件不残留（`config.toml.tmp*` 之类不应留下）
  3. 校验失败时**不写文件**，原文件内容与 mtime 均未变
- **类型**: 功能 | **风险**: 中（用户配置被写坏是严重体验问题）
- **验证层级**: 快速门禁 | **自动化**: 必须
- **最便宜的验证**: 单测：保存成功 → 重新读回断言相等；保存失败 → 读回原内容断言不变

### AC-008: UI Providers 页面可增删改并保存

- **前置条件**: 已启动桌面端
- **测试步骤**: 1. 新增 provider 2. 编辑字段 3. 添加/删除 model 行 4. 设默认 provider 5. 保存 6. 重启应用再看
- **预期结果**:
  1. 增删改均即时反映在列表/表单
  2. 保存后 `~/.ct/config.toml` 内容与之对应
  3. **重启应用后配置仍在**（这是本需求的核心诉求）
  4. 校验失败（name 重复 / URL 空）时给出**字段级**提示且不写文件
- **类型**: 功能 | **风险**: 中 | **验证层级**: E2E | **自动化**: 部分（可自动化：保存后读文件断言；人工：界面交互与重启）
- **最便宜的验证**: 手工操作 + `Get-Content ~/.ct/config.toml` 核对；重启一次确认持久化

### AC-009: 已保存的 key 不明文显示、不回填原文

- **前置条件**: 配置里有一个明文 key `sk-SECRET-should-not-leak`
- **测试步骤**: 1. 打开 Providers 页 2. 观察该 provider 的 key 字段显示 3. 不做修改直接保存
- **预期结果**:
  1. 界面**不显示**完整 key（掩码，如 `••••abcd` 或 `sk-…abcd`）
  2. 输入框未聚焦/未修改时**不回填**原文
  3. **不修改直接保存**，文件里的 key **保持原值不变**（不能被掩码字符串覆盖写回）
     ⚠ 这是最容易出的 bug：把 UI 的掩码值当成新 key 写回，等于把 key 毁了
- **类型**: 功能 | **风险**: 高（写坏用户 key）
- **验证层级**: E2E | **自动化**: 部分（"保存后文件 key 未变"可自动化）
- **最便宜的验证**: 单测：保存时 key 字段为"未修改"标记 → 断言写回值等于原值

### AC-010: 测试连接能区分四类结果

- **前置条件**: 四个 fixture（可用本地假端点或 mock）
- **测试步骤**: 对每种情况点"测试连接"
- **预期结果**: 四类结果**分别可辨**，不混为一谈 ——
  | 情形 | 期望提示 |
  |---|---|
  | 网络不通（连接拒绝/超时） | 连接失败 |
  | 鉴权失败 401/403 | 鉴权失败（key 无效） |
  | `/models` 端点不存在 404 | **无法通过 /models 验证**（≠ 配置错误） |
  | 200 | 连接成功（可列出 model 数量） |
- **反面要求**: 404 情形**不得**报成"配置错误"或"key 无效" —— 有些 OpenAI 兼容端点不实现 `/models`
- **类型**: 功能 | **风险**: 中 | **验证层级**: 快速门禁 | **自动化**: 必须（用本地假 HTTP 或 mock adapter）
- **最便宜的验证**: 单测对四种状态码断言返回的枚举变体

### AC-011: CLI 与 UI 共用同一份配置

- **前置条件**: 一份配置文件
- **测试步骤**:
  1. 用 UI 保存 provider `X`
  2. 用 CLI `ct run --provider X` 跑
  3. 反向：手改配置文件，重启 UI 看是否读到
- **预期结果**: 双向一致 —— UI 写的 CLI 能读，手改的 UI 能看到。**不存在两份配置源**
- **类型**: 功能 | **风险**: 中 | **验证层级**: 集成 | **自动化**: 部分
- **最便宜的验证**: UI 保存后 `Get-Content` 文件，再跑 CLI 断言读到同一 base_url

### AC-012: 密钥零泄漏（跨全部输出面）

- **前置条件**: 配置里放一个可识别的哨兵 key `sk-LEAKCANARY-12345`
- **测试步骤**: 逐个检查下列输出面是否出现该字符串
  1. `ct run` / `ct trace` 的 stdout 与 stderr
  2. `RUST_LOG=debug` / `trace` 级别的日志
  3. 错误信息（含故意触发的 401、连接失败、配置错误）
  4. `--help` 输出
  5. 写入 `~/.ct/runs.db` 的 `trace_json`
  6. UI 界面文本
- **预期结果**: **全部 0 命中**
- **类型**: 安全 | **风险**: 高 | **验证层级**: 快速门禁 | **自动化**: 必须
- **最便宜的验证**: 单测/脚本：捕获各输出字符串，断言不含哨兵值

---

## 门禁（Dev 自验 + QA 复验共用）

1. `cargo build --all-targets --offline` → **0 条告警**
   `... | Select-String -Pattern '^warning: ' | Where-Object { $_.Line -notmatch 'generated \d+ warning' } | Measure-Object`
2. `cargo test --offline` → **既有 111 条全绿 + 新增全绿**（按目标求和）
3. `cargo run --offline -- validate examples/weather-agent.yaml` → EXIT=0
4. `cargo check --offline --manifest-path ui/src-tauri/Cargo.toml` → EXIT=0、0 告警（**这一项本轮必须跑通**，上轮曾因缓存问题漏掉）
5. 前端 `npm run check` → 0 errors；`npm run build` → 成功
6. `ui/package.json` / `ui/package-lock.json` 依赖集合**未变**（新增依赖只允许是 Recipes 侧的 `toml`）
7. **无配置文件时行为不变**（AC-006 的验证）
8. **密钥零泄漏**（AC-012 的哨兵扫描）
9. 仓库零污染：无临时脚本/夹具残留；`~/.ct/config.toml` **不得**被提交进仓库
10. `Cargo.lock` 变更**仅**包含新增 `toml` 及其必要传递依赖，逐个列出

## 明确不在本需求范围

- 系统凭据管理器（keyring / Windows Credential Manager）—— crate 不在离线缓存，需联网
- 配置 schema 版本迁移
- provider 负载均衡 / 故障转移 / 并行请求
- REQ-002 用量统计按 provider 维度细分（后续可打通）
- 配置文件的加密存储
