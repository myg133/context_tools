# REQ-001 测试用例：修正文档漂移与编译告警

> **类型**：用例设计（Pre-merge 前），非执行验证报告
> **需求**：REQ-001-doc-drift　**基线**：`develop@20be021`　**工作分支**：`feature/REQ-001`
> **设计者**：QA Agent　**设计日期**：2026-12-11　**最后复核**：2026-12-11（Dev `7e6890f` + BA `8a11b92` 之后）
> **被测对象**：文档产物（`README.md` / `DEVELOPMENT.md` / `Cargo.toml` / `ui/package.json`）+ 3 个 Rust 源文件的告警清理

---

## 0. 执行约定（先读这一节，否则命令会误判）

### 0.1 运行环境基线（实测确认）

| 项 | 实测值 | 说明 |
|----|--------|------|
| OS / Shell | win32 10.0.19045 / PowerShell 7.5.4 | 主 Shell 为 **pwsh**，非 bash |
| cargo / rustc | 1.96.0 / 1.96.0 | 满足 AC-005 前置条件 |
| grep | GNU grep 3.0 @ `D:\msys64\usr\bin\grep.exe` | MSYS2 版，**在 PATH 中** |
| bash | `D:\msys64\usr\bin\bash.exe` | 可选；**不保证所有模式都能在 pwsh 下正确转义**（见 0.3） |
| 网络 | 首次 `cargo build` 可能需要拉 crates.io 缓存 | **本机实测：非 `--offline` 构建会因网络失败**，`--offline` 稳定通过 |

### 0.2 被测代码树位置

