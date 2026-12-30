mod common;
#[path = "common/polling.rs"]
mod polling;

use anyhow::{ensure, Context, Result};
use common::{TempRepo, CAGE};
use git_cage::git::{
    discover,
    worktree::{self, PrimarySession, WorktreeRecord},
    RepoContext,
};
use std::{env, ffi::OsString, fs, path::Path, process::Command, time::Duration};

const ID: &str = "01234567-89ab-4cde-8123-0123456789ab";

struct Fixture {
    repo: TempRepo,
    ctx: RepoContext,
    path: OsString,
}

impl Fixture {
    fn new(logs: bool) -> Result<Self> {
        let repo = TempRepo::new("cage sessions")?;
        repo.commit_config(&format!(
            r#"
persist_logs = {logs}
[sandbox]
disable = true
allow_unsafe_auto_approve = true
[adapters.broken]
program = "missing-agent-cage-fixture"
[adapters.local]
program = "git"
args = ["rev-parse", "--sq-quote"]
"#
        ))?;
        let ctx = discover(&repo.0)?;
        let bin = repo.0.join("fixture-bin");
        fs::create_dir(&bin)?;
        let helper = bin.join(format!("fake_agent{}", env::consts::EXE_SUFFIX));
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("common")
            .join("fake_agent.rs");
        let output = Command::new("rustc")
            .current_dir(&repo.0)
            .arg("--edition=2021")
            .arg(source)
            .arg("-o")
            .arg(&helper)
            .output()?;
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        for agent in ["codex", "claude", "dsh", "gemini", "opencode", "aider"] {
            fs::copy(
                &helper,
                bin.join(format!("{agent}{}", env::consts::EXE_SUFFIX)),
            )?;
        }
        let path = env::join_paths(
            std::iter::once(bin).chain(env::split_paths(&env::var_os("PATH").unwrap_or_default())),
        )?;
        Ok(Self { repo, ctx, path })
    }

