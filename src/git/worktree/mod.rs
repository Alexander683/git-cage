mod accept;
mod fingerprint;
pub(crate) use fingerprint::inspect_worktree;
pub use fingerprint::verification_fingerprint;
mod locks;
mod logs;
mod store;

pub(crate) use accept::{accept_with_policy, is_hydrated_path, sensitive_file};
pub use accept::{accept_worktree, AcceptReport};
use locks::cleanup_control_files;
pub(crate) use locks::{
    acquire_launch_lease, acquire_worker_lease, cleanup_task_tmp_dir, ensure_private_dir,
    ensure_task_tmp_dir, is_task_pending, lock_lifecycle, lock_port_allocation, locks_dir,
    reserve_launch, sweep_orphan_tmp_files, LaunchReservation,
};
pub use locks::{
    acquire_task_lease, create_stop_sentinel, ensure_task_idle, is_task_active, lock_accept,
    remove_stop_sentinel, stop_path, stop_sentinel_exists, worker_job_path, TaskLease,
};
pub use logs::{log_path, open_log_writer, read_log, TaskLogWriter};
pub(crate) use store::{
    establish_session, mark_run_started, record_task_sandbox_tier, record_verification_result,
};
pub use store::{
    format_duration_ms, list_metadata, load_metadata, mark_task_started, now_unix_ms,
    record_task_error, record_task_killed, record_task_running_exit, record_task_verify,
    save_metadata, PrimaryBinding, PrimarySession, WorktreeMetadata, WorktreeRecord,
};
use store::{metadata_files, metadata_path};