Dev 的工作树在 `D:\MyCodes\Rust\context_tools\feature-REQ-001\`，**不是** `code/`。
`code/` 是 `develop` 分支的 CI 工作区。AC 原文写"位于 `code/`"，但**本轮验收必须对 `feature-REQ-001/` 执行**——否则验的是旧代码。

下文所有命令默认在**仓库根容器** `D:\MyCodes\Rust\context_tools` 下执行，并先切到被测工作树：

```powershell
Set-Location D:\MyCodes\Rust\context_tools\feature-REQ-001
```

### 0.3 ⚠ 关键陷阱：pwsh 下 grep 的模式转义

**本轮实测确认（Windows/pwsh + MSYS2 grep 3.0）**：

| 写法 | 结果 | 结论 |
|------|------|------|
| `grep -rn "E:\\\\Workspaces\|myg13"`（acceptance.md 原文） | **只命中 `myg13`，漏掉全部 `E:\Workspaces`** | ❌ **假通过**，不能直接用 |
| `grep -rnE 'E:\\Workspaces\|myg13'`（双反斜杠） | 命中 3 处 | ✅ 可用 |
| `grep -rnF -e 'E:\Workspaces' -e 'myg13'` | 命中 3 处 | ✅ **推荐**（无转义歧义） |

**根因**：pwsh 会把 `\|` 解释为管道操作符、把 `\\\\` 折叠掉，导致 pattern 实际到达 grep 时已变形；
而 bash 下同一命令正常。**结论：本文件统一使用 `-F`（固定字符串）或单引号 ERE 形式，不使用 acceptance.md 的原始字面量。**

另一个已确认的坑：pwsh 下 `'v?0\.[0-9]+\.[0-9]+'` 会被吞掉反斜杠，退化成 `.` 通配，
在 `context_window: 200000` 上产生 `"00000"` 假命中。**版本号正则一律用 `[.]` 代替 `\.`**。

### 0.4 ⚠ 关键陷阱：`cargo build` 的告警计数

`cargo build --all-targets` 输出中，**每条真实告警之外还有 2 行汇总行**：

```
warning: unused import: `futures::StreamExt`          ← 真实告警
warning: value assigned to `done` is never read        ← 真实告警
warning: value assigned to `done` is never read        ← 真实告警
warning: value assigned to `streaming_step` is never read  ← 真实告警
warning: `context-tools` (lib) generated 4 warnings       ← 汇总行
warning: `context-tools` (lib test) generated 4 warnings (4 duplicates)  ← 汇总行
```

基线实测：**`grep -c "^warning: "` = 6，而真实告警只有 4 条**。
AC-005 说"告警数为 0"——修完后两种口径都是 0，结论一致；但**中间态**（如剩 2 条）两种口径会给出 6 vs 2。
故本文件的告警断言**统一剔除汇总行**，只数真实诊断。

---

## 1. 用例总览

**用例总数：21**（自动化 18 / 人工 3）

| AC | 用例编号 | 条数 | 自动化 | 人工 |
|----|---------|------|--------|------|
| AC-001 | TC-001 ~ TC-005 | 5 | 5 | 0 |
| AC-002 | TC-006 ~ TC-009 | 4 | 4 | 0 |
| AC-003 | TC-010 ~ TC-012 | 3 | 1 | 2 |
| AC-004 | TC-013 ~ TC-016 | 4 | 3 | 1 |
| AC-005 | TC-017 ~ TC-019 | 3 | 3 | 0 |
| 回归 | TC-020 ~ TC-021 | 2 | 2 | 0 |
| **合计** | | **21** | **18** | **3** |

### AC → 用例覆盖对照表

| AC | 验收要点 | 用例编号 |
|----|---------|---------|
| AC-001 | README `⏳` 数量为 0 | TC-001 |
| AC-001 | 测试数表述为 82 | TC-002 |
| AC-001 | 口径完整（lib 40 / assembler 11 / executor 12 / loop 7 / openai_compat 12） | TC-003 |
| AC-001 | 口径与 `cargo test` 实测逐项吻合 | TC-004 |
| AC-001 | 5 个功能项标记为 ✅ | TC-005 |
| AC-002 | `Cargo.toml` = 0.6.0 | TC-006 |
| AC-002 | `ui/package.json` = 0.6.0 | TC-006 |
| AC-002 | `ui/src-tauri/Cargo.toml` = 0.6.0 | TC-006 |
| AC-002 | `ui/src-tauri/tauri.conf.json` = 0.6.0 | TC-006 |
| AC-002 | README / DEVELOPMENT.md 版本表述 = 0.6.0 | TC-007 |
| AC-002 | 4 处版本号互不矛盾（无 0.1.0–0.5.0 残留） | TC-008 |
| AC-002 | `Cargo.lock` 与 `Cargo.toml` 同步 | TC-009 |
| AC-003 | 失效路径命中数为 0 | TC-010 |
| AC-003 | §8 构建命令以 `code/` 为基准 | TC-011 |
| AC-003 | §9 不再指向已不存在的用户 profile 文件 | TC-012 |
| AC-004 | `fixed`/`rolling` 标注为真实实现 | TC-013 |
| AC-004 | `priority`/`summary` 标注为 stub | TC-014 |
| AC-004 | 文档 stub 描述与 `assembler.rs` 提示串逐条对应 | TC-015 |
| AC-004 | 示例设计所用 stub 策略有显式标注 | TC-016 |
| AC-005 | `cargo build --all-targets` 真实告警数 = 0 | TC-017 |
| AC-005 | `cargo test` = 82 passed / 0 failed | TC-018 |
| AC-005 | `src/llm/sse.rs` 7 个既有 SSE 单测仍通过 | TC-019 |
| 回归 | 文档改动不得引入运行时行为变化 | TC-020 |
| 回归 | `src` 改动仅为告警清理 | TC-021 |

---

## 2. 用例明细

### AC-001　README 状态与实现一致

#### TC-001　README 中 `⏳` 待办标记数为 0

| 项 | 值 |
|----|----|
| 关联 AC | AC-001 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：已 `Set-Location D:\MyCodes\Rust\context_tools\feature-REQ-001`

**最便宜的验证**（单条命令，几百毫秒）：
```powershell
$grep = 'D:\msys64\usr\bin\grep.exe'
& $grep -o '⏳' README.md | Measure-Object -Line | Select-Object -ExpandProperty Lines
```

**测试步骤**
1. 在被测工作树根目录执行上面的命令。
2. 记录输出的数字。

**预期结果**
- 输出 **0**（即 README 全文不含 `⏳` 字符）。
- 退出码语义：`grep -o` 无匹配时无输出，`Measure-Object -Line` 计数为 0。

**判定依据**：`acceptance.md` AC-001 明文要求"`grep -c "⏳" README.md` 应为 0"。
**注意**：基线实测为 **5** 处（README.md:30-34，"What's next (next iteration)" 段），Dev 改后实测为 **0**。

**设计说明（为何用 `-o` 而不是 `-c`）**
`grep -c` 统计的是**命中行数**，`grep -o | Measure-Object` 统计的是**出现次数**。
本例两者恰好都应为 0，故 `-c` 也可用；但若后续文档出现"同一行内 2 个 `⏳`"，`-c` 会少报。
统一用 `-o` 口径更稳。

---

#### TC-002　README 测试数表述为 82

| 项 | 值 |
|----|----|
| 关联 AC | AC-001 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**：
```powershell
& $grep -nE '^\- .*\*\*[0-9]+ tests?\*\*' README.md
```

**测试步骤**
1. 执行上面的命令，抓取输出行。
2. 从行中提取 `**N tests**` 的 N。

**预期结果**
- 恰好命中 **1 行**（README 的状态列表中那一行）。
- 提取出的 N **= 82**。

**判定依据**：AC-001 预期结果"测试数写 82"。
**实测**：
- 基线：README.md:27 为 `✅ **53 tests** — assembler (11) + executor integration (12) + executor unit (13) + openai_compat (12) + loop (5)`
- 改后：README.md:32 为 `✅ **82 tests** — lib unit (40) + assembler (11) + executor (12) + loop (7) + openai_compat (12)`

**注意**：正则用 `\*\*[0-9]+ tests?\*\*` 锁定粗体包裹的数字，避免误命中正文里的其他数字。
`tests?` 兼容单复数写法。

---

#### TC-003　README 测试数口径完整（5 个分项 + 数值）

| 项 | 值 |
|----|----|
| 关联 AC | AC-001 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**：
```powershell
$line = & $grep -nE '^\- .*\*\*82 tests?\*\*' README.md
if (-not $line) { Write-Error 'FAIL: 未找到 **82 tests** 行'; exit 1 }
$missing = @()
foreach ($pair in @(@('lib',40),@('assembler',11),@('executor',12),@('loop',7),@('openai_compat',12))) {
  $name = $pair[0]; $num = $pair[1]
  if ($line -notmatch ("(?i)" + [regex]::Escape($name) + "[^\r\n]{0,20}\(" + $num + "\)")) { $missing += "$name($num)" }
}
if ($missing) { Write-Error ("FAIL 口径缺失: " + ($missing -join ', ')) } else { Write-Output 'PASS 口径完整' }
```

**测试步骤**
1. 执行上面的脚本。
2. 检查是否输出 `PASS 口径完整`。

**预期结果**
- 输出 `PASS 口径完整`，无 FAIL。
- 即 README 的 82 tests 行内同时出现：`lib`→40、`assembler`→11、`executor`→12、`loop`→7、`openai_compat`→12。

**判定依据**：AC-001 预期结果"标注口径（lib 40 + assembler 11 + executor 12 + loop 7 + openai_compat 12）"。

**已知陷阱（务必注意）**
基线 README 的口径是 `executor integration (12) + executor unit (13)`，合计 53。
AC 要求的新口径是 `executor (12)` 单项 + `lib (40)`。
**"executor" 在新旧两套口径里含义不同**（新口径把 executor unit 的 13 个单测并入 lib 40）。
因此断言必须**锁定 5 个分项名与数值的配对**，不能只 grep 数字，否则会把旧口径的 `executor integration (12)` 误判为通过。

---

#### TC-004　README 口径与 `cargo test` 实测逐项吻合

| 项 | 值 |
|----|----|
| 关联 AC | AC-001 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 异步集成 |
| 自动化 | ✅ 必须 |

**前置条件**：Rust 工具链可用；依赖已缓存（否则加 `--offline`）。

**最便宜的验证**：
```powershell
$env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'ct-req001-verify'
$out = & cargo test --offline 2>&1 | Out-String
$counts = @{}; $cur = ''
foreach ($l in ($out -split "`r?`n")) {
  if ($l -match 'Running unittests\s+src\\lib\.rs')            { $cur = 'lib' }
  elseif ($l -match 'Running tests\\(\w+)\.rs')                { $cur = $Matches[1] }
  elseif ($l -match 'test result: ok\. (\d+) passed')          { $counts[$cur] = [int]$Matches[1] }
}
$expect = @{ lib=40; assembler=11; executor=12; loop=7; openai_compat=12 }
foreach ($k in 'lib','assembler','executor','loop','openai_compat') {
  $ok = ($counts[$k] -eq $expect[$k])
  "{0,-14} actual={1,-4} expect={2,-4} {3}" -f $k, $counts[$k], $expect[$k], $(if($ok){'OK'}else{'MISMATCH'})
}
"sum = " + (($counts.Values | Measure-Object -Sum).Sum) + " (expect 82)"
```

**测试步骤**
1. 执行上面的脚本（首次需编译，约 1-2 分钟）。
2. 逐行核对 5 个分项与总数。

**预期结果**
- 5 行全部 `OK`：`lib=40 assembler=11 executor=12 loop=7 openai_compat=12`。
- `sum = 82`。

**判定依据**：AC-001 要求"测试数写 82 且标注口径"。只查文档不查实际，**无法证明口径正确**——口径必须与真实测试数一致。

**实测基线**（`develop@20be021`）：40 / 0 / 11 / 12 / 7 / 12 / 0，分项合计恰为 82，与 AC-001 口径完全吻合。
`cargo test` 实际输出 **7 行** `test result:`（含 `src/main.rs` 的 0 个与 Doc-tests 的 0 个），**不存在单独一行写着 "82 passed"**——必须求和。

---

#### TC-005　5 个历史 ⏳ 功能项均标记为 ✅

| 项 | 值 |
|----|----|
| 关联 AC | AC-001 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 中** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**：
```powershell
foreach ($kw in @('tokeniz','SSE','REPL','SQLite','Compare')) {
  $n = & $grep -cE "^.*✅.*$kw" README.md
  "{0,-10} lines-with-check={1} {2}" -f $kw, $n, $(if($n -ge 1){'OK'}else{'MISSING'})
}
```

**测试步骤**
1. 执行上面的命令。
2. 检查 5 行是否全部 `OK`。

**预期结果**
- 5 个关键字各至少命中 **1 行**，且该行同时含 `✅`：
  `tokeniz` / `SSE` / `REPL` / `SQLite` / `Compare`。

**判定依据**：AC-001 预期结果"tiktoken 分词、SSE 流式、多轮 REPL、SQLite 持久化、A/B 对比 5 项均为 ✅"。

**实测（改后 README）**
```
tokeniz    lines-with-check=1 OK   ← README.md:26 Real tokenization
SSE        lines-with-check=1 OK   ← README.md:27 Streaming responses (SSE)
REPL       lines-with-check=1 OK   ← README.md:28 Multi-turn driver (REPL)
SQLite     lines-with-check=2 OK   ← README.md:28 + README.md:29（同一能力被两行提及）
Compare    lines-with-check=1 OK   ← README.md:30 Compare mode (A/B)
```

**设计说明（为何用 `-ge 1` 而非 `-eq 1`）**
实测 `SQLite` 命中 **2 行**：README.md:28（Multi-turn driver 用 SQLite 存储）和 README.md:29（Trace persistence）。
AC-001 要求的是"5 个功能项被标记为 ✅"，**不是"每个关键字只出现一次"**。
若写成 `-eq 1`，`SQLite` 会被误判为 FAIL。这类"存在性"断言一律用 `-ge 1`。

---

### AC-002　版本号单一化

#### TC-006　4 处版本声明均为 0.6.0

| 项 | 值 |
|----|----|
| 关联 AC | AC-002 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 中** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**（覆盖 BA 扩充后的 AC-002 全部 4 个文件）：
```powershell
& $grep -nE '^version = "0[.]6[.]0"$' Cargo.toml
& $grep -nE '"version"[ ]*:[ ]*"0[.]6[.]0"' ui/package.json
& $grep -nE '^version = "0[.]6[.]0"$' ui/src-tauri/Cargo.toml
& $grep -nE '"version"[ ]*:[ ]*"0[.]6[.]0"' ui/src-tauri/tauri.conf.json
```

**测试步骤**
1. 执行上面 4 条命令。
2. 检查每条**各命中恰好 1 行**，且行内容为对应文件的 `0.6.0`。

**预期结果**
- 4 条命令**各命中恰好 1 行**：
  | 文件 | 实测命中位置 |
  |------|------------|
  | `Cargo.toml` | 第 3 行 `version = "0.6.0"` |
  | `ui/package.json` | `"version": "0.6.0",` |
  | `ui/src-tauri/Cargo.toml` | `version = "0.6.0"` |
  | `ui/src-tauri/tauri.conf.json` | `"version": "0.6.0",` |

**判定依据**：AC-002 预期结果"全部为 `0.6.0`"。
**注**：AC-002 已由 BA 在 commit `8a11b92` 扩充为 4 个文件
（根 `Cargo.toml`、`ui/package.json`、`ui/src-tauri/Cargo.toml`、`ui/src-tauri/tauri.conf.json`），
并明确"`tauri.conf.json` 是 Tauri v2 取版本的实际来源，优先于 crate 版本"。
本用例按扩充后的范围执行。

**基线实测（设计期）**：`Cargo.toml:3` 与 `ui/package.json:4` 均为 `0.1.0`，
`ui/src-tauri/Cargo.toml:3` 与 `ui/src-tauri/tauri.conf.json:4` 亦为 `0.1.0`——即 4 处全部分裂。

**实测基线**：两处均为 `0.1.0`（`Cargo.toml:3`、`ui/package.json:4`），与 demand.md 描述的"版本号分裂"一致。
改后实测：`Cargo.toml` 与 `ui/package.json` 均已是 `0.6.0`。

**注意**：正则中的点用 `[.]` 而非 `\.`——**pwsh 下 `\.` 会被吞掉**，退化成通配符后
`^version = "0.6.0"$` 仍会误命中 `"0.6x0"` 之类的行。用 `[.]` 杜绝此风险（已在 0.3 节实测确认）。

---

#### TC-007　README 与 DEVELOPMENT.md 的版本表述为 0.6.0

| 项 | 值 |
|----|----|
| 关联 AC | AC-002 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P1 / 中** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**：
```powershell
& $grep -nE 'v?0[.]6[.]0' README.md
& $grep -nE 'v?0[.]6[.]0' DEVELOPMENT.md | Select-Object -First 5
```

**测试步骤**
1. 执行上面的命令。
2. 检查 README 至少 1 处、DEVELOPMENT.md 至少 1 处提到 `0.6.0`。

**预期结果**
- README 命中 ≥ 1 行，且该行是**当前产品版本**的表述（不是历史 changelog 行）。
- DEVELOPMENT.md 命中 ≥ 1 行，同样须为**当前版本**表述。
- **README 基线不含任何版本号**（实测：`grep -oE 'v?0[.][0-9]+[.][0-9]+' README.md` 基线只匹配到 `context_window: 200000` 的误命中，README 本身无版本串），因此改后 README **必须新增**版本标注才算通过。改后实测 README.md:11 为 `**v0.6.0** — the vertical slice is **end-to-end working**.`

**判定依据**：AC-002 步骤 3"读 README/DEVELOPMENT 中的版本表述"。

---

#### TC-008　4 处版本号互不矛盾

| 项 | 值 |
|----|----|
| 关联 AC | AC-002 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 中** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**：
```powershell
& $grep -rnF -e '0.1.0' -e '0.2.0' -e '0.3.0' -e '0.4.0' -e '0.5.0' Cargo.toml ui/package.json README.md
```

**测试步骤**
1. 执行上面的命令。
2. 检查输出为空。

**预期结果**
- **无任何输出**（`Cargo.toml` / `ui/package.json` / `README.md` 三者中不出现 0.1.0–0.5.0 的版本声明）。
- 退出码 1（无匹配）。

**判定依据**：AC-002"版本号单一化"。

**实测（改后）**：三文件均无 0.1.0–0.5.0 残留。
基线实测 `Cargo.toml:3` 与 `ui/package.json:4` 均为 `0.1.0`。

**⚠ 范围（关联 B-3，已由 BA 正式扩充）**：Dev 追加提交 `7e6890f` 已把 `ui/src-tauri/Cargo.toml` 与
`ui/src-tauri/tauri.conf.json` 也统一到 `0.6.0`；BA 随后在 commit `8a11b92` 正式把 AC-002
扩充到这 4 个版本文件。故本用例断言范围取 **5 个文件**（4 个版本声明位 + README）：
```powershell
& $grep -rnF -e '0.1.0' -e '0.2.0' -e '0.3.0' -e '0.4.0' -e '0.5.0' `
  Cargo.toml ui/package.json ui/src-tauri/Cargo.toml ui/src-tauri/tauri.conf.json README.md
```
实测（提交后）**退出码 1（无输出）** ✅。
注意 `Cargo.lock` / `ui/src-tauri/Cargo.lock` **不在此断言范围内**——
它们的 `version` 字段描述的是依赖包版本（本机实测 `Cargo.lock` 首个匹配是 `0.8.12`），
只有 `name = "context-tools"` / `name = "context-tools-ui"` 那两条属于本项目的版本声明，由 TC-009 单独校验。

