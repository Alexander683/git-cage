# Architecture

[git-cage](../../README.md) · [简体中文](../zh/architecture.md)

```mermaid
flowchart LR
    CREATE["cage create / run -c"] -->|"prepare task"| META[".cage/meta/id.json"]
    CLI["CLI (cage run / stop)"] -->|"launch + OK handshake"| WK["Detached cage __worker<br/>(TaskLease + SandboxGuard)"]
    WK --> PTY["One-way Output PTY<br/>(ConPTY DSR reply)"]
    PTY --> LOG[".cage/logs/id.log<br/>(0600, bounded)"]
    WK -->|"on exit 0"| VER["Verifier (--verify)"]
    WK -->|"atomic JSON"| META
    CLI -.->|".cage/locks/id.stop"| WK

    META --> SYNC["TaskSync<br/>(background poll)"]
    LOG --> TAIL["LogTailer<br/>(in-thread vt100::Parser)"]
    CR["ConflictRadar<br/>(dynamic Git poll)"] -->|"ConflictSnapshot"| BUS["AppEvent (mpsc)"]
    SYNC -->|"TasksSynced"| BUS
    TAIL -->|"TerminalDirty"| BUS
    BUS --> UI["Unified cage ui<br/>(ratatui + tui-term)"]
```

- A **task** keeps a worktree, a branch, verification settings and at most one primary agent and session. `create` prepares this environment and leaves it idle. `run -c` also launches the first run.
- An **agent** is a host CLI. It owns each **session** and its conversation. The worker can capture a primary ID from a bounded copy of startup output without changing PTY bytes or relying on log persistence. The [adapter guide](adapters.md) describes each host's policy.
- The current or last executor is recorded separately. A one-shot run uses the same files without replacing the primary binding. Dashboard follow-ups and regular CLI runs share the same session selection.
- Each run starts a detached `__worker` process. It uses the system Git executable, saves the result and exits after verification. Threads communicate through standard library channels and shared state.
- `TaskSync`, `LogTailer` and `ConflictRadar` run in the background. The log thread parses ANSI output at the pane’s dimensions and sends lightweight events to the UI.
- The radar tracks committed and uncommitted changes since each task’s `base_commit`, excluding recorded hydration copies and symlinks. An alert means multiple tasks touched the same path.
- `.cage/locks/<id>.lock` protects a task and `.cage/accept.lock` serializes merges. The worker receives stop requests through `.cage/locks/<id>.stop`.
- During `run -c`, the launcher locks `.cage/locks/<id>.launch` until all workers start or rollback finishes. This prevents another command from reusing a fast finisher while a sibling can still fail to start. An unlocked file does not block reuse.
