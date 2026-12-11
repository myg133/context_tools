# 需求：Provider 配置（持久化配置文件 + UI 配置页面）

- **需求编号**: REQ-003
- **优先级**: P1
- **状态**: 草稿
- **提出人**: 用户（2026-12-11："先补配置文件吧。UI上也要加 provider 配置页面。注意需要考虑多 provider 和多模型的情况。"）
- **来源**: REQ-002 补做视觉验收时暴露——要验 `extractFinalResponse` / Compare A/B 需要真实 LLM，
  而当前**没有任何配置文件**，UI 三个输入框不持久化，每次重启都要重填

## 需求描述

工具目前没有配置文件：`~/.ct/` 下只有 `runs.db`，代码里也没有任何 config 文件读取逻辑。
LLM 连接信息只有三个手填输入框（UI，`$state`，重启即丢）与 CLI 参数 / 环境变量（`CT_BASE_URL` 等）。

用户要的是：

1. **一份持久化配置文件**，CLI 与桌面端共用
2. **UI 上的 provider 配置页面**，能增删改并保存回文件
3. **支持多 provider 与多模型** —— 不是"一个 endpoint 三个字段"，而是"配若干个 provider，
   每个 provider 下挂若干 model，随时切换"

### 当前状态（BA 实测，2026-12-11）

| 事实 | 位置 | 影响 |
|---|---|---|
| `~/.ct/` 只有 `runs.db`，**无配置文件** | `dirs::home_dir()/.ct/` | 用户无处持久化配置 |
| UI 的 base url / api key / model 是 `$state` | `ui/src/App.svelte:41-42` 及运行区输入框 | **重启即丢**；apiKey 默认空串 |
| UI 的 api key placeholder 写 `(env CT_API_KEY)` | `App.svelte:485` | ⚠ **误导**：后端无 env fallback（见下） |
| 后端只接收前端传入的 `Option<String>` | `ui/src-tauri/src/commands.rs:112` `OpenAiAdapter::new(&config.base_url, config.api_key.clone())` | UI 留空 ≠ 读 env，而是**不带 Authorization 头** |
| CLI 用 clap 的 `env =` 绑定 | `src/main.rs:73-81` | CLI 侧**真读** `CT_BASE_URL` / `CT_API_KEY` / `CT_MODEL` |
| CLI 默认 `base_url` = `http://localhost:11434/v1` | `src/main.rs:73` | 指向 Ollama；本机 **11434 未监听** |
| design YAML 有 `model:` 字段 | `examples/weather-agent.yaml:2` | 作为 model 的最终 fallback |
| **依赖里没有 toml crate** | `Cargo.toml` 只有 `serde_yml` / `serde_json` | 需新增 `toml` 依赖 —— **离线缓存已有** `toml-0.8.23.crate`，可 `--offline` 构建 |
| 系统凭据管理器不可用 | `keyring` / `secrecy` **不在离线缓存**，需联网下载（本机走 ustc 镜像，有失败风险） | 故本需求**不采用** keyring，按用户决策走「明文 + 环境变量引用」 |

## 已决策事项（用户拍板，2026-12-11）

| 决策 | 内容 |
|---|---|
| **API key 存储** | 配置文件**同时支持两种**：`api_key`（明文）或 `api_key_env`（引用环境变量名）。见功能要求 3 的优先级与互斥规则 |
| **Compose 输入框** | 改成**下拉选择**（provider / model），**保留临时覆盖**（不写回配置） |
| 配置文件格式 | **TOML**（Rust 工具惯例；`toml 0.8` 可离线引入） |
| CLI 与 UI | **共用同一份配置文件** |

## 功能要求

### 1. 配置文件

- 位置：`~/.ct/config.toml`（`dirs::home_dir()/.ct/config.toml`，与 `runs.db` 同目录）
- 格式 TOML，结构：

```toml
# 默认使用哪个 provider（可选；缺省时取 providers 里的第一个）
default_provider = "deepseek"

[[providers]]
name         = "deepseek"                                  # 唯一标识，UI 里显示
base_url     = "https://api.deepseek.com/v1"
api_key      = "sk-..."                                    # 二选一：明文
# api_key_env = "DEEPSEEK_API_KEY"                         # 二选一：引用环境变量名
default_model = "deepseek-chat"
models        = ["deepseek-chat", "deepseek-reasoner"]

[[providers]]
name         = "ollama"
base_url     = "http://localhost:11434/v1"
default_model = "qwen2.5:7b"
models        = ["qwen2.5:7b", "llama3.1:8b"]
```

- **文件不存在 → 静默使用内置默认，行为与当前完全一致**（`http://localhost:11434/v1`、无 key）。
  不得报警、不得创建空文件（除非用户保存）。
- **文件存在但解析失败 → 友好错误**，指明文件路径与出错行/字段，**不得 panic、不得静默当作空配置**
  （静默吞会让人以为配置生效了，实际没生效）。

### 2. 多 provider / 多模型建模

- `providers` 是**有序数组**，每个 provider 有：`name`（唯一）、`base_url`、`api_key` 或 `api_key_env`、
  `default_model`（可选）、`models`（可选数组）
- `name` **必须唯一**，重复视为配置错误
- `models` 缺省或为空 → 该 provider 允许**自由输入** model（不强制从列表选）
- `default_model` 未设 → 取 `models[0]`；两者都没有 → 回退到 design YAML 的 `model:`
- `default_provider` 未设 → 取 `providers[0].name`；指向不存在的 provider → 配置错误

