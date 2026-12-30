mod common;

use anyhow::{Context, Result};
use common::TempRepo;
use git_cage::git::{discover, run_git, worktree, RepoContext};
use serde_json::Value;
use std::fs;

fn fixture() -> Result<(TempRepo, RepoContext)> {
    let repo = TempRepo::new("cage-lifecycle")?;
    // Git quotes its argv without touching a host agent or depending on a shell.
    repo.commit_config(
        r#"
[sandbox]
allow_unsafe_auto_approve = true
[adapters.probe]
program = "git"
args = ["rev-parse", "--sq-quote", "start"]
resume_args = ["rev-parse", "--sq-quote", "continue"]
prompt_flag = "--input"
"#,
    )?;
    let ctx = discover(&repo.0)?;
    Ok((repo, ctx))
}

fn rejected(repo: &TempRepo, args: &[&str], hint: &str) -> Result<()> {
    let output = repo.output(args)?;
    assert!(!output.status.success(), "unexpected success: {args:?}");
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains(hint), "cage {args:?}: {stderr}");
    Ok(())
}

#[test]
fn create_hydrates_an_idle_task_and_neither_create_form_can_replace_it() -> Result<()> {
    let (repo, ctx) = fixture()?;
    let base = run_git(&repo.0, &["rev-parse", "HEAD"])?;
    repo.commit_config("[hydrate]\ncopy = ['local.txt']\n")?;
    fs::write(repo.0.join("local.txt"), "initial")?;
    repo.cage(&["create", "parser", "--base", "HEAD~1"])?;
    let record = worktree::load_metadata(&ctx, "parser")?.context("missing new task")?;
    let detail: Value = serde_json::from_str(&repo.cage(&["show", "parser", "--json"])?)?;
    assert_eq!(detail["schema_version"], 1);
    assert_eq!(detail["state"], "IDLE");
    assert_eq!(detail["active"], false);
    assert_eq!(detail["head_commit"], base);
    assert_eq!(detail["base_commit"], base);
    assert!(record.primary_agent().is_none() && record.agent.is_none());
    assert!(!record.has_run && record.started_at_ms.is_none());
    assert!(!worktree::worker_job_path(&ctx, "parser")?.exists());
    assert!(worktree::read_log(&ctx, "parser")?.is_none());
    let local = record.path.join("local.txt");
    assert_eq!(fs::read(&local)?, b"initial");
    fs::write(&local, "working copy")?;
    rejected(&repo, &["create", "parser"], "already exists")?;
    rejected(
        &repo,
        &["run", "-c", "parser", "--", "git", "status"],
        "already exists",
    )?;
    assert_eq!(worktree::list_metadata(&ctx)?, [record]);
    assert_eq!(fs::read(local)?, b"working copy");
    Ok(())
}

#[test]
fn missing_targets_and_invalid_revisions_do_not_initialize_cage() -> Result<()> {
    let (repo, ctx) = fixture()?;
    let before = run_git(&repo.0, &["show-ref"])?;
    for args in [
        &["run"][..],
        &["run", "--", "git", "status"],
        &["run", "-a", "probe", "-p", "hello"],
    ] {
        rejected(&repo, args, "cage run --create")?;
    }
    rejected(&repo, &["run", "absent", "--", "git", "status"], "absent")?;
    rejected(
        &repo,
        &["create", "new", "--base", "missing-ref"],
        "missing-ref",
    )?;
    rejected(
        &repo,
        &[
            "run",
            "-c",
            "new",
            "--base",
            "missing-ref",
            "--",
            "git",
            "status",
        ],
        "missing-ref",
    )?;
    assert!(!ctx.cage_dir.exists());
    assert_eq!(run_git(&repo.0, &["show-ref"])?, before);
    assert_eq!(worktree::list_worktrees(&ctx)?.len(), 1);
    Ok(())
}

#[test]
fn create_flag_accepts_either_order_and_can_allocate_an_id() -> Result<()> {
    let (repo, ctx) = fixture()?;
    for (prefix, expected) in [
        (&["run", "-c", "first"][..], Some("first")),
        (&["run", "second", "--create"], Some("second")),
        (&["run", "-c"], None),
    ] {
        let mut args = prefix.to_vec();
        args.extend(["--wait", "--json", "--", "git", "status", "--short"]);
        let result: Value = serde_json::from_str(&repo.cage(&args)?)?;
        assert_eq!(result["schema_version"], 1);
        assert_eq!(result["success"], true);
        assert_eq!(result["total"], 1);
        let task = &result["tasks"][0];
        let id = task["id"].as_str().context("missing task ID")?;
        if let Some(expected) = expected {
            assert_eq!(id, expected);
        } else {
            assert!(id.starts_with("run-"), "{id}");
        }
        assert_eq!(task["branch"], worktree::branch_name(id));
        assert_eq!(task["agent"], "generic");
        let record = worktree::load_metadata(&ctx, id)?.context("missing task")?;
        assert_eq!(record.last_exit_code, Some(0));
        assert!(record.primary_agent().is_none());
    }
    assert_eq!(worktree::list_metadata(&ctx)?.len(), 3);
    Ok(())
}