use super::{
    canonicalize_path, check_directory, current_branch, diff::status_porcelain, git_output,
    init_cage_dir, resolve_git_dir, run_git, RepoContext,
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    branch: Option<String>,
    detached_head: Option<String>,
    locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CleanPreviewItem {
    pub id: String,
    pub worktree_path: Option<PathBuf>,
    pub branch: Option<String>,
    pub log_exists: bool,
    pub metadata_exists: bool,
    pub tmp_dir_exists: bool,
    pub active: bool,
    pub dirty: bool,
    pub unmerged: bool,
    pub needs_force: bool,
    pub would_remove: bool,
    pub blockers: Vec<String>,
}

fn filtered_id(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn reserved_device_name(id: &str) -> bool {
    matches!(
        id.as_bytes(),
        b"con"
            | b"prn"
            | b"aux"
            | b"nul"
            | [b'c', b'o', b'm', b'1'..=b'9']
            | [b'l', b'p', b't', b'1'..=b'9']
    )
}

fn normalize_id(raw: &str, trim_leading_dash: bool) -> String {
    let filtered = filtered_id(raw);
    let id = if trim_leading_dash {
        filtered.trim_start_matches('-').to_owned()
    } else {
        filtered
    };
    if id.is_empty() {
        "task".into()
    } else if reserved_device_name(&id)
        || raw.split_once('.').is_some_and(|(stem, _)| {
            let stem = filtered_id(stem);
            let stem = if trim_leading_dash {
                stem.trim_start_matches('-')
            } else {
                stem.as_str()
            };
            reserved_device_name(stem)
        })
    {
        format!("task-{id}")
    } else {
        id
    }
}

pub fn sanitize_id(raw: &str) -> String {
    normalize_id(raw, true)
}

/// Validate an existing or legacy task ID (permits legacy leading '-' so old
/// tasks can still be inspected, stopped, accepted, and cleaned).
pub(crate) fn validate_id(id: &str) -> Result<()> {
    ensure!(normalize_id(id, false) == id, "Invalid cage task id {id:?}");
    Ok(())
}

/// Validate a newly created task ID (must not start with '-').
pub(crate) fn validate_new_id(id: &str) -> Result<()> {
    ensure!(
        !id.starts_with('-'),
        "Invalid cage task id {id:?}: task IDs cannot start with '-'"
    );
    validate_id(id)
}

/// Format an existing/legacy task ID for CLI command hints.
pub(crate) fn id_arg(id: &str) -> String {
    if id.starts_with('-') {
        format!("-- {id}")
    } else {
        id.into()
    }
}

pub fn branch_name(id: &str) -> String {
    format!("cage/{id}/work")
}

pub(crate) fn legacy_branch_name(id: &str) -> String {
    format!("cage/{id}")
}

fn parse_cage_branch_id(branch: &str) -> Option<&str> {
    let rest = branch.strip_prefix("cage/")?;
    if let Some(id) = rest.strip_suffix("/work") {
        (!id.is_empty() && !id.contains('/')).then_some(id)
    } else {
        (!rest.is_empty() && !rest.contains('/')).then_some(rest)
    }
}

fn validate_task_branch(id: &str, record: &WorktreeRecord) -> Result<()> {
    ensure!(
        record.id == id && parse_cage_branch_id(&record.branch) == Some(id),
        "Mismatched metadata for task '{id}': unexpected branch '{}'",
        record.branch
    );
    Ok(())
}

pub(crate) fn resolve_task_branch(
    ctx: &RepoContext,
    id: &str,
    record: Option<&WorktreeRecord>,
) -> Result<String> {
    if let Some(record) = record {
        validate_task_branch(id, record)?;
        return Ok(record.branch.clone());
    }
    let branches = cage_branches(ctx)?;
    let current = branch_name(id);
    if branches.contains(&current) {
        return Ok(current);
    }
    let legacy = legacy_branch_name(id);
    if branches.contains(&legacy) {
        return Ok(legacy);
    }
    Ok(current)
}

pub(crate) fn task_path(ctx: &RepoContext, id: &str) -> Result<PathBuf> {
    Ok(load_metadata(ctx, id)?
        .map(|record| record.task.path)
        .unwrap_or_else(|| ctx.worktrees_dir.join(id)))
}

pub(crate) fn load_resume_record(ctx: &RepoContext, id: &str) -> Result<WorktreeRecord> {
    let record = load_metadata(ctx, id)?.with_context(|| format!("Unknown task '{id}'"))?;
    validate_task_branch(id, &record)?;
    let path = &record.path;
    ensure!(
        path.is_dir(),
        "Missing worktree for task '{id}' at {}",
        path.display()
    );
    // Never grant sandbox access to the main checkout or a substituted worktree.
    ensure!(
        canonicalize_path(path)? == ctx.worktrees_dir.join(id)
            && matches_registration(ctx, path)?
            && resolve_git_dir(path, "--git-common-dir")? == ctx.git_common_dir
            && current_branch(path)? == record.branch,
        "Expected {} to be checked out at {}",
        record.branch,
        path.display()
    );
    Ok(record)
}

// Enumerate first, then read each record independently. One damaged record
// shouldn't prevent stopping or verifying the rest of the repository.
pub(crate) fn metadata_ids(ctx: &RepoContext) -> Result<Vec<String>> {
    metadata_files(ctx)?
        .into_iter()
        .map(|path| {
            path.file_stem()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
                .context("Invalid metadata id")
        })
        .collect()
}

pub fn existing_task_ids(ctx: &RepoContext) -> Result<BTreeSet<String>> {
    let mut ids = BTreeSet::from_iter(metadata_ids(ctx)?);
    if ctx
        .worktrees_dir
        .try_exists()
        .context("Checking worktrees directory")?
    {
        check_directory(&ctx.worktrees_dir)?;
        for entry in fs::read_dir(&ctx.worktrees_dir).context("Listing worktrees")? {
            let entry = entry.context("Reading worktree entry")?;
            if let Some(name) = entry.file_name().to_str() {
                ids.insert(name.to_owned());
            }
        }
    }
    for branch in cage_branches(ctx)? {
        if let Some(id) = parse_cage_branch_id(&branch) {
            ids.insert(id.to_owned());
        }
    }
    Ok(ids)
}

fn git_path(path: &Path) -> Result<&str> {
    path.to_str().context("Worktree path is not UTF-8")
}

pub fn create_worktree(ctx: &RepoContext, id: &str, base_ref: Option<&str>) -> Result<PathBuf> {
    validate_new_id(id)?;
    init_cage_dir(ctx)?;
    let path = ctx.worktrees_dir.join(id);
    check_directory(&path)?;
    let branch = branch_name(id);
    let mut args = vec!["worktree", "add", "-b", &branch, "--", git_path(&path)?];
    args.extend(base_ref);
    run_git(&ctx.repo_root, &args)?;
    Ok(path)
}

pub fn list_worktrees(ctx: &RepoContext) -> Result<Vec<WorktreeEntry>> {
    let (output, separator) =
        match git_output(&ctx.repo_root, &["worktree", "list", "--porcelain", "-z"]) {
            Ok(output) => (output, 0),
            // Git 2.34 (Ubuntu 22.04) only offers the line-delimited format.
            Err(error) if error.to_string().contains("unknown switch") => (
                git_output(&ctx.repo_root, &["worktree", "list", "--porcelain"])?,
                b'\n',
            ),
            Err(error) => return Err(error),
        };
    // A sibling linked worktree can have an arbitrary byte path on Unix.
    let mut fields = output.split(|&b| b == separator).map(|field| {
        if separator == b'\n' {
            field.strip_suffix(b"\r").unwrap_or(field)
        } else {
            field
        }
    });
    let mut entries = Vec::new();
    while let Some(first) = fields.next() {
        if first.is_empty() {
            continue;
        }
        let path = first
            .strip_prefix(b"worktree ")
            .context("Missing worktree path in git worktree list")?;
        let raw = super::diff::literal_path(path)?;
        let mut branch = None;
        let mut head = None;
        let mut detached = false;
        let mut locked = false;
        for field in fields.by_ref().take_while(|field| !field.is_empty()) {
            if let Some(name) = field.strip_prefix(b"branch refs/heads/") {
                branch = Some(String::from_utf8_lossy(name).into_owned());
            } else if let Some(oid) = field.strip_prefix(b"HEAD ") {
                head = Some(oid);
            } else if field == b"detached" {
                detached = true;
            } else if field == b"locked" || field.starts_with(b"locked ") {
                locked = true;
            }
        }
        entries.push(WorktreeEntry {
            path: canonicalize_path(&raw).unwrap_or(raw),
            branch,
            detached_head: if detached {
                Some(std::str::from_utf8(head.context("Missing detached HEAD")?)?.to_owned())
            } else {
                None
            },
            locked,
        });
    }
    Ok(entries)
}

fn remove_checkout(ctx: &RepoContext, path: &Path, force: bool) -> Result<()> {
    check_directory(path)?;
    // Git can remove a stale registration by path without pruning other worktrees.
    if !path.try_exists().context("Checking worktree path")?
        && !list_worktrees(ctx)?.iter().any(|entry| entry.path == path)
    {
        return Ok(());
    }
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.extend(["--", git_path(path)?]);
    git_output(&ctx.repo_root, &args).with_context(|| {
        if force {
            format!("Removing worktree {}", path.display())
        } else {
            format!(
                "Cannot remove {}. Commit changes or use --force to discard them",
                path.display()
            )
        }
    })?;
    if force
        && path
            .try_exists()
            .context("Checking for leftover worktree")?
    {
        fs::remove_dir_all(path).with_context(|| format!("Removing {}", path.display()))?;
    }
    Ok(())
}

fn cage_branches(ctx: &RepoContext) -> Result<Vec<String>> {
    let refs = run_git(
        &ctx.repo_root,
        &[
            "for-each-ref",
            "--format=%(refname:strip=2)",
            "refs/heads/cage/",
        ],
    )?;
    Ok(refs.lines().map(String::from).collect())
}

fn ensure_merged(ctx: &RepoContext, branch: &str) -> Result<()> {
    let root = &ctx.repo_root;
    let reference = format!("refs/heads/{branch}");
    let check = |target: &str| {
        git_output(root, &["merge-base", "--is-ancestor", &reference, target])
            .with_context(|| format!("Branch {branch} is not merged into {target}. Merge it first or use --force to discard it"))
    };
    check("HEAD")?;
    // branch -d checks a configured upstream instead of HEAD when it resolves.
    if let Ok(upstream) = run_git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--symbolic-full-name",
            &format!("{branch}@{{upstream}}"),
        ],
    ) {
        check(&upstream)?;
    }
    Ok(())
}