    fn invoke(&self, args: &[&str], success: bool) -> Result<String> {
        let out = Command::new(CAGE)
            .current_dir(&self.repo.0)
            .env("PATH", &self.path)
            .env("HOME", &self.repo.0)
            .env("USERPROFILE", &self.repo.0)
            .env_remove("CODEX_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("GEMINI_CLI_HOME")
            .env_remove("OPENCODE_CONFIG_DIR")
            .env_remove("DSH_HOME")
            .args(args)
            .output()?;
        let stdout = String::from_utf8(out.stdout)?;
        let stderr = String::from_utf8(out.stderr)?;
        ensure!(
            out.status.success() == success,
            "{args:?}: {stdout}\n{stderr}"
        );
        Ok(if success { stdout } else { stderr })
    }

    fn record(&self, task: &str) -> Result<WorktreeRecord> {
        worktree::load_metadata(&self.ctx, task)?.context("missing record")
    }

    fn args(&self, task: &str) -> Result<Vec<String>> {
        Ok(
            fs::read_to_string(self.ctx.worktrees_dir.join(task).join("invocation.txt"))?
                .lines()
                .map(String::from)
                .collect(),
        )
    }

    fn run(&self, task: &str, options: &[&str]) -> Result<Vec<String>> {
        let mut argv = vec!["run", task, "--wait"];
        argv.extend_from_slice(options);
        self.invoke(&argv, true)?;
        self.args(task)
    }
}

#[test]
fn codex_binding_survives_independent_runs_failures_and_stop_without_logs() -> Result<()> {
    let f = Fixture::new(false)?;
    f.repo.cage(&["create", "core"])?;
    f.invoke(&["run", "core", "--wait", "--", "git", "status"], true)?;
    assert!(f.record("core")?.primary_agent().is_none());
    f.run("core", &["-a", "codex", "-p", "develop"])?;
    let binding = f.record("core")?.primary;
    assert_eq!(
        f.record("core")?.primary_session(),
        &PrimarySession::Exact(ID.into())
    );
    assert!(worktree::read_log(&f.ctx, "core")?.is_none());
    let resumed = f.run("core", &["-a", "codex", "-p", "more"])?;
    assert_eq!(resumed[..3], ["exec", "resume", ID]);
    let rejected = f.invoke(&["run", "core", "-a", "claude", "-p", "review"], false)?;
    assert!(rejected.contains("--one-shot"));
    let review = f.run("core", &["--one-shot", "-p", "review"])?;
    assert_eq!(review[0], "exec");
    assert!(!review.iter().any(|v| v == ID || v == "resume"));
    assert!(f.record("core")?.path.join("review.txt").is_file());
    let tmp = f.invoke(
        &[
            "run",
            "core",
            "--wait",
            "--json",
            "--one-shot",
            "-a",
            "claude",
            "-p",
            "review",
        ],
        true,
    )?;
    let summary: serde_json::Value = serde_json::from_str(&tmp)?;
    assert_eq!(summary["tasks"][0]["agent"], "claude");
    assert_eq!(f.record("core")?.agent.as_deref(), Some("claude"));
    assert_eq!(f.record("core")?.primary, binding);
    let shown = f.invoke(&["show", "core", "--json"], true)?;
    let detail: serde_json::Value = serde_json::from_str(&shown)?;
    assert_eq!(detail["primary_agent"], "codex");
    assert_eq!(detail["primary_session"], "exact");
    assert_eq!(detail["agent"], "claude");
    assert!(!shown.contains(ID), "show must not expose raw session ID");
    assert!(!f
        .args("core")?
        .iter()
        .any(|v| v == "--resume" || v == "--session-id"));

    for options in [
        &["-a", "broken", "-p", "failed-launch"][..],
        &["-p", "nonzero"],
        &["-p", "check", "--verify", "exit 7"],
        &["-p", "worker-error", "--verify", "exit 0"],
    ] {
        let mut args = vec!["run", "core", "--one-shot", "--wait"];
        args.extend_from_slice(options);
        f.invoke(&args, false)?;
        assert_eq!(f.record("core")?.primary, binding);
    }
    let failed = f.record("core")?;
    assert!(failed.last_error.is_some(), "{failed:?}");
    fs::remove_file(f.ctx.cage_dir.join("tmp").join("core"))?;
    f.invoke(&["run", "core", "--one-shot", "-p", "sleep"], true)?;
    polling::wait_until(Duration::from_secs(8), || {
        Ok(f.args("core")?.last().is_some_and(|s| s == "sleep"))
    })?;
    f.repo.cage(&["stop", "core"])?;
    assert!(f.record("core")?.killed);
    f.repo
        .cage(&["verify", "core", "--cmd", "git status --short"])?;
    assert_eq!(f.record("core")?.primary, binding);
    let err = f.invoke(&["run", "core", "--wait", "-p", "nonzero"], false)?;
    assert!(err.contains("13"), "{err}");
    assert_eq!(f.args("core")?[..3], ["exec", "resume", ID]);
    assert_eq!(
        f.run("core", &["-p", "again"])?[..3],
        ["exec", "resume", ID]
    );
    Ok(())
}

#[test]
fn prompt_with_passthrough_defaults_to_primary_and_host_args_stay_flexible() -> Result<()> {
    let f = Fixture::new(false)?;
    f.run("primary", &["-c", "-a", "codex", "-p", "start"])?;

    // Omitting -a with -p and -- forwards host arguments to the primary agent.
    let forwarded = f.run("primary", &["-p", "follow", "--", "--profile", "fork"])?;
    assert_eq!(forwarded[..3], ["exec", "resume", ID]);
    assert!(
        forwarded
            .windows(2)
            .any(|pair| pair == ["--profile", "fork"]),
        "{forwarded:?}"
    );

    // Same for --one-shot without -a when the primary session is exact.
    let review = f.run(
        "primary",
        &["--one-shot", "-p", "review", "--", "--profile", "resume"],
    )?;
    assert_eq!(review[0], "exec");
    assert!(!review.iter().any(|v| v == ID));
    assert!(
        review
            .windows(2)
            .any(|pair| pair == ["--profile", "resume"]),
        "{review:?}"
    );

    // Without a primary agent, -p with -- prompts the user to pick -a.
    f.repo.cage(&["create", "unbound"])?;
    let err = f.invoke(&["run", "unbound", "-p", "go", "--", "--json"], false)?;
    assert!(err.contains("no primary agent"), "{err}");

    // Codex --one-shot rejects session selectors and cross-worktree --all/--last.
    for selector in [
        &["resume", "--last", "--all"][..],
        &["-m", "o3", "resume", "--last", "--all"],
        &["resume", ID],
        &["fork", ID],
        &["--all"],
        &["--last"],
    ] {
        let mut args = vec![
            "run",
            "primary",
            "--one-shot",
            "--wait",
            "-a",
            "codex",
            "-p",
            "inspect",
            "--",
        ];
        args.extend_from_slice(selector);
        assert!(f.invoke(&args, false)?.contains("--one-shot"));
    }

    // Codex fallback via --last refuses --all so it stays scoped to the task worktree.
    f.run("fallback", &["-c", "-a", "codex", "-p", "silent"])?;
    let error = f.invoke(
        &["run", "fallback", "-p", "go", "--wait", "--", "--all"],
        false,
    )?;
    assert!(error.contains("--all"), "{error}");
    assert_eq!(
        f.record("fallback")?.primary_session(),
        &PrimarySession::Host
    );

    // Explicit host session selectors on --one-shot are still rejected for dsh/gemini/opencode.
    for (agent, selector) in [
        ("dsh", &["--session-id", "other"][..]),
        ("gemini", &["--resume", ID]),
        ("opencode", &["--session", "ses_other"]),
    ] {
        let mut args = vec![
            "run",
            "primary",
            "--one-shot",
            "--wait",
            "-a",
            agent,
            "-p",
            "inspect",
            "--",
        ];
        args.extend_from_slice(selector);
        assert!(f.invoke(&args, false)?.contains("--one-shot"));
    }

    // Tokens after a second -- are positional and are not parsed as explicit session IDs.
    f.run(
        "hidden",
        &[
            "-c",
            "-a",
            "dsh",
            "-p",
            "go",
            "--",
            "--",
            "--session-id",
            "other",
        ],
    )?;
    assert_eq!(f.record("hidden")?.primary_session(), &PrimarySession::Host);

    f.repo.cage(&["create", "info"])?;
    for flag in ["--version", "--help", "-v"] {
        let error = f.invoke(
            &[
                "run", "info", "-a", "claude", "-p", "go", "--wait", "--", flag,
            ],
            false,
        )?;
        assert!(error.contains(&format!("claude {flag}")), "{error}");
        assert!(f.record("info")?.primary_agent().is_none());
    }
    let args = f.run(
        "info",
        &["--one-shot", "-a", "claude", "-p", "go", "--", "--help"],
    )?;
    assert!(args.iter().any(|arg| arg == "--help"));
    assert!(f.record("info")?.primary_agent().is_none());
    Ok(())
}

#[test]
fn codex_command_names_and_flags_remain_literal_prompts() -> Result<()> {
    let f = Fixture::new(false)?;
    let args = f.run("literal", &["-c", "-a", "codex", "-p", "fork"])?;
    assert!(args.ends_with(&["--".into(), "fork".into()]), "{args:?}");
    for prompt in ["resume", "review", "--last", "-m"] {
        let option = format!("--prompt={prompt}");
        let review = f.run("literal", &["--one-shot", &option])?;
        assert!(
            review.ends_with(&["--".into(), prompt.into()]),
            "{review:?}"
        );
    }
    let followup = f.run("literal", &["--prompt=--last"])?;
    assert_eq!(followup[..3], ["exec", "resume", ID]);
    assert!(
        followup.ends_with(&["--".into(), "--last".into()]),
        "{followup:?}"
    );
    Ok(())
}

#[test]
fn claude_confirms_uuid_on_success_and_legacy_and_unbound_tasks_stay_distinct() -> Result<()> {
    let f = Fixture::new(true)?;
    f.repo.cage(&["create", "foo"])?;
    f.run("foo", &["--one-shot", "-a", "codex", "-p", "review"])?;
    assert!(f.record("foo")?.primary_agent().is_none());
    f.invoke(&["run", "foo", "-p", "no-agent"], false)?;
    f.invoke(
        &["run", "foo", "--wait", "-a", "claude", "-p", "nonzero"],
        false,
    )?;
    let attempt = f.args("foo")?;
    assert_eq!(attempt[0], "--session-id");
    assert_eq!(f.record("foo")?.primary_session(), &PrimarySession::Fresh);
    let started = f.run("foo", &["-p", "retry"])?;
    assert_eq!(started[0], "--session-id");
    assert_ne!(attempt[1], started[1]);
    assert_eq!(started[1].len(), 36);
    assert_eq!(started[1].as_bytes()[14], b'4');
    f.run("foo", &["--one-shot", "-p", "review"])?;
    assert_eq!(
        f.run("foo", &["-p", "again"])?[..2],
        ["--resume", &started[1]]
    );
    let mut old = serde_json::to_value(f.record("foo")?)?;
    old.as_object_mut().unwrap().remove("primary");
    fs::write(
        f.ctx.cage_dir.join("meta").join("foo.json"),
        serde_json::to_vec(&old)?,
    )?;
    f.invoke(&["run", "foo", "--wait", "--", "git", "status"], true)?;
    f.invoke(&["run", "foo", "--one-shot", "-p", "unsafe"], false)?;
    assert_eq!(f.run("foo", &["-p", "legacy"])?[0], "--continue");
    f.run("plain", &["-c", "-a", "codex", "-p", "silent"])?;
    f.invoke(&["run", "plain", "--one-shot", "-p", "unsafe"], false)?;
    assert_eq!(
        f.run("plain", &["-p", "retry"])?[..3],
        ["exec", "resume", "--last"]
    );
    f.invoke(
        &["run", "-c", "local", "--wait", "-a", "local", "-p", "hi"],
        true,
    )?;
    assert!(f
        .invoke(&["run", "local", "-p", "more"], false)?
        .contains("resume_args"));
    Ok(())
}

#[test]
fn opted_in_events_and_explicit_ids_pin_the_host_without_rewriting_output() -> Result<()> {
    let f = Fixture::new(true)?;
    for (agent, flags, selector, id) in [
        ("dsh", &["--json"][..], "--session-id", "session-123"),
        (
            "gemini",
            &["--output-format", "stream-json"],
            "--resume",
            ID,
        ),
        ("opencode", &["--format=json"], "--session", "ses_abc"),
        ("codex", &["--json"], "resume", ID),
    ] {
        let mut args = vec!["-c", "-a", agent, "-p", "start", "--"];
        args.extend_from_slice(flags);
        f.run(agent, &args)?;
        let log = f.repo.cage(&["logs", agent, "--plain"])?;
        assert!(log.contains(id) && log.contains("\"type\""), "{log:?}");
        assert_eq!(
            f.record(agent)?.primary_session(),
            &PrimarySession::Exact(id.into())
        );
        let independent = f.run(agent, &["--one-shot", "-p", "other"])?;
        assert!(!independent.iter().any(|s| s == selector));
        let followup = f.run(agent, &["-p", "more"])?;
        assert!(
            followup.windows(2).any(|args| args == [selector, id]),
            "{followup:?}"
        );
    }
    f.run("explicit", &["-c", "-a", "dsh", "-p", "plain"])?;
    assert!(f
        .invoke(&["run", "explicit", "-p", "more"], false)?
        .contains("--session-id"));
    f.run(
        "explicit",
        &["-a", "dsh", "-p", "more", "--", "--session-id=existing"],
    )?;
    assert_eq!(
        f.run("explicit", &["-p", "again"])?[..3],
        ["headless", "--session-id", "existing"]
    );
    for tail in [
        &["--session-id", "other"][..],
        &["--session-id="],
        &["--session-id", "  "],
        &["--session-id", "existing", "--session-id=other"],
    ] {
        let mut args = vec!["run", "explicit", "-a", "dsh", "-p", "conflict", "--"];
        args.extend_from_slice(tail);
        f.invoke(&args, false)?;
    }
    for (agent, flag) in [
        ("gemini", "--resume"),
        ("opencode", "--continue"),
        ("aider", "--restore-chat-history"),
    ] {
        let name = format!("plain-{agent}");
        f.run(&name, &["-c", "-a", agent, "-p", "start"])?;
        f.invoke(&["run", &name, "--one-shot", "-p", "review"], false)?;
        assert!(f.run(&name, &["-p", "continue"])?.iter().any(|s| s == flag));
    }
    Ok(())
}
