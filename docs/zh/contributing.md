# 参与贡献

[git-cage](../../README_ZH.md) · [English](../../CONTRIBUTING.md)

欢迎参与 git-cage！你可以从报告一个容易复现的问题、改进一段示例或补充一个回归测试开始。**构建和测试 Cage 无需安装 AI 助手，也不需要 API Key 或付费订阅。**

## 选择任务

先看看[适合新手的任务](https://github.com/xiaopaLLL/git-cage/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22good%20first%20issue%22)和[需要帮助的任务](https://github.com/xiaopaLLL/git-cage/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22help%20wanted%22)。找到感兴趣的 Issue 后，先查看评论和关联的 PR，确认还没人接手，再留言说明你想参与。

小修正可以直接提交 PR。新增功能或调整命令行、JSON 输出、沙箱行为前，请先[创建 Issue](https://github.com/xiaopaLLL/git-cage/issues/new/choose)，一起确定改动范围。

## 本地构建与测试

安装 Git 和 [Rust 稳定版](https://rustup.rs/)（1.89 或更高版本）。Fork 仓库并将自己的 Fork 克隆到本地，在仓库根目录执行以下命令。

```sh
rustup component add rustfmt clippy
cargo build --locked
cargo run --locked -- --help
```

`cargo run` 使用当前源码构建的程序。可以先跑几项[配置测试](../../src/config.rs)，也可以试试[双助手测试](../../tests/run_wait_json.rs)，它用本地 Shell 命令模拟一个助手成功、另一个失败的情况。

```sh
cargo test --locked --lib config::tests
cargo test --locked --test run_wait_json run_wait_json_multi_agent_default_vs_require_all
```

想亲手跑一个任务，可以在 `--` 后传入普通命令。确认输出里出现 `## cage/local-check/work` 后，再清理这个示例任务。

```sh
cargo run --locked -- run --name local-check --wait --plain -- git status --short --branch
cargo run --locked -- clean --id local-check
```

## 从哪里开始读代码

| 功能 | 入口 |
| --- | --- |
| 命令行、输出与配置 | [src/cli](../../src/cli) · [src/config.rs](../../src/config.rs) |
| 工作树、差异与合并 | [src/git](../../src/git) |
| 助手命令、沙箱与后台任务 | [src/adapter](../../src/adapter) · [src/sandbox](../../src/sandbox) · [src/runner](../../src/runner) |
| 验收、冲突检测与工作台 | [src/observer](../../src/observer) · [src/ui](../../src/ui) |

各模块如何协作可参考[架构设计](architecture.md)，详细工程规范见 [AGENTS.md](../../AGENTS.md)。

- 使用 Rust 标准库线程和系统 Git。磁盘和 Git 操作放在界面主线程之外执行。引入新依赖前请先讨论。
- 返回错误时附上上下文。生产代码中禁止使用 `unwrap()` 和 `expect()`。
- 在临时 Git 仓库中运行测试，优先复用[测试辅助代码](../../tests/common)或相邻用例的写法。测试应能离线运行，使用本地命令模拟助手。

## 提交 Pull Request

1. 从 `main` 创建分支，名称尽量体现改动内容，例如 `fix/doctor-hint`。一次 PR 聚焦一件事，用简短的提交信息说明改动。
2. 修复 Bug 时补充回归测试。行为有变化时同步更新相关中英文文档，需要翻译协助可以在 PR 中说明。
3. 从自己的 Fork 向 `main` 提交 PR。如有关联 Issue 请附上链接，说明验证平台、检查内容和结果，以及哪些检查没能运行。

改动代码时，请在自己的平台上按顺序运行以下检查。如果只改了文档，核对相关链接、示例和排版即可，可以跳过 Rust 检查。

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --lib --bins -- -D warnings -D clippy::unwrap_used -D clippy::expect_used
cargo test
```

如果主要改动有 AI 参与，请简要说明它帮你做了什么。请亲自审查、测试并确保能解释提交的内容。请勿在 Issue 或 PR 中贴出凭证、私人提示词或助手对话记录。
