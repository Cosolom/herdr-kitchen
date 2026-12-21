//! What differs between the agents kitchen runs (Claude Code, Codex, any other CLI): how one is
//! launched, where its session lives, how its usage is read, which commands its pane takes and
//! how its dialogs look. Callers ask an agent's kind (`agents.kind`) instead of assuming Claude.

use std::path::PathBuf;

use crate::commands::Ctx;
use crate::ledger::Role;

pub mod claude;
pub mod plain;

/// What a launch line needs. `cmd` is the command resolved from the config for this role.
pub struct Launch<'a> {
    pub role: Role,
    /// `None` for the chef.
    pub tenant: Option<&'a crate::config::Tenant>,
    pub cmd: &'a [String],
    /// `chef`, `sous@acme`, `<name>@<tenant>`.
    pub name: &'a str,
    pub dir: &'a std::path::Path,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// A session id to resume.
    pub resume: Option<&'a str>,
    /// The first prompt, unquoted.
    pub first: Option<&'a str>,
}

/// A session found on disk: its kind, its transcript and the directory it ran in.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionInfo {
    pub kind: &'static str,
    pub path: PathBuf,
    pub cwd: Option<PathBuf>,
}

/// A command kitchen types into a resting agent's pane.
#[derive(Debug, Clone, PartialEq)]
pub enum PaneCommand {
    Compact,
    Clear,
    Rename(String),
}

/// Reads a transcript incrementally.
pub trait UsageReader: Send {
    fn advance(&mut self) -> std::io::Result<crate::transcript::Usage>;
}

/// An agent's question dialogs on its screen.
pub trait DialogOps: Sync {
    fn parse(&self, screen: &str) -> crate::dialog::Parsed;
    /// Whether `screen` still shows the dialog `q` was read from.
    fn still(&self, screen: &str, q: &crate::dialog::Dialog) -> bool;
}

pub trait AgentKind: Sync {
    fn name(&self) -> &'static str;
    /// The command when the config names none; `None`: the config must name one.
    fn default_cmd(&self) -> Option<Vec<String>>;
    /// The text typed into the pane's shell to start (or resume) the agent.
    fn line(&self, ctx: &Ctx, l: &Launch) -> anyhow::Result<String>;
    fn session(&self, ctx: &Ctx, id: &str) -> Option<SessionInfo>;
    /// A live subagent's transcript (commis).
    fn subagent(&self, ctx: &Ctx, session: &str, key: &str) -> Option<PathBuf>;
    fn usage_reader(&self, path: PathBuf) -> Option<Box<dyn UsageReader>>;
    fn command(&self, c: &PaneCommand) -> Option<String>;
    fn dialog(&self) -> Option<&'static dyn DialogOps>;
    /// The first prompt that gives the chef or the sous its role.
    fn role_prompt(&self, role: Role) -> Option<&'static str>;
}

/// The adapter for a kind's name: `claude`, else plain.
pub fn kind(name: &str) -> &'static dyn AgentKind {
    match name {
        "claude" => &claude::Claude,
        _ => &plain::Plain,
    }
}

/// The command a kind runs when the config names none: its adapter's, else the binary of an
/// agent kitchen knows by name (`codex` before its adapter exists), else none.
pub fn default_cmd(name: &str) -> Option<Vec<String>> {
    kind(name).default_cmd().or_else(|| ["codex"].contains(&name).then(|| vec![name.to_string()]))
}

/// The adapter of an agent row.
pub fn of(a: &crate::ledger::Agent) -> &'static dyn AgentKind {
    kind(&a.kind)
}

/// A session by id, whichever agent made it (Claude first).
pub fn session_any(ctx: &Ctx, id: &str) -> Option<SessionInfo> {
    [kind("claude")].into_iter().find_map(|k| k.session(ctx, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_knows_claude_and_falls_back_to_plain() {
        assert_eq!(kind("claude").name(), "claude");
        assert_eq!(kind("opencode").name(), "plain");
        assert_eq!(kind("claude").default_cmd(), Some(vec!["claude".to_string()]));
        assert_eq!(kind("opencode").default_cmd(), None);
        assert_eq!(kind("claude").role_prompt(Role::Sous), Some("/kitchen-sous"));
        assert_eq!(kind("opencode").command(&PaneCommand::Compact), None);
    }
}