#[test]
fn removed_syntax_and_invalid_targets_cannot_act_on_an_existing_task() -> Result<()> {
    let (repo, ctx) = fixture()?;
    repo.cage(&["create", "foo"])?;
    let before = worktree::list_metadata(&ctx)?;
    for (args, hint) in [
        (&["spawn", "bar"][..], "cage create foo"),
        (
            &["run", "--name", "foo", "--", "git", "status"],
            "cage run -c foo",
        ),
        (
            &["run", "--resume=foo", "--", "git", "status"],
            "cage run foo -p",
        ),
        (
            &["run", "-r", "foo", "--", "git", "status"],
            "cage run foo -p",
        ),
        (&["clean", "--id", "foo", "--force"], "cage clean foo bar"),
        (
            &["run", "foo", "--base", "HEAD", "--", "git", "status"],
            "--create",
        ),
        (
            &["run", "fo.o", "--", "git", "status"],
            "Invalid cage task id",
        ),
        (
            &["run", "-c", "bad/id", "--", "git", "status"],
            "Invalid cage task id",
        ),
        (&["create", "bad/id"], "Invalid cage task id"),
    ] {
        rejected(&repo, args, hint)?;
    }
    assert_eq!(worktree::list_metadata(&ctx)?, before);
    assert_eq!(worktree::list_worktrees(&ctx)?.len(), 2);
    assert!(ctx.worktrees_dir.join("foo").is_dir());
    Ok(())
}

#[test]
fn invalid_one_shot_and_parallel_combinations_never_start_work() -> Result<()> {
    let (repo, ctx) = fixture()?;
    repo.cage(&["create", "foo"])?;
    let before = worktree::list_metadata(&ctx)?;
    for args in [
        &["run", "-c", "bar", "--one-shot", "-a", "probe", "-p", "hi"][..],
        &["run", "foo", "--one-shot", "--", "git", "status"],
        &[
            "run",
            "foo",
            "--one-shot",
            "-a",
            "generic",
            "--",
            "git",
            "status",
        ],
        &["run", "foo", "--one-shot", "-a", "probe,probe", "-p", "hi"],
        &["run", "foo", "-a", "probe,probe", "-p", "hi"],
    ] {
        let output = repo.output(args)?;
        let error = String::from_utf8(output.stderr)?;
        assert!(!output.status.success(), "{args:?}");
        assert!(
            error.contains("--one-shot") || error.contains("--create"),
            "{args:?}: {error}"
        );
    }
    assert_eq!(worktree::list_metadata(&ctx)?, before);
    assert_eq!(worktree::list_worktrees(&ctx)?.len(), 2);
    assert!(worktree::read_log(&ctx, "foo")?.is_none());
    Ok(())
}

#[test]
fn host_and_generic_passthrough_keep_old_option_names_and_use_the_same_tree() -> Result<()> {
    let (repo, ctx) = fixture()?;
    repo.cage(&["create", "foo"])?;
    let first = repo.cage(&[
        "run", "foo", "--wait", "--plain", "-a", "probe", "-p", "first", "--", "--name", "outside",
        "-r",
    ])?;
    assert!(
        first.contains("'start' '--input' 'first' '--name' 'outside' '-r'"),
        "{first}"
    );
    let command = repo.cage(&[
        "run",
        "foo",
        "--wait",
        "--plain",
        "--",
        "git",
        "rev-parse",
        "--sq-quote",
        "--resume=foo",
        "--name",
        "arg",
        "--",
        "--create",
    ])?;
    assert!(
        command.contains("'--resume=foo' '--name' 'arg' '--' '--create'"),
        "{command}"
    );
    let record = worktree::load_metadata(&ctx, "foo")?.context("missing task")?;
    assert_eq!(record.agent.as_deref(), Some("generic"));
    assert_eq!(record.primary_agent(), Some("probe"));
    let resumed = repo.cage(&["run", "foo", "--wait", "--plain", "-p", "next"])?;
    assert!(resumed.contains("'continue' '--input' 'next'"), "{resumed}");
    let forwarded = repo.cage(&[
        "run",
        "foo",
        "--wait",
        "--plain",
        "-p",
        "with-args",
        "--",
        "--flag",
        "val",
    ])?;
    assert!(
        forwarded.contains("'continue' '--input' 'with-args' '--flag' 'val'"),
        "{forwarded}"
    );
    assert_eq!(worktree::list_metadata(&ctx)?.len(), 1);
    Ok(())
}

