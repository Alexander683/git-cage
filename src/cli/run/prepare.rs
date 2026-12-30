use super::VerifyOptions;
use crate::{
    adapter::CommandSpec,
    config::CageConfig,
    git::{
        self,
        worktree::{self, TaskLease, WorktreeMetadata, WorktreeRecord},
        RepoContext,
    },
    sandbox::{
        self,
        hydrate::{hydrate_worktree, HydrationReport},
        SandboxPolicy,
    },
};
use anyhow::{bail, Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) fn run_hint(id: &str, options: &str) -> String {
    if id.starts_with('-') {
        format!("cage run {options} -- {id}")
    } else {
        format!("cage run {id} {options}")
    }
}

pub(super) fn resolve_base(ctx: &RepoContext, base: Option<&str>) -> Result<String> {
    let revision = format!("{}^{{commit}}", base.unwrap_or("HEAD"));
    git::run_git(
        &ctx.repo_root,
        &["rev-parse", "--verify", "--end-of-options", &revision],
    )
    .with_context(|| format!("Resolving task base {revision}"))
}

pub(super) fn allocate_task_ids(
    existing: &mut BTreeSet<String>,
    name: Option<&str>,
    agents: &[String],
) -> Result<Vec<String>> {
    if let Some(id) = name {
        worktree::validate_id(id)?;
    }
    if agents.len() <= 1 {
        if let Some(raw) = name {
            let id = raw.to_owned();
            if existing.contains(&id) {
                let arg = worktree::id_arg(&id);
                bail!("Task '{id}' already exists. Use cage run {arg} -- git status to run in it.");
            }
            existing.insert(id.clone());
            return Ok(vec![id]);
        }
        let stamp = timestamp_ms()?;
        let id = allocate_unique(&format!("run-{stamp}"), existing);
        existing.insert(id.clone());
        return Ok(vec![id]);
    }
    let stamp = timestamp_ms()?;
    let prefix = match name {
        Some(raw) => raw.to_owned(),
        None => format!("run-{stamp}"),
    };
    let mut totals = BTreeMap::<&str, usize>::new();
    for agent in agents {
        *totals.entry(agent.as_str()).or_default() += 1;
    }
    let mut seen = BTreeMap::<&str, usize>::new();
    let mut ids = Vec::with_capacity(agents.len());
    for agent in agents {
        let occurrence = seen.entry(agent).or_default();
        *occurrence += 1;
        let base = if totals[agent.as_str()] > 1 {
            format!("{prefix}-{agent}-{occurrence}")
        } else {
            format!("{prefix}-{agent}")
        };
        let id = allocate_unique(&worktree::sanitize_id(&base), existing);
        existing.insert(id.clone());
        ids.push(id);
    }
    Ok(ids)
}

fn allocate_unique(base: &str, existing: &BTreeSet<String>) -> String {
    if !existing.contains(base) {
        return base.to_owned();
    }
    let mut suffix = 2u64;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

fn timestamp_ms() -> Result<u128> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("Generating task timestamp")?
        .as_millis())
}

pub(super) fn rollback_created(
    ctx: &RepoContext,
    created: Vec<worktree::LaunchReservation>,
    error: anyhow::Error,
) -> anyhow::Error {
    let mut error = error;
    for reservation in created.into_iter().rev() {
        let id = reservation.id.clone();
        if let Err(cleanup) = worktree::rollback_launch(ctx, reservation) {
            error = error.context(format!("Could not roll back {id}: {cleanup:#}"));
        }
    }
    error
}

pub(super) fn create_task_record(
    ctx: &RepoContext,
    config: &CageConfig,
    id: &str,
    base_commit: &str,
    launch: bool,
    verify: &VerifyOptions,
) -> Result<(WorktreeRecord, HydrationReport, TaskLease)> {
    let lease = if launch {
        worktree::acquire_launch_lease(ctx, id)?
    } else {
        worktree::acquire_task_lease(ctx, id)?
    };
    // Check again under the lease. A failed post-checkout hook may leave
    // both a new checkout and branch, so establish ownership before adding.
    if worktree::load_metadata(ctx, id)?.is_some() || worktree::existing_task_ids(ctx)?.contains(id)
    {
        bail!(
            "Task '{id}' already exists. Use cage run {} -- git status.",
            worktree::id_arg(id)
        );
    }
    let result = (|| -> Result<(WorktreeRecord, HydrationReport)> {
        let path = worktree::create_worktree(ctx, id, Some(base_commit))?;
        let _lock = worktree::lock_port_allocation(ctx)?;
        let excluded = worktree::list_metadata(ctx)?
            .into_iter()
            .map(|task| task.port)
            .collect();
        let report = hydrate_worktree(&ctx.repo_root, &path, config, &excluded)?;
        let task = WorktreeMetadata {
            id: id.to_owned(),
            branch: worktree::branch_name(id),
            path,
            port: report.port,
            agent: None,
            base_commit: Some(base_commit.to_owned()),
            hydrated_copies: report.copied.clone(),
        };
        let record = WorktreeRecord {
            task,
            primary: worktree::PrimaryBinding::Unbound,
            hydrated_symlinks: report.symlinked.clone(),
            last_exit_code: None,
            race: false,
            verify_fingerprint: None,
            last_verify: None,
            killed: false,
            has_run: false,
            verify_cmd: verify.command.clone(),
            verify_timeout_secs: verify.timeout_secs,
            last_error: None,
            started_at_ms: None,
            finished_at_ms: None,
            sandbox_tier: None,
        };
        worktree::save_metadata(ctx, &record)?;
        Ok((record, report))
    })();
    match result {
        Ok((record, report)) => Ok((record, report, lease)),
        Err(error) => {
            if !worktree::existing_task_ids(ctx).is_ok_and(|ids| ids.contains(id)) {
                return Err(error);
            }
            let error = match worktree::rollback_worktree(ctx, id, lease) {
                Ok(()) => error,
                Err(cleanup) => error.context(format!("Could not roll back {id}: {cleanup:#}")),
            };
            Err(error)
        }
    }
}

