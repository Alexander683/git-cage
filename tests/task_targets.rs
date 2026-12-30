mod common;
#[path = "common/polling.rs"]
mod polling;

use anyhow::{Context, Result};
use common::{TempRepo, CAGE};
use git_cage::{
    event::VerifyOutcome,
    git::{discover, run_git, worktree::*, RepoContext},
};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    time::Duration,
};

fn fixture(ids: &[&str]) -> Result<(TempRepo, RepoContext)> {
    let repo = TempRepo::new("cage-targets")?;
    repo.commit_config("")?;
    let ctx = discover(&repo.0)?;
    for id in ids {
        repo.cage(&["create", "--", id])?;
    }
    Ok((repo, ctx))
}

#[test]
fn target_lists_are_required_exclusive_and_never_sanitized() -> Result<()> {
    let (repo, ctx) = fixture(&["alpha"])?;
    let before = load_metadata(&ctx, "alpha")?;
    for command in ["stop", "verify", "clean", "wait"] {
        let missing = repo.output(&[command])?;
        assert!(!missing.status.success());
        let help = String::from_utf8(missing.stderr)?;
        assert!(help.contains("--all") && help.contains("ID"), "{help}");
        for args in [
            vec![command, "--all", "alpha"],
            vec![command, "alpha", "--all"],
            vec![command, "../alpha"],
            vec![command, "Alpha"],
            vec![command, "alpha!"],
        ] {
            let result = repo.output(&args)?;
            assert!(!result.status.success(), "{args:?}");
        }
    }
    for args in [
        vec!["clean", "--force"],
        vec!["clean", "--dry-run"],
        vec!["clean", "--id", "alpha"],
        vec!["clean", "--force", "alpha", "missing"],
        vec!["clean", "missing", "--dry-run", "--json"],
    ] {
        let result = repo.output(&args)?;
        assert!(!result.status.success(), "{args:?}");
    }
    assert_eq!(load_metadata(&ctx, "alpha")?, before);
    assert!(ctx.worktrees_dir.join("alpha").is_dir());
    Ok(())
}

#[test]
fn stop_publishes_all_requests_before_waiting_and_reports_errors() -> Result<()> {
    let (repo, ctx) = fixture(&["one", "-two", "idle", "untouched"])?;
    let first = acquire_task_lease(&ctx, "one")?;
    let second = acquire_task_lease(&ctx, "-two")?;
    let _other = acquire_task_lease(&ctx, "untouched")?;
    let child = Command::new(CAGE)
        .current_dir(&repo.0)
        .args(["stop", "--", "one", "missing", "one", "idle", "-two"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Neither simulated worker exits until both have received a request.
    let sent = polling::wait_until(Duration::from_secs(5), || {
        Ok(stop_sentinel_exists(&ctx, "one") && stop_sentinel_exists(&ctx, "-two"))
    });
    drop((first, second));
    let output = child.wait_with_output()?;
    sent?;
    assert!(!output.status.success());
    assert!(!stop_sentinel_exists(&ctx, "untouched"));
    assert!(!stop_sentinel_exists(&ctx, "idle"));
    let text = String::from_utf8(output.stdout)?;
    assert_eq!(text.matches("Stopped one").count(), 1, "{text}");
    assert!(text.contains("Stopped -two"), "{text}");
    assert!(text.contains("'idle' is not running"), "{text}");
    assert!(String::from_utf8(output.stderr)?.contains("Unknown task 'missing'"));
    Ok(())
}

#[test]
fn verify_continues_past_active_missing_and_failed_targets() -> Result<()> {
    let (repo, ctx) = fixture(&["active", "fails", "-ok", "untouched"])?;
    let _lease = acquire_task_lease(&ctx, "active")?;
    let mut task = load_metadata(&ctx, "-ok")?.context("missing task")?;
    task.primary = PrimaryBinding::Agent {
        name: "codex".to_owned(),
        session: PrimarySession::Exact("019c87e1-8012-7934-b76d-d9dc3429ea3a".into()),
    };
    task.agent = Some("claude".into());
    save_metadata(&ctx, &task)?;
    fs::write(task.path.join(".cage.toml"), "# MARKER")?;
    let check = "git grep MARKER -- .cage.toml";
    let output = repo.output(&[
        "verify",
        "--cmd",
        check,
        "--verify-timeout",
        "17",
        "--",
        "active",
        "missing",
        "fails",
        "fails",
        "-ok",
        "-ok",
    ])?;
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("currently active"), "{stderr}");
    assert!(stderr.contains("Unknown task 'missing'"), "{stderr}");
    assert_eq!(stderr.matches("fails FAIL").count(), 1, "{stderr}");
    assert!(stderr.contains("failed for 3 task(s)"), "{stderr}");
    assert_eq!(
        String::from_utf8(output.stdout)?
            .matches("-ok PASS")
            .count(),
        1
    );
    let updated = load_metadata(&ctx, "-ok")?.context("missing task")?;
    assert_eq!(updated.primary, task.primary);
    assert_eq!(updated.agent, task.agent);
    assert_eq!(updated.verify_cmd.as_deref(), Some(check));
    assert_eq!(updated.verify_timeout_secs, Some(17));
    assert!(matches!(
        updated.last_verify,
        Some(VerifyOutcome::Passed { .. })
    ));
    for id in ["active", "untouched"] {
        let task = load_metadata(&ctx, id)?.context("missing task")?;
        assert!(task.last_verify.is_none());
        assert!(task.verify_cmd.is_none());
    }
    Ok(())
}

#[test]
fn a_damaged_record_does_not_hide_healthy_tasks_from_all() -> Result<()> {
    let (repo, ctx) = fixture(&["broken", "healthy"])?;
    let metadata = ctx.cage_dir.join("meta").join("broken.json");
    fs::write(&metadata, b"{")?;
    let result = repo.output(&["verify", "--all", "--cmd", "git status --short"])?;
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)?.contains("broken"));
    assert!(String::from_utf8(result.stdout)?.contains("healthy PASS"));
    assert_eq!(fs::read(&metadata)?, b"{");
    assert!(repo.cage(&["stop", "--all"])?.contains("No active tasks"));
    repo.cage(&["clean", "--all"])?;
    assert!(list_metadata(&ctx)?.is_empty());
    Ok(())
}

