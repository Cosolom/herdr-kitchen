//! What differs between the agents kitchen runs (Claude Code, Codex, any other CLI): how one is
//! launched, where its session lives, how its usage is read, which commands its pane takes and
//! how its dialogs look. Callers ask an agent's kind (`agents.kind`) instead of assuming Claude.

use std::path::PathBuf;

use crate::commands::Ctx;
use crate::ledger::Role;

pub mod claude;
pub mod codex;
pub mod codex_dialog;
pub mod codex_thread;
pub mod codex_usage;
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
    /// What the transcript gained since the last call, as running totals; a half-written last
    /// line waits for the next call.
    fn advance(&mut self) -> std::io::Result<crate::transcript::Usage>;
    /// The totals of the whole file now, a final line without its newline included.
    fn read_all(&mut self) -> std::io::Result<crate::transcript::Usage> {
        self.advance()
    }
    /// Also keep the largest context since each of these moments (`Usage::peaks`, same order);
    /// call it before the first read.
    fn peaks_since(&mut self, _since: &[chrono::DateTime<chrono::Utc>]) {}
}

/// An agent's question dialogs on its screen.
pub trait DialogOps: Sync {
    fn parse(&self, screen: &str) -> crate::dialog::Parsed;
    /// Whether `screen` still shows the dialog the question `q` was read from: the same
    /// text and options. A draft typed into the dialog's field does not count, nor where the
    /// text is broken (the pane may have another width now). A permission prompt goes by its
    /// question line alone: what is above it is drawn to the pane's width.
    fn still(&self, screen: &str, q: &crate::ledger::Question) -> bool {
        let crate::dialog::Parsed::Dialog(d) = self.parse(screen) else {
            return false;
        };
        use crate::dialog::{same_text, without_draft};
        let same = if d.type_option.is_some() {
            same_text(
                &without_draft(&q.text),
                &format!("{}{}", d.title, without_draft(&d.body)),
            )
        } else {
            q.text.lines().next().unwrap_or_default() == d.title
        };
        same && d.options == q.options
    }
}

/// How a blocked screen of this agent reads as a question: its kind's dialog parser, else
/// the screen as it is (a raw question).
pub fn parse_screen(kind_name: &str, screen: &str) -> crate::dialog::Parsed {
    match kind(kind_name).dialog() {
        Some(d) => d.parse(screen),
        None => crate::dialog::Parsed::Raw(crate::dialog::raw_tail(screen)),
    }
}

/// What is on a blocked screen above its dialog, whichever agent drew it; all of it when no
/// dialog is read there.
pub fn above_dialog(screen: &str) -> Vec<&str> {
    codex_dialog::above(screen).unwrap_or_else(|| crate::dialog::above_dialog(screen))
}

pub trait AgentKind: Sync {
    fn name(&self) -> &'static str;
    /// The command when the config names none; `None`: the config must name one.
    fn default_cmd(&self) -> Option<Vec<String>>;
    /// The text typed into the pane's shell to start (or resume) the agent.
    fn line(&self, ctx: &Ctx, l: &Launch) -> anyhow::Result<String>;
    fn session(&self, lk: &Lookup, id: &str) -> Option<SessionInfo>;
    /// A live subagent's transcript (commis).
    fn subagent(&self, lk: &Lookup, session: &str, key: &str) -> Option<PathBuf>;
    fn usage_reader(&self, path: PathBuf) -> Option<Box<dyn UsageReader>>;
    /// The conversation in a session's file; `None`: the board shows the pane's screen.
    fn thread(&self, _path: PathBuf) -> Option<crate::thread::Thread> {
        None
    }
    fn command(&self, c: &PaneCommand) -> Option<String>;
    /// The key that passes the menu its `Clear` command opened, when `screen` shows one.
    fn clear_menu(&self, _screen: &str) -> Option<&'static str> {
        None
    }
    fn dialog(&self) -> Option<&'static dyn DialogOps>;
    /// The first prompt that gives the chef or the sous its role.
    fn role_prompt(&self, role: Role) -> Option<&'static str>;
    /// Whether `line` can continue a session. Without it a session id is of no use: the agent
    /// starts anew with its role.
    fn resumes(&self) -> bool {
        true
    }
    /// Whether nothing reports its cost, so kitchen estimates it from `[prices]`.
    fn estimates_cost(&self) -> bool {
        false
    }
}