**为何不做成"全仓 4 个文件都 grep"**：DEVELOPMENT.md 里有大量**合法的历史版本标记**
（实测：`v0.2.0`×2、`v0.3.0`×2、`v0.4.0`×2、`v0.5.0`×2，均为 "Done (v0.x.0)" 里程碑回溯）。
这些**不是**版本分裂，不应被改。把它们纳入断言会逼 Dev 去篡改历史记录。
因此本用例只对 3 个"当前版本声明位"做矛盾检测。

---

#### TC-009　`Cargo.lock` 与 `Cargo.toml` 版本同步

| 项 | 值 |
|----|----|
| 关联 AC | AC-002 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P1 / 低** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**：
```powershell
& $grep -A 1 'name = "context-tools"' Cargo.lock | Select-String 'version'
```

**测试步骤**
1. 执行上面的命令。
2. 读出 `version` 值。

**预期结果**
- `Cargo.lock` 中 `name = "context-tools"` 条目的 version 为 **0.6.0**。
- 执行 `git status --short Cargo.lock` 后，`Cargo.lock` 与 `Cargo.toml` **不应出现"一个改了一个没改"**的状态。

**判定依据**：AC-002"版本号单一化"的完整性。`Cargo.lock` 是**受版本控制的跟踪文件**（实测 `git ls-files --error-unmatch Cargo.lock` 成功），
不改会导致 CI 的 `--locked` 构建失败。

**实测（改后）**：`Cargo.lock:257` 已是 `version = "0.6.0"`；`git status --short Cargo.lock` 显示 ` M Cargo.lock`（与 `Cargo.toml` 同批修改）。

**盲区提示**：`ui/src-tauri/Cargo.lock`（Tauri 子 crate，独立 workspace）**不在** `cargo build --all-targets` 的覆盖范围内，
实测其内 `context-tools-ui` 版本仍为 `0.1.0`。**这属于 AC-002 未覆盖的版本面**，见第 4 节盲区 B-3。

---

### AC-003　路径引用有效

#### TC-010　失效路径命中数为 0

| 项 | 值 |
|----|----|
| 关联 AC | AC-003 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**（**不**使用 acceptance.md 的原始字面量，原因见 0.3）：
```powershell
& $grep -rnF -e 'E:\Workspaces' -e 'myg13' README.md DEVELOPMENT.md
```

**测试步骤**
1. 执行上面的命令。
2. 检查**无任何输出**且退出码为 1。

**预期结果**
- 无输出，退出码 **1**（grep 未找到匹配）。

**判定依据**：AC-003"无失效路径"。

**实测**
- 基线（改前）命中 **3 处**：
  ```
  DEVELOPMENT.md:359: From the workspace root `E:\Workspaces\context_tools`:
  DEVELOPMENT.md:386: - **User profile**: `C:\Users\myg13\.mavis\memory\user.md` ...
  DEVELOPMENT.md:387: - **Project workspace**: `E:\Workspaces\context_tools\`
  ```
  README.md 基线**无**命中。
- 改后实测：命中 **0 处**。

**⚠ 必须避开的写法**
```powershell
# ❌ 不要这样用（acceptance.md:31 的原始字面量）
& $grep -rn "E:\\\\Workspaces\|myg13" README.md DEVELOPMENT.md
```
pwsh 下实测**只命中 `myg13` 一处，漏掉全部 3 处 `E:\Workspaces`**——会产生**假通过**：
文档里 `E:\Workspaces` 还在，命令却只报 1 处，看起来"接近干净"。
**本用例一律用 `-F` + 多 `-e` 形式。**

---

#### TC-011　DEVELOPMENT.md §8 构建命令以 `code/` 为基准

| 项 | 值 |
|----|----|
| 关联 AC | AC-003 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P1 / 中** |
| 验证层级 | **手工验证** |
| 自动化 | ⚠️ 可半自动（存在性可查，语义需人工） |

**前置条件**：同上。

**最便宜的验证**（半自动部分）：
```powershell
& $grep -n -A 20 '^## 8[.]' DEVELOPMENT.md
```

**测试步骤（人工核对）**
1. 打开 `DEVELOPMENT.md`，定位 `## 8. Build & Test Commands`（实测改后位于 **373 行**）。
2. 读第 375–378 行的引导语，确认其声明"命令以**持有 Cargo.toml 的仓库根**为基准"，
   且明确"在 agent workspace 中即 `code/`"。