fn delete_branch(ctx: &RepoContext, branch: &str, force: bool) -> Result<()> {
    let flag = if force { "-D" } else { "-d" };
    git_output(&ctx.repo_root, &["branch", flag, "--", branch]).with_context(|| {
        if force {
            format!("Deleting branch {branch}")
        } else {
            format!("Cannot safely delete {branch}. Use --force to discard unmerged work")
        }
    })?;
    Ok(())
}

pub fn remove_worktree(ctx: &RepoContext, id: &str, force: bool) -> Result<()> {
    clean_selected(ctx, &[id.to_owned()], force).map(|_| ())
}

fn remove_task_files<'a>(ctx: &RepoContext, ids: impl IntoIterator<Item = &'a str>) -> Result<()> {
    for id in ids {
        let log = match log_path(ctx, id) {
            Ok(path) => Some(path),
            Err(_) => {
                // A corrupted log entry must not prevent metadata cleanup or rollback.
                remove_corrupt_log(ctx, id);
                None
            }
        };
        let mut paths = vec![metadata_path(ctx, id)?];
        paths.extend(log);
        for path in paths {
            match retry_windows_io(|| fs::remove_file(&path)) {
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                result => result.with_context(|| format!("Removing {}", path.display()))?,
            }
        }
    }
    Ok(())
}

