# Contributing to git-cage

[git-cage](README.md) · [简体中文](docs/zh/contributing.md)

Thanks for helping improve Cage. A small bug report, a clearer example or a regression test is a good place to start. **You can build and test Cage without an agent CLI, API key or AI subscription.**

## Find something to work on

Browse [good first issues](https://github.com/xiaopaLLL/git-cage/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22good%20first%20issue%22) or [help wanted](https://github.com/xiaopaLLL/git-cage/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22help%20wanted%22). Check the comments and linked pull requests, then leave a short note if you'd like to take an issue.

Small fixes can go straight to a pull request. For a new feature or a change to the CLI, JSON output or sandbox behavior, please [open an issue](https://github.com/xiaopaLLL/git-cage/issues/new/choose) first so we can agree on the scope.

## Build and test locally

Install Git and [stable Rust](https://rustup.rs/) (1.89 or newer). Fork the repository, clone your fork and run these commands from the repository root.

```sh
rustup component add rustfmt clippy
cargo build --locked
cargo run --locked -- --help
```

`cargo run` uses your local build. Try a few [configuration tests](src/config.rs) or run a [two-agent test](tests/run_wait_json.rs) that simulates success and failure with local shell commands.

```sh
cargo test --locked --lib config::tests
cargo test --locked --test run_wait_json run_wait_json_multi_agent_default_vs_require_all
```

To try a task yourself, pass a command after `--`. Look for `## cage/local-check/work` in the output, then remove the example task.

```sh
cargo run --locked -- run --name local-check --wait --plain -- git status --short --branch
cargo run --locked -- clean --id local-check
```

## Where to make changes

| Area | Start here |
| --- | --- |
| Commands, output and configuration | [src/cli](src/cli) · [src/config.rs](src/config.rs) |
| Worktrees, diffs and merges | [src/git](src/git) |
| Agent commands, isolation and workers | [src/adapter](src/adapter) · [src/sandbox](src/sandbox) · [src/runner](src/runner) |
| Verification, conflict detection and dashboard | [src/observer](src/observer) · [src/ui](src/ui) |

See [Architecture](docs/en/architecture.md) for how the parts fit together and [AGENTS.md](AGENTS.md) for detailed engineering guidelines in Chinese.

- Use standard Rust threads and the system Git executable. Keep disk and Git operations off the UI thread. Discuss new dependencies first.
- Return errors with context. Do not use `unwrap()` or `expect()` in production code.
- Run tests in temporary Git repositories. Reuse [test helpers](tests/common) or a nearby fixture. Keep tests offline and simulate agents locally.

## Submit a pull request

1. Create a branch from `main` with a descriptive name such as `fix/doctor-hint`. Keep the change focused and use short commit messages that explain the change.
2. Add a regression test for a bug fix. If behavior changes, update the relevant English and Chinese docs. Ask for translation help in the PR if needed.
3. Open a pull request from your fork to `main`. Link any related issue and describe what you checked, on which platform and with what results. Mention any checks you couldn't run.

For code changes, run these checks in order on your platform. For documentation alone, check the affected links, examples and formatting. You can skip the Rust checks.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --lib --bins -- -D warnings -D clippy::unwrap_used -D clippy::expect_used
cargo test
```

If AI helped write a substantial part of the change, mention how you used it. Review and test the result yourself, and be ready to explain it. Keep credentials, private prompts and agent transcripts out of issues and pull requests.
