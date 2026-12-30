use super::{output, Targets};
use crate::{
    git::{
        self,
        worktree::{self, WorktreeRecord},
        RepoContext,
    },
    runner::SignalShutdown,
};
use anyhow::{bail, Context, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const NO_TASKS_TO_WAIT: &str = "No tasks to wait for";

fn resolve_targets(ctx: &RepoContext, selection: Targets) -> Result<Vec<String>> {
    let all = selection.all;
    let targets = selection.metadata_ids(ctx)?;
    if all {
        return Ok(targets);
    }
    if targets.is_empty() {
        bail!("{NO_TASKS_TO_WAIT}");
    }
    for id in &targets {
        if worktree::load_metadata(ctx, id)?.is_none() {
            bail!("Unknown task '{id}'");
        }
    }
    Ok(targets)
}

fn worktree_change_count(record: &WorktreeRecord) -> Option<usize> {
    if !record.path.try_exists().ok()? {
        return None;
    }
    let (_, paths) = worktree::inspect_worktree(record).ok()?;
    Some(
        paths
            .iter()
            .filter(|path| {
                !worktree::is_hydrated_path(
                    path.as_path(),
                    record
                        .hydrated_copies
                        .iter()
                        .chain(&record.hydrated_symlinks),
                )
            })
            .count(),
    )
}

fn emit_summary_json(summary: &output::WaitSummaryJson) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(summary).context("Encoding wait summary")?
    );
    Ok(())
}

fn format_duration(duration_ms: Option<u64>) -> String {
    duration_ms.map_or_else(|| "-".to_owned(), worktree::format_duration_ms)
}

fn format_summary_table(summary: &output::WaitSummaryJson) -> String {
    let mut lines = Vec::with_capacity(summary.tasks.len() + 2);
    lines.push(format!(
        "{:<24} {:<16} {:<12} {:<12} {:<10} RESULT",
        "ID", "AGENT", "STATE", "VERIFY", "DURATION"
    ));
    for task in &summary.tasks {
        lines.push(format!(
            "{:<24} {:<16} {:<12} {:<12} {:<10} {}",
            task.id,
            task.agent.as_deref().unwrap_or("-"),
            task.state,
            task.verify,
            format_duration(task.duration_ms),
            if task.success { "PASS" } else { "FAIL" },
        ));
        if let Some(reason) = task.failure_reason.as_deref() {
            lines.push(format!("  failure: {reason}"));
        }
    }
    let timeout = if summary.timed_out {
        " (timed out)"
    } else {
        ""
    };
    lines.push(format!(
        "Total: {}  Succeeded: {}  Failed: {}{timeout}",
        summary.total, summary.succeeded, summary.failed
    ));
    lines.join("\n")
}

