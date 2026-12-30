# Agent adapters

[git-cage](../../README.md) · [简体中文](../zh/adapters.md)

## Built-in non-interactive adapters

Cage runs agents non-interactively. The dashboard displays their output without forwarding keyboard input. Every built-in and custom adapter requires a non-empty `-p / --prompt` or `--prompt-file` (pass `-` to read from stdin). Generic `-- <cmd...>` commands do not need a prompt. On Windows, npm/pnpm/yarn `.cmd` shims (e.g., `codex.cmd`, `claude.cmd`, `gemini.cmd`, `dsh.cmd`, `opencode.cmd`) are unwrapped to invoke `node.exe` or the target `.exe` directly, while generic `.cmd`/`.bat` scripts are validated and escaped against BatBadBut injection.

| Adapter | Initial command | Auto-approval flag | Follow-up with a bound ID | Without an ID |
| --- | --- | --- | --- | --- |
| `codex` | `codex exec ... <prompt>` | `--dangerously-bypass-approvals-and-sandbox` | `codex exec resume <id> ... <prompt>` | `exec resume --last` |
| `claude` | `claude --session-id <uuid> ... -p <prompt>` | `--dangerously-skip-permissions` | `claude --resume <uuid> ... -p <prompt>` | `--continue` for legacy tasks |
| `dsh` | `dsh headless ... <prompt>` | `--approval-policy never` | `dsh headless --session-id <id> ... <prompt>` | Requires an existing session ID |
| `gemini` | `gemini ... --prompt <prompt>` | `--approval-mode yolo` | `gemini --resume <uuid> ... --prompt <prompt>` | `--resume latest` |
| `opencode` | `opencode run ... <prompt>` | `--auto` | `opencode run --session <id> ... <prompt>` | `run --continue` |
| `aider` | `aider ... --message <prompt>` | `--yes-always` | No ID binding | Aider manages `--restore-chat-history` |

## Session binding

The first regular agent run selects the task's primary agent. The host CLI owns the conversation. For a legacy task, the last saved agent becomes the primary agent unless it was a generic command. Cage stores the binding in task metadata, never scans the host's conversation files or databases and installs no hooks. `cage run <id> -p "..."` and dashboard `r` use the same policy.

- **Codex** — Cage checks a bounded copy of the startup banner for a matching worktree and session UUID. This works with `persist_logs = false`. A changed, missing or unrecognized banner can leave a task without an ID. Explicitly requesting host JSON with `-a codex -- --json` enables recognition of `thread.started`.
- **Claude Code** — Cage supplies a new UUID on the first regular run and saves it after a successful agent exit. Older records may lack a UUID.
- **DSH, Gemini and OpenCode** — To capture an ID automatically, request the host's event stream on the first run. Cage checks the opening event for DSH's `session` (`sessionId`), Gemini's `init` (`session_id`) or OpenCode's `step_start` (`sessionID`). Their default text output does not establish an exact binding.
- **Aider** — Aider controls its own history. Cage does not read or redirect that file.

```sh
cage run -c cache -a dsh -p "Implement the cache" --wait -- --json
cage run cache -p "Add expiration tests" --wait
cage run -c docs -a gemini -p "Update API docs" --wait -- --output-format stream-json
cage run -c parser -a opencode -p "Optimize the parser" --wait -- --format json
```

The host must emit a recognized event near startup (leading non-JSON stderr notices within the bounded header budget are skipped). A format change or a truncated event can prevent ID capture. The last column of the table describes follow-ups without an ID after a successful run.

Put `-a` and Cage options before `--`. Arguments after `--` are an expert passthrough owned by the caller: they are forwarded verbatim to the host CLI, and output stays in its native format in the log. Cage's own `--json` controls launch or result summaries and does not request host events. Cage does not parse full host CLI grammars or guarantee that arbitrary passthrough flags (such as Codex flags placed before a `resume` subcommand, e.g. `-m o3 resume ...`, or host-specific session switches on other CLIs) will not conflict with session handling; it only enforces targeted guardrails — explicit session selectors for `dsh`/`gemini`/`opencode`, `--help`/`--version` during initial binding, and Codex's `--all` on `--last` fallback plus leading `resume`/`fork` and `--last`/`--all` under `--one-shot` to prevent silent cross-worktree session selection. To inspect a host without binding a session, use a generic command such as `cage run foo -- claude --version`.

If the task lacks a bound ID and you know an existing host session, you can supply `-a dsh -- --session-id <id>`, `-a gemini -- --resume <uuid>` or `-a opencode -- --session <id>` with the prompt. A successful agent exit confirms that ID. You cannot replace a bound ID or pass session selectors to `--one-shot` for these hosts.

DSH uses `--session-id` to reopen a session. After a native text run with no ID captured, DSH needs this explicit CLI step before dashboard follow-ups work. If an exact resume fails, Cage reports the failure without retrying the host's latest conversation.

## Independent reviews

`cage run foo --one-shot -p "Review the implementation"` uses a new conversation. **The worktree, file edits and verification settings are shared.** The run gets its own status, duration, exit code and check result. A failure or stop leaves the primary binding intact.

A same-agent review requires an exact binding. When the agent relies on the most recent session, manually launching it in the same directory may change which conversation it resumes. On a Codex task, use `cage run foo -a claude --one-shot -p "Review"` to ask another agent. On an unbound task, select `-a` for the review and the task stays unbound. Choose a different adapter only if it uses independent session storage.

## Custom adapter template

Add this section to the repository’s `.cage.toml`.

```toml
[adapters.local]
program = "my-agent"
args = ["run"]
resume_args = ["resume", "--last"]
prompt_flag = "-p"
auto_approve_args = ["--yes"]
rw_config_dirs = []
```

The `[adapters.local]` example above assumes a CLI named `my-agent` with `run` and `resume --last` commands. Set `program` to your CLI executable and adjust each argument array element to match your tool.

```sh
cage run -c review -a local -p "Review the parser" --wait
cage run review -p "Add edge-case tests for empty input"
```

Set nonempty `resume_args` to enable resuming the same adapter (these replace `args` on resume). Without `resume_args`, use a new task or configure the host's resume command before sending a follow-up. Custom adapters, including overrides of built-in names, have no exact binding, so a same-adapter one-shot review is unavailable.

Prompts are always required for custom adapters and are positional by default. Set `prompt_flag` to precede the prompt, or place `{prompt}` in either argument list to control its exact placement (takes priority). Cage applies the same sandbox and auto-approve guard to `auto_approve_args` as for built-in agents.
