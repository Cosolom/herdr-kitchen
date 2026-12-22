//! Any agent kitchen has no adapter for: launched by its configured command, watched through
//! Herdr's status and its screen only.

use std::path::PathBuf;

use super::{AgentKind, DialogOps, Launch, Lookup, PaneCommand, SessionInfo, UsageReader};
use crate::commands::Ctx;
use crate::ledger::Role;

pub struct Plain;

impl AgentKind for Plain {
    fn name(&self) -> &'static str {
        "plain"
    }
    fn default_cmd(&self) -> Option<Vec<String>> {
        None
    }
    fn line(&self, _ctx: &Ctx, l: &Launch) -> anyhow::Result<String> {
        anyhow::ensure!(
            !l.cmd.is_empty(),
            "plain agent has no default command; set agent_cmd"
        );
        let mut line = l.cmd.join(" ");
        if let Some(first) = l.first {
            line.push(' ');
            line.push_str(&crate::commands::shell_quote(first));
        }
        Ok(line)
    }
    fn session(&self, _lk: &Lookup, _id: &str) -> Option<SessionInfo> {
        None
    }
    fn subagent(&self, _lk: &Lookup, _session: &str, _key: &str) -> Option<PathBuf> {
        None
    }
    fn usage_reader(&self, _path: PathBuf) -> Option<Box<dyn UsageReader>> {
        None
    }
    fn command(&self, _c: &PaneCommand) -> Option<String> {
        None
    }
    fn dialog(&self) -> Option<&'static dyn DialogOps> {
        None
    }
    fn role_prompt(&self, _role: Role) -> Option<&'static str> {
        None
    }
    fn resumes(&self) -> bool {
        false
    }
}