pub(super) fn wait(
    selection: Targets,
    timeout_secs: Option<u64>,
    json: bool,
    require_all: bool,
) -> Result<()> {
    let ctx = git::discover(Path::new("."))?;
    let targets = resolve_targets(&ctx, selection)?;
    if targets.is_empty() {
        if json {
            emit_summary_json(&output::build_wait_summary(Vec::new(), require_all, false))?;
        }
        bail!("{NO_TASKS_TO_WAIT}");
    }

    // Signal handling only stops this wait command; it never stops background tasks.
    let shutdown = SignalShutdown::new()?;
    let deadline = match timeout_secs {
        Some(secs) => Some(
            Instant::now()
                .checked_add(Duration::from_secs(secs))
                .context("Timeout value is too large")?,
        ),
        None => None,
    };
    let mut timed_out = false;
    loop {
        if shutdown.interrupted() {
            bail!("Interrupted by signal");
        }
        let mut any_active = false;
        for id in &targets {
            if worktree::load_metadata(&ctx, id)?.is_none() {
                bail!("Task '{id}' was removed while waiting");
            }
            if worktree::is_task_pending(&ctx, id)? {
                any_active = true;
            }
        }
        if !any_active {
            break;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            timed_out = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }

    if shutdown.interrupted() {
        bail!("Interrupted by signal");
    }

    let now_ms = worktree::now_unix_ms();
    let mut results = Vec::with_capacity(targets.len());
    for id in &targets {
        let mut record = worktree::load_metadata(&ctx, id)?
            .with_context(|| format!("Task '{id}' was removed while waiting"))?;
        record.refresh_verification();
        let active = worktree::is_task_pending(&ctx, id)?;
        let changes = if active || timed_out {
            None
        } else {
            worktree_change_count(&record)
        };
        results.push(output::build_task_result(&record, active, changes, now_ms));
    }
    if shutdown.interrupted() {
        bail!("Interrupted by signal");
    }

    let summary = output::build_wait_summary(results, require_all, timed_out);
    if json {
        emit_summary_json(&summary)?;
    } else {
        println!("{}", format_summary_table(&summary));
    }

    if timed_out {
        bail!("Timed out waiting for tasks");
    }
    if !summary.success && require_all {
        bail!("One or more tasks failed");
    }
    if !summary.success {
        bail!("All task contenders failed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{tests::TempRepo, worktree::WorktreeMetadata};
    use std::path::PathBuf;

    fn record(id: &str) -> WorktreeRecord {
        WorktreeRecord {
            task: WorktreeMetadata {
                id: id.to_owned(),
                branch: worktree::branch_name(id),
                path: PathBuf::from("worktrees").join(id),
                port: 0,
                agent: Some("mock".to_owned()),
                base_commit: None,
                hydrated_copies: Vec::new(),
            },
            hydrated_symlinks: Vec::new(),
            last_exit_code: None,
            last_verify: None,
            verify_fingerprint: None,
            race: false,
            killed: false,
            primary: Default::default(),
            has_run: false,
            verify_cmd: None,
            verify_timeout_secs: None,
            last_error: None,
            started_at_ms: None,
            finished_at_ms: None,
            sandbox_tier: None,
        }
    }

    fn save_task(ctx: &RepoContext, id: &str) -> Result<()> {
        let mut rec = record(id);
        rec.task.path = ctx.worktrees_dir.join(id);
        worktree::save_metadata(ctx, &rec)
    }

    #[test]
    fn explicit_ids_are_deduped_and_validated_without_normalizing() -> Result<()> {
        let repo = TempRepo::new()?;
        let ctx = git::discover(&repo.0)?;
        save_task(&ctx, "alpha")?;
        save_task(&ctx, "beta")?;

        let explicit = |ids: &[&str]| Targets {
            ids: ids.iter().map(|id| id.to_string()).collect(),
            all: false,
        };
        let targets = resolve_targets(&ctx, explicit(&["beta", "alpha", "beta", "alpha"]))?;
        assert_eq!(targets, ["beta", "alpha"]);
        for invalid in ["Alpha!", "Beta", "../alpha", ""] {
            assert!(resolve_targets(&ctx, explicit(&[invalid])).is_err());
        }

        let error = resolve_targets(&ctx, explicit(&["missing"]))
            .err()
            .context("unknown task should fail")?;
        assert_eq!(error.to_string(), "Unknown task 'missing'");

        let empty = resolve_targets(&ctx, explicit(&[]))
            .err()
            .context("empty target list should fail")?;
        assert_eq!(empty.to_string(), NO_TASKS_TO_WAIT);
        Ok(())
    }

    #[test]
    fn snapshot_all_ids_uses_metadata_snapshot() -> Result<()> {
        let repo = TempRepo::new()?;
        let ctx = git::discover(&repo.0)?;
        let all = || Targets {
            ids: Vec::new(),
            all: true,
        };
        assert!(resolve_targets(&ctx, all())?.is_empty());

        save_task(&ctx, "beta")?;
        save_task(&ctx, "alpha")?;
        assert_eq!(
            resolve_targets(&ctx, all())?,
            ["alpha".to_owned(), "beta".to_owned()]
        );
        Ok(())
    }

    #[test]
    fn summary_table_formats_rows_and_failure_reasons() {
        let mut ok = record("ok-task");
        ok.has_run = true;
        ok.last_exit_code = Some(0);
        ok.started_at_ms = Some(1_000);
        ok.finished_at_ms = Some(2_500);

        let mut idle = record("idle-task");
        idle.agent = None;

        let results = vec![
            output::build_task_result(&ok, false, Some(2), 5_000),
            output::build_task_result(&idle, false, None, 5_000),
        ];
        let summary = output::build_wait_summary(results, true, false);
        let table = format_summary_table(&summary);

        assert!(table.contains("ID"));
        assert!(table.contains("AGENT"));
        assert!(table.contains("STATE"));
        assert!(table.contains("VERIFY"));
        assert!(table.contains("DURATION"));
        assert!(table.contains("RESULT"));
        assert!(table.contains("ok-task"));
        assert!(table.contains("mock"));
        assert!(table.contains("EXITED(0)"));
        assert!(table.contains("1s"));
        assert!(table.contains("PASS"));
        assert!(table.contains("idle-task"));
        assert!(table.contains("IDLE"));
        assert!(table.contains("FAIL"));
        assert!(table.contains("failure: Task has not run"));
        assert!(table.contains("Total: 2  Succeeded: 1  Failed: 1"));

        let timed_out = output::build_wait_summary(Vec::new(), false, true);
        let table = format_summary_table(&timed_out);
        assert!(table.contains("(timed out)"));
    }
}