3. 读代码块（实测 380–395 行），确认：
   - 代码块内含 `cd code`（实测 382 行）；
   - 其后所有 cargo / npm 命令均为**相对路径**，无 `E:\` / `C:\` 绝对路径；
   - `cd ui` 之类的相对跳转与新基准自洽。

**预期结果**
- §8 引导语指明基准为 `code/`（或等价表述"持有 Cargo.toml 的目录"）。
- 代码块以 `cd code` 开头，后续命令全部相对。
- §8 全文**无**任何盘符绝对路径（`[A-Za-z]:\\`）。

**判定依据**：AC-003 预期结果"构建命令以仓库根相对路径表述（`cd code` 后执行）"。

**实测（改后）**：§8 引导语为
> "All commands below run from the **repository root** — the directory that holds `Cargo.toml`. Inside the agent workspace that is `code/`..."

代码块首行为 `# From the workspace root` + `cd code`。✅

**为何不能纯自动化**：AC 要求的是"**语义上**以 `code/` 为基准"。
`grep -c 'cd code'` 只能证明出现过这个字符串，无法证明
(a) 引导语与代码块自洽、(b) 其余命令确实相对于该基准、(c) 没有残留绝对路径。
故定为人工验证，但把"找哪一段"写死，降低人工成本。

**半自动补强**（可选）：在 §8 范围内断言无盘符路径
```powershell
$sec8 = (& $grep -n -A 25 '^## 8[.]' DEVELOPMENT.md) -join "`n"
if ($sec8 -match '[A-Za-z]:\\') { Write-Error 'FAIL: §8 仍有绝对路径' } else { Write-Output 'PASS: §8 无绝对路径' }
```

---

#### TC-012　§9 不再指向已不存在的用户 profile 文件

| 项 | 值 |
|----|----|
| 关联 AC | AC-003 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P1 / 中** |
| 验证层级 | **手工验证** |
| 自动化 | ✅ 可自动（TC-010 已覆盖字面量） |

**前置条件**：同上。

**最便宜的验证**：
```powershell
& $grep -n -A 15 '^## 9[.]' DEVELOPMENT.md
```

**测试步骤（人工核对）**
1. 打开 `DEVELOPMENT.md`，定位 `## 9. Reference`（实测改后位于 **406 行**）。
2. 确认已**不存在**指向用户 profile 的条目（基线为 `C:\Users\myg13\.mavis\memory\user.md`）。
3. 确认 §9 保留的是**仓库级**参考信息（实测改后：仓库根说明 + 构建产物清单 + 一段关于 Tauri 打包版本独立跟踪的说明）。

**预期结果**
- §9 中无 `C:\Users\<用户名>\...` 形式的个人 profile 路径。
- §9 仍有实质内容（不是被整段删除）——需求只要求"替换为当前真实路径 / 删除失效引用"，
  **不是**要求把 §9 清空。

**判定依据**：demand.md 功能要求 3"DEVELOPMENT.md 中的失效路径全部替换为当前真实路径；**删除指向已不存在的用户 profile 文件的引用**"。

**实测（改后）**：§9 已无 `myg13` 路径；改后保留
`- **Repository root**: the directory holding Cargo.toml — inside the agent workspace it is code/.`
并新增了关于 `ui/src-tauri` 打包版本独立于 crate 版本的说明（415–417 行）。

**盲区提示**：改后的 §9 仍保留 `Context Tools_0.1.0_x64_en-US.msi` 等**含 `0.1.0` 的产物文件名**（411–412 行）。
这是**真实产物名**（Tauri 打包版本确实还是 0.1.0），不是版本声明漂移，**不应**被 TC-008 判为 FAIL——
但 TC-008 的范围限定在 `Cargo.toml`/`ui/package.json`/`README.md`，故不冲突。见盲区 B-3。

---

### AC-004　策略能力描述准确

#### TC-013　`fixed` / `rolling` 标注为真实实现

| 项 | 值 |
|----|----|
| 关联 AC | AC-004 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 中** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**（**按 `### Strategies` 段落作用域断言**，不要全文件 grep）：
```powershell
$lines = Get-Content README.md
$secStart = -1
for ($i=0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match '^### Strategies') { $secStart=$i; break } }
if ($secStart -lt 0) { Write-Error 'FAIL: README 无 ### Strategies 段'; exit 1 }
$sec = $lines[$secStart..([Math]::Min($secStart+20, $lines.Count-1))]
$realIdx = -1
for ($i=0; $i -lt $sec.Count; $i++) { if ($sec[$i] -match 'Real implementation|真实实现') { $realIdx=$i; break } }
if ($realIdx -lt 0) { Write-Error 'FAIL: 无"真实实现"分组'; exit 1 }
$inReal = @()
for ($i=$realIdx; $i -lt $sec.Count; $i++) { if ($i -gt $realIdx -and $sec[$i] -match '^\*\*Stubs') { break }; $inReal += $sec[$i] }
$realTxt = $inReal -join "`n"
foreach ($k in @('fixed','rolling')) {
  $ok = $realTxt -match ("-\s+``" + [regex]::Escape($k))
  "{0,-8} in-real-group={1}" -f $k, $ok
}
```

**测试步骤**
1. 执行上面的脚本。
2. 检查 `fixed` 与 `rolling` 两行均输出 `in-real-group=True`。

**预期结果**
- README 的 `### Strategies` 段内存在"真实实现"分组标题。
- `fixed { elasticity: N }` 与 `rolling { n: N }` 两条**落在该分组内**，且不带 stub 标记。

**判定依据**：AC-004"明确区分'fixed / rolling 为真实实现'"。

**实测（改后 README.md:118–131）**：
```
### Strategies
**Real implementations:**
- `fixed { elasticity: N }` — hard ±N% around the budget target
- `rolling { n: N }` — keep only the latest N items
**Stubs** (truncate to the slot budget — no priority ordering, no LLM summarisation):
- `priority` — ...
- `summary` — ...
```
✅

**⚠ 基线陷阱（已实测确认，这条最容易写错）**
1. 基线 README.md:19 有一行 `✅ **Strategies** — ... `priority`/`summary` (stubs that truncate)`。
   它位于 **Status 列表**而非 `### Strategies` 段。全文件 grep `real implementation` 会把它一起捞进来，
   造成"基线也过"的假象。**故本用例按段落作用域断言。**
2. 改后 README.md:19 的措辞变成 `... are real implementations; `priority` / `summary` are stubs ...`，
   **含小写 `real implementations`**。若用大小写不敏感的 grep（`-i`），这一行同样会命中——
   **必须区分大小写**（本用例命令用 pwsh `-match`，默认即区分大小写）。
3. 段落定位用 `Get-Content` 而非 `[System.IO.File]::ReadAllLines()`：
   后者按**进程工作目录**解析相对路径，`Set-Location` 后仍指向旧目录，会导致 `secStart` 取到错误位置。
   （本轮实际踩到的坑：`ReadAllLines` 取到 `-1`，换 `Get-Content` 后正确取到 117。）

---

#### TC-014　`priority` / `summary` 标注为 stub

| 项 | 值 |
|----|----|
| 关联 AC | AC-004 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 中** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**：
```powershell
& $grep -nE '^- .*`(priority|summary)' README.md
& $grep -nE '(stub|Stub|未实现|not implemented)' README.md
```

**测试步骤**
1. 执行命令，抓取 `priority` / `summary` 两条描述行。
2. 检查每行是否含 stub 标记。

**预期结果**
- `priority` 与 `summary` 两条描述行均含 stub 标记（`stub` / `Stub` / `not implemented` 之一）。
- 二者位于 "Stubs" 分组内（与 TC-013 的"Real implementations"分组互斥）。

**判定依据**：AC-004"'priority / summary 为截断 stub'"。

**实测（改后 README.md:127–129）**：
```
**Stubs** (truncate to the slot budget — no priority ordering, no LLM summarisation):
- `priority` — currently only truncates the content to the budget; dropping by slot priority is **not** implemented
- `summary` — currently only truncates the content to the budget; LLM-summarizing older turns is **not** implemented
```
✅

**⚠ 基线陷阱（重要）**：基线 README.md:122 / :124 写的是
```
- `priority` — drop content by slot priority when over
- `summary` — LLM-summarize oldest content when over
```
**这两句是明确的功能夸大**（宣称 priority 按优先级丢弃、summary 调用 LLM 摘要）。
所以本用例**不能只断言"含 stub 字样"**，必须同时断言
**这两句夸大描述已消失**：
```powershell
& $grep -nE 'LLM-summarize|drop content by slot priority' README.md
```
预期**无输出**（退出码 1）。实测改后：**已消失** ✅

---

#### TC-015　文档 stub 描述与 `assembler.rs` 提示串逐条对应

| 项 | 值 |
|----|----|
| 关联 AC | AC-004 |
| 类型 | **文档一致性**（本 AC 唯一以文档措辞精确性为核心的条目） |
| 优先级 / 风险 | **P0 / 中** |
| 验证层级 | **手工验证**（+ 自动化辅助） |
| 自动化 | ⚠️ 辅助可自动，"逐条对应"需人工 |

**前置条件**：同上。

**最便宜的验证**（取源码真值）：
```powershell
& $grep -nE '"[a-z]+ strategy stub:' src/assembler.rs
```

**测试步骤**
1. 执行上面的命令，得到**运行时实际会写进 trace 的 stub 提示串全集**。
   实测（`develop@20be021` 基线，Dev 改动后仍为 3 条）**恰好 3 条**：
   ```
   253: "summary strategy stub: keeping all turns; LLM compression not yet implemented"
   330: "priority strategy stub: truncated to budget"
   339: "summary strategy stub: truncated to budget"
   ```
2. 打开 `README.md` 的 `### Strategies` 段（实测 118 行）与 `examples/weather-agent.yaml`。
3. **逐条比对**：上表 3 条提示串，每一条都能在文档里找到对应说明；
   反向，文档里声称的每条 stub 行为，也都能在源码里找到对应提示串。