#[test]
fn clean_selected_preflights_all_targets_and_preserves_unselected_resources() -> Result<()> {
    let (repo, ctx) = fixture(&["-a", "b", "untouched"])?;
    let a = ctx.worktrees_dir.join("-a");
    let b = ctx.worktrees_dir.join("b");
    let other = ctx.worktrees_dir.join("untouched");
    let metadata = load_metadata(&ctx, "untouched")?;
    let tmp = ctx.cage_dir.join("tmp").join("untouched");
    fs::create_dir_all(&tmp)?;
    fs::write(tmp.join("file"), b"keep")?;
    open_log_writer(&ctx, "untouched", 128, false)?.write_all(b"keep")?;
    let _other_lease = acquire_task_lease(&ctx, "untouched")?;
    fs::write(b.join("draft"), b"keep")?;
    let preview: serde_json::Value = serde_json::from_str(&repo.cage(&[
        "clean",
        "--dry-run",
        "--json",
        "--",
        "b",
        "-a",
        "b",
    ])?)?;
    let items = preview["items"].as_array().context("items")?;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "-a");
    assert_eq!(items[0]["would_remove"], true);
    assert_eq!(items[1]["id"], "b");
    assert_eq!(items[1]["would_remove"], false);
    assert!(!repo.output(&["clean", "--", "-a", "b"])?.status.success());
    assert!(a.is_dir());
    let lease = acquire_task_lease(&ctx, "b")?;
    let args = ["clean", "--force", "--", "b", "-a", "-a"];
    let busy = repo.output(&args)?;
    assert!(!busy.status.success());
    assert!(String::from_utf8(busy.stderr)?.contains("currently active"));
    assert!(a.is_dir());
    drop(lease);
    let path = b.to_str().context("task path")?;
    run_git(&repo.0, &["worktree", "lock", path])?;
    let locked = repo.output(&args)?;
    assert!(!locked.status.success());
    assert!(a.is_dir());
    assert_eq!(fs::read(b.join("draft"))?, b"keep");
    run_git(&repo.0, &["worktree", "unlock", path])?;
    assert!(repo.cage(&args)?.contains("Cleaned 2 tasks"));
    assert!(!a.exists() && !b.exists());
    assert!(other.is_dir());
    assert_eq!(load_metadata(&ctx, "untouched")?, metadata);
    assert_eq!(fs::read(tmp.join("file"))?, b"keep");
    assert_eq!(read_log(&ctx, "untouched")?.context("log")?, b"keep");
    assert!(is_task_active(&ctx, "untouched")?);
    assert_eq!(
        run_git(
            &repo.0,
            &["branch", "--format=%(refname:short)", "--list", "cage/*"]
        )?,
        "cage/untouched/work"
    );
    Ok(())
}

#[test]
fn clean_removes_only_the_requested_stale_registration() -> Result<()> {
    let (repo, ctx) = fixture(&["old", "other"])?;
    for id in ["old", "other"] {
        fs::remove_dir_all(ctx.worktrees_dir.join(id))?;
    }
    repo.cage(&["clean", "old"])?;
    let entries = list_worktrees(&ctx)?;
    assert!(entries
        .iter()
        .any(|entry| entry.path == ctx.worktrees_dir.join("other")));
    assert!(!entries
        .iter()
        .any(|entry| entry.path == ctx.worktrees_dir.join("old")));
    assert!(load_metadata(&ctx, "other")?.is_some());
    assert!(load_metadata(&ctx, "old")?.is_none());
    Ok(())
}