### 3. API key 解析规则（写死）

对**选中**的 provider，按下列顺序取 key：

1. 若设了 `api_key`（非空）→ 用它
2. 否则若设了 `api_key_env` → 读该名字的环境变量；**变量不存在或为空 → 明确的配置错误**
   （提示"provider X 的 api_key_env = Y，但环境变量 Y 未设置"）
3. 两者都没设 → 无 key（合法，用于 Ollama 这类不需要鉴权的 endpoint）

- `api_key` 与 `api_key_env` **同时设置 → 视为配置错误**（避免"以为在用环境变量，其实在用明文"）
  > 这是刻意的严格：两种都设时无法从行为上判断哪个生效，错误比猜测安全。

### 4. 优先级（写死，必须可验证）

**显式 CLI 参数 > 配置文件 > 环境变量 > 内置默认**

- 说明：配置文件代表用户主动写下的意图，应能覆盖"全局环境变量"；显式命令行参数最高。
- `model` 的最终 fallback 顺序：CLI `--model` > 配置文件（provider.default_model / models[0]）>
  env `CT_MODEL` > design YAML 的 `model:` > 报错
- UI 侧同一套规则（UI 的"临时覆盖"等价于"显式参数"，只作用于本次运行，不写回文件）。
- ⚠ 实现注意：现 `main.rs` 用 clap 的 `#[arg(env = ...)]` 直接绑定环境变量，
  **无法区分"用户显式传了 --base-url"与"env 给了"**。要实现本优先级，需改为
  `Option<T>` 不设 `env`，由代码按上述顺序解析（并保留 `--help` 里对 env 的说明）。

### 5. UI Providers 配置页面

- 新增标签页（与现有 5 个标签同级，命名建议 `Providers`）
- 左侧 provider 列表：显示 name + base_url 摘要；可新增 / 删除 / 选中
- 右侧编辑表单：`name`、`base_url`、key 模式（明文 / 环境变量名，二选一切换）、
  `models`（可增删的行）、`default_model`（下拉，来源是 models；models 为空则自由输入）
- 顶部或底部：默认 provider 选择
- **保存**按钮：写回 `~/.ct/config.toml`；写入前做完整性校验（name 唯一、URL 非空等），
  校验失败不写文件并给出字段级提示
- **测试连接**按钮：对选中 provider 发一个轻量请求验证可用性
  - 用 `GET {base_url}/models`（不消耗 completion token）
  - 该端点不可用时，明确显示"无法通过 /models 验证"，**不得**报成"配置错误"
  - 测试结果要区分：网络不通 / 鉴权失败（401/403）/ 端点不存在（404）/ 成功
- 页面上**不得明文显示已有 key**：已保存的 key 显示为掩码（如 `sk-…abcd` 或 `••••`），
  编辑时不回填原文；用户不修改则保持原值

### 6. Compose 视图改造

- 原三个手填框（base url / api key / model）改为：**provider 下拉 + model 下拉**
- 下拉数据来自配置文件；未配置任何 provider 时，回退到当前行为（手填框）并提示"未配置 provider"
- **保留临时覆盖**：可展开"高级"改写 base_url / key / model 的本次取值，
  不写回配置文件；界面需明确标示这是"仅本次生效"
- 选择 provider/model 后，运行按钮使用的就是该组合

### 7. CLI 共用配置

- `ct run` / `ct trace` 读同一份 `~/.ct/config.toml`
- 新增可选参数指定 provider / model（如 `--provider <name>`），优先级按功能要求 4
- 无配置文件时，CLI 行为与当前**完全一致**（默认 Ollama、env 变量仍生效）

### 8. 安全

- `~/.ct/config.toml` 在仓库外，**不得**进入版本控制
- 明文 key **绝不出现在**：日志、trace、错误信息、`--help`、CLI 输出、UI 明文展示
  （沿用现有 `NEVER logged` 约定，`main.rs:75`）
- 保存配置时的校验错误信息不得回显 key 内容

## 非功能要求

- **向后兼容（硬要求）**：无配置文件、无 provider 选择时，一切行为与当前完全一致。
  这是本需求最容易破坏的地方，需专门 AC 覆盖。
- **不破坏既有测试**：既有 **111** 条测试全绿。
- **新增依赖仅限 `toml 0.8`**（离线缓存已有）；前端**不新增 npm 依赖**。
- **写文件安全**：保存配置用"临时文件 + 原子替换"，避免写到一半断电损坏原文件。
- **错误可读**：配置文件解析错误必须给出行号或字段路径。
  Windows 路径的反斜杠在 TOML 里需转义，文档要标注（`base_url` 通常无此问题，但要在文档里提一句）。
- **门禁**：`cargo build --all-targets --offline` 零告警；`cargo test --offline` 全绿；
  `cargo run -- validate examples/weather-agent.yaml` 退出码 0。

## 不在本需求范围

- 系统凭据管理器（keyring）—— crate 不在离线缓存，且有失败风险；用户已选择明文 + env 引用
- 配置的版本迁移 / schema 升级机制（v1 先不做，结构简单）
- provider 的负载均衡 / 故障转移 / 多 provider 同时请求
- 用量（REQ-002）按 provider 维度细分统计 —— 两者可后续打通，本需求不做
