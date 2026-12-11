# 回收 / 巡检日志

格式：`{日期} | {对象} | {类型} | {详情} | {执行者}`

| 日期 | 对象 | 类型 | 详情 | 执行者 |
|------|------|------|------|--------|
| _（示例）2026-10-21 | workspace-audit | clean | 无违规 | ba-a1b2 |
| _（示例）2026-10-21 | REQ-001 | merged-cleanup | worktree + branch removed | dev-c3d4 |
| 2026-12-11 | repo-root | workspace-migrate | 单 main 裸仓库 → workspace 根容器；建 develop/demand/deploy + code/BA/Deploy worktree；main 未改动（仍指 v0.6.0 代码提交） | ba-mavis-20261211112500-c7f3 |
| 2026-12-11 | workspace-audit | clean | `git ls-files` 恰好 2 个文件（.gitignore + README.md）；worktree 全部平铺在仓库根下一层；无嵌套/中间层 | ba-mavis-20261211112500-c7f3 |
| 2026-12-11 | REQ-001 | merged-cleanup | PR #1 合并入 `develop`（merge commit `090409c`）后回收：worktree `feature-REQ-001` 移除（`aw claim release --remove-worktree`）、本地分支 `feature/REQ-001` 删除（was `ab4d72b`）、远端同名分支删除、aw 认领释放（claim list 已空）；worktree 剩 root/BA/code/Deploy 四项 | ba-mavis-20261211112500-c7f3 |
| 2026-12-11 | REQ-002 | merged-cleanup | PR #2 合并入 `develop`（merge commit `7b97a48`）后回收：worktree `feature-REQ-002` 移除（`aw claim release --remove-worktree`，目录已不存在）、本地分支 `feature/REQ-002` 删除（was `af683db`）、远端同名分支删除（首次 SSH 断连，重试成功）、`git remote prune origin` 清理陈旧引用、aw 认领释放（claim list 已空）；worktree 剩 root/BA/code/Deploy 四项，四个 worktree 全部 clean | ba-mavis-20261211112500-c7f3 |
| 2026-12-11 | workspace-audit | clean | 两次需求交付（REQ-001 / REQ-002）后复检：根容器仍恰好 2 个跟踪文件；无 feature worktree 残留；无 `%TEMP%` 夹具残留；无临时探针文件入库 | ba-mavis-20261211112500-c7f3 |

类型：`workspace-audit` / `merged-cleanup` / `cancelled` / `forced` / `violation-fixed`。