/// `text` as an agent of `kind_name` reads it: unmarked lines stay; a block between
/// `<!-- agent: claude -->` (or `<!-- agent: other -->`) and `<!-- agent: end -->` stays only
/// for that kind (`other`: every kind but Claude); the marker lines go.
pub fn render_for(text: &str, kind_name: &str) -> String {
    if !text.contains("<!-- agent: ") {
        return text.to_string();
    }
    let mine = if kind_name == "claude" {
        "claude"
    } else {
        "other"
    };
    let mut keep = true;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match line
            .trim()
            .strip_prefix("<!-- agent: ")
            .and_then(|r| r.strip_suffix("-->"))
            .map(str::trim)
        {
            Some("end") => keep = true,
            Some(k) => keep = k == mine,
            None if keep => out.push_str(line),
            None => {}
        }
    }
    out
}

/// A role's rules for an agent with no skills: its skill's text without the front matter and
/// the managed marker, rendered for `other`.
pub fn role_text(role: Role) -> String {
    let skill = match role {
        Role::Chef => "kitchen-chef",
        Role::Sous => "kitchen-sous",
        _ => "kitchen-cook",
    };
    let body = crate::commands::setup::SKILLS
        .iter()
        .find(|(n, _)| *n == skill)
        .map_or("", |(_, b)| b);
    let body = body
        .strip_prefix("---")
        .and_then(|r| r.split_once("\n---").map(|(_, rest)| rest))
        .unwrap_or(body);
    let body = body.trim_start_matches(['\r', '\n']);
    let body = body
        .strip_prefix(crate::commands::setup::MANAGED)
        .unwrap_or(body)
        .trim_start_matches(['\r', '\n']);
    render_for(body, "other")
}

/// Write a role's text for a non-Claude chef (`<state>/roles/chef.md`) or sous
/// (`<state>/roles/<tenant>/sous.md`); kitchen's state, never the tenant's repo.
pub fn role_file(
    state_dir: &std::path::Path,
    role: Role,
    tenant: Option<&str>,
) -> anyhow::Result<PathBuf> {
    let dir = state_dir.join("roles");
    let path = match tenant {
        Some(t) => dir.join(t).join(format!("{}.md", role.as_str())),
        None => dir.join(format!("{}.md", role.as_str())),
    };
    std::fs::create_dir_all(path.parent().expect("role dir"))?;
    std::fs::write(&path, role_text(role))?;
    Ok(path)
}

/// The first prompt that gives an agent its role: its skill (`/kitchen-sous`) where it has
/// one, else "Read <role file> and follow it."
pub fn role_opening(
    adapter: &dyn AgentKind,
    state_dir: &std::path::Path,
    role: Role,
    tenant: Option<&str>,
) -> anyhow::Result<String> {
    match adapter.role_prompt(role) {
        Some(p) => Ok(p.to_string()),
        None => Ok(format!(
            "Read {} and follow it.",
            role_file(state_dir, role, tenant)?.display()
        )),
    }
}

/// How an agent of `kind_name` puts a question on the pass, as a phrase after "ask it".
pub fn ask_with(kind_name: &str) -> &'static str {
    if kind_name == "claude" {
        "with `AskUserQuestion`"
    } else {
        "with `kitchen ask \"<question>\" --option <a> --option <b>`, not a question tool of your own, and end your turn (the answer comes as a message `Answer to #N`)"
    }
}

/// The adapter for a kind's name: `claude`, `codex`, else plain.
pub fn kind(name: &str) -> &'static dyn AgentKind {
    match name {
        "claude" => &claude::Claude,
        "codex" => &codex::Codex,
        _ => &plain::Plain,
    }
}

/// The command a kind runs when the config names none.
pub fn default_cmd(name: &str) -> Option<Vec<String>> {
    kind(name).default_cmd()
}

/// The adapter of an agent row.
pub fn of(a: &crate::ledger::Agent) -> &'static dyn AgentKind {
    kind(&a.kind)
}

/// A session by id, whichever agent made it (Claude first).
pub fn session_any(lk: &Lookup, id: &str) -> Option<SessionInfo> {
    [kind("claude"), kind("codex")]
        .into_iter()
        .find_map(|k| k.session(lk, id))
}

/// The usage of an agent's session so far, read whole through its kind's adapter, with the
/// largest context since each moment of `since`.
pub fn usage(
    lk: &Lookup,
    kind_name: &str,
    session: &str,
    since: &[chrono::DateTime<chrono::Utc>],
) -> Option<crate::transcript::Usage> {
    let k = kind(kind_name);
    let mut r = k.usage_reader(k.session(lk, session)?.path)?;
    r.peaks_since(since);
    r.read_all().ok()
}

/// Where the agents keep their sessions on this machine.
#[derive(Debug, Clone)]
pub struct Lookup {
    /// Claude Code's projects dir (`~/.claude/projects`).
    pub claude_projects: PathBuf,
    /// Codex's home (`$CODEX_HOME`, else `~/.codex`).
    pub codex_home: PathBuf,
}