4. 特别核对 `summary` 的**两条不同提示串**：
   - `keeping all turns; LLM compression not yet implemented`（history 级：保留全部轮次）
   - `truncated to budget`（文本级：按预算截断）

**预期结果**
- 源码 3 条提示串 ↔ 文档表述**一一对应，无遗漏、无杜撰**。
- 文档若提到 `… strategy stub: truncated to budget`，则必须是**确实会出现的**那条。

**判定依据**：AC-004"与 `src/assembler.rs` 中的 `strategy stub` 提示串逐条对应"。

**⚠ 本用例实测发现的一处不一致（当前 Dev 版本的遗留问题）**

我用 `ct trace` 实跑了 `examples/weather-agent.yaml`（该设计的 `conversation` 槽是 **history** 类型 + `summary` 策略），
trace 实际输出的 note 是：

```json
"notes": [
  "summary strategy stub: keeping all turns; LLM compression not yet implemented"
]
```

而 **README.md:131 当前写的是**：
> Both stubs are labelled in the trace (`"priority (stub: truncate)"` / `"summary (stub: truncate)"`) and carry a `… strategy stub: truncated to budget` note

—— README 引用的是 **`truncated to budget`** 那条，但示例设计里 history 槽实际触发的是 **`keeping all turns`** 那条。
**这是当前 Dev 版本里 README 与运行时的一处措辞不对齐**，建议在 Pre-merge 审核中提出。
（补测证据见第 3 节 TC-015 的复现命令。）

---

#### TC-016　示例设计所用 stub 策略有显式标注

| 项 | 值 |
|----|----|
| 关联 AC | AC-004 |
| 类型 | 功能（文档一致性） |
| 优先级 / 风险 | **P0 / 中** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：同上。

**最便宜的验证**：
```powershell
& $grep -nE 'kind: (priority|summary)' examples/weather-agent.yaml
& $grep -nE 'STUB|stub' examples/weather-agent.yaml
```

**测试步骤**
1. 执行上面两条命令。
2. 检查每个使用 stub 策略的槽位**附近**是否有显式标注。

**预期结果**
- `examples/weather-agent.yaml` 中使用 `priority` 与 `summary` 的槽位**各自**有显式 stub 标注（注释）。
- 标注内容明确指向"仅截断到预算、未实现真实语义"。

**判定依据**：AC-004"示例设计所用 stub 策略有显式标注"；demand.md"并在示例设计上标注 stub 语义"。

**实测（改后 `examples/weather-agent.yaml`）**：
- `kind: priority`（21 行）→ 上方 17–19 行有 `# STUB STRATEGY: ... See src/assembler.rs ("priority strategy stub: truncated to budget").`
- `kind: summary`（60 行）→ 上方 57–59 行有对应 `# STUB STRATEGY: ...` 注释
- `kind: fixed`（9 行）/ `kind: rolling`（46 行）→ **无** stub 标注 ✅（真实实现不该被误标）

**自动化断言（推荐写成脚本）**：
```powershell
$yaml = Get-Content examples/weather-agent.yaml
$stubKinds = @('priority','summary')
foreach ($k in $stubKinds) {
  $idx = 0 .. ($yaml.Count-1) | Where-Object { $yaml[$_] -match "kind:\s*$k" }
  foreach ($i in $idx) {
    $ctx = ($yaml[[Math]::Max(0,$i-4)..$i]) -join "`n"
    $ok = $ctx -match 'STUB|stub'
    "{0,-8} line {1}: {2}" -f $k, ($i+1), $(if($ok){'ANNOTATED OK'}else{'MISSING ANNOTATION'})
  }
}
```
预期两个 stub 槽位均输出 `ANNOTATED OK`。

**同时验证未过度标注**：`fixed` / `rolling` 槽位附近**不应**出现 `STUB` 注释。

---

### AC-005　编译零告警且测试全绿

#### TC-017　`cargo build --all-targets` 真实告警数为 0

| 项 | 值 |
|----|----|
| 关联 AC | AC-005 |
| 类型 | 功能 |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：Rust 工具链可用；依赖已缓存（**本机实测需加 `--offline`**，否则会因网络失败）。

**最便宜的验证**：
```powershell
$env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'ct-req001-verify'
$out = & cargo build --all-targets --offline 2>&1 | Out-String
$real = ($out -split "`r?`n" | Where-Object { $_ -match '^warning: ' -and $_ -notmatch 'generated \d+ warning' })
"real warnings = " + $real.Count
$real
```

**测试步骤**
1. 执行上面的脚本。
2. 检查计数与明细。

**预期结果**
- `real warnings = 0`，明细为空。
- 构建整体退出码为 0（**无 error**）。

**判定依据**：AC-005"构建 0 条 warning"。

**实测（基线 `develop@20be021`）**：**真实告警 4 条**，位置与 demand.md 描述**完全一致**：
```
warning: unused import: `futures::StreamExt`            --> src/compare.rs:32:5
warning: value assigned to `done` is never read          --> src/llm/sse.rs:101:29
warning: value assigned to `done` is never read          --> src/llm/sse.rs:133:37
warning: value assigned to `streaming_step` is never read --> src/tool_loop.rs:427:13
```
**实测（Dev 当前版本）**：`real warnings = 0` ✅

**⚠ 计数口径（0.4 节已详述）**
`grep -c "^warning: "` 在基线给出 **6**（4 条真实 + 2 条 "generated N warnings" 汇总行）。
AC-005 原文的"最便宜的验证"写的是 `grep -c "^warning: "` 输出 0——修完后确实为 0，结论不受影响；
但若在中间态用它判断"还剩几条"，会得到错误数字。故本用例统一剔除汇总行。

**⚠ 缓存陷阱**：cargo 会缓存编译结果。实测**二次构建仍会重放同样的告警**，因此不必 `cargo clean`；
但为稳妥，本用例用独立的 `CARGO_TARGET_DIR`（指向 TEMP），**不污染 Dev 的 `target/`**。

**⚠ 网络陷阱**：本机实测 `cargo build --all-targets`（不带 `--offline`）会因 crates.io 拉取失败而中断；
`--offline` 稳定通过。**验收执行时必须带 `--offline`**，否则会得到与需求无关的失败。

---

#### TC-018　`cargo test` 结果为 82 passed / 0 failed

| 项 | 值 |
|----|----|
| 关联 AC | AC-005 |
| 类型 | 功能 |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：Rust 工具链可用；依赖已缓存。

**最便宜的验证**：
```powershell
$out = & cargo test --offline 2>&1 | Out-String
$sum = 0; $fail = 0
Select-String -InputObject $out -Pattern 'test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed' -AllMatches |
  ForEach-Object { foreach ($m in $_.Matches) { $sum += [int]$m.Groups[1].Value; $fail += [int]$m.Groups[2].Value } }
