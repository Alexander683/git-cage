use super::*;
use crate::git::{tests::TempRepo, worktree::branch_name};

#[cfg(unix)]
#[test]
fn second_signal_terminates_child() -> Result<()> {
    use signal_hook::consts::{SIGHUP, SIGTERM};
    use std::{os::unix::process::ExitStatusExt, process::Command};
    const CHILD: &str = "CAGE_TEST_SIGNAL_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let old = SignalShutdown::new()?;
        let previous = Arc::clone(&old.flag);
        let ids = old.ids.clone();
        assert_eq!(ids.len(), 6);
        drop(old);
        for id in ids {
            assert!(!signal_hook::low_level::unregister(id));
        }
        let guard = SignalShutdown::new()?;
        signal_hook::low_level::raise(SIGTERM)?;
        assert!(guard.interrupted());
        assert!(!previous.load(Ordering::Acquire));
        signal_hook::low_level::raise(SIGHUP)?;
        panic!("second signal did not terminate child");
    }
    let repo = TempRepo::new()?;
    let status = Command::new(std::env::current_exe()?)
        .current_dir(&repo.0)
        .args([
            "--exact",
            "runner::test_support::second_signal_terminates_child",
        ])
        .env(CHILD, "1")
        .status()?;
    assert_eq!(status.signal(), Some(SIGHUP));
    Ok(())
}

pub fn dashboard_tasks(repo: &TempRepo) -> Result<TaskManager> {
    let mut manager = TaskManager::new();
    manager.apply_snapshots(&[
        TaskSnapshot {
            active: true,
            worktree_exists: true,
            record: WorktreeRecord {
                task: WorktreeMetadata {
                    id: "live".into(),
                    branch: branch_name("live"),
                    base_commit: None,
                    agent: Some("local".into()),
                    path: repo.0.clone(),
                    port: 4000,
                    hydrated_copies: Vec::new(),
                },
                hydrated_symlinks: Vec::new(),
                last_exit_code: None,
                race: false,
                verify_fingerprint: None,
                last_verify: None,
                killed: false,
                primary: Default::default(),
                has_run: true,
                verify_cmd: None,
                verify_timeout_secs: None,
                last_error: None,
                started_at_ms: None,
                finished_at_ms: None,
                sandbox_tier: None,
            },
        },
        TaskSnapshot {
            active: false,
            worktree_exists: true,
            record: WorktreeRecord {
                task: WorktreeMetadata {
                    id: "idle".into(),
                    branch: branch_name("idle"),
                    base_commit: None,
                    agent: None,
                    path: repo.0.clone(),
                    port: 4001,
                    hydrated_copies: Vec::new(),
                },
                hydrated_symlinks: Vec::new(),
                last_exit_code: None,
                race: false,
                verify_fingerprint: None,
                last_verify: None,
                killed: false,
                primary: Default::default(),
                has_run: false,
                verify_cmd: None,
                verify_timeout_secs: None,
                last_error: None,
                started_at_ms: None,
                finished_at_ms: None,
                sandbox_tier: None,
            },
        },
    ]);
    let mut parser = vt100::Parser::new(26, 68, crate::config::DEFAULT_SCROLLBACK);
    parser.process(b"\x1b[31mhello PTY\x1b[0m\r\n");
    manager.tasks_mut()[0].set_log_parser(Some(Arc::new(Mutex::new(parser))));
    Ok(manager)
}

#[cfg(windows)]
#[test]
fn console_shutdown_handles_first_interrupt_only() -> Result<()> {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT};
    let _repo = TempRepo::new()?;
    let guard = std::mem::ManuallyDrop::new(SignalShutdown { console: true });
    INTERRUPTED.store(false, Ordering::Release);
    assert_eq!(on_console_signal(CTRL_CLOSE_EVENT), 0);
    assert!(!guard.interrupted());
    assert_eq!(on_console_signal(CTRL_C_EVENT), 1);
    assert!(guard.interrupted());
    assert_eq!(on_console_signal(CTRL_BREAK_EVENT), 0);
    INTERRUPTED.store(false, Ordering::Release);
    Ok(())
}
