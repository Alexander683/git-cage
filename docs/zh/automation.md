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

## 在 Python 中处理失败结果

`cage run -c <id> --wait --json` 中任务失败时会返回非零退出码，但仍会在 stdout 输出 `schema_version: 1` 的汇总；而启动前失败（例如 `--base` 指定的修订不存在）会在 stderr 输出诊断信息且 stdout 为空。解析 JSON 前应先检查 stdout，避免抛出二次 `JSONDecodeError` 而掩盖原始错误。

```python
import json
from pathlib import Path
import subprocess
import tempfile


def run_wait_json(repo: Path, args: list[str]) -> tuple[int, dict | None, str]:
    proc = subprocess.run(
        ["cage", *args], cwd=repo, capture_output=True, text=True
    )
    summary = None
    raw = proc.stdout.strip()
    if raw:
        try:
            data = json.loads(raw)
        except json.JSONDecodeError:
            pass
        else:
            if isinstance(data, dict) and data.get("schema_version") == 1:
                summary = data
    return proc.returncode, summary, proc.stderr.strip() or raw


with tempfile.TemporaryDirectory() as tmp:
    repo = Path(tmp)
    subprocess.run(["git", "init"], cwd=repo, check=True, capture_output=True)
    subprocess.run(["git", "config", "user.name", "Example"], cwd=repo, check=True)
    subprocess.run(
        ["git", "config", "user.email", "example@local"], cwd=repo, check=True
    )
    (repo / "README.md").write_text("hello\n", encoding="utf-8")
    subprocess.run(["git", "add", "README.md"], cwd=repo, check=True)
    subprocess.run(
        ["git", "commit", "-m", "init"], cwd=repo, check=True, capture_output=True
    )

    cases = [
        (
            "py-ok",
            ["run", "-c", "py-ok", "--wait", "--json", "--", "git", "status", "--short"],
        ),
        (
            "py-fail",
            [
                "run", "-c", "py-fail", "--wait", "--json", "--",
                "git", "rev-parse", "--verify", "refs/heads/missing",
            ],
        ),
        (
            "py-launch-err",
            [
                "run", "-c", "py-launch-err", "--base", "refs/heads/missing",
                "--wait", "--json", "--", "git", "status", "--short",
            ],
        ),
    ]
    created: list[str] = []
    try:
        for task_id, args in cases:
            code, summary, err = run_wait_json(repo, args)
            if summary is not None:
                created.extend(task["id"] for task in summary["tasks"])
                if code == 0 and summary["success"]:
                    print(f"{task_id}: ok (exit={code}, summary=yes)")
                else:
                    reason = (
                        summary["tasks"][0]["failure_reason"]
                        if summary["tasks"]
                        else "no tasks"
                    )
                    print(
                        f"{task_id}: task failed "
                        f"(exit={code}, summary=yes, reason={reason})"
                    )
            else:
                detail = err.splitlines()[0] if err else "<empty>"
                print(
                    f"{task_id}: launch error "
                    f"(exit={code}, summary=no, stderr={detail})"
                )
    finally:
        if created:
            subprocess.run(
                ["cage", "clean", "--force", *created],
                cwd=repo,
                check=True,
                capture_output=True,
            )
```

不带 `--wait` 的后台调用 `cage run -c <id> --json -- git ...` 返回的是已启动任务的 JSON 数组，而不是 `WaitSummaryJson` 对象，因为单次 `run` 可以同时启动多个任务（例如多助手或 `-n`），并在任务结束前立即返回各任务的启动元数据。清理时请将脚本实际创建的任务 ID 传给 `cage clean --force <id...>`，避免误删仓库中的其他任务。
