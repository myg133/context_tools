# 状态：REQ-003

- **状态**: 进行中
- **更新者**: ba-mavis-20261211112500-c7f3
- **更新时间**: 2026-12-11 23:40

> **交接说明（2026-12-11 23:40）**：用户要求"这个改完后先停，后面有时间再协作完成"。
> 本需求停在 **进行中**，代码在 `feature/REQ-003`（已推 origin，HEAD `a9b0aac`），worktree 保留在
> `feature-REQ-003/`。**未开 PR、未合并 `develop`（仍为 `7b97a48`）、未动 `main`。**
> 下次接续从本文末尾「下次接续」一节开始。

## 状态历史

| 时间 | 从 | 到 | 操作者 | 备注 |
|------|----|----|--------|------|
| 2026-12-11 21:15 | — | 草稿 | ba-mavis-20261211112500-c7f3 | 用户提出"先补配置文件吧。UI 上也要加 provider 配置页面。注意需要考虑多 provider 和多模型的情况"。BA 已完成本机事实勘察（无配置文件、`~/.ct/` 只有 runs.db、clap `env=` 无法区分 CLI/env、`toml` 可离线引入而 `keyring` 不可）并通过问卷确认两个关键决策：**API key 明文 + 可引用环境变量**、**Compose 改下拉并保留临时覆盖**。产出 `demand.md` + `acceptance.md`（12 条 AC + 10 条门禁） |
| 2026-12-11 21:18 | 草稿 | 已评审 | ba-mavis-20261211112500-c7f3 | 评审结论：需求描述、优先级链（CLI > 配置 > env > 默认）、key 解析规则（明文/env 互斥）、多 provider 建模、向后兼容硬要求均已写死且可逐条验证；两处高风险点（无配置时行为不变、UI 掩码回填毁 key）已单列 AC-006 / AC-009 |
| 2026-12-11 21:18 | 已评审 | 已就绪 | ba-mavis-20261211112500-c7f3 | 具备派单条件：基线 `develop@7b97a48`（111 测试全绿）、依赖可行性已确认（`toml 0.8` 在离线缓存）、12 条 AC 均可机器或人工验证 |
| 2026-12-11 21:20 | 已就绪 | 进行中 | ba-mavis-20261211112500-c7f3 | 已认领并派单：worktree `feature-REQ-003`、分支 `feature/REQ-003`（基线 `develop@7b97a48`）、manifest 由 aw 生成（commit `50e9624`）。派 Dev 实现（12 条 AC） |
| 2026-12-11 22:35 | 进行中 | 待验证 | ba-mavis-20261211112500-c7f3 | Dev 首版交付（`56fe28c`）。BA 独立核实：`cargo build --locked` 0 告警、**142 测试全绿**（既有 111 + 新增 31）、`ui/src-tauri` `cargo check` **EXIT=0**（REQ-002 期间曾被跳过，本轮真正编译通过）、`--locked` 证明 Dev 手工恢复的 `Cargo.lock` 自洽。**BA 独立验证三项关键 AC**：AC-006 向后兼容（`ct trace` 在 develop 与分支上归一化时间戳后 **IDENTICAL**）、AC-012 密钥零泄漏（8 个输出面 + `runs.db` 全部 **0 命中**，对照组 1 命中证明扫描有效）、AC-009 掩码不回填（**变异测试**：让 `Keep` 丢弃凭据 → 对应用例立刻转红、其余 30 条照绿） |
| 2026-12-11 23:05 | 待验证 | 已退回 | ba-mavis-20261211112500-c7f3 | **用户真人复现高严重缺陷**：Providers 页两个「＋ 新增 provider」按钮点击完全无反应。BA 排除了 5 类常见原因（`loadError` 导致 disabled、覆盖层/`pointer-events`、`data-tauri-drag-region`、元素不可命中、编译/运行时错误），并发现 BA 自身的点击自动化在此环境被系统拦截（连点 Compose 标签也失败），故未能第一时间判定为产品缺陷。派回 Dev 带运行时诊断修复 |
| 2026-12-11 23:35 | 已退回 | 进行中 | ba-mavis-20261211112500-c7f3 | Dev 定位并修复（`b7edacf` + `a9b0aac`）。**根因**：`$effect` 调用的 `seed()` 内部读取响应式 `drafts`（`drafts.length > 0 ? drafts[0]._uid`），而 `seed()` 又写 `drafts` → 自失效死循环 → Svelte 抛 `effect_update_depth_exceeded` → 任何 state 变更都提交不到 DOM，表现为"点了没反应"。**这解释了全部矛盾现象**：DOM/事件层正常（disabled=false、tooltip 正常）、vite 纯前端不暴露（`invoke` 缺失 → `config` 为 null → effect 体不执行）。修复两处：`seed()` 改用局部 `const next` 不再读 `drafts`；`$effect` 加 `seededFrom` 身份守卫。**BA 独立复核**：0 告警、142 测试仍全绿、`npm run build` 成功、新增的无头 e2e **4 场景全过**（`itemsAfterAdd=1` / `formFields=5` / 掩码不回填 / `api_key={mode:"keep"}` / 重新读取生效）；**BA 变异验证**：把两处修复都回退成原 bug 版本 → e2e **立刻转红 Exit=1**，报错正是 `effect_update_depth_exceeded` 与 `a draft appeared — 0`，还原后转绿 —— 证明根因判断正确且该测试真有守护力 |

## 退回原因（历史留档，2026-12-11 23:05）

**用户真人复现（非自动化误报）**：Providers 页两个「＋ 新增 provider」按钮点击后完全无反应，
页面停留空态，列表与表单都不出现。

