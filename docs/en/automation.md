# JSON and CI

[git-cage](../../README.md) · [简体中文](../zh/automation.md)

```bash
# Run the Rust test suite in a separate worktree and capture its final summary
cage run -c --wait --json -- cargo test > result.json

# Wait for all current tasks (snapshot at start) with a 10-minute timeout
cage wait --all --timeout 600 --json
```

`run -c --wait --json` writes only the summary to stdout. Diagnostics go to stderr. A failed result sets a nonzero exit code. One successful task suffices by default. Use `--require-all` to require every launched task to succeed.

`cage wait` waits for existing tasks. Ctrl+C or SIGTERM leaves background workers running. Reaching `--timeout` returns a nonzero exit code. Tasks that have never run count as failed. When no tasks exist, `cage wait --all --json` returns an empty summary with `success: false` and exits nonzero.

The `agent` field reports the current or last execution, including an independent review or a generic command. Follow-ups still use the primary agent. Cage's `--json` is separate from host arguments passed after `--`. For example, `cage run -c cache -a dsh -p "Implement the cache" --wait --json -- --json` requests both the final Cage summary and DSH events for [session binding](adapters.md).

## JSON formats

| Command | Standard output |
| --- | --- |
| `cage run -c --json -- git status` | Array of launched tasks |
| `cage list --json` | Array of tasks, with `changes: null` in fast mode |
| `cage show <id> --json` | One task with its current status, `primary_agent`, and `primary_session` |
| `cage run -c --wait --json -- git status` | Final summary for this run |
| `cage wait --all --json` | Summary of tasks present when waiting started |
| `cage compare <a> <b> --json` | Files and patch differences between two tasks |
| `cage clean --all --dry-run --json` | Cleanup preview and blockers |

The first two commands return plain arrays. The others return objects with `schema_version: 1`.

- `WaitSummaryJson` — `schema_version`, `require_all`, `total`, `succeeded`, `failed`, `success`, `timed_out`, `tasks[]`.
- `tasks[]` (`TaskResultJson`) — `schema_version`, `id`, `agent`, `branch`, `path`, `state`, `exit_code`, `verify`, `verify_stale`, `started_at_ms`, `finished_at_ms`, `duration_ms`, `changes`, `last_error`, `success`, `failure_reason`.
- `compare` — `same_base`, `identical`, `truncated`, `task_a`, `task_b`, `only_a`, `only_b`, `both_modified` (`path`, `same_content`, `note`), `diff_text`.
- `clean --all --dry-run` — `force`, `items`.
