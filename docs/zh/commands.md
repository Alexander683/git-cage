# 命令参考

[git-cage](../../README_ZH.md) · [English](../en/commands.md)

用 `cage --version`（`-V`）查看版本，用 `cage help <command>` 或 `cage <command> --help`（`-h`）查看详细帮助。

[doctor](#doctor) · [init](#init) · [create](#create) · [run](#run) · [stop](#stop) · [ui](#ui) · [list](#list) · [show](#show) · [diff](#diff) · [compare](#compare) · [logs](#logs) · [open](#open) · [verify](#verify) · [accept](#accept) · [wait](#wait) · [clean](#clean)

## doctor

`cage doctor`

检测 Git、宿主助手、桌面编辑器、宿主沙箱级别，并输出针对当前平台的 `Next Steps` 引导。

## init

`cage init`

`--write-config`

准备 `.cage/`。传入 `--write-config` 时仅在 `.cage.toml` 不存在时写入默认配置。

## create

`cage create <id> [--base <ref>]`

从 `HEAD` 或指定提交创建任务分支（`cage/<id>/work`）和工作树，按[仓库配置](configuration.md)准备文件，分配端口并保存为 `IDLE` 任务。此时不会启动助手或后台 Worker。任务 ID 已存在时会报错。

请使用由小写 ASCII 字母、数字、短横线和下划线组成的非空 ID，新建任务不能以短横线开头，并避开 `con`、`nul` 等保留设备名。操作已有任务时请准确填写 ID，非法 ID 会被拒绝。历史遗留的短横线开头任务仍可列出、查看、验收、停止和清理（把选项写在 `--` 之前，例如 `cage clean -- -foo`）。

旧版元数据、工作树和 `cage/<id>` 分支仍可使用。详见[迁移对照表](../../CHANGELOG.md#breaking-changes-and-migration-from-v03x)。

## run

`cage run [OPTIONS] [ID] [-- <COMMAND>...]`

### 选择或创建任务

| 命令 | 效果 |
| --- | --- |
| `cage run foo -a codex -p "实现功能"` | 在已有任务 `foo` 中执行。首次正常运行时绑定 Codex。 |
| `cage run foo -p "补充测试"` | 在同一工作树中向主助手追问。 |
| `cage run -c foo -a codex -p "实现功能"` | 创建并启动 `foo`。若该任务已存在则报错。 |
| `cage run foo --create -a codex -p "实现功能"` | 同样是创建并启动，`--create` 也可以写在 ID 后。 |
| `cage run -c -a codex -p "实现功能"` | 自动创建名为 `run-<Unix 毫秒>` 的任务，撞名时会追加后缀。 |
| `cage run -c smoke -- git status --short` | 创建 `smoke` 并运行普通命令，任务保持未绑定。 |
| `cage run foo -- cargo test` | 在已有的 `foo` 中运行普通命令，保留原有主绑定。 |

省略 `-c` / `--create` 时，必须提供已存在的任务 ID。只有创建新任务时才能使用 `--base <ref>` 或多个 `-a` / `--agent` 值。Cage 在批量创建前检查所需的可执行文件。每个助手均从同一提交开始，在各自独立的工作树中运行。

```sh
cage run -c ttl -a codex,claude -p "让缓存条目在 TTL 结束后过期" --verify "cargo test" --ui
cage run -c parser -a codex,codex --prompt-file task.txt --wait --json
cage run -c --wait --plain -- git status --short --branch
```

前两个例子分别生成 `ttl-codex`、`ttl-claude` 和 `parser-codex-1`、`parser-codex-2`。重复的助手会依次编号。自动生成的 ID 如果撞名，会额外增加后缀。可以用 `cage list` 确认实际名称。

### 助手、提示词与独立运行

- 助手必须使用 `-p` / `--prompt <text>` 或 `--prompt-file <path>` 提供非空提示词。两者都可以传入 `-` 从 stdin 读取 UTF-8 文本。stdin 与 `--ui` 互斥。
- 显式指定 `-a`，或在已有已绑定任务上提供 `-p` / `--prompt-file` 时，`--` 之后的参数传给所选或主助手 CLI。未指定 `-a` 且不带提示词时，`-- <command>...` 执行普通命令，即使任务已有主助手。普通命令不接受提示词。
- 任务绑定后，省略 `-a` 追问或显式指定相同助手都会按[适配器能力](adapters.md)恢复主会话。临时使用其他助手需要 `--one-shot`。
- `cage run foo -a claude --one-shot -p "审查代码"` 会在**同一工作树**中另开会话。文件改动保留，任务显示本次执行的结果。普通续跑和工作台 `r` 仍然指向原主助手和主会话。
- `--one-shot` 仅适用于已有任务和单个助手。未绑定任务需显式指定 `-a`，执行后仍未绑定。已绑定任务默认使用主助手，但只有精确绑定会话后，才能用同一助手进行独立审查。`--one-shot` 不能与普通命令或 `--create` 同用。

### 执行与输出

- 默认启动独立后台 Worker 并返回任务 ID。每个任务同一时间只能有一次运行或验收。`--ui` 打开工作台并聚焦首个启动的任务，与 `--wait` 和 `--json` 互斥。
- `--verify <cmd>` 和 `--verify-timeout <seconds>` 设置验收命令和超时时间，之后续跑和工作台追问会沿用这些配置。助手或命令成功退出后会执行验收。`--no-sandbox`、`--unsafe-verify` 和 `--unsafe-auto-approve` 详见[助手权限](security.md)。
- `--wait` 在单任务时流式输出已保存的日志，在多任务时打印汇总表。任务退出码为 0 且通过验收（若已配置）才算成功。默认至少一个任务成功即可。配合 `--require-all` 则要求全部成功。
- `--plain` 去除 ANSI 和 ConPTY 控制序列，`--raw` 保留原始字节（默认）。两者均要求配合 `--wait`，彼此互斥且与 `--json` 互斥。
- `--json` 输出启动任务的元数据数组（`id`、`agent`、`branch`、`path`、`port`、`log_path`）。`--wait --json` 仅在 stdout 输出[最终汇总](automation.md)。

## stop

`cage stop <id>...` 或 `cage stop --all`

`cage stop foo bar` 会先向两个任务的运行或验收进程发送停止请求，再统一等待，整批最多等待 10 秒。Worker 通过各自的哨兵文件接收请求。已空闲的任务无需处理。若任务不存在或停止失败，其余目标仍会被处理，命令最终以非零状态退出。当前没有活动任务时，`stop --all` 成功退出。

`stop`、`verify`、`wait` 和 `clean` 均要求提供一个或多个 ID，或显式指定 `--all`，两者互斥。重复 ID 只处理一次。非法 ID 会使整批选择被拒绝。

## ui

`cage ui`

`--no-sandbox`、`--unsafe-verify`、`--unsafe-auto-approve`

打开全仓库统一实时工作台。选项用于工作台内按 `r` 派发追问任务。

## list

`cage list`

`--fast`、`--json`

以表格或 JSON 显示任务 ID、当前或最近一次执行的助手、状态（`ACTIVE`、`VERIFYING`、`EXITED(code)`、`ERROR`、`KILLED`、`IDLE`）、分支、端口、验证结果、耗时（`DURATION`）、改动文件数及 `last_error`。`--fast` 不对每个任务调用 Git：改动数显示为 `?`（JSON 为 `changes: null`），尚未重新核验指纹的通过结果显示 `PASS?`，旧版缺少指纹的通过结果显示 `STALE`。不带 `--fast` 的普通 `list` 会重新校验指纹并显示 `PASS` 或 `STALE`。JSON 行包含 `started_at_ms`、`finished_at_ms`、`duration_ms`、`changes` 与 `last_error`。

## show

`cage show <id>`

`--json`

显示单个任务的详细元数据与状态，包括 `primary_agent`、`primary_session`（`none`、`fresh`、`host` 或 `exact`）、当前或最近执行者 `agent`，以及实际持久化的 `sandbox_tier`（未记录沙箱级别时，例如旧版元数据，文本显示 `unknown`、JSON 返回 `null`）。绝不暴露 `verify_cmd`、原始会话 ID、提示词、环境变量或原始命令参数。

## diff

`cage diff <id>`

`--stat`、`--include-untracked`

查看相对任务起始提交的改动。`--stat` 仅显示统计和未跟踪路径。`--include-untracked` 为只读操作，额外提供未跟踪文本预览与统计，跳过敏感文件和已水合路径，对二进制/符号链接/非常规文件做安全摘要，且单文件预览上限 64 KiB、总输出上限 256 KiB，并按 UTF-8 安全截断。

## compare

`cage compare <id-a> <id-b>`

`--stat`、`--json`

只读比较两个任务，允许它们从不同提交开始。按路径将改动分为 `only_a`、`only_b` 和 `both_modified` 三组。两边都改过的文件用 `same_content` 表示最终内容是否相同。默认附带有大小上限的补丁，用 `--stat` 可以省略补丁。

## logs

`cage logs <id>`

`--tail <LINES>`、`-f, --follow`、`--plain`、`--raw`

输出已保存的终端日志（可只取最后 N 行），或持续跟随运行中任务的日志直至结束。`--plain` 将 ANSI/ConPTY 控制序列剥离为干净的 UTF-8 文本。与 `--tail` 同用时按可见非空行计数。`--raw` 输出未经过滤的原始字节（默认），与 `--plain` 互斥。`--follow` 可正确处理日志回卷。

## open

`cage open <id>`

`--with <editor>`

启动指定编辑器，默认依次检测 `cursor`、`code`、`zed`。

## verify

`cage verify <id>...` 或 `cage verify --all`

`--cmd <cmd>`、`--verify-timeout <秒>`、`--unsafe-verify`

`cage verify foo bar --cmd "cargo test" --verify-timeout 600` 保存指定的命令和超时时间，再依次验收各个工作树。任务不存在、忙碌、验收失败或缺少命令时，最终返回非零退出码。除非操作被中断，其他有效任务仍会继续验收。手动验收不启动助手，保留原来的主绑定。

## accept

`cage accept <id>`

`--squash`、`--keep`、`--allow-failed`

将所选任务合并到当前分支。可用 `--squash` 将改动合为一次提交。默认只删除被采纳的任务，`--keep` 会保留该任务。其他任务可继续运行。过期或旧版缺少指纹的通过记录需要重新执行 `cage verify <id>`。

## wait

`cage wait <id>...` 或 `cage wait --all`

`--timeout <SECONDS>`、`--json`、`--require-all`

等待已有任务完成，但不会停止它们。Ctrl+C/SIGTERM 只退出等待命令，不会停止后台 Worker。达到 `--timeout` 时以非零状态退出。`--json` 在 stdout 输出 `WaitSummaryJson`。默认要求至少一个任务成功，`--require-all` 要求全部目标任务成功。从未运行的空闲任务计为失败。目标 ID 不存在时整批报错。没有任务时，`wait --all --json` 仍会输出空汇总并以非零状态退出。

## clean

`cage clean <id>...` 或 `cage clean --all`

`--force`、`--dry-run`、`--json`

```sh
cage clean foo bar --dry-run --json
cage clean foo bar
cage clean --all --dry-run
```

`clean` 必须指定目标，使用 `--force` 或 `--dry-run` 时也一样。`--all` 包含旧版任务分支和孤儿元数据，没有目标时成功退出。`--dry-run` 只读预览所选任务，逐项显示阻塞原因。存在阻塞本身不会使预览失败。`--json` 必须配合 `--dry-run`。未知 ID 会导致整批报错，预览时也如此。

Cage 按稳定顺序取得所有目标的任务租约，统一预检后再开始删除。存在本地改动、未合并分支或分离 HEAD 上未合并的提交时会阻止整批清理。压缩合并后 Git 仍可能将任务分支视为未合并。**`--force` 可能丢弃上述全部改动，包括未跟踪文件。** 活动任务、启动中的任务、被 Git 锁定的工作树及与 Git 登记不符的目录仍受保护。若删除过程中出现意外的 Git 或文件系统错误，可能只完成了部分清理。重试前请查看命令报告和 `cage list`。

## 用 Git 和 Cage 比较两个补丁

本示例只需 Git、Cage 和 Shell，不需要助手账号或网络访问。

在临时仓库中创建初始提交（如未配置 `user.name` 和 `user.email`，请先设置）：

```sh
git init demo
cd demo
echo base > README.md
git add README.md
git commit -m "initial"
```

在 PowerShell 中，将 `echo base > README.md` 替换为 `Set-Content README.md base`。

运行两个任务，分别向 `README.md` 追加不同内容。两个任务各自修改独立的工作树，主工作区保持不变：

```sh
# Bash
cage run --name patch-a --wait --plain -- sh -c "echo patch-a >> README.md"
cage run --name patch-b --wait --plain -- sh -c "echo patch-b >> README.md"
```

```powershell
# PowerShell
cage run --name patch-a --wait --plain -- powershell.exe -NoProfile -Command "Add-Content README.md patch-a"
cage run --name patch-b --wait --plain -- powershell.exe -NoProfile -Command "Add-Content README.md patch-b"
```

以只读方式对比两个工作树。`README.md` 会列在 `Modified in both:` 下并标记为 `README.md [different]`，diff 对比 `-patch-a` 与 `+patch-b`：

```sh
cage compare patch-a patch-b
```

在 `patch-a` 工作树中运行验收命令：

```sh
cage verify patch-a --cmd "git diff --check"
```

从主工作区再次修改 `patch-a` 工作树中的 `README.md`，然后用 `cage list` 查看状态：

```sh
# Bash
echo patch-a-2 >> .cage/worktrees/patch-a/README.md
cage list
```

```powershell
# PowerShell
Add-Content .cage\worktrees\patch-a\README.md patch-a-2
cage list
```

`patch-a` 会变为 `STALE`（工作树在验收后发生改动），`patch-b` 仍显示 `-`。不带 `--cmd` 重新运行 `cage verify`，即可复用已保存的验收命令并刷新为 `PASS`：

```sh
cage verify patch-a
```

先预览清理结果：

```sh
cage clean --id patch-a --dry-run
cage clean --id patch-b --dry-run
```

由于两个工作树都有未提交的改动，预览会显示 `dirty=yes` 并阻止清理。确认预览结果且可以丢弃这些未提交改动后，再使用 `--force` 清理示例任务：

```sh
cage clean --id patch-a --force
cage clean --id patch-b --force
```

## 合并前重新验收

手动修改任务里的代码后，可以直接重跑保存的验收命令，无需再次调用助手。

```sh
cage verify ttl-codex
```

| 结果 | 含义 | 下一步 |
| --- | --- | --- |
| `PASS` | 验收通过，任务内容和验收时的快照一致。 | 审查改动后再合并。 |
| `PASS?` | `list --fast` 跳过了快照比对。 | 用 `cage show ttl-codex` 刷新结果。 |
| `STALE` | 验收期间或通过后代码有变动，或旧版记录缺少快照。 | 重新运行 `cage verify ttl-codex`。 |
| `FAIL(code)` | 验收未通过。 | 在工作台按 `v` 查看验收日志。 |

验收命令和超时优先沿用任务保存的值，其次使用仓库配置。运行 `cage verify ttl-codex --cmd "cargo test" --verify-timeout 600` 可同时更新两项设置，后续验收和续跑都会沿用。验收默认遵循常规沙箱策略，`--unsafe-verify` 仅对本次生效。用 `cage stop <id>` 可以取消验收。手动验收保留助手的退出状态、错误和执行时间。

`cage verify --all` 依次检查所有任务。如果没有任务，或任一任务忙碌、缺少命令或验收失败，命令会以非零状态退出。

自动和手动验收都会比对命令执行前后的分支、HEAD、暂存区、工作区修改及未被忽略的未跟踪文件，排除环境准备时复制或链接的路径。建议将构建产物放在 Git 已忽略的目录。验收结果只覆盖任务工作树，目标分支在此期间可能已有新改动。

`accept` 持有任务锁时会再次检查结果。验收失败、Worker 出错、任务被停止或 Agent 退出失败时，需要在 CLI 显式传入 `--allow-failed` 批准合并。这个选项无法跳过活动任务锁、过期或进行中的验收以及本地文件保护。未配置验收的任务在成功运行或手动 `cage create` 后仍可正常合并。普通合并和压缩合并都会预检主工作区中的忽略文件及文件与目录冲突。被拦截后请先移开冲突文件，再检查任务分支。此时任务分支可能已经生成快照提交，需要重新验收。

## 审查、快照与多终端并发安全机制

- **仓库锁和任务锁** — `accept` 在创建快照、合并或压缩合并、回滚和清理期间，全程持有 `.cage/accept.lock` 和所选任务的 `.cage/locks/<id>.lock`。
- **`accept` 安全护栏：** 要求主工作区干净，并拒绝在分离 `HEAD` 状态下合并。合并前会自动为任务未提交改动打快照（自动排除环境准备时记录的复制文件和符号链接），并拒绝自动提交未跟踪（`??`）敏感文件以及在 `base_commit` 中不存在的新增/重命名/复制暂存敏感路径（如 `.env`、`.env.*`、`*.pem`、`*.key`、`id_rsa`）。文件名恰好为 `.env.example`、`.env.sample`、`.env.template` 的模板可通过检查。合并或压缩合并发生冲突时会自动中止并还原主工作区。

## 故障排查

- **`list --fast` 显示 `?` / `PASS?`：** `--fast` 按设计跳过 Git 检查。请运行不带 `--fast` 的 `cage list`（或 `cage show <id>`）获取实时改动数与经指纹核验的 `PASS` / `STALE`。
- **验收显示 `STALE`：** 验收后工作树发生了改动，或记录早于验证指纹机制。请重新运行 `cage verify <id>`。`accept` 始终会刷新验证状态并拒绝过期的通过结果。
- **任务显示 `Sandbox Tier: unknown`：** 未持久化沙箱级别（例如旧版元数据）。`show --json` 报告 `sandbox_tier: null`。
- **日志包含转义码或 ConPTY 噪声：** 使用 `cage logs <id> --plain`（或 `cage run -c --wait --plain -- git status`）。`--plain` 与 `--raw` 不能同时使用。
- **`diff` 中缺少未跟踪文件或内容被截断：** 传入 `--include-untracked`。敏感文件和已水合路径会被跳过，二进制/符号链接文件仅做摘要，单文件预览上限 64 KiB，总输出上限 256 KiB。
- **中断等待** — 中断 `cage wait` 不会停止已有 Worker。在 Unix 或 Windows 控制台中，按 Ctrl+C 中断 `run --wait` 会请求停止本次启动的 Worker。请用 `cage list` 查看其状态。
- **`clean` 拒绝清理任务：** 即使使用 `--force`，活动任务也会被阻止。请等待其完成或先运行 `cage stop <id>`。可使用 `cage clean <id> --dry-run [--json]` 只读预览将清理的项目与阻塞原因。
