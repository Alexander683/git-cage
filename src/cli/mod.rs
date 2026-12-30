mod compare;
mod inspect;
mod output;
mod run;
mod show;
mod targets;
mod verify;
mod wait;

use crate::{config::CageConfig, git};
use anyhow::Result;
use clap::{Parser, Subcommand};
use inspect::{accept_task, clean, doctor, open_task};
use run::{create, dashboard, run, stop_tasks, UiLaunchOptions};
use std::path::{Path, PathBuf};
use targets::Targets;

#[derive(Debug, Parser)]
#[command(
    name = "cage",
    version,
    about = "Manage isolated Git worktrees for concurrent coding agents"
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
    /// Check installed tools and sandbox support.
    Doctor,
    /// Prepare the repository for cage worktrees.
    Init {
        /// Create .cage.toml with defaults if it does not exist.
        #[arg(long)]
        write_config: bool,
    },
    /// Create and hydrate an idle task without starting an agent.
    Create {
        /// Exact task ID for the worktree and branch.
        id: String,
        /// Start the task branch at this Git revision (default: HEAD).
        #[arg(long)]
        base: Option<String>,
    },
    /// Run in an existing task, or create one with -c.
    ///
    /// Without -a, a prompt continues the primary agent and -- starts a command.
    /// With -a, arguments after -- go directly to that agent.
    #[command(
        after_help = "Examples:\n  cage run -c parser -a codex -p 'Build the parser'\n  cage run parser -p 'Add tests'\n  cage run parser -- git status\n  cage run -p 'Continue' -- -leading-dash-id"
    )]
    Run(RunOptions),
    /// Check tasks in sequence using saved or configured checks. Any failure fails the command.
    Verify {
        #[command(flatten)]
        targets: Targets,
        /// Override and save the verification shell command.
        #[arg(long)]
        cmd: Option<String>,
        /// Override and save the verification timeout.
        #[arg(long, value_name = "SECONDS")]
        verify_timeout: Option<u64>,
        /// Disable OS filesystem write sandboxing for this verification only.
        #[arg(long)]
        unsafe_verify: bool,
    },
    /// Wait for existing background tasks to finish without stopping them on Ctrl+C.
    Wait {
        #[command(flatten)]
        targets: Targets,
        /// Stop waiting after this many seconds and exit non-zero.
        #[arg(long, value_name = "SECONDS")]
        timeout: Option<u64>,
        /// Print final task results as JSON on stdout.
        #[arg(long)]
        json: bool,
        /// Require every target task to succeed (default: at least one succeeds).
        #[arg(long)]
        require_all: bool,
    },
    /// Stop selected background tasks and verification checks.
    Stop {
        #[command(flatten)]
        targets: Targets,
    },
    /// Show the unified live dashboard for all tasks.
    Ui {
        /// Disable sandboxing when resuming tasks from the dashboard.
        #[arg(long)]
        no_sandbox: bool,
        /// Disable OS filesystem write sandboxing for --verify commands.
        #[arg(long)]
        unsafe_verify: bool,
        /// Enable agent auto-approval flags even without OS filesystem sandboxing.
        #[arg(long)]
        unsafe_auto_approve: bool,
    },
    /// List task status, verification results and change counts.
    List {
        /// Print the task list as JSON.
        #[arg(long)]
        json: bool,
        /// Skip change counts and verification refresh. PASS? indicates an unchecked result.
        #[arg(long)]
        fast: bool,
    },
    /// Compare two tasks' status, verification results and final code changes.
    Compare {
        /// First task ID from cage list.
        id_a: String,
        /// Second task ID from cage list.
        id_b: String,
        /// Print comparison report as JSON.
        #[arg(long)]
        json: bool,
        /// Omit the unified diff and show only summary and file sets.
        #[arg(long)]
        stat: bool,
    },
    /// Show detailed metadata and status for a single task.
    Show {
        /// Task ID from cage list.
        id: String,
        /// Print task details as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show changes since the task's starting commit.
    Diff {
        /// Task ID from cage list.
        id: String,
        /// Omit the patch and show only statistics and untracked paths.
        #[arg(long)]
        stat: bool,
        /// Include untracked files in statistics and preview up to 64 KiB per text file.
        #[arg(long)]
        include_untracked: bool,
    },
    /// Write saved task terminal output to stdout.
    Logs {
        /// Task ID from cage list.
        id: String,
        /// Show only the last N lines.
        #[arg(long, value_name = "LINES")]
        tail: Option<usize>,
        /// Follow a running task's log until it finishes.
        #[arg(short, long)]
        follow: bool,
        /// Strip ANSI/ConPTY control sequences and emit clean UTF-8 text.
        #[arg(long, conflicts_with = "raw")]
        plain: bool,
        /// Emit raw terminal output bytes without filtering (default).
        #[arg(long, conflicts_with = "plain")]
        raw: bool,
    },
    /// Open a task worktree.
    Open {
        /// Task ID to open in an editor.
        id: String,
        /// Choose an editor executable (default order: cursor, code, zed).
        #[arg(long)]
        with: Option<String>,
    },
    /// Merge a task and remove only its worktree and branch by default.
    Accept {
        /// Task ID to merge into the current branch.
        id: String,
        /// Accept a failed or stopped task. Stale checks still require cage verify.
        #[arg(long)]
        allow_failed: bool,
        /// Combine the task changes into one commit.
        #[arg(long)]
        squash: bool,
        /// Keep this task's worktree and branch after merging.
        #[arg(long)]
        keep: bool,
    },
    /// Remove selected tasks' worktrees and branches. Use --all to clean every task.
    Clean {
        #[command(flatten)]
        targets: Targets,
        /// Discard unmerged branches, uncommitted changes and untracked files.
        #[arg(long)]
        force: bool,
        /// Preview what would be removed without making any changes.
        #[arg(long)]
        dry_run: bool,
        /// Print the dry-run preview as JSON (requires --dry-run).
        #[arg(long, requires = "dry_run")]
        json: bool,
    },
}