"passed=$sum failed=$fail (expect passed=82 failed=0)"
```

**测试步骤**
1. 执行上面的脚本。
2. 检查总数。

**预期结果**
- `passed=82 failed=0`。
- 且**无** `FAILED` / `panicked` 标记。

**判定依据**：AC-005"测试 82 passed / 0 failed"。

**实测（基线与 Dev 当前版本均已实测）**：分项 `40 / 0 / 11 / 12 / 7 / 12 / 0`，合计 **82 passed / 0 failed** ✅

**⚠ 断言口径**：`cargo test` **不会**输出单独一行 `82 passed`。
它按 target 分 7 行输出（lib 40、main 0、assembler 11、executor 12、loop 7、openai_compat 12、Doc-tests 0）。
**必须求和**——直接 `grep "82 passed"` 永远匹配不到（实测确认）。

---

#### TC-019　`src/llm/sse.rs` 的 7 个既有 SSE 单测仍通过

| 项 | 值 |
|----|----|
| 关联 AC | AC-005 |
| 类型 | 功能 |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须 |

**前置条件**：Rust 工具链可用；依赖已缓存。

**最便宜的验证**：
```powershell
& cargo test --offline --lib sse:: 2>&1 | Select-String 'test result|llm::sse::tests::'
```

**测试步骤**
1. 执行上面的命令。
2. 检查 `test result` 行与 7 个测试名。

**预期结果**
- `test result: ok. 7 passed; 0 failed; ... 33 filtered out;`
- 7 个用例名**全部**出现且状态为 `ok`：
  ```
  llm::sse::tests::parses_three_text_chunks_then_done
  llm::sse::tests::handles_fragmented_bytes
  llm::sse::tests::ignores_comments_and_unknown_fields
  llm::sse::tests::crlf_line_endings
  llm::sse::tests::malformed_chunk_yields_err
  llm::sse::tests::empty_data_line_is_skipped
  llm::sse::tests::splits_mid_payload_across_chunks
  ```

**判定依据**：AC-005 与 status.md 阻塞项均把"7 个 SSE 单测"指定为状态机回归防线。

**实测**：基线与 Dev 当前版本**均为 7 passed / 0 failed** ✅
（实测 `cargo test sse::` 会额外跑 5 个 target 的空壳，`filtered out` 计数 33 = lib 40 - 7，无副作用。）

**⚠ 这条防线的覆盖盲区（必须让 BA/Dev 知晓）**
7 个用例的输入**全部以 `[DONE]` 结尾**，即它们只覆盖"正常结束"路径。
**`[DONE]` 之后仍有数据到达**这一分支**没有任何用例覆盖**。
我用一个独立探针（`rustc` 编译的最小复现）验证了这一点：
若把状态机改成"yield Done 后立即 `break`"，**这 7 个用例仍全部通过**，
但 `data: [DONE]` 之后再来的 frame 会从"被 yield"变成"被丢弃"——
**行为变了，7 个单测测不出来**。

实测（探针，9 组输入对照）：
```
case1 ends-at-DONE     same=true
case2 frame-AFTER-DONE same=false   ← 现有 7 个用例完全没覆盖这一组
case3 same-chunk       same=false
...
ALL EQUIVALENT = true  （针对 Dev 当前的实际改法）
```
结论：**Dev 当前采用的改法（整体移除 `done` 标志）在 9 组输入下与基线行为等价** ✅；
但"7 个单测全绿"本身**不足以证明** SSE 边界行为未变——详见第 4 节盲区 B-1。

---

### 回归：文档改动不得引入运行时行为变化

#### TC-020　`cargo test` 全绿 + 关键运行时行为抽样不变

| 项 | 值 |
|----|----|
| 关联 AC | 回归（覆盖 AC-005 的"不改变运行时行为"约束） |
| 类型 | 功能 |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 异步集成 |
| 自动化 | ✅ 必须 |

**前置条件**：Rust 工具链可用；依赖已缓存。

**最便宜的验证**（三步合并）：
```powershell
# 1) 全量测试
$out = & cargo test --offline 2>&1 | Out-String
$sum=0; $fail=0
Select-String -InputObject $out -Pattern 'test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed' -AllMatches |
  ForEach-Object { foreach ($m in $_.Matches) { $sum += [int]$m.Groups[1].Value; $fail += [int]$m.Groups[2].Value } }
"passed=$sum failed=$fail (expect 82 / 0)"

# 2) 端到端冒烟：真实跑一次 assemble，确认 trace 仍带 stub 标记
$env:CT_MODEL='test-model'
& (Join-Path $env:CARGO_TARGET_DIR 'debug\ct.exe') trace `
  --design examples/weather-agent.yaml --turn 'hello' `
  --history '[{"user":"hi","assistant":"hello"}]' `
  --tools '{"weather-api":"{\"temp\":25}"}' 2>&1 |
  Select-String 'strategy stub'

# 3) 示例设计仍可校验
& (Join-Path $env:CARGO_TARGET_DIR 'debug\ct.exe') validate examples/weather-agent.yaml
```

**测试步骤**
1. 执行上述三步。
2. 分别核对。

**预期结果**
1. `passed=82 failed=0`。
2. `ct trace` 输出中**仍出现** `summary strategy stub: keeping all turns; LLM compression not yet implemented`
   （证明告警清理没有把 stub 提示串删掉——那会**改变 trace 输出**，属运行时行为变化）。
3. `ct validate examples/weather-agent.yaml` 退出码 0、无 error
   （证明给 YAML 加的 `# STUB STRATEGY:` 注释没有破坏解析）。

**判定依据**：需求"清零 4 条编译告警（**不改变运行时行为**）"；demand.md 非功能要求"兼容性：cargo test 仍需 82/82 全绿"。

**实测（Dev 当前版本，全部通过）**
- `passed=82 failed=0` ✅
- `ct trace` 实测输出（节选）：
  ```json
  { "id": "conversation", "type": "history",
    "notes": ["summary strategy stub: keeping all turns; LLM compression not yet implemented"] }
  ```
  ✅ stub 提示串仍在。
- `ct validate examples/weather-agent.yaml` ✅

**为什么必须做第 2、3 步**：`cargo test` 全绿**只**证明已有断言没被破坏。
本需求的核心风险恰恰是"**改了没人测到的分支**"（见 TC-019 的盲区）。
`ct trace` 的实测输出是**端到端证据**：它同时验证了 assembler 的 stub 语义与 YAML 注释的兼容性。

**复现命令补充（验证 stub 提示串的三种形态）**：把某个槽位预算调小到超限，可同时触发两条提示串。实测：
```powershell
# 构造一个 priority(超预算) + summary(history) 的最小设计
# 实测 notes：
#   priority → "priority strategy stub: truncated to budget"
#   summary  → ["summary strategy stub: keeping all turns; ...", "summary strategy stub: truncated to budget"]
#   labels   → "priority (stub: truncate)" / "summary (stub: truncate)"
```

---

#### TC-021　`src` 改动仅为告警清理

| 项 | 值 |
|----|----|
| 关联 AC | 回归 |
| 类型 | 功能 |
| 优先级 / 风险 | **P0 / 高** |
| 验证层级 | 快速门禁 |
| 自动化 | ✅ 必须（+ 人工复核 diff） |

**前置条件**：同上。

**最便宜的验证**：
```powershell
git diff --stat develop..HEAD -- src
git diff --stat develop..HEAD -- src | Select-String -NotMatch 'compare\.rs|sse\.rs|tool_loop\.rs'
```

**测试步骤**
1. 执行上面的命令。
2. 检查改动文件集合与改动规模。

**预期结果**
- `src/` 下**只**有 3 个文件被改动：`src/compare.rs`、`src/llm/sse.rs`、`src/tool_loop.rs`。
- **不应**出现其他 `src/` 文件（尤其 `src/assembler.rs`、`src/types.rs`、`src/executor/*` 等业务逻辑文件）。
- 每文件改动行数应**很小**（告警清理级别，通常 ≤ 10 行/文件）。

**判定依据**：需求"清零 4 条编译告警（**不改变运行时行为**）"。
若 `assembler.rs` 被改动，则 AC-004 的对照基准（`strategy stub` 提示串）本身被动了，
TC-015 的"逐条对应"将失去稳定参照——这是一个**硬性红线**。

**实测（Dev 当前版本）**
```
 src/compare.rs  |  1 -
 src/llm/sse.rs  | 79 ++++++++---------
 src/tool_loop.rs|  1 -
```
- 文件集合 ✅ 恰好 3 个，未越界。
- ⚠ **但 `sse.rs` 改动达 79 行**，远超"告警清理"级别：
  Dev 采取的是**移除 `done` 标志 + 重写整个状态机循环**的方案，而非删掉 2 行死赋值。
  这**不必然是问题**（TC-020 第 2 步 + 探针 9 组对照均证明行为等价），
  但**必须人工逐行 review 该 diff**，不能因为"测试全绿"就放行。

**人工复核要点（review `src/llm/sse.rs` diff 时逐条看）**
1. `data: [DONE]` 之后到达的数据，其行为与基线一致（基线：仍会被 yield）。
2. 流以 `\n` 结尾但无 `[DONE]` 时，正常收尾（基线行为）。
3. 流中途出错时，`yield Err` 后**立即终止**（基线行为），不会继续读。
4. 缓冲区末尾有**不完整行**时（无换行结尾），该行仍被 flush（基线：`parse_data_line(&rest)` 分支）。

