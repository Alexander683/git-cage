# 架构设计

[git-cage](../../README_ZH.md) · [English](../en/architecture.md)

```mermaid
flowchart LR
    CREATE["cage create / run -c"] -->|"准备任务"| META[".cage/meta/id.json"]
    CLI["CLI (cage run / stop)"] -->|"拉起 + OK 握手"| WK["独立后台 cage __worker<br/>(TaskLease + SandboxGuard)"]
    WK --> PTY["单向只读输出 PTY<br/>(兼容 ConPTY DSR 应答)"]
    PTY --> LOG[".cage/logs/id.log<br/>(0600, 有界刷盘)"]
    WK -->|"退出码 0 后"| VER["Verifier (--verify)"]
    WK -->|"原子写入 JSON"| META
    CLI -.->|".cage/locks/id.stop"| WK

    META --> SYNC["TaskSync<br/>(后台元数据同步)"]
    LOG --> TAIL["LogTailer<br/>(后台线程 vt100::Parser)"]
    CR["ConflictRadar<br/>(动态 Git 轮询)"] -->|"ConflictSnapshot"| BUS["AppEvent (mpsc)"]
    SYNC -->|"TasksSynced"| BUS
    TAIL -->|"TerminalDirty"| BUS
    BUS --> UI["统一工作台 cage ui<br/>(ratatui + tui-term)"]
```

- **任务**拥有工作树、分支和验收配置，最多绑定一个主助手和一个主会话。`create` 只准备环境，任务保持空闲。`run -c` 还会启动首次执行。
- **助手**是宿主 CLI，由它管理**会话**及对话内容。Worker 可以从一段有大小限制的启动输出副本中识别主会话 ID，不修改 PTY 字节，也不依赖日志持久化。各宿主的策略见[助手适配器](adapters.md)。
- 当前或最近一次执行者单独记录。独立审查共享文件并保留主绑定。工作台追问与命令行普通续跑使用相同的会话选择规则。
- 每次执行启动独立的 `__worker` 进程。它通过系统 Git 管理工作树，在任务和验收结束后保存结果并退出。线程通过标准库的通道和共享状态通信。
- `TaskSync`、`LogTailer` 和 `ConflictRadar` 分别在后台同步任务、解析日志和检查重叠路径。终端解析器按窗格尺寸更新，只向界面发送轻量事件。
- 冲突检测以每个任务的 `base_commit` 为起点，涵盖已提交和未提交的改动，排除环境准备时记录的复制文件和符号链接。多个任务修改同一路径时，界面显示提醒。
- `.cage/locks/<id>.lock` 保护单个任务，`.cage/accept.lock` 串行化合并。停止请求通过 `.cage/locks/<id>.stop` 传达给后台进程。
- `run -c` 会锁定 `.cage/locks/<id>.launch`，直到全部 Worker 启动成功或回滚结束。即使一个任务提前退出，其他命令也无法在同批任务仍可能回滚时复用它。文件解锁后不影响复用。