#[test]
fn leading_dash_ids_are_blocked_on_create_but_legacy_tasks_stay_manageable() -> Result<()> {
    let (repo, ctx) = fixture()?;
    repo.cage(&["create", "foo"])?;
    for args in [&["create", "--", "-dash"][..], &["create", "--", "--"]] {
        rejected(&repo, args, "cannot start with '-'")?;
    }
    rejected(
        &repo,
        &["run", "-c", "bar", "-p", "Build", "--", "--json"],
        "-a/--agent",
    )?;
    rejected(
        &repo,
        &[
            "run", "foo", "-a", "generic", "-p", "hi", "--", "git", "status",
        ],
        "Generic commands do not accept",
    )?;
    rejected(
        &repo,
        &["run", "foo", "-p", "hi", "--", "--json"],
        "no primary agent",
    )?;

    // Seed legacy leading-dash worktrees (`-old` and `--all`) + v0.3 metadata on disk.
    let head = run_git(&repo.0, &["rev-parse", "HEAD"])?;
    for (id, port, file) in [("-old", 4998u16, "old.txt"), ("--all", 4999u16, "all.txt")] {
        let legacy_path = ctx.worktrees_dir.join(id);
        let branch = format!("cage/{id}");
        run_git(
            &repo.0,
            &[
                "worktree",
                "add",
                "-b",
                &branch,
                "--",
                legacy_path.to_str().context("legacy path")?,
            ],
        )?;
        fs::write(legacy_path.join(file), format!("from {id}"))?;
        fs::write(
            ctx.cage_dir.join("meta").join(format!("{id}.json")),
            serde_json::to_vec(&serde_json::json!({
                "id": id,
                "branch": branch,
                "path": legacy_path,
                "port": port,
                "agent": "generic",
                "base_commit": head,
                "hydrated_copies": [],
                "last_exit_code": 0,
                "has_run": true,
                "verify_cmd": "git status --short",
                "last_verify": {"Passed": {"summary": "legacy"}}
            }))?,
        )?;
    }

    let list = repo.cage(&["list"])?;
    assert!(
        list.contains("-old") && list.contains("--all") && list.contains("foo"),
        "{list}"
    );
    for id in ["-old", "--all"] {
        let shown: Value = serde_json::from_str(&repo.cage(&["show", "--json", "--", id])?)?;
        assert_eq!(shown["id"], id);
        // Active task error hints must include `--` before leading-dash IDs.
        let lease = worktree::acquire_task_lease(&ctx, id)?;
        rejected(&repo, &["accept", "--", id], &format!("cage stop -- {id}"))?;
        drop(lease);
        // Stale verification hints must include `--` so `--all` never suggests verifying the whole repo.
        rejected(
            &repo,
            &["accept", "--", id],
            &format!("cage verify -- {id}"),
        )?;
    }

    // `cage verify -- --all` must verify only the `--all` task, leaving `-old` stale.
    let verified_all = repo.cage(&["verify", "--", "--all"])?;
    assert!(
        verified_all.contains("--all PASS") && !verified_all.contains("-old PASS"),
        "{verified_all}"
    );
    rejected(&repo, &["accept", "--", "-old"], "cage verify -- -old")?;

    repo.cage(&["accept", "--", "--all"])?;
    assert_eq!(fs::read(repo.0.join("all.txt"))?, b"from --all");
    assert!(!ctx.worktrees_dir.join("--all").exists());

    repo.cage(&["verify", "--", "-old"])?;
    repo.cage(&["accept", "--", "-old"])?;
    assert_eq!(fs::read(repo.0.join("old.txt"))?, b"from -old");
    assert!(!ctx.worktrees_dir.join("-old").exists());

    let preview = repo.cage(&["clean", "--all", "--dry-run"])?;
    assert!(preview.contains("foo"), "{preview}");
    repo.cage(&["stop", "--all"])?;
    assert_eq!(worktree::list_metadata(&ctx)?.len(), 1);
    Ok(())
}
