# Command reference

[git-cage](../../README.md) · [简体中文](../zh/commands.md)

Use `cage --version` (`-V`), `cage help <command>`, or `cage <command> --help` (`-h`).

[doctor](#doctor) · [init](#init) · [create](#create) · [run](#run) · [stop](#stop) · [ui](#ui) · [list](#list) · [show](#show) · [diff](#diff) · [compare](#compare) · [logs](#logs) · [open](#open) · [verify](#verify) · [accept](#accept) · [wait](#wait) · [clean](#clean)

## doctor

`cage doctor`

Check Git, agents, editors, host sandbox tier, and print tailored `Next Steps` guidance.

## init

`cage init`

`--write-config`

Prepare `.cage/`. With `--write-config`, creates a default `.cage.toml` if absent.

## create

`cage create <id> [--base <ref>]`

Create a task branch (`cage/<id>/work`) and worktree from `HEAD` or the given revision, prepare [configured files](configuration.md), allocate a port and save an `IDLE` task. No agent or background worker starts. A duplicate ID fails.

Use a nonempty ID of lowercase ASCII letters, digits, hyphens and underscores, without a leading hyphen. Avoid reserved device names such as `con` and `nul`. Supply exact IDs for existing tasks. Cage rejects invalid IDs instead of rewriting them. Existing legacy tasks with a leading hyphen can still be listed, inspected, accepted, stopped and cleaned (put options before `--`, e.g. `cage clean -- -foo`).

Existing metadata, worktrees and legacy `cage/<id>` branches remain supported. See the [migration table](../../CHANGELOG.md#breaking-changes-and-migration-from-v03x).

## run

`cage run [OPTIONS] [ID] [-- <COMMAND>...]`

### Choose or create a task

| Command | Effect |
| --- | --- |
| `cage run foo -a codex -p "Build"` | Use existing `foo`. Bind Codex on its first regular agent run. |
| `cage run foo -p "Add tests"` | Continue with the primary agent in the same worktree. |
| `cage run -c foo -a codex -p "Build"` | Create `foo` and start it. An existing `foo` is an error. |
| `cage run foo --create -a codex -p "Build"` | Same shortcut with `--create` after the ID. |
| `cage run -c -a codex -p "Build"` | Create a task named `run-<Unix ms>` with a suffix on collision. |
| `cage run -c smoke -- git status --short` | Create `smoke` and run a command without binding an agent. |
| `cage run foo -- cargo test` | Run a command in existing `foo`. Keep its primary binding. |

Without `-c` / `--create`, an existing ID is required. Only new tasks accept `--base <ref>` or multiple `-a` / `--agent` values. Cage checks executables before creating a batch. Each agent starts from the same commit in an independent worktree.

```sh
cage run -c ttl -a codex,claude -p "Expire cached entries after their TTL" --verify "cargo test" --ui
cage run -c parser -a codex,codex --prompt-file task.txt --wait --json
cage run -c --wait --plain -- git status --short --branch
```

The first two examples create `ttl-codex`, `ttl-claude` and `parser-codex-1`, `parser-codex-2`. Repeated agents are numbered. Generated IDs get extra suffixes on collision. Use `cage list` to check the names.

### Agents, prompts and independent runs

- Give agents a nonempty `-p` / `--prompt <text>` or `--prompt-file <path>`. Pass `-` to either to read UTF-8 from stdin. Stdin conflicts with `--ui`.
- With `-a` — or on an existing bound task with `-p` / `--prompt-file` — arguments after `--` go to the selected or primary host CLI. Without `-a` and without a prompt, `-- <command>...` runs a generic command even on a bound task. Generic commands do not accept prompts.
- Once bound, omitting `-a` on a follow-up or naming the same agent resumes the primary session according to [adapter support](adapters.md). Switching agents requires `--one-shot`.
- `cage run foo -a claude --one-shot -p "Review"` starts a separate conversation **in the same worktree**. Edits persist and the latest execution result updates. Normal runs and dashboard `r` still target the original agent and session.
- `--one-shot` requires an existing task and one agent. On an unbound task specify `-a` and the task stays unbound. On a bound task the primary agent is the default, but same-agent reviews require an exact session binding. Generic commands and `--create` cannot be combined with `--one-shot`.

### Execution and output

- The default launches a detached worker and returns the task ID. Only one run or check may be active per task. `--ui` opens the dashboard focused on the first launch and conflicts with `--wait` and `--json`.
- `--verify <cmd>` and `--verify-timeout <seconds>` set the check and timeout saved for later runs and dashboard follow-ups. The check runs after a successful exit. See [agent permissions](security.md) for `--no-sandbox`, `--unsafe-verify` and `--unsafe-auto-approve`.
- `--wait` streams the saved log for a single task or prints a multi-task summary. A successful result requires exit code 0 and a passing check if configured. One successful task suffices by default. `--require-all` requires `--wait` and makes every task count.
- `--plain` strips ANSI and ConPTY sequences. `--raw` keeps raw bytes (default). Both require `--wait` and conflict with each other and `--json`.
- `--json` returns launched tasks (`id`, `agent`, `branch`, `path`, `port`, `log_path`) as an array. `--wait --json` prints only the [final summary](automation.md) on stdout.

## stop

`cage stop <id>...` or `cage stop --all`

`cage stop foo bar` requests cancellation for both runs or checks before waiting up to ten seconds for the whole batch. Workers receive stop requests through per-task sentinel files. Already idle tasks need no action. A missing task or failed stop results in a nonzero exit while the other selected tasks are still processed. `stop --all` succeeds if nothing is running.

For `stop`, `verify`, `wait` and `clean`, give one or more IDs **or** `--all`. Duplicate IDs count once. An invalid ID rejects the selection.

## ui

`cage ui`

`--no-sandbox`, `--unsafe-verify`, `--unsafe-auto-approve`

Open the dashboard for all tasks. Options apply when dispatching follow-up prompts (`r`).

## list

`cage list`

`--fast`, `--json`

Show task IDs, current or last agents, state (`ACTIVE`, `VERIFYING`, `EXITED(code)`, `ERROR`, `KILLED`, `IDLE`), branches, ports, verification results, duration, change counts, and `last_error`. `--fast` makes no Git calls per task: change counts display as `?` (JSON `changes: null`), unchecked fingerprinted passes show `PASS?`, and legacy un-fingerprinted passes show `STALE`. Normal `list` rechecks fingerprints and shows `PASS` or `STALE`. JSON rows include `started_at_ms`, `finished_at_ms`, `duration_ms`, `changes`, and `last_error`.

## show

`cage show <id>`

`--json`

Show detailed metadata and status for one task, including `primary_agent`, `primary_session` (`none`, `fresh`, `host`, or `exact`), current/last `agent`, and the real persisted `sandbox_tier` (or `unknown` in text / `null` in JSON when no tier was recorded, such as legacy records). Never exposes `verify_cmd`, raw session IDs, prompts, environment variables, or raw command arguments.

## diff

`cage diff <id>`

`--stat`, `--include-untracked`

Show changes since the task's base commit. `--stat` shows only statistics and untracked paths. `--include-untracked` is read-only and adds untracked text previews/stats, skips sensitive files and hydrated paths, summarizes binary/symlink/non-regular files safely, and caps previews at 64 KiB per file and 256 KiB total with UTF-8-safe truncation.

## compare

`cage compare <id-a> <id-b>`

`--stat`, `--json`

Compare two tasks without changing either worktree. Their base commits may differ. The report groups paths under `only_a`, `only_b` and `both_modified`. For shared paths, `same_content` indicates whether the resulting files match. Use `--stat` to omit the size-limited patch.

## logs

`cage logs <id>`

`--tail <LINES>`, `-f, --follow`, `--plain`, `--raw`

Print saved terminal output (optionally last `N` lines), or follow a running task's log until it finishes. `--plain` strips ANSI/ConPTY control sequences into clean UTF-8 text. With `--tail`, it counts visible non-empty lines. `--raw` emits unfiltered raw bytes (the default) and is mutually exclusive with `--plain`. `--follow` handles log rollover.

## open

`cage open <id>`

`--with <editor>`

Launch the specified editor or auto-detect `cursor`, `code`, then `zed`.

## verify

`cage verify <id>...` or `cage verify --all`

`--cmd <cmd>`, `--verify-timeout <seconds>`, `--unsafe-verify`

`cage verify foo bar --cmd "cargo test" --verify-timeout 600` saves the overrides and checks each selected worktree in turn. Missing, busy or failing tasks and absent check commands cause a nonzero exit. Other valid tasks still run unless interrupted. No agent is launched and the primary binding is preserved.

## accept

`cage accept <id>`

`--squash`, `--keep`, `--allow-failed`

Merge the selected task into the current branch, optionally as one commit with `--squash`. Cage removes only the accepted task by default. `--keep` retains it. Other tasks may still be running. A stale or legacy un-fingerprinted pass requires a fresh `cage verify <id>`.

## wait

`cage wait <id>...` or `cage wait --all`

`--timeout <SECONDS>`, `--json`, `--require-all`

Wait for existing tasks without stopping them. Ctrl+C/SIGTERM exits waiting without stopping background workers. `--timeout` exits non-zero when reached. `--json` prints `WaitSummaryJson` on stdout. Default requires at least one task to succeed. `--require-all` requires every target. Idle tasks that have never run count as failures. Missing IDs fail the entire selection. When there are no tasks, `wait --all --json` still prints an empty summary and exits nonzero.

## clean

`cage clean <id>...` or `cage clean --all`

`--force`, `--dry-run`, `--json`

```sh
cage clean foo bar --dry-run --json
cage clean foo bar
cage clean --all --dry-run
```

`clean` requires explicit targets even with `--force` or `--dry-run`. `--all` includes legacy task branches and orphaned metadata. It succeeds on an empty selection. `--dry-run` previews only the selected tasks without changes. Cage reports blockers per task. Blockers alone do not fail the preview. `--json` requires `--dry-run`. An unknown ID fails the selection, including previews.

Cage acquires all selected task leases in stable order and checks every target before deleting any. Local edits, unmerged branches and unmerged detached HEAD commits block the batch. Git may still consider a squash-merged branch unmerged. **`--force` can discard all of these changes, including untracked files.** Active tasks, pending launches, Git-locked worktrees and directories that no longer match their Git registrations remain protected. Unexpected Git or filesystem errors during deletion may leave a partially completed batch. Check the report and `cage list` before retrying.

## Compare two patches with Git and Cage

This walkthrough uses only Git, Cage, and your shell (no agent account or network access).

Create a disposable repository with an initial commit (configure `user.name` and `user.email` first if unset):

```sh
git init demo
cd demo
echo base > README.md
git add README.md
git commit -m "initial"
```

On PowerShell, replace `echo base > README.md` with `Set-Content README.md base`.

Run two tasks that each append a different line to `README.md`. Each task edits its own worktree while the main checkout stays unchanged:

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

Compare the two worktrees without modifying them. `README.md` appears under `Modified in both:` as `README.md [different]`, and the diff shows `-patch-a` against `+patch-b`:

```sh
cage compare patch-a patch-b
```

Run a verification check in `patch-a`:

```sh
cage verify patch-a --cmd "git diff --check"
```

Edit `README.md` in the `patch-a` worktree from the main checkout, then check status with `cage list`:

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

`patch-a` now shows `STALE` because its worktree changed after verification (`patch-b` still shows `-`). Re-run `cage verify` without `--cmd` to reuse the saved command and refresh `PASS`:

```sh
cage verify patch-a
```

Preview cleanup first:

```sh
cage clean --id patch-a --dry-run
cage clean --id patch-b --dry-run
```

Because both worktrees have uncommitted edits, the preview reports `dirty=yes` and blocks removal. Once you have reviewed the preview and are ready to discard those uncommitted edits, force-clean the example tasks:

```sh
cage clean --id patch-a --force
cage clean --id patch-b --force
```

## Recheck a task before merging

After editing a task, run its saved check again without calling the agent.

```sh
cage verify ttl-codex
```

| Result | Meaning | Next step |
| --- | --- | --- |
| `PASS` | The check passed and the task still matches the verified snapshot. | Review the patch before merging. |
| `PASS?` | `list --fast` skipped the snapshot comparison. | Run `cage show ttl-codex` to refresh it. |
| `STALE` | The task changed during or after verification, or an older result lacks a snapshot. | Run `cage verify ttl-codex` again. |
| `FAIL(code)` | The check failed. | Press `v` in the dashboard to inspect the log. |

Cage uses the task's saved command and timeout, falling back to repository settings. To set both for future checks and follow-ups, run `cage verify ttl-codex --cmd "cargo test" --verify-timeout 600`. The usual sandbox applies. `--unsafe-verify` affects only the current check. Use `cage stop <id>` to cancel. Manual verification preserves the agent's exit status, errors and timing.

`cage verify --all` checks tasks in sequence. It exits nonzero if no tasks exist or if any task is busy, lacks a command or fails verification.

Automatic and manual checks compare the branch, HEAD, index, modified files and non-ignored untracked files before and after the command. Paths copied or linked during environment setup are excluded. Keep build output in ignored directories. A pass covers the task worktree only. The target branch may have changed since the task started.

`accept` rechecks under the task lease. Failed checks, worker errors, stopped tasks and unsuccessful agent exits require explicit CLI approval with `--allow-failed`. This flag cannot override active tasks, stale or pending checks, or local file conflicts. Tasks without configured checks can still be accepted after a successful run or `cage create`. Before either merge mode, Cage checks incoming paths for ignored files and file/directory collisions. If blocked, move the local files aside and inspect the task. A task snapshot commit may already exist and require a fresh check.

## Review, snapshots, and multi-terminal safety

- **Repository and task locks** — `accept` holds `.cage/accept.lock` and the selected task's `.cage/locks/<id>.lock` through snapshot, merge or squash, rollback and cleanup.
- **Before merging** — Requires a clean main checkout and refuses detached `HEAD`. Before merging, Cage snapshots outstanding task changes while excluding recorded hydration copies and symlinks. Snapshots refuse untracked (`??`) sensitive files and newly staged additions, renames, or copies whose sensitive paths were absent at `base_commit` (e.g., `.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa`). The exact names `.env.example`, `.env.sample`, and `.env.template` are exempt. On merge or squash conflicts, Cage aborts and restores the main checkout cleanly.

## Troubleshooting

- **`list --fast` shows `?` / `PASS?`:** `--fast` avoids Git work by design. Run `cage list` without `--fast` (or `cage show <id>`) for live change counts and fingerprint-verified `PASS` / `STALE`.
- **A verification shows `STALE`:** the worktree changed after the check or the record predates verification fingerprints. Run `cage verify <id>` again. `accept` always refreshes verification state and refuses stale passes.
- **A task shows `Sandbox Tier: unknown`:** no tier was persisted (for example, legacy metadata). `show --json` reports `sandbox_tier: null`.
- **Logs contain escape codes or ConPTY noise:** use `cage logs <id> --plain` (or `cage run -c --wait --plain -- git status`). `--plain` and `--raw` cannot be combined.
- **Untracked files are missing or truncated in `diff`:** pass `--include-untracked`. Sensitive and hydrated paths are skipped, binary/symlink files are summarized, previews cap at 64 KiB per file, and output caps at 256 KiB total.
- **Interrupting a wait** — `cage wait` exits without stopping existing workers. On Unix or in a Windows console, pressing Ctrl+C during `run --wait` requests cancellation of the workers it launched. Check `cage list` for their status.
- **`clean` refuses a task:** active tasks are blocked even with `--force`. Wait for completion or run `cage stop <id>` first. Use `cage clean <id> --dry-run [--json]` to preview items and blockers without changing anything.