pub(in crate::cli) fn create(
    ctx: &RepoContext,
    config: &CageConfig,
    id: &str,
    base: Option<&str>,
) -> Result<(WorktreeMetadata, HydrationReport, TaskLease)> {
    worktree::validate_id(id)?;
    let base_commit = resolve_base(ctx, base)?;
    let verify = VerifyOptions::default();
    let (record, report, lease) =
        create_task_record(ctx, config, id, &base_commit, false, &verify)?;
    Ok((record.task, report, lease))
}

pub(in crate::cli) fn resolve_verify_extra_rw_paths(
    ctx: &RepoContext,
    config: &CageConfig,
) -> Result<Vec<PathBuf>> {
    let Some(verify) = &config.verify else {
        return Ok(Vec::new());
    };
    verify
        .extra_rw_paths()
        .iter()
        .map(|path| {
            if path.starts_with("~") {
                sandbox::resolve_config_rw_dir(path)
            } else {
                Ok(ctx.repo_root.join(path))
            }
        })
        .collect()
}

pub(super) fn sandbox_policy(
    ctx: &RepoContext,
    task: &WorktreeMetadata,
    config: &CageConfig,
    command: &CommandSpec,
    disabled: bool,
) -> Result<SandboxPolicy> {
    let mut extra_rw_paths: Vec<_> = config
        .sandbox
        .extra_rw_paths
        .iter()
        .map(|path| ctx.repo_root.join(path))
        .collect();
    for dir in &command.rw_config_dirs {
        extra_rw_paths.push(sandbox::resolve_config_rw_dir(dir)?);
    }
    let policy = worktree_policy(ctx, task, disabled, extra_rw_paths)?;
    sandbox::prepare_sandbox_paths(&policy, &command.rw_config_dirs)?;
    Ok(policy)
}

pub(in crate::cli) fn worktree_policy(
    ctx: &RepoContext,
    task: &WorktreeMetadata,
    disabled: bool,
    extra_rw_paths: Vec<PathBuf>,
) -> Result<SandboxPolicy> {
    let git_dir = git::run_git(&task.path, &["rev-parse", "--absolute-git-dir"])?;
    let worktree_id = Path::new(&git_dir)
        .file_name()
        .and_then(|id| id.to_str())
        .context("Resolving Git worktree id")?;
    let tmp_dir = Some(worktree::ensure_task_tmp_dir(ctx, &task.id)?);
    Ok(SandboxPolicy {
        worktree_path: task.path.clone(),
        repo_root: ctx.repo_root.clone(),
        git_common_dir: ctx.git_common_dir.clone(),
        worktree_id: worktree_id.to_owned(),
        task_id: task.id.clone(),
        tmp_dir,
        extra_rw_paths,
        disabled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::TempRepo;

    #[test]
    fn task_ids_deduplicate_and_multi_agent_occurrences() -> Result<()> {
        let _repo = TempRepo::new()?;
        let mut existing = BTreeSet::from([
            "foo".to_owned(),
            "foo-local".to_owned(),
            "foo-local-1".to_owned(),
        ]);
        let ids = allocate_task_ids(
            &mut existing,
            Some("foo"),
            &["local".into(), "local".into()],
        )?;
        assert_eq!(ids, ["foo-local-1-2", "foo-local-2"]);
        let ids = allocate_task_ids(
            &mut existing,
            Some("foo"),
            &["local".into(), "other".into()],
        )?;
        assert_eq!(ids.len(), 2);
        assert!(ids[0].starts_with("foo-local") && ids[0] != "foo-local");
        assert_eq!(ids[1], "foo-other");
        let error = allocate_task_ids(&mut existing, Some("foo"), &[]).unwrap_err();
        assert!(error.to_string().contains("cage run foo -- git status"));
        existing.insert("-hint".to_owned());
        let dash_error = allocate_task_ids(&mut existing, Some("-hint"), &[]).unwrap_err();
        assert!(
            dash_error
                .to_string()
                .contains("cage run -- -hint -- git status"),
            "{dash_error}"
        );
        Ok(())
    }
}
