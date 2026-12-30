use crate::{
    cli::Targets,
    git::{worktree, RepoContext},
};
use anyhow::{bail, Context, Result};
use std::{
    fs,
    time::{Duration, Instant},
};

const STOP_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StopOutcome {
    Stopped,
    NotRunning,
}

#[derive(Default)]
struct StopReport<'a> {
    stopped: Vec<&'a str>,
    idle: Vec<&'a str>,
    failures: Vec<String>,
}

impl StopReport<'_> {
    fn check(&self) -> Result<()> {
        if !self.failures.is_empty() {
            bail!("Stopping tasks failed: {}", self.failures.join(", "));
        }
        Ok(())
    }
}

fn all_candidates(ctx: &RepoContext) -> Result<Vec<String>> {
    let mut candidates = worktree::existing_task_ids(ctx)?;
    let locks = worktree::locks_dir(ctx)?;
    if locks.try_exists().context("Checking task lock directory")? {
        for entry in fs::read_dir(locks).context("Listing task locks")? {
            let name = entry.context("Reading task lock")?.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".lock")) else {
                continue;
            };
            if worktree::validate_id(id).is_ok() {
                candidates.insert(id.to_owned());
            }
        }
    }
    Ok(candidates.into_iter().collect())
}

pub(in crate::cli) fn stop_tasks(ctx: &RepoContext, targets: Targets) -> Result<()> {
    let all = targets.all;
    let ids = match targets.explicit_ids()? {
        Some(ids) => ids,
        None => all_candidates(ctx)?,
    };
    let report = stop_batch(ctx, ids.iter().map(String::as_str), !all, STOP_TIMEOUT)?;
    for id in &report.stopped {
        println!("Stopped {id}");
    }
    if !all {
        for id in &report.idle {
            println!("Task '{id}' is not running.");
        }
    }
    if all || ids.len() > 1 {
        if report.stopped.is_empty() && report.failures.is_empty() {
            println!("No active tasks.");
        } else {
            println!(
                "Stopped {} tasks, {} failed.",
                report.stopped.len(),
                report.failures.len()
            );
        }
    }
    report.check()
}

pub(super) fn stop_task(ctx: &RepoContext, id: &str) -> Result<StopOutcome> {
    let report = stop_batch(ctx, [id], true, STOP_TIMEOUT)?;
    report.check()?;
    Ok(if report.stopped.is_empty() {
        StopOutcome::NotRunning
    } else {
        StopOutcome::Stopped
    })
}

pub(super) fn stop_and_wait(ctx: &RepoContext, ids: &[String], timeout: Duration) -> Result<()> {
    stop_batch(ctx, ids.iter().map(String::as_str), false, timeout)?.check()
}

fn request_stop(ctx: &RepoContext, id: &str, check_exists: bool) -> Result<bool> {
    if worktree::is_task_active(ctx, id)? {
        worktree::create_stop_sentinel(ctx, id)?;
        return Ok(true);
    }
    if check_exists
        && !ctx.worktrees_dir.join(id).is_dir()
        && worktree::load_metadata(ctx, id)?.is_none()
    {
        bail!("Unknown task '{id}'");
    }
    worktree::remove_stop_sentinel(ctx, id)?;
    Ok(false)
}

fn stop_batch<'a>(
    ctx: &RepoContext,
    ids: impl IntoIterator<Item = &'a str>,
    check_exists: bool,
    timeout: Duration,
) -> Result<StopReport<'a>> {
    let mut report = StopReport::default();
    let mut pending = Vec::new();
    let mut ids = ids.into_iter().peekable();
    if ids.peek().is_none() {
        return Ok(report);
    }
    // Publish every request before waiting. Workers need this lock to finish.
    let transition = worktree::lock_lifecycle(ctx)?;
    for id in ids {
        match request_stop(ctx, id, check_exists) {
            Ok(true) => pending.push(id),
            Ok(false) => report.idle.push(id),
            Err(error) => report.failures.push(format!("{id}: {error:#}")),
        }
    }
    drop(transition);
    let start = Instant::now();
    while !pending.is_empty() {
        pending.retain(|&id| {
            match worktree::is_task_pending(ctx, id) {
                Ok(false) => report.stopped.push(id),
                Ok(true) if start.elapsed() < timeout => return true,
                Ok(true) => report
                    .failures
                    .push(format!("Timed out waiting for task '{id}' to stop")),
                Err(error) => report.failures.push(format!("{id}: {error:#}")),
            }
            false
        });
        if !pending.is_empty() {
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    Ok(report)
}