fn remove_corrupt_log(ctx: &RepoContext, id: &str) {
    if validate_id(id).is_err() || check_directory(&ctx.cage_dir).is_err() {
        return;
    }
    let logs = ctx.cage_dir.join("logs");
    if logs.is_symlink() {
        return;
    }
    let path = logs.join(format!("{id}.log"));
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_symlink() || meta.is_file() => {
            let _ = fs::remove_file(path);
        }
        Ok(meta) if meta.is_dir() => {
            let _ = fs::remove_dir_all(path);
        }
        _ => {}
    }
}

#[derive(Default)]
struct CleanTarget {
    branch: Option<String>,
    detached_head: Option<String>,
    registered: bool,
    blockers: Vec<String>,
}

fn cleanup_scope(
    ctx: &RepoContext,
    selected: Option<&[String]>,
) -> Result<BTreeMap<String, CleanTarget>> {
    check_directory(&ctx.cage_dir)?;
    check_directory(&ctx.worktrees_dir)?;
    let mut scope = BTreeMap::<String, CleanTarget>::new();
    for branch in cage_branches(ctx)? {
        if let Some(id) = parse_cage_branch_id(&branch) {
            let target = scope.entry(id.to_owned()).or_default();
            target.branch = Some(branch);
        }
    }
    for checkout in list_worktrees(ctx)? {
        if checkout.path.parent() == Some(&ctx.worktrees_dir) {
            let id = checkout
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .context("Invalid worktree id")?;
            let target = scope.entry(id.to_owned()).or_default();
            target.registered = true;
            target.detached_head = checkout.detached_head;
            if checkout.locked {
                target.blockers.push("worktree is locked by Git".into());
            }
            if let Some(branch) = &checkout.branch {
                if parse_cage_branch_id(branch) != Some(id) {
                    target
                        .blockers
                        .push(format!("unexpected checked-out branch {branch}"));
                }
            }
        }
        if let Some(id) = checkout.branch.as_deref().and_then(parse_cage_branch_id) {
            if checkout.path != ctx.worktrees_dir.join(id) {
                if let Some(target) = scope.get_mut(id) {
                    target.blockers.push(format!(
                        "branch is checked out at {}",
                        checkout.path.display()
                    ));
                }
            }
        }
    }
    for id in metadata_ids(ctx)? {
        scope.entry(id).or_default();
    }
    if let Some(ids) = selected {
        let mut filtered = BTreeMap::new();
        for id in ids {
            validate_id(id)?;
            if !filtered.contains_key(id) {
                let target = scope
                    .remove(id)
                    .with_context(|| format!("Unknown task '{id}'"))?;
                filtered.insert(id.clone(), target);
            }
        }
        return Ok(filtered);
    }
    for id in scope.keys() {
        validate_id(id)?;
    }
    Ok(scope)
}

fn clean_target(ctx: &RepoContext, id: &str, target: &CleanTarget, force: bool) -> Result<()> {
    if target.registered {
        remove_checkout(ctx, &ctx.worktrees_dir.join(id), force)?;
    }
    if let Some(branch) = &target.branch {
        delete_branch(ctx, branch, force)?;
    }
    remove_task_files(ctx, [id])?;
    cleanup_task_tmp_dir(ctx, id)
}

