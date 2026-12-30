use super::{
    app::RightPaneMode, task_cleaned, ActionOutcome, AppState, DashboardAction, TaskManager,
};
use crate::event::TaskId;
use crate::runner::ManagedTask;
use anyhow::{anyhow, bail, Context, Result};
use std::sync::mpsc;

pub(super) struct ActionRequest {
    pub(super) id: u64,
    pub(super) action: DashboardAction,
}

pub(super) struct ActionReply {
    pub(super) id: u64,
    pub(super) outcome: Result<ActionOutcome>,
}

pub(super) struct Actions {
    requests: mpsc::Sender<ActionRequest>,
    replies: mpsc::Receiver<ActionReply>,
    next_id: u64,
    pending_diff: Option<(u64, TaskId, bool)>,
    pending_compare: Option<(u64, TaskId, TaskId)>,
    pending_verify: Vec<(u64, TaskId)>,
    pending_blocking_id: Option<u64>,
}

impl Actions {
    pub(super) fn new(
        requests: mpsc::Sender<ActionRequest>,
        replies: mpsc::Receiver<ActionReply>,
    ) -> Self {
        Self {
            requests,
            replies,
            next_id: 0,
            pending_diff: None,
            pending_compare: None,
            pending_verify: Vec::new(),
            pending_blocking_id: None,
        }
    }

    pub(super) fn executing(&self) -> bool {
        self.pending_blocking_id.is_some()
    }

    pub(super) fn start(
        &mut self,
        action: DashboardAction,
        manager: &TaskManager,
        state: &mut AppState,
    ) -> Result<()> {
        state.dirty = true;
        let message = match &action {
            DashboardAction::LoadDiff { .. } => None,
            DashboardAction::LoadCompare { .. } => None,
            DashboardAction::VerifyTask(task_id) => {
                if self
                    .pending_verify
                    .iter()
                    .any(|(_, pending)| pending == task_id)
                {
                    return Ok(());
                }
                if manager.get(task_id).is_some_and(ManagedTask::is_active) {
                    state.status_message =
                        Some(format!("Task '{task_id}' is still running or verifying."));
                    return Ok(());
                }
                None
            }
            DashboardAction::OpenTask(_) => Some("Opening editor..."),
            DashboardAction::ResumeTask { task_id, .. } => {
                if manager.get(task_id).is_some_and(ManagedTask::is_active) {
                    state.status_message =
                        Some(format!("Task '{task_id}' is still running or verifying."));
                    return Ok(());
                }
                if manager
                    .get(task_id)
                    .is_some_and(|task| task.primary_agent.is_none())
                {
                    state.status_message =
                        Some(format!("Task '{task_id}' has no resumable agent."));
                    return Ok(());
                }
                Some("Resuming task...")
            }
            DashboardAction::StopTask(task_id) => {
                if !manager.get(task_id).is_some_and(ManagedTask::is_active) {
                    state.status_message = Some(format!("Task '{task_id}' is not running."));
                    return Ok(());
                }
                Some("Stopping task...")
            }
            DashboardAction::CleanTask { task_id, .. } => {
                if manager.get(task_id).is_some_and(ManagedTask::is_active) {
                    state.status_message = Some(format!(
                        "Task '{task_id}' is still running or verifying. Wait for it to finish before cleaning."
                    ));
                    return Ok(());
                }
                Some("Cleaning task...")
            }
            DashboardAction::AcceptTask { task_id, .. } => {
                if manager.get(task_id).is_some_and(ManagedTask::is_active) {
                    state.status_message = Some(format!(
                        "Task '{task_id}' is still running or verifying. Wait for it to finish before accepting."
                    ));
                    return Ok(());
                }
                Some("Accepting task...")
            }
        };
        let pending_diff = if let DashboardAction::LoadDiff {
            task_id,
            include_untracked,
        } = &action
        {
            Some((task_id.clone(), *include_untracked))
        } else {
            None
        };
        let pending_compare = if let DashboardAction::LoadCompare { task_a, task_b } = &action {
            Some((task_a.clone(), task_b.clone()))
        } else {
            None
        };
        let pending_verify = match &action {
            DashboardAction::VerifyTask(task_id) => Some(task_id.clone()),
            _ => None,
        };
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .context("Dashboard request IDs exhausted")?;
        self.requests
            .send(ActionRequest { id, action })
            .map_err(|_| anyhow!("Dashboard action handler stopped"))?;
        if let Some((task_id, include_untracked)) = pending_diff {
            self.pending_diff = Some((id, task_id, include_untracked));
        } else if let Some((task_a, task_b)) = pending_compare {
            self.pending_compare = Some((id, task_a, task_b));
        } else if let Some(task_id) = pending_verify {
            self.pending_verify.push((id, task_id));
        } else if let Some(message) = message {
            self.pending_blocking_id = Some(id);
            state.status_message = Some(message.into());
        }
        Ok(())
    }