BA 已排除的原因（逐条有证据）：

| 排查项 | 结论 | 依据 |
|---|---|---|
| `loadError` 非空导致 `disabled` | 排除 | Tauri 渲染的是 `{:else if drafts.length === 0}` 分支（空态），不是 `{#if loadError}` 分支（"配置文件无法解析"）→ `loadError` 为 null |
| 覆盖层 / `pointer-events` | 排除 | 组件内无 `pointer-events`、无绝对定位覆盖层 |
| `data-tauri-drag-region` 吞点击 | 排除 | `App.svelte` / `ProvidersView.svelte` / `app.css` 全无该属性 |
| 元素不可命中 | 排除 | 悬停能显示 `title` tooltip |
| 编译 / 运行时错误 | 排除 | `npm run check` 0 errors、build 成功、启动日志无异常 |

**根因（Dev 实测确认，BA 已变异复核）**：seeding `$effect` 读取了它自己写入的响应式 `drafts`，
形成 `effect → seed() → 读 drafts → 写 drafts → effect` 的死循环，Svelte 抛
`effect_update_depth_exceeded`，导致 state 变更无法提交到 DOM。

## 阻塞项

**唯一的阻塞项已修复**（见上），但**仍有一项待人工确认**：

- **UI 持久化端到端**：`新增 → 保存 → 关闭应用 → 重启 → 配置仍在`。
  其中"写"（原子写 + 往返）由 `tests/provider_config.rs` 覆盖、"读"（UI 与 CLI 同一路径同一函数）
  由 `ct config show` 与 `ui_save_payload_is_readable_by_the_cli_resolver` 覆盖，
  但"重启后仍在"这一步**没有自动化**，BA 的点击自动化在本机被系统拦截，需用户手动点一次确认。

## 已决策事项（BA 记录）

| 决策 | 内容 | 决策者 |
|---|---|---|
| API key 存储 | 配置文件**同时支持** `api_key`（明文）与 `api_key_env`（引用环境变量名）；两者同时设置视为配置错误 | 用户（2026-12-11 问卷） |
| Compose 输入框 | 改为 provider / model **下拉**，**保留临时覆盖**（不写回配置） | 用户（2026-12-11 问卷） |
| 配置文件格式 | **TOML**，路径 `~/.ct/config.toml` | BA（Rust 工具惯例） |
| `toml` 版本 | **0.9.12**（而非 demand 里写的 0.8）。理由：`0.8.23` 要求 `toml_datetime ^0.6.11`，与 `ui/src-tauri/Cargo.lock` 里被 `proc-macro-crate 2.0.2` 精确钉死的 `toml_datetime =0.6.3` 冲突；`0.8.2` 不在离线缓存。`0.9.12` 是唯一能同时满足离线构建与门禁 4 的选择。API 用法一致 | Dev 上报，BA 接受 |
| CLI 与 UI | 共用同一份配置文件，不存在两份配置源 | BA |
| 优先级 | 显式 CLI 参数 > 配置文件 > 环境变量 > 内置默认 | BA（配置文件代表用户主动意图，应能覆盖全局 env） |
| 不采用 keyring | `keyring`/`secrecy` 不在离线缓存，需联网且本机走 ustc 镜像有失败风险；且用户已选明文方案 | BA（技术可行性 + 用户决策） |
| 同步严格性 | `api_key` 与 `api_key_env` 同时设置 → **报错**而非猜测 | BA（行为不可判定时，错误比猜测安全） |

## 备注

- 本需求直接来自 REQ-002 视觉验收时暴露的缺口：要验证 `extractFinalResponse` 与 Compare A/B
  需要真实 LLM，而当前配置无法持久化，每次重启都要重填。
- **向后兼容是最高风险项**：无配置文件时必须与当前行为逐字段一致，已单列为 AC-006 并进 10 条门禁。
- **UI 回填 key 是最容易写坏用户数据的地方**：掩码显示 + 未修改保存必须保持原值，已单列为 AC-009。
- 门禁 4 特别要求跑通 `ui/src-tauri` 的 `cargo check`——REQ-002 期间这项曾因本地缓存问题被跳过，
  本需求触及后端凭据传递，必须真正编译过。
- **`Cargo.lock` 是手工恢复的**：cargo 在添加依赖时连带升级了无关 crate（wasm-bindgen 家族等），
  Dev 逐项恢复原版本，`cargo build --locked` 通过证明自洽。**技术债**：今后若再改依赖，
  cargo 可能再次自动升级这些包，建议所有构建门禁统一带 `--locked`。
- **`CompareView.svelte:76` 有同类 `$effect` 反模式**（读自己写的 `leftDesignPath`），
  但有 `!leftDesignPath` 守卫只会多跑一轮即收敛、不会死循环，属既有代码，本次未动。

## 下次接续

1. **先做人工确认（唯一未验证项）**：`cd feature-REQ-003/ui && npm run tauri dev` →
   Providers → 「＋ 新增 provider」→ 填 name / base_url / model → 保存 →
   `Get-Content ~/.ct/config.toml` 核对 → **关掉应用重启** → 回 Providers 页看配置是否仍在。
2. 确认通过后：状态 → 已验证 → 开 PR 到 `develop`（PR 描述须说明 `toml 0.9` 偏离与 `Cargo.lock` 手工恢复）。
3. 合并后：`aw claim release REQ-003 --remove-worktree`、删本地/远端分支、记入 `cleanup-log.md`、状态 → 已完成。
4. 然后用户配一个真实 provider，把 REQ-002 遗留的三项未验证（`extractFinalResponse` 实际调用、
   Compare A/B token 维度、Chat 完整流程）一次性验掉。
