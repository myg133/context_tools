# Context Tools — Agent Workspace 根容器

> **prompt / context 运行时调试器**（Rust 核心 + Tauri 2 / Svelte 5 桌面端 + `ct` CLI）
> 仓库地址：git@github.com:myg133/context_tools.git ｜ 当前产品版本：v0.6.0

本仓库采用 **Agent Workspace 工作流**：`workspace` 分支是仓库根容器，**所有 worktree 在仓库根平铺**（无中间目录层、无嵌套）。业务代码在 `code/`，需求在 `BA/`，部署配置在 `Deploy/`。

## 目录 ↔ 分支对应表

| 路径 | 分支 | 角色 | 说明 |
|------|------|------|------|
| `./` | `workspace` | **根容器** | **只跟踪 README.md + .gitignore**（双层防御） |
| `code/` | `develop` | CI 主工作区 | Rust 库 + `ct` CLI + Tauri 桌面端源码；`.gitignore` 由 develop 跟踪 |
| `BA/` | `demand` | BA Agent | 需求文档、验收标准、迭代计划、调度注册表；`.gitignore` 由 demand 跟踪 |
| `Deploy/` | `deploy` | Deploy Agent | 部署配置（只放配置，不做构建） |
| `feature-REQ-xxx/` | `feature/REQ-xxx` | Dev Agent | 单需求开发，按需创建，合并后回收 |
| `hotfix-xxx/` | `hotfix/xxx` | Dev Agent | 紧急修复，按需创建 |

`main` = 生产发布标记分支（当前指向 v0.6.0 的代码提交），`develop` = 日常集成分支，PR 目标为 `develop`。

**关于 `.gitignore`**：
- 仓库根 `.gitignore` 使用**双层防御**：`!README.md` + `!.gitignore` + `*` + `!*/`（白名单层）+ `/*/`（屏蔽所有第一层子目录）
- 即使误操作 `git add .`，`workspace` 分支也只会跟踪那 2 个元数据文件
- 其他 worktree 各自的 `.gitignore` 由对应工作分支管理，workspace 一概不管

## 快速上手

### 1. 克隆

```bash
git clone git@github.com:myg133/context_tools.git
cd context_tools          # 默认落在 workspace 主 worktree
```

### 2. 注册 worktree（已 clone 过 workspace 分支时）

```bash
git worktree add code develop
git worktree add BA demand
git worktree add Deploy deploy
```

### 3. 跑起来

```bash
cd code
cargo build
cargo test                # 84 个测试：lib 42 + assembler 11 + executor 12 + loop 7 + openai_compat 12
cargo run -- validate examples/weather-agent.yaml

cd ui && npm install && npm run tauri dev    # Tauri 2 + Svelte 5 桌面端
```

### 4. 接到需求后

在仓库根跑（用相对路径保持平铺）：

```bash
git worktree add feature-REQ-001 -b feature/REQ-001 develop
```

或在 `BA/` 里跑（`../` 回到仓库根）：

```bash
cd BA && git worktree add ../feature-REQ-001 -b feature/REQ-001 develop
```

### 5. 提交 PR

```bash
git commit -m "[Dev] {描述} (关联: REQ-xxx)"
git push -u origin feature/REQ-xxx
# 在 GitHub 创建 PR → develop
```

PR 合并后回收 worktree：在仓库根执行 `git worktree remove feature-REQ-001 && git branch -d feature/REQ-001`。

## 各角色 Agent 入口

- **BA Agent**（主 agent）→ `BA/`（`demand` 分支）：需求、验收标准、状态流转、REQ 编号认领
- **Dev Agent**（子 agent）→ `feature-REQ-xxx/`：实现 + 自验证 + 开 PR
- **QA Agent**（子 agent）→ Pre-merge 在 `feature-REQ-xxx/`，Post-merge 在 `code/` + staging
- **Deploy Agent**（子 agent）→ `Deploy/`：部署配置、发布、回滚
- **Explore Agent**（子 agent，只读）→ 任意目录

## 硬规则

- ❌ `workspace` 分支**只跟踪 `README.md` + `.gitignore`**（`git ls-files` 必须恰好 2 行）
- ✅ 根 `.gitignore` 使用双层防御（白名单层 + `/*/` 屏蔽第一层子目录）
- ❌ 不向 `workspace` 分支提交 PR；`workspace` 与 `develop`/`main` 不互相合并
- ❌ 不在仓库根加中间目录层（禁止 `workspaces/` `agents/` 等），不做 worktree 二级嵌套
- ✅ 各 worktree 自己的 `.gitignore` 由对应分支维护；`.local/` 为各 worktree 的本地暂存（不跟踪）
- ✅ `demand` 分支的 commit 必须携带 session ID：`[BA] {描述} [session: {id}]`
- ✅ 状态流转由 BA 独占写入：Dev / QA 不直接改 `status.md`
- ✅ BA 每次启动执行 workspace 巡检（`git ls-files` + `git worktree list`）

## 工具链

本机 Agent Workspace 工具（skill 目录：`C:\Users\myg133\.minimax\skills\agent-workspace\`，CLI + MCP：`C:\Users\myg133\.agents\skills\agent-workspace\scripts\aw.py`）：

```bash
python <skill>/scripts/aw.py verify          # 硬约束自检（根文件 / 拓扑 / 命名）
python <skill>/scripts/aw.py audit           # 只读巡检
python <skill>/scripts/aw.py claim next      # 认领下一个 REQ
python <skill>/scripts/aw.py msg report --subject "..." --body "..."   # BA 报备
```

规范文档（本仓库不含 skill 源码，需读本机 skill 目录）：
`C:\Users\myg133\.minimax\skills\agent-workspace\SKILL.md`（索引）→ `references/roles/<角色>.md` / `references/global/` / `references/lifecycle/`；
CLI 与 MCP 实现：`C:\Users\myg133\.agents\skills\agent-workspace\scripts\aw.py`。