---

## 3. 复现命令：TC-015 的运行时取证

`ct trace` 用来核对文档描述与运行时实际行为是否一致（TC-015 的核心证据）：

```powershell
Set-Location D:\MyCodes\Rust\context_tools\feature-REQ-001
$env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'ct-req001-verify'
& cargo build --all-targets --offline
$ct = Join-Path $env:CARGO_TARGET_DIR 'debug\ct.exe'

# 1) 示例设计：conversation 槽是 history + summary
& $ct trace --design examples/weather-agent.yaml --turn 'hello' `
  --history '[{"user":"hi","assistant":"hello"}]' `
  --tools '{"weather-api":"{\"temp\":25}"}"'

# 2) 搜索全部 stub 提示串
& $ct trace --design examples/weather-agent.yaml --turn 'hello' `
  --history '[{"user":"hi","assistant":"hello"}]' 2>&1 | Select-String 'strategy stub'

# 3) 源码侧真值（3 条）
& $grep -nE '"[a-z]+ strategy stub:' src/assembler.rs
```

**实测（Dev 当前版本）**：`ct trace` 输出的 note 是
`summary strategy stub: keeping all turns; LLM compression not yet implemented`，
而 README.md:131 引用的是 `… strategy stub: truncated to budget`。
**两者不一致** → 见 TC-015 的"⚠ 实测发现"。

---

## 4. 风险点与盲区（本次交付的核心价值）

以下每条都基于本轮**实测取证**，不是推测。请 BA 与 Dev 重点过一遍。

### B-1（高）　AC-004 的"逐条对应"目前**做不到逐条**，且 README 有一处已确认的对不齐

- **事实 1**：`src/assembler.rs` 里运行时**实际会写进 trace 的 stub 提示串有 3 条**（`develop` 与 Dev 当前版本都是 3 条）：
  ```
  "summary strategy stub: keeping all turns; LLM compression not yet implemented"   ← assembler.rs:253（history 级）
  "priority strategy stub: truncated to budget"                                    ← assembler.rs:330（文本级）
  "summary strategy stub: truncated to budget"                                     ← assembler.rs:339（文本级）
  ```
  `summary` 有**两种不同的 stub 行为**（history 级"保留全部轮次"、文本级"按预算截断"），
  而 AC-004 与 demand.md 都只提"2 stub（priority / summary）"。
  **一条提示串 ≠ 一个策略**，"逐条对应"这句话本身有歧义，需要 BA 明确按什么粒度验收。
- **事实 2（已确认的不一致）**：README.md:131 声称两个 stub 都携带 `… strategy stub: truncated to budget` note，
  但 `examples/weather-agent.yaml` 的 `summary` 槽是 **history 类型**，
  实跑 `ct trace` 得到的是 `keeping all turns; LLM compression not yet implemented`。
  **README 引用的那条 note 与示例实际触发的不是同一条。**
- **建议**：BA 澄清 AC-004 的验收粒度（按策略 2 条 vs 按提示串 3 条）；
  Dev 修正 README 的 note 表述（改为"history 级保留全部轮次 / 文本级按预算截断"两分句）。

### B-2（高）　AC-005 的"7 个 SSE 单测"作为回归防线**存在覆盖盲区**

- 7 个 SSE 用例的输入**全部以 `[DONE]` 结尾**，只覆盖正常结束路径。
- **实测（独立探针，`rustc` 编译的最小复现）**：若把状态机改成"yield Done 后立即 break"，
  **这 7 个用例仍全部通过**，但 `[DONE]` 之后到达的 frame 从"被 yield"变成"被丢弃"——
  **运行时行为变了，而 7 个单测测不出来。**
- **对 Dev 当前改法的独立结论**：Dev 采用的是整体移除 `done` 标志的方案，
  我用 9 组输入（含 `[DONE]` 后有 frame、同 chunk 内 DONE+frame、无 DONE、CRLF、
  末尾不完整行、空 body、仅 DONE、注释+ DONE 等）逐一对照基线实现，
  **9/9 行为等价** ✅。所以**当前实现是安全的**，但这是我的额外取证，不是现有用例覆盖的。
- **建议**：AC-005 的验收标准建议补一条"至少一个覆盖 `[DONE]` 之后仍有数据的用例"，
  否则未来任何"顺手重构 SSE"的改动都可能悄悄破坏行为而无人察觉。

### B-3（🟢 已闭环，但暴露了需求侧写法问题）　AC-002 的"版本号单一化"**原本漏掉了 Tauri 打包版本这条版本面**

- **设计期实测（Dev 首次提交 `752e11e` 之前）**：全仓有 **6 处**版本声明，AC-002 只点了 2 处
  （`Cargo.toml` / `ui/package.json`）+ 2 处文档。遗漏的是：
  - `ui/src-tauri/Cargo.toml` → 仍是 `0.1.0`
  - `ui/src-tauri/tauri.conf.json` → 仍是 `0.1.0`
  - `ui/src-tauri/Cargo.lock` → 同上（受版本控制）
- 这直接导致 `DEVELOPMENT.md` §9 的产物名是 `Context Tools_0.1.0_x64_en-US.msi` / `..._nsis\Context Tools_0.1.0_x64-setup.exe`。
- **本轮已缓解**：Dev 在追加提交 **`7e6890f`**（12:11:27）"版本号单一化至 Tauri 打包侧"中，
  已把 `ui/src-tauri/Cargo.toml` / `tauri.conf.json` 升至 `0.6.0`，同步锁文件，
  并把 §9 产物名更新为 `Context Tools_0.6.0_x64_...`。
  **复核实测（提交后）**：全仓 6 处版本面**已无任何 `0.1.0` 残留**（`grep -rnF '0.1.0'` 退出码 1）✅
- **已闭环**：BA 随后在 commit **`8a11b92`**（"扩充 REQ-001 AC-002：版本号单一化覆盖 Tauri 打包版本"）
  中正式把 AC-002 扩充为 4 个版本文件，并补充"Tauri 打包产物名随之变为 `Context Tools_0.6.0_x64_*`
  （`tauri.conf.json` 是 Tauri v2 取版本的实际来源，优先于 crate 版本）"。
  TC-006 / TC-008 的断言范围已按扩充后的 AC-002 同步更新。
- **本条的教训仍有价值**：**需求文档的"版本号单一化"如果不点名文件清单，
  就会漏掉同类版本面**。建议 BA 后续需求一律给出显式文件清单，而不是只写"版本号统一"。

### B-4（中）　acceptance.md 里两条"最便宜的验证"命令**在 pwsh 下给出错误结论**

| 出处 | 原命令 | pwsh 实测结果 | 判定 |
|------|--------|--------------|------|
| acceptance.md:31 | `grep -rn "E:\\\\Workspaces\|myg13" README.md DEVELOPMENT.md` | **只命中 `myg13`（1 处），漏掉 3 处 `E:\Workspaces`** | ❌ **假通过** |
| acceptance.md:50 | `grep -c "^warning: "` | 基线返回 **6**，真实告警只有 **4** | ⚠️ 口径不符 |

- 这两条是 AC 指定的"最便宜的验证"，若被直接粘进 pwsh 执行：
  - AC-003 会**误判为通过**（而实际还有 3 处失效路径）；
  - AC-005 在中间态会**误报剩余告警数**。
- **建议**：BA 修订 acceptance.md 的"最便宜的验证"为可移植形式
  （AC-003 → `grep -rnF -e 'E:\Workspaces' -e 'myg13'`；AC-005 → 剔除 `generated N warnings` 汇总行）。
  本文件已全部采用修订后的形式。

### B-5（中）　AC-001 的"口径"存在**新旧两套语义冲突**，字符串断言会误判

- 旧口径（基线 README.md:27）：`assembler (11) + executor integration (12) + executor unit (13) + openai_compat (12) + loop (5)` = 53
- 新口径（AC-001 要求）：`lib 40 + assembler 11 + executor 12 + loop 7 + openai_compat 12` = 82
- 两者**对 "executor" 的含义不同**：新口径把 executor unit 的 13 个单测并入了 `lib 40`；
  且 `loop` 从 5 变成 7（旧口径本身就漏了 `tests/loop.rs` 的 7 个）。
- **后果**：任何只 grep 数字或只 grep `executor (12)` 的断言，
  都会把旧口径的 `executor integration (12)` 误判为"已满足"。
  TC-003 因此锁定**分项名 + 数值配对**，并用 TC-004 与 `cargo test` 实测交叉验证。

### B-6（中）　AC-005 的"82 passed"**不是 cargo 的输出形态**，朴素断言必然失败

- `cargo test` 按 target 分 **7 行**输出 `test result:`，**不存在**任何一行写着 `82 passed`。
- 直接 `grep "82 passed"` → 永远 0 命中（实测确认）。
- 必须**求和**（40+0+11+12+7+12+0 = 82）。
- 附带：AC-005 写"`cargo test` 结果为 82 passed / 0 failed"，
  但 **Doc-tests 与 `src/main.rs` 各贡献一个 `0 passed` 的行**，求和脚本若用 `+=` 累加需注意跳过 `0` 行不影响结果，但用 `-eq 82` 直接比对**单行**则会误判。

### B-7（低）　AC-001 的"5 个功能项标记为 ✅"**不能断言每个关键字只出现一次**

- 实测 `SQLite` 命中 **2 行**（README.md:28 Multi-turn driver 用 SQLite 存储、README.md:29 Trace persistence）。
- AC-001 要求的是"5 项被标记为 ✅"，**不是**"每个关键字恰好出现一次"。
- 断言写成 `-eq 1` 会把 `SQLite` 误判为 FAIL。TC-005 用 `-ge 1`。

### B-8（低）　环境依赖：本机 `cargo build` **必须带 `--offline`**

- 实测：不带 `--offline` 的 `cargo build --all-targets` 会因 crates.io 拉取失败而中断（exit 101）；
  带 `--offline` 稳定通过（exit 0）。
- **这不是产品缺陷，是环境约束**，但会让验收脚本在无网环境下"假失败"。
- 建议验收执行命令统一带 `--offline`（TC-017/018/019/020 已全部带上）。
- 附带：`ui/src-tauri` 是**独立 workspace**，本机 `cargo check` 其依赖无法离线获取，
  **该 crate 的告警状况本轮无法验证**（见第 5 节）。

---

## 5. 未验证 / 超出范围

| 项 | 原因 |
|----|------|
| `ui/src-tauri` crate 的告警数 | 独立 workspace，依赖 `alloc-no-stdlib` 等无法离线获取（实测 `cargo check --offline` 失败：`failed to download alloc-no-stdlib v2.0.4`）。**不在 AC-005 范围内**（AC-005 只提 `cargo build --all-targets`）。Dev 的 `7e6890f` 改动了 `ui/src-tauri/Cargo.toml` 版本号与锁文件，但**未验证**该 crate 的编译告警状态——若有 CI 覆盖 Tauri crate，需补跑一次。 |
| `ui/` 前端构建（`npm run build` / `svelte-check`） | 本需求不涉及前端代码；`ui/package.json` 版本改动不影响构建产物正确性。未执行。 |
| 真实 LLM 端到端联调 | 需真实 API Key 与网络，超出 Pre-merge 用例设计范围。TC-020 用 `ct trace`（无需 LLM）覆盖了 assembler 侧行为。 |
| Dev 提交后的最终复核 | 本设计的命令已在 Dev 的**已提交**状态（`feature/REQ-001` @ `7e6890f`）上复跑并通过：TC-001~TC-010、TC-013~TC-014、TC-016 全部实测通过；TC-011 半自动断言通过；TC-017 实测 `real warnings = 0`；TC-020 的 `ct validate` 退出码 0。**TC-012 与 TC-015 的语义核对仍需人工完成**（前者需读 §9，后者需人工对照 3 条 stub 提示串）。 |

---

## 6. 已提交状态（`feature/REQ-001` @ `7e6890f`）的复核结果

Dev 在本设计完成前提交了 2 个 commit：

| commit | 时间 | 内容 |
|--------|------|------|
| `752e11e` | 12:04:39 | 修正文档漂移与编译告警（README 状态对齐 82 测试、版本单一化 0.6.0、清理失效路径、标注 stub 策略、清零 4 条编译告警） |
| `7e6890f` | 12:11:27 | 版本号单一化至 Tauri 打包侧（`src-tauri` Cargo.toml / tauri.conf.json 升至 0.6.0，同步锁文件与 DEVELOPMENT §9 产物名） |

**已提交状态下的 `git diff --stat develop..HEAD`（实测）**：

```
 Cargo.lock                   |  2 +-
 Cargo.toml                   |  2 +-
 DEVELOPMENT.md               | 68 +++++++++++++++++++++-------------
 README.md                    | 72 +++++++++++++++++++-----------------------
 examples/weather-agent.yaml  |  6 ++++
 feature-meta/manifest.json   | 10 ++++++
 src/compare.rs               |  1 -
 src/llm/sse.rs               | 79 +++++++++++++++++++++--------------------------
 src/tool_loop.rs             |  1 -
 ui/package-lock.json         |  4 +--
 ui/package.json              |  2 +-
 ui/src-tauri/Cargo.lock      |  4 +--
 ui/src-tauri/Cargo.toml      |  2 +-
 ui/src-tauri/tauri.conf.json |  2 +-
 14 files changed, 133 insertions(+), 122 deletions(-)