#[derive(Debug, Default, clap::Args)]
pub(crate) struct RunOptions {
    /// Existing task ID, or new ID/prefix with -c (default with -c: run-<timestamp>).
    id: Option<String>,
    /// Create before launching. Never overwrite an existing task.
    #[arg(short, long, help_heading = "Task")]
    create: bool,
    /// Start new task branches at this revision (requires --create).
    #[arg(long, value_name = "REF", requires = "create", help_heading = "Task")]
    base: Option<String>,
    /// Agent to bind or continue. Comma-separated agents require --create.
    #[arg(short, long, value_delimiter = ',', help_heading = "Agent")]
    agent: Vec<String>,
    /// Use an independent session. Shares the task worktree and keeps file changes.
    #[arg(long, conflicts_with = "create", help_heading = "Agent")]
    one_shot: bool,
    /// Non-empty prompt (pass '-' to read from stdin).
    #[arg(short, long, help_heading = "Agent")]
    prompt: Option<String>,
    /// Read a UTF-8 prompt from a file or '-' for stdin.
    #[arg(
        long,
        value_name = "PATH",
        conflicts_with = "prompt",
        help_heading = "Agent"
    )]
    prompt_file: Option<PathBuf>,
    /// Run this shell command after success, overriding the configured check.
    #[arg(help_heading = "Verification", long)]
    verify: Option<String>,
    /// Override the verification timeout (default 300 seconds).
    #[arg(help_heading = "Verification", long, value_name = "SECONDS")]
    verify_timeout: Option<u64>,
    /// Wait for completion, streaming output for a single task or a summary table.
    #[arg(help_heading = "Output", long, conflicts_with = "ui")]
    wait: bool,
    /// Require every target task to succeed when used with --wait.
    #[arg(help_heading = "Output", long, requires = "wait")]
    require_all: bool,
    /// Strip ANSI/ConPTY control sequences from streamed --wait output.
    #[arg(
        help_heading = "Output",
        long,
        requires = "wait",
        conflicts_with = "raw"
    )]
    plain: bool,
    /// Stream raw terminal output bytes during --wait (default).
    #[arg(
        help_heading = "Output",
        long,
        requires = "wait",
        conflicts_with = "plain"
    )]
    raw: bool,
    /// Open the unified dashboard focused on the first launched task.
    #[arg(help_heading = "Output", long, conflicts_with = "wait")]
    ui: bool,
    /// Print launched task metadata as JSON, or final results with --wait.
    #[arg(help_heading = "Output", long, conflicts_with_all = ["ui", "plain", "raw"])]
    json: bool,
    /// Disable sandboxing. Agents require explicit unsafe auto-approval.
    #[arg(help_heading = "Isolation", long)]
    no_sandbox: bool,
    /// Disable OS filesystem write sandboxing for --verify commands.
    #[arg(help_heading = "Isolation", long)]
    unsafe_verify: bool,
    /// Enable agent auto-approval flags even without OS filesystem sandboxing.
    #[arg(help_heading = "Isolation", long)]
    unsafe_auto_approve: bool,
    /// Command to execute, or extra host arguments when -a is explicit.
    #[arg(last = true, value_name = "COMMAND")]
    passthrough: Vec<String>,
}