    pub(super) fn poll(
        &mut self,
        state: &mut AppState,
        manager: &mut TaskManager,
    ) -> Result<Option<String>> {
        match self.replies.try_recv() {
            Ok(ActionReply { id, outcome }) => {
                if self.pending_blocking_id == Some(id) {
                    self.pending_blocking_id = None;
                } else if self
                    .pending_diff
                    .as_ref()
                    .is_some_and(|(pending, _, _)| *pending == id)
                {
                    let Some((_, task_id, include_untracked)) = self.pending_diff.take() else {
                        return Ok(None);
                    };
                    let selected_matches = state
                        .selected_task(manager.tasks())
                        .is_some_and(|task| task.id == task_id);
                    if !state.diff_loading
                        || state.right_pane != RightPaneMode::Diff
                        || state.diff_include_untracked != include_untracked
                        || !selected_matches
                    {
                        return Ok(None);
                    }
                    state.diff_loading = false;
                } else if self
                    .pending_compare
                    .as_ref()
                    .is_some_and(|(pending, _, _)| *pending == id)
                {
                    let Some((_, task_a, task_b)) = self.pending_compare.take() else {
                        return Ok(None);
                    };
                    let missing = manager.get(&task_a).is_none() || manager.get(&task_b).is_none();
                    if !state.compare_loading || state.right_pane != RightPaneMode::Compare {
                        return Ok(None);
                    }
                    if missing {
                        state.compare_loading = false;
                        state.compare_scroll = 0;
                        state.right_pane = RightPaneMode::Terminal;
                        state.dirty = true;
                        return Ok(None);
                    }
                    state.compare_loading = false;
                } else if let Some(index) = self
                    .pending_verify
                    .iter()
                    .position(|(pending, _)| *pending == id)
                {
                    let (_, task_id) = self.pending_verify.swap_remove(index);
                    if state
                        .selected_task(manager.tasks())
                        .is_none_or(|task| task.id != task_id)
                    {
                        return Ok(None);
                    }
                } else {
                    return Ok(None);
                }
                state.status_message = match outcome {
                    Ok(ActionOutcome::DiffLoaded {
                        task_id,
                        include_untracked,
                        diff,
                    }) => {
                        state.diff_include_untracked = include_untracked;
                        state.diff_view = Some((task_id, diff));
                        None
                    }
                    Ok(ActionOutcome::CompareLoaded {
                        task_a,
                        task_b,
                        data,
                    }) => {
                        let (side_a, side_b, report) = *data;
                        state.compare_view = Some((task_a, task_b, side_a, side_b, report));
                        None
                    }
                    Ok(ActionOutcome::TaskCleaned { task_id, message }) => {
                        task_cleaned(state, manager, &task_id);
                        Some(message)
                    }
                    Ok(ActionOutcome::Message(message)) => Some(message),
                    Ok(ActionOutcome::Exit(message)) => return Ok(Some(message)),
                    Err(error) => Some(format!("{error:#}")),
                };
                state.dirty = true;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => bail!("Dashboard action handler stopped"),
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        git::tests::TempRepo, runner::test_support::dashboard_tasks, sandbox::SandboxTier,
    };

    #[test]
    fn delayed_verification_reply_cannot_replace_another_tasks_status() -> Result<()> {
        let repo = TempRepo::new()?;
        let mut manager = dashboard_tasks(&repo)?;
        let mut state = AppState::new(SandboxTier::Disabled);
        let (send, requests) = mpsc::channel();
        let (replies, recv) = mpsc::channel();
        let mut actions = Actions::new(send, recv);
        let verify = DashboardAction::VerifyTask("idle".into());
        state.selected = 1;
        actions.start(verify.clone(), &manager, &mut state)?;
        let request = requests.try_recv()?;
        actions.start(verify.clone(), &manager, &mut state)?;
        state.selected = 0;
        state.status_message = Some("live is running".into());
        replies.send(ActionReply {
            id: request.id,
            outcome: Err(anyhow!("missing check")),
        })?;
        assert!(actions.poll(&mut state, &mut manager)?.is_none());
        assert_eq!(state.status_message.as_deref(), Some("live is running"));
        assert!(requests.try_recv().is_err());

        state.selected = 1;
        actions.start(verify, &manager, &mut state)?;
        replies.send(ActionReply {
            id: requests.try_recv()?.id,
            outcome: Ok(ActionOutcome::Message("checking idle".into())),
        })?;
        assert!(actions.poll(&mut state, &mut manager)?.is_none());
        assert_eq!(state.status_message.as_deref(), Some("checking idle"));
        Ok(())
    }

    #[test]
    fn accept_checks_only_the_confirmed_task_and_waits_for_its_reply() -> Result<()> {
        let repo = TempRepo::new()?;
        let mut manager = dashboard_tasks(&repo)?;
        let mut state = AppState::new(SandboxTier::Disabled);
        let (send, requests) = mpsc::channel();
        let (replies, recv) = mpsc::channel();
        let mut actions = Actions::new(send, recv);
        let accept = |id: &str| DashboardAction::AcceptTask {
            task_id: id.into(),
            squash: true,
        };
        actions.start(accept("live"), &manager, &mut state)?;
        assert!(!actions.executing());
        assert!(requests.try_recv().is_err());
        assert!(state.status_message.as_deref().unwrap().contains("live"));

        actions.start(accept("idle"), &manager, &mut state)?;
        let request = requests.try_recv()?;
        assert_eq!(request.action, accept("idle"));
        for id in [request.id + 1, request.id] {
            replies.send(ActionReply {
                id,
                outcome: Ok(ActionOutcome::Exit("merged idle".into())),
            })?;
        }
        assert!(actions.poll(&mut state, &mut manager)?.is_none());
        assert!(actions.executing());
        assert_eq!(
            actions.poll(&mut state, &mut manager)?.as_deref(),
            Some("merged idle")
        );
        assert!(!actions.executing());
        Ok(())
    }
}