impl Default for Lookup {
    /// This machine's.
    fn default() -> Self {
        Self {
            claude_projects: crate::transcript::default_projects_dir(),
            codex_home: codex::default_home(),
        }
    }
}

impl Lookup {
    /// Claude's sessions right in `dir`, Codex's home in `dir/codex` (tests).
    #[cfg(test)]
    pub fn under(dir: &std::path::Path) -> Self {
        Self {
            claude_projects: dir.to_path_buf(),
            codex_home: dir.join("codex"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every text that tells an agent how to ask names the way its own kind asks.
    #[test]
    fn texts_for_another_agent_name_no_ask_user_question() {
        let mut texts: Vec<(&str, &str)> = crate::commands::setup::SKILLS
            .iter()
            .filter(|(n, _)| *n != "kitchen-retro")
            .map(|&(n, b)| (n, b))
            .collect();
        texts.push(("preamble", crate::commands::PREAMBLE));
        for (name, body) in texts {
            let other = render_for(body, "codex");
            assert!(!other.contains("AskUserQuestion"), "{name}: {other}");
            assert!(other.contains("kitchen ask"), "{name}");
            assert!(!other.contains("<!-- agent"), "{name}");
            let claude = render_for(body, "claude");
            assert!(claude.contains("AskUserQuestion"), "{name}");
            assert!(!claude.contains("kitchen ask \""), "{name}");
            assert!(!claude.contains("<!-- agent"), "{name}");
        }
        assert!(!crate::inspector::brief::PROD_LINE.contains("AskUserQuestion"));
        assert!(!crate::lang::Lang::agent_rule(None).contains("AskUserQuestion"));
        assert!(ask_with("codex").contains("kitchen ask"));
        assert!(ask_with("claude").contains("AskUserQuestion"));
    }

    #[test]
    fn render_for_keeps_the_kinds_blocks_and_drops_the_markers() {
        let t = "a\n<!-- agent: claude -->\nb\n<!-- agent: end -->\n<!-- agent: other -->\nc\n<!-- agent: end -->\nd\n";
        assert_eq!(render_for(t, "claude"), "a\nb\nd\n");
        assert_eq!(render_for(t, "codex"), "a\nc\nd\n");
        assert_eq!(render_for("no markers", "codex"), "no markers");
    }

    #[test]
    fn session_of_a_v19_row_is_claude() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("C--repo");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("s-1.jsonl"), "{\"cwd\":\"C:/repo\"}\n").unwrap();
        let lk = Lookup::under(dir.path());
        let s = session_any(&lk, "s-1").expect("found");
        assert_eq!(
            (s.kind, s.path, s.cwd),
            (
                "claude",
                proj.join("s-1.jsonl"),
                Some(PathBuf::from("C:/repo"))
            )
        );
        assert_eq!(session_any(&lk, "s-9"), None);
        // A pre-v20 agent row reads `claude` (the migration's default), so its session is Claude's.
        let l = crate::ledger::Ledger::open_memory().unwrap();
        let id = l
            .register_agent(crate::ledger::NewAgent {
                pane_id: "p1".into(),
                name: "seo".into(),
                ..Default::default()
            })
            .unwrap();
        let a = l.agent(id).unwrap().unwrap();
        assert_eq!(of(&a).session(&lk, "s-1").map(|s| s.kind), Some("claude"));
    }

    #[test]
    fn session_any_finds_either_agents_session() {
        let dir = tempfile::tempdir().unwrap();
        let lk = Lookup::under(dir.path());
        let id = codex::tests::ID;
        assert_eq!(session_any(&lk, id), None);
        codex::tests::rollout(&lk.codex_home, "2026-12-21", id, codex::tests::ROLLOUT);
        assert_eq!(session_any(&lk, id).map(|s| s.kind), Some("codex"));
        let proj = dir.path().join("C--repo");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("s-1.jsonl"), "{\"cwd\":\"C:/repo\"}\n").unwrap();
        assert_eq!(session_any(&lk, "s-1").map(|s| s.kind), Some("claude"));
    }

    #[test]
    fn the_registry_knows_its_agents_and_falls_back_to_plain() {
        assert_eq!(kind("claude").name(), "claude");
        assert_eq!(kind("codex").name(), "codex");
        assert_eq!(default_cmd("codex"), Some(vec!["codex".to_string()]));
        assert!(kind("codex").resumes());
        assert_eq!(kind("opencode").name(), "plain");
        assert_eq!(
            kind("claude").default_cmd(),
            Some(vec!["claude".to_string()])
        );
        assert_eq!(kind("opencode").default_cmd(), None);
        assert_eq!(
            kind("claude").role_prompt(Role::Sous),
            Some("/kitchen-sous")
        );
        assert_eq!(kind("opencode").command(&PaneCommand::Compact), None);
    }
}
