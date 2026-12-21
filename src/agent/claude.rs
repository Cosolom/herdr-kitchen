//! Claude Code: today's launch, transcripts, commands and dialogs.

use std::path::PathBuf;

use super::{AgentKind, DialogOps, Launch, PaneCommand, SessionInfo, UsageReader};
use crate::commands::Ctx;
use crate::ledger::Role;

pub struct Claude;

impl AgentKind for Claude {
    fn name(&self) -> &'static str {
        "claude"
    }
    fn default_cmd(&self) -> Option<Vec<String>> {
        Some(vec!["claude".to_string()])
    }
    fn line(&self, _ctx: &Ctx, _l: &Launch) -> anyhow::Result<String> {
        todo!("Task 4")
    }
    fn session(&self, _ctx: &Ctx, _id: &str) -> Option<SessionInfo> {
        todo!("Task 5")
    }
    fn subagent(&self, _ctx: &Ctx, _session: &str, _key: &str) -> Option<PathBuf> {
        todo!("Task 5")
    }
    fn usage_reader(&self, _path: PathBuf) -> Option<Box<dyn UsageReader>> {
        todo!("Task 5")
    }
    fn command(&self, c: &PaneCommand) -> Option<String> {
        Some(match c {
            PaneCommand::Compact => "/compact".to_string(),
            PaneCommand::Clear => "/clear".to_string(),
            PaneCommand::Rename(n) => format!("/rename {n}"),
        })
    }
    fn dialog(&self) -> Option<&'static dyn DialogOps> {
        todo!("Task 7")
    }
    fn role_prompt(&self, role: Role) -> Option<&'static str> {
        match role {
            Role::Chef => Some("/kitchen-chef"),
            Role::Sous => Some("/kitchen-sous"),
            _ => None,
        }
    }
}