pub fn clean_all(ctx: &RepoContext, force: bool) -> Result<Vec<String>> {
    let cleaned = clean_scope(ctx, None, force)?;
    sweep_orphan_tmp_files(ctx);
    Ok(cleaned)
}

pub(crate) fn clean_selected(
    ctx: &RepoContext,
    ids: &[String],
    force: bool,
) -> Result<Vec<String>> {
    ensure!(!ids.is_empty(), "Specify task IDs or use cage clean --all");
    clean_scope(ctx, Some(ids), force)
}

fn clean_scope(ctx: &RepoContext, selected: Option<&[String]>, force: bool) -> Result<Vec<String>> {
    // Freeze the set first, then refresh Git state with every lease held in ID order.
    let ids: Vec<_> = cleanup_scope(ctx, selected)?.into_keys().collect();
    if ids.is_empty() {
        return Ok(ids);
    }
    let leases = ids
        .iter()
        .map(|id| acquire_task_lease(ctx, id))
        .collect::<Result<Vec<_>>>()?;
    clean_leased(ctx, &ids, leases, force)
}

pub(crate) fn rollback_worktree(ctx: &RepoContext, id: &str, lease: TaskLease) -> Result<()> {
    clean_leased(ctx, &[id.to_owned()], vec![lease], true).map(|_| ())
}

pub(crate) fn rollback_launch(ctx: &RepoContext, reservation: LaunchReservation) -> Result<()> {
    let (id, lease) = reservation.reclaim(ctx)?;
    rollback_worktree(ctx, &id, lease)
}

fn clean_leased(
    ctx: &RepoContext,
    ids: &[String],
    leases: Vec<TaskLease>,
    force: bool,
) -> Result<Vec<String>> {
    let scope = cleanup_scope(ctx, Some(ids))?;
    let mut blockers = Vec::new();
    for (id, target) in &scope {
        let item = inspect_clean_target(ctx, id, target, force, false)?;
        if !item.would_remove {
            blockers.push(format!("{id}: {}", item.blockers.join(", ")));
        }
    }
    ensure!(
        blockers.is_empty(),
        "Cannot remove tasks. {}",
        blockers.join(". ")
    );

    let mut removed = Vec::new();
    let mut failures = Vec::new();
    for (id, target) in scope {
        match clean_target(ctx, &id, &target, force) {
            Ok(()) => removed.push(id),
            Err(error) => failures.push(format!("{id}: {error:#}")),
        }
    }
    let _transition = lock_lifecycle(ctx)?;
    drop(leases);
    let mut cleaned = Vec::new();
    for id in removed {
        match cleanup_control_files(ctx, &id) {
            Ok(()) => cleaned.push(id),
            Err(error) => failures.push(format!("{id} (control files): {error:#}")),
        }
    }
    ensure!(
        failures.is_empty(),
        "Cleaned {} tasks [{}]. Failed: {}",
        cleaned.len(),
        cleaned.join(", "),
        failures.join(". ")
    );
    Ok(cleaned)
}

pub fn preview_clean(
    ctx: &RepoContext,
    id: Option<&str>,
    force: bool,
) -> Result<Vec<CleanPreviewItem>> {
    let ids = id.map(|id| [id.to_owned()]);
    preview_clean_tasks(ctx, ids.as_ref().map(|ids| ids.as_slice()), force)
}

pub(crate) fn preview_clean_tasks(
    ctx: &RepoContext,
    selected: Option<&[String]>,
    force: bool,
) -> Result<Vec<CleanPreviewItem>> {
    cleanup_scope(ctx, selected)?
        .into_iter()
        .map(|(id, target)| inspect_clean_target(ctx, &id, &target, force, true))
        .collect()
}

fn matches_registration(ctx: &RepoContext, path: &Path) -> Result<bool> {
    // A stale registration can outlive the checkout. Check both directions:
    // a copied .git file could point to a sibling in the very same repository.
    let marker = path.join(".git");
    if !marker.is_file() || marker.is_symlink() {
        return Ok(false);
    }
    let admin = resolve_git_dir(path, "--git-dir")?;
    let backlink = admin.join("gitdir");
    if admin.parent() != Some(&ctx.git_common_dir.join("worktrees")) || backlink.is_symlink() {
        return Ok(false);
    }
    let pointer = fs::read_to_string(&backlink)
        .with_context(|| format!("Reading Git worktree backlink {}", backlink.display()))?;
    let expected = canonicalize_path(&marker)?;
    match canonicalize_path(&admin.join(pointer.trim_end_matches(['\r', '\n']))) {
        Ok(actual) => Ok(actual == expected),
        Err(_) => Ok(false),
    }
}

