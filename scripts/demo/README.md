# Recording the git-cage dashboard

[English README](../../README.md) · [中文首页](../../README_ZH.md)

The checked-in GIF and screenshots show `cage 0.3.2` on Linux in WSL. The recorder now targets `cage 0.4.x`. It uses the new `run -c ttl` syntax and reads the version for the GIF title from the binary.

The recording uses a private tmux server, a temporary home and a disposable Git repository. A local `.cage.toml` maps all three adapter names to [agent.py](agent.py). It needs no agent installation or account.

## Record a new demo

Use Linux with Landlock, Git, Bash, tmux, rustup with a working Rust toolchain, Python 3, Pillow and the regular and bold DejaVu Sans Mono fonts. From the repository root, run the following with Cargo dependencies already cached.

```sh
cargo build --release --locked --offline
python3 -B scripts/demo/record.py target/release/cage target/readme-capture
```

The second argument is the output directory. Review `demo.gif`, `dashboard.png`, `conflict.png`, `diff-view.png` and `compare.png` there before replacing the files in `assets/`.

## What runs

The recorder types this command in the temporary repository.

```sh
cage run -c ttl -a codex,claude,gemini -p "Expire cached entries after their TTL" --verify "cargo test" --ui
```

1. [record.py](record.py) creates a small Rust crate with a failing expiration test. A value created at tick 10 with a lifetime of 5 must be present at 14 and absent at 15 and 16.
2. Three worker processes change the same function in different Git worktrees. One patch uses `<=` and deliberately fails the test at tick 15. The labels identify the simulated adapters and say nothing about the performance of real models.
3. Cage executes `cargo test` offline in each task. The recorder opens the failing log, the patch and the two-task comparison. It selects squash merge in the dashboard, checks Git history and reruns the tests on the merged tree.
4. [terminal.py](terminal.py) renders the ANSI cells captured by `tmux capture-pane -e` at 130 columns by 29 rows. The recorder types the launch and Git history commands into Bash in three-character steps. The GIF includes a window title and a visible typing cursor, with pauses for reviewing patches. Timing, ports and temporary paths may vary between runs.

The private server and the temporary repository are removed when the script finishes.
