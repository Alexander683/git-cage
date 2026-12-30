use crate::git::{worktree, RepoContext};
use anyhow::Result;
use std::collections::HashSet;

#[derive(Debug, clap::Args)]
#[group(required = true, multiple = false)]
pub(crate) struct Targets {
    /// Task IDs from cage list. Put options first and use -- before a leading-dash ID.
    #[arg(value_name = "ID")]
    pub ids: Vec<String>,
    /// Select all tasks present at the start of the command.
    #[arg(long)]
    pub all: bool,
}

impl Targets {
    /// Validate before any action. A spelling error must never select a different task.
    pub(super) fn explicit_ids(self) -> Result<Option<Vec<String>>> {
        if self.all {
            return Ok(None);
        }
        let mut ids = self.ids;
        let mut seen = HashSet::new();
        for id in &ids {
            worktree::validate_id(id)?;
        }
        ids.retain(|id| seen.insert(id.clone()));
        Ok(Some(ids))
    }

    pub(super) fn metadata_ids(self, ctx: &RepoContext) -> Result<Vec<String>> {
        if let Some(ids) = self.explicit_ids()? {
            return Ok(ids);
        }
        worktree::metadata_ids(ctx)
    }
}