fn inspect_clean_target(
    ctx: &RepoContext,
    id: &str,
    target: &CleanTarget,
    force: bool,
    preview: bool,
) -> Result<CleanPreviewItem> {
    let metadata = metadata_path(ctx, id)?;
    let metadata_exists = metadata.is_file();
    let log_exists = log_path(ctx, id).ok().is_some_and(|path| path.is_file());
    let tmp_dir = locks::task_tmp_dir(ctx, id)?;
    let tmp_dir_exists = tmp_dir
        .try_exists()
        .context("Checking task temporary directory")?;
    let worktree_dir = ctx.worktrees_dir.join(id);
    check_directory(&worktree_dir)?;
    let branch = target.branch.clone();
    let mut blockers = target.blockers.clone();
    if preview && locks::launch_reserved(ctx, id)? {
        blockers.push("task is still in a launch batch".to_owned());
    }
    let worktree_path = worktree_dir
        .try_exists()
        .context("Checking worktree directory")?
        .then_some(worktree_dir);
    let substituted = worktree_path.as_deref().is_some_and(|path| {
        !target.registered || !matches_registration(ctx, path).unwrap_or(false)
    });
    if substituted {
        blockers.push("directory does not match its Git worktree registration".to_owned());
    }
    if metadata.is_dir() || (tmp_dir_exists && !tmp_dir.is_dir()) {
        blockers.push("unexpected task metadata or temporary path type".to_owned());
    }
    // Actual cleanup already has the exclusive task lease and must not probe itself.
    let active = preview && is_task_pending(ctx, id)?;
    let inspect_changes = preview || !force;
    let dirty = match &worktree_path {
        Some(path) if inspect_changes && !substituted => !status_porcelain(path)?.is_empty(),
        _ => false,
    };
    let detached_unmerged = inspect_changes
        && target.detached_head.as_deref().is_some_and(|head| {
            git_output(
                &ctx.repo_root,
                &["merge-base", "--is-ancestor", head, "HEAD"],
            )
            .is_err()
        });
    let unmerged = detached_unmerged
        || inspect_changes
            && branch
                .as_deref()
                .is_some_and(|name| ensure_merged(ctx, name).is_err());
    if active {
        blockers.push("task is active (running or verifying)".to_owned());
    }
    if !force && dirty {
        blockers.push("worktree has uncommitted changes (use --force)".to_owned());
    }
    if !force && detached_unmerged {
        blockers.push("detached commit is not merged into HEAD (use --force)".to_owned());
    } else if !force && unmerged {
        blockers.push("branch is not merged into HEAD or upstream (use --force)".to_owned());
    }
    Ok(CleanPreviewItem {
        id: id.to_owned(),
        worktree_path,
        branch,
        log_exists,
        metadata_exists,
        tmp_dir_exists,
        active,
        dirty,
        unmerged,
        needs_force: dirty || unmerged,
        would_remove: blockers.is_empty(),
        blockers,
    })
}

#[cfg(any(windows, test))]
pub(super) fn is_transient_windows_io_error(raw_os_error: Option<i32>) -> bool {
    // ERROR_ACCESS_DENIED (5, delete-pending) and ERROR_SHARING_VIOLATION (32).
    matches!(raw_os_error, Some(5 | 32))
}

pub(super) fn retry_windows_io<T>(op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut op = op;
    #[cfg(windows)]
    {
        const MAX_ATTEMPTS: usize = 10;
        const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(10);
        let mut attempt = 1;
        loop {
            match op() {
                Err(err)
                    if attempt < MAX_ATTEMPTS
                        && is_transient_windows_io_error(err.raw_os_error()) =>
                {
                    attempt += 1;
                    std::thread::sleep(RETRY_DELAY);
                }
                result => return result,
            }
        }
    }
    #[cfg(not(windows))]
    {
        op()
    }
}

#[cfg(test)]
mod tests;
