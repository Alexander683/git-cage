# 助手适配器

[git-cage](../../README_ZH.md) · [English](../en/adapters.md)

## 内置非交互适配器

`git-cage` 以非交互模式启动助手。工作台显示日志，不转发键盘输入。使用内置或自定义适配器时**必须传入非空 `-p / --prompt` 或 `--prompt-file`**（传入 `-` 可从 stdin 读取。通用 `-- <cmd...>` 命令透传不受此限）。在 Windows 上，npm/pnpm/yarn 生成的 `.cmd` shim（如 `codex.cmd`、`claude.cmd`、`gemini.cmd`、`dsh.cmd`、`opencode.cmd`）会被自动解包并直接启动 `node.exe` 或真实 `.exe`，通用 `.cmd`/`.bat` 脚本则经严格校验与转义防御 BatBadBut 注入。

| 适配器 | 首次运行命令 | 自动批准参数 | 已绑定 ID 的续跑方式 | 未绑定 ID 的续跑方式 |
| --- | --- | --- | --- | --- |
| `codex` | `codex exec ... <prompt>` | `--dangerously-bypass-approvals-and-sandbox` | `codex exec resume <id> ... <prompt>` | `exec resume --last` |
| `claude` | `claude --session-id <uuid> ... -p <prompt>` | `--dangerously-skip-permissions` | `claude --resume <uuid> ... -p <prompt>` | 旧任务使用 `--continue` |
| `dsh` | `dsh headless ... <prompt>` | `--approval-policy never` | `dsh headless --session-id <id> ... <prompt>` | 需指定已有会话 ID |
| `gemini` | `gemini ... --prompt <prompt>` | `--approval-mode yolo` | `gemini --resume <uuid> ... --prompt <prompt>` | `--resume latest` |
| `opencode` | `opencode run ... <prompt>` | `--auto` | `opencode run --session <id> ... <prompt>` | `run --continue` |
| `aider` | `aider ... --message <prompt>` | `--yes-always` | 不绑定 ID | Aider 自行处理 `--restore-chat-history` |

## 会话绑定

首次正常运行时，任务会绑定主助手。对于旧任务，Cage 将已保存的上次执行者视为主助手，普通命令除外。宿主 CLI 管理对话，Cage 将绑定信息保存在任务元数据中，不扫描宿主对话文件或数据库，也不安装钩子。`cage run <id> -p "..."` 与工作台 `r` 使用相同的续跑规则。

- **Codex** — Cage 只检查一段有大小限制的启动输出副本，核对工作树路径和会话 UUID。`persist_logs = false` 时仍可识别。启动头格式变化、缺失或无法识别时，可能无法获得 ID。显式传入 `-a codex -- --json` 后，Cage 可识别 `thread.started` 事件。
- **Claude Code** — Cage 首次正常运行时传入新 UUID，助手成功退出后保存该 UUID。旧记录可能缺少此字段。
- **DSH、Gemini 和 OpenCode** — 若希望自动获取 ID，首次运行时可要求宿主输出事件流。Cage 会检查起始事件中 DSH 的 `session`（`sessionId`）、Gemini 的 `init`（`session_id`）或 OpenCode 的 `step_start`（`sessionID`）。默认文本输出无法建立精确绑定。
- **Aider** — 由 Aider 自行管理历史文件，Cage 不读取或重定向该文件。

```sh
cage run -c cache -a dsh -p "实现缓存" --wait -- --json
cage run cache -p "补充过期测试" --wait
cage run -c docs -a gemini -p "更新 API 文档" --wait -- --output-format stream-json
cage run -c parser -a opencode -p "优化解析器" --wait -- --format json
```

宿主需要在启动头部输出可识别的事件（有界头部预算内的前置非 JSON stderr 提示会被跳过）。格式变化或事件截断仍可能导致无法获取 ID。上表最后一列说明了成功执行后未获得 ID 时的续跑方式。

请把 `-a` 和 Cage 选项写在 `--` 前面。`--` 之后的参数属于调用方自负的高级透传通道：Cage 会原样传给宿主 CLI，日志保留宿主原始格式；Cage 自己的 `--json` 只控制启动信息或结果汇总格式，不会要求宿主输出事件流。Cage **不会**完整解析各宿主 CLI 的参数语法，也不保证任意透传参数（例如写在 `resume` 子命令之前的 Codex 选项如 `-m o3 resume ...`，或其他宿主自定义的会话切换参数）不与会话管理冲突；Cage 只保留少量高风险护栏——`dsh`/`gemini`/`opencode` 的显式会话参数校验、首次绑定时的 `--help`/`--version` 拦截，以及 Codex 在 `--last` 降级续跑时禁止 `--all`、在 `--one-shot` 时禁止首词 `resume`/`fork` 与 `--last`/`--all`，以防止静默跨工作树误选会话。如需查看宿主版本且不绑定会话，可执行普通命令 `cage run foo -- claude --version`。

如果任务尚未精确绑定、但你已有明确的宿主会话，可以在带提示词的命令中使用 `-a dsh -- --session-id <id>`、`-a gemini -- --resume <uuid>` 或 `-a opencode -- --session <id>`。助手成功退出后会确认该 ID。已绑定的 ID 不能被替换，这几种宿主也不能在 `--one-shot` 中指定已有会话。

DSH 的 `--session-id` 用于恢复已有会话。如果之前的文本模式运行未能取得 ID，需先通过 CLI 显式指定，之后才能从工作台追问。一旦有了精确 ID，恢复失败会直接报错，Cage 不会改用最近会话重试。

## 独立审查

`cage run foo --one-shot -p "独立审查这份实现"` 会开启新对话。**工作树、文件改动和验收配置仍然共享。** 本次运行有自己的状态、耗时、退出码和验收结果。失败或停止不会改变主绑定。

使用同一助手做独立审查需要精确绑定。依赖最近会话的助手如果在同一目录被手动启动，之后续跑的会话可能发生变化。对于绑定了 Codex 的任务，可用 `cage run foo -a claude --one-shot -p "审查代码"` 临时调用其他助手。对未绑定的任务显式指定 `-a` 做独立审查后，任务仍保持未绑定。选择其他适配器时，请确认它与主助手使用各自独立的会话存储。

## 自定义适配器模板

将下列配置加入仓库根目录的 `.cage.toml`。

```toml
[adapters.local]
program = "my-agent"
args = ["run"]
resume_args = ["resume", "--last"]
prompt_flag = "-p"
auto_approve_args = ["--yes"]
rw_config_dirs = []
```

上面的 `[adapters.local]` 示例假设本地程序名为 `my-agent`，支持 `run` 和 `resume --last`。接入其他 CLI 或内部工具时，将 `program` 改为实际可执行文件名，并按该 CLI 支持的参数修改数组（每个元素代表一个参数）。

```sh
cage run -c review -a local -p "审查解析器" --wait
cage run review -p "补充空输入的边界测试"
```

配置非空的 `resume_args` 即可启用同适配器续跑（续跑时替代 `args`）。若未设置 `resume_args`，请新建任务，或先配置宿主的续跑命令再追问。自定义适配器（包括覆盖内置名称的配置）无法精确绑定会话，因此不能使用同一适配器做独立审查。

自定义适配器同样要求非空提示词，默认作为位置参数传递。可用 `prompt_flag` 指定前置参数名，或在任一参数数组内用 `{prompt}` 指定插入位置（优先级最高）。`auto_approve_args` 与内置助手遵循相同的沙箱与自动批准防卡死策略。
