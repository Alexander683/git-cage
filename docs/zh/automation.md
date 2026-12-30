# JSON 与 CI

[git-cage](../../README_ZH.md) · [English](../en/automation.md)

```bash
# 在独立工作树中运行 Rust 测试并保存最终汇总
cage run -c --wait --json -- cargo test > result.json

# 等待当前全部任务（以启动时快照为准），超时 10 分钟
cage wait --all --timeout 600 --json
```

`run -c --wait --json` 仅在 stdout 输出汇总，诊断信息输出到 stderr。结果失败时以非零状态退出。默认至少一个任务成功即可，使用 `--require-all` 则要求所有启动的任务都成功。

`cage wait` 等待已有任务完成。Ctrl+C 或 SIGTERM 只会退出等待，后台 Worker 继续运行。达到 `--timeout` 时返回非零退出码。从未运行的任务计为失败。没有任务时，`cage wait --all --json` 返回含 `success: false` 的空汇总，并以非零状态退出。

`agent` 字段表示当前或最近一次执行者，包括独立审查的助手或普通命令。追问仍使用主助手。Cage 自己的 `--json` 与 `--` 之后的宿主参数各自生效。例如 `cage run -c cache -a dsh -p "实现缓存" --wait --json -- --json` 同时请求 Cage 输出最终汇总和 DSH 输出可用于[会话绑定](adapters.md)的事件。

## JSON 格式

| 命令 | 标准输出 |
| --- | --- |
| `cage run -c --json -- git status` | 启动任务的元数据数组 |
| `cage list --json` | 任务数组，使用 `--fast` 时 `changes` 为 `null` |
| `cage show <id> --json` | 单个任务的详情，含 `primary_agent` 与 `primary_session` |
| `cage run -c --wait --json -- git status` | 本次启动任务的最终汇总 |
| `cage wait --all --json` | 开始等待时已存在的全部任务汇总 |
| `cage compare <a> <b> --json` | 两个任务的文件与补丁差异 |
| `cage clean --all --dry-run --json` | 清理预览及阻塞原因 |

前两种输出直接返回数组，其余命令返回带 `schema_version: 1` 的对象。

- `WaitSummaryJson` — `schema_version`, `require_all`, `total`, `succeeded`, `failed`, `success`, `timed_out`, `tasks[]`.
- `tasks[]` (`TaskResultJson`) — `schema_version`, `id`, `agent`, `branch`, `path`, `state`, `exit_code`, `verify`, `verify_stale`, `started_at_ms`, `finished_at_ms`, `duration_ms`, `changes`, `last_error`, `success`, `failure_reason`.
- `compare` — `same_base`, `identical`, `truncated`, `task_a`, `task_b`, `only_a`, `only_b`, `both_modified` (`path`, `same_content`, `note`), `diff_text`.
- `clean --all --dry-run` — `force`, `items`.
