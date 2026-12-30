mod common;

use anyhow::{Context, Result};
use common::{TempRepo, CAGE};
use git_cage::event::VerifyOutcome;
use git_cage::git::{discover, run_git, worktree};
use std::{fs, process::Command};

#[test]
fn final_lock_failure_cannot_report_success_or_strand_verification() -> Result<()> {
    let command = if cfg!(windows) {
        "powershell -NoProfile -Command [IO.File]::Delete($env:CAGE_TEST_LOCK); [IO.Directory]::CreateDirectory($env:CAGE_TEST_LOCK)"
    } else {
        r#"mv "$CAGE_TEST_LOCK" "$CAGE_TEST_LOCK.saved" && mkdir "$CAGE_TEST_LOCK""#
    };
    for manual in [true, false] {
        let repo = TempRepo::new("final-lock")?;
        repo.commit_config("")?;
        repo.cage(&["create", "check"])?;
        let ctx = discover(&repo.0)?;
        let lock = ctx.cage_dir.join("lifecycle.lock");
        let mut cage = Command::new(CAGE);
        cage.current_dir(&repo.0).env("CAGE_TEST_LOCK", &lock);
        if manual {
            cage.args(["verify", "check", "--unsafe-verify", "--cmd", command]);
        } else {
            cage.args([
                "run",
                "check",
                "--no-sandbox",
                "--wait",
                "--verify",
                command,
                "--",
                "git",
                "status",
            ]);
        }
        let output = cage.output()?;
        assert!(lock.is_dir(), "{output:?}");
        assert!(!output.status.success(), "{output:?}");
        let record = worktree::load_metadata(&ctx, "check")?.context("missing check")?;
        if manual {
            assert!(
                matches!(record.last_verify, Some(VerifyOutcome::Failed { .. })),
                "{record:?}"
            );
        } else {
            assert!(
                record
                    .last_error
                    .as_deref()
                    .is_some_and(|msg| msg.contains("lifecycle.lock")),
                "{record:?}"
            );
            assert!(record.finished_at_ms.is_some());
        }
        assert!(!worktree::is_task_active(&ctx, "check")?);
    }
    Ok(())
}

#[test]
fn failed_one_shot_preflight_releases_only_its_private_resources() -> Result<()> {
    let repo = TempRepo::new("one-shot-preflight")?;
    repo.commit_config(
        r#"[sandbox]
disable = true
allow_unsafe_auto_approve = true
[adapters.local]
program = "git"
args = ["rev-parse", "--sq-quote"]
[adapters.review]
program = "git"
args = ["rev-parse", "--sq-quote"]
"#,
    )?;
    repo.cage(&["run", "-c", "task", "--wait", "-a", "local", "-p", "start"])?;
    let ctx = discover(&repo.0)?;
    let record = || worktree::load_metadata(&ctx, "task")?.context("missing task");
    let original = record()?;
    let log = worktree::log_path(&ctx, "task")?;
    let job = worktree::worker_job_path(&ctx, "task")?;
    let saved = fs::read(&log)?;
    fs::remove_file(&log)?;
    for blocked in [&log, &job] {
        fs::create_dir(blocked)?;
        let out = repo.output(&["run", "task", "--one-shot", "-a", "review", "-p", "review"])?;
        assert!(!out.status.success());
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            error.contains("log file") || error.contains("worker job"),
            "{error}"
        );
        assert_eq!(record()?, original);
        assert!(!worktree::is_task_active(&ctx, "task")?);
        assert!(!ctx.cage_dir.join("tmp").join("task").exists());
        fs::remove_dir(blocked)?;
    }
    fs::write(log, saved)?;
    repo.cage(&["run", "task", "--wait", "--", "git", "status"])?;
    assert_eq!(record()?.primary, original.primary);
    Ok(())
}

#[test]
fn other_commands_cannot_reuse_an_early_finisher_during_batch_startup() -> Result<()> {
    let repo = TempRepo::new("launch-reservation")?;
    repo.commit_config("")?;
    repo.cage(&["run", "-c", "early", "--wait", "--", "git", "status"])?;
    let ctx = discover(&repo.0)?;
    let reserve = ctx.cage_dir.join("locks").join("early.launch");
    let owner = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&reserve)?;
    owner.lock()?;
    let before = worktree::load_metadata(&ctx, "early")?;
    for args in [
        &["run", "early", "--wait", "--", "git", "status"][..],
        &["verify", "early", "--cmd", "git status"],
        &["accept", "early", "--keep"],
        &["clean", "early", "--force"],
    ] {
        let out = repo.output(args)?;
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && error.contains("launch"),
            "{args:?}: {error}"
        );
        assert_eq!(worktree::load_metadata(&ctx, "early")?, before);
    }
    let preview = repo.cage(&["clean", "early", "--force", "--dry-run", "--json"])?;
    assert!(preview.contains("launch"), "{preview}");
    drop(owner);
    repo.cage(&["run", "early", "--wait", "--", "git", "status"])?;
    repo.cage(&["clean", "early", "--force"])?;
    assert!(!reserve.exists());
    Ok(())
}

#[test]
fn task_metadata_cannot_impersonate_another_task() -> Result<()> {
    let repo = TempRepo::new("misplaced-meta")?;
    repo.commit_config("")?;
    repo.cage(&["create", "alpha"])?;
    let ctx = discover(&repo.0)?;
    let meta = ctx.cage_dir.join("meta");
    fs::copy(meta.join("alpha.json"), meta.join("beta.json"))?;
    assert!(worktree::load_metadata(&ctx, "beta").is_err());
    assert!(worktree::list_metadata(&ctx).is_err());
    assert!(!repo.output(&["show", "beta", "--json"])?.status.success());
    assert!(worktree::load_metadata(&ctx, "alpha")?.is_some());
    Ok(())
}

#[test]
fn failed_checkout_hook_rolls_back_new_branch_and_checkout() -> Result<()> {
    let repo = TempRepo::new("hook-rollback")?;
    repo.commit_config("")?;
    let ctx = discover(&repo.0)?;
    let hooks = repo.0.join("local-hooks");
    fs::create_dir(&hooks)?;
    let hook = hooks.join("post-checkout");
    fs::write(&hook, "#!/bin/sh\nexit 1\n")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755))?;
    }
    run_git(
        &repo.0,
        &[
            "config",
            "core.hooksPath",
            hooks.to_str().context("hook path")?,
        ],
    )?;
    run_git(&repo.0, &["branch", "cage/existing/work"])?;
    for id in ["new", "existing"] {
        assert!(!repo.output(&["create", id])?.status.success());
        assert!(!ctx.worktrees_dir.join(id).exists(), "{id}");
        assert!(worktree::load_metadata(&ctx, id)?.is_none());
    }
    assert_eq!(
        run_git(&repo.0, &["branch", "--list", "cage/*/work"])?,
        "cage/existing/work"
    );
    assert_eq!(worktree::list_worktrees(&ctx)?.len(), 1);
    Ok(())
}