// Only annotate errors reported by clap. Never scan or rewrite the host argv.
fn migration_hint(error: &mut clap::Error) {
    use clap::error::{ContextKind, ContextValue};
    let invalid = error
        .get(ContextKind::InvalidArg)
        .or_else(|| error.get(ContextKind::InvalidSubcommand));
    let Some(ContextValue::String(arg)) = invalid else {
        return;
    };
    let tip = match arg.as_str() {
        "spawn" => "create an idle task with 'cage create foo'",
        "--name" => "create and launch with 'cage run -c foo -a codex -p \"Build\"'",
        "--resume" | "-r" => {
            "continue with 'cage run foo -p \"Continue\"'. Add --one-shot for an independent review"
        }
        "--id" => "use positional IDs, e.g. 'cage clean foo bar --dry-run'",
        "--prune-others" => {
            "use 'cage accept foo', then explicitly select other tasks with 'cage clean bar baz'"
        }
        _ => return,
    };
    error.insert(
        ContextKind::Suggested,
        ContextValue::StyledStrs(vec![tip.into()]),
    );
}

pub fn run_cli() -> Result<()> {
    let cli = Cli::try_parse().unwrap_or_else(|mut error| {
        migration_hint(&mut error);
        error.exit()
    });
    match cli.command {
        Commands::Init { write_config } => {
            let ctx = git::discover(Path::new("."))?;
            git::init_cage_dir(&ctx)?;
            if write_config {
                let path = CageConfig::write_default_template(&ctx.repo_root)?;
                println!("Config {}", path.display());
            }
            println!("Initialized {}", ctx.cage_dir.display());
        }
        Commands::Create { id, base } => {
            let ctx = git::discover(Path::new("."))?;
            let config = CageConfig::load(&ctx.repo_root)?;
            let (task, report, _lease) = create(&ctx, &config, &id, base.as_deref())?;
            println!(
                "Created {} path={} branch={} port={} copied={} symlinked={}",
                task.id,
                task.path.display(),
                task.branch,
                task.port,
                report.copied.len(),
                report.symlinked.len()
            );
        }
        Commands::Clean {
            targets,
            force,
            dry_run,
            json,
        } => clean(targets, force, dry_run, json)?,
        Commands::Doctor => doctor()?,
        Commands::Run(options) => run(options)?,
        Commands::Verify {
            targets,
            cmd,
            verify_timeout,
            unsafe_verify,
        } => verify::verify(targets, cmd, verify_timeout, unsafe_verify)?,
        Commands::Wait {
            targets,
            timeout,
            json,
            require_all,
        } => wait::wait(targets, timeout, json, require_all)?,
        Commands::Stop { targets } => {
            let ctx = git::discover(Path::new("."))?;
            stop_tasks(&ctx, targets)?;
        }
        Commands::List { json, fast } => inspect::list(json, fast)?,
        Commands::Compare {
            id_a,
            id_b,
            json,
            stat,
        } => compare::compare(&id_a, &id_b, json, stat)?,
        Commands::Show { id, json } => show::show(&id, json)?,
        Commands::Diff {
            id,
            stat,
            include_untracked,
        } => inspect::diff(&id, stat, include_untracked)?,
        Commands::Logs {
            id,
            tail,
            follow,
            plain,
            raw,
        } => inspect::logs(&id, tail, follow, plain && !raw)?,
        Commands::Ui {
            no_sandbox,
            unsafe_verify,
            unsafe_auto_approve,
        } => {
            let ctx = git::discover(Path::new("."))?;
            let config = CageConfig::load(&ctx.repo_root)?;
            dashboard(
                &ctx,
                config,
                None,
                UiLaunchOptions {
                    no_sandbox,
                    unsafe_verify,
                    unsafe_auto_approve,
                },
            )?;
        }
        Commands::Open { id, with } => {
            let ctx = git::discover(Path::new("."))?;
            println!("{}", open_task(&ctx, &id, with.as_deref())?);
        }
        Commands::Accept {
            id,
            allow_failed,
            squash,
            keep,
        } => {
            let ctx = git::discover(Path::new("."))?;
            println!("{}", accept_task(&ctx, &id, squash, keep, allow_failed)?);
        }
    }
    Ok(())
}