```

`src/` 恰好 3 个文件，与 TC-021 的预期**一致** ✅

**本轮实跑的复核结果（自动化部分）**

| 用例 | 实测结果 |
|------|---------|
| TC-001 | `⏳` 出现次数 = **0** ✅ |
| TC-002 | README.md:32 `✅ **82 tests** — lib unit (40) + assembler (11) + executor (12) + loop (7) + openai_compat (12)` ✅ |
| TC-003 | `PASS 口径完整` ✅ |
| TC-005 | tokeniz / SSE / REPL / SQLite(2) / Compare 全部 OK ✅ |
| TC-006 | 4 文件各命中 1 行：`Cargo.toml:3`、`ui/package.json:4`、`ui/src-tauri/Cargo.toml:3`、`ui/src-tauri/tauri.conf.json:4` 均 `0.6.0` ✅ |
| TC-008 | 5 文件扩展范围下 `grep -rnF '0.1.0'...` 退出码 1（无残留）✅ |
| TC-009 | `Cargo.lock:257` = `0.6.0` ✅ |
| TC-010 | `grep -rnF -e 'E:\Workspaces' -e 'myg13'` 退出码 1（0 命中）✅ |
| TC-011 | 半自动断言 `PASS: §8 无绝对路径` ✅ |
| TC-013 | 段落作用域断言 `fixed` / `rolling` 均 `in-real-group=True` ✅ |
| TC-014 | 夸大描述 `LLM-summarize` / `drop content by slot priority` 退出码 1（已消失）✅ |
| TC-016 | `kind: priority`(21) / `kind: summary`(61) 均有 `STUB STRATEGY` 注释 ✅ |
| TC-017 | `real warnings = 0` ✅ |
| TC-018 | `passed=82 failed=0` ✅ |
| TC-019 | `cargo test sse::` → **7 passed / 0 failed** ✅ |
| TC-020 | `ct validate` 退出码 0；`ct trace` 仍输出 stub 提示串 ✅ |
| TC-021 | `src/` 恰好 3 个文件 ✅ |

**仍需人工完成的 3 条**：TC-011（§8 语义）、TC-012（§9 语义）、TC-015（README ↔ `assembler.rs` 逐条对照）。
其中 **TC-015 目前仍存在一处不一致**，见 B-1。

---

## 7. 建议的执行顺序（Pre-merge 审核）

```
第 1 轮（秒级，纯静态，不编译）
  TC-001 TC-002 TC-003 TC-005 TC-006 TC-007 TC-008 TC-009
  TC-010 TC-013 TC-014 TC-016
  → 先跑这些，快速排掉文档层问题

第 2 轮（分钟级，需要编译）
  TC-004 TC-017 TC-018 TC-019
  → cargo build --offline + cargo test --offline

第 3 轮（人工 + 少量命令）
  TC-011 TC-012 TC-015 TC-016(复核) TC-020 TC-021
  → §8/§9 人工核对、README↔assembler.rs 逐条对照、ct trace 取证、src diff 逐行 review
```

**放行门槛建议**
- 第 1、2 轮**全部通过**（16 条自动化用例：第 1 轮 12 条 + 第 2 轮 4 条）。
- TC-015 的 README/运行时 note 不一致已修正或已被 BA 明确接受（关联 B-1）；TC-011 / TC-012 / TC-015 三条人工用例已核对。
- TC-021 的 `src/llm/sse.rs` 79 行 diff 已人工逐行 review 通过（关联 B-2）。

---

## 8. 变更记录

| 日期 | 变更 | 作者 |
|------|------|------|
| 2026-12-11 | 初版：21 条用例，覆盖 5 条 AC + 2 条回归用例 | QA Agent |
| 2026-12-11 | 复核 Dev 已提交状态（commit `7e6890f`）：B-3 更新为已缓解；TC-008 范围扩展至 `ui/src-tauri/*`；TC-013 改为段落作用域断言并补 3 条实测陷阱；新增第 6 节复核结果 | QA Agent |