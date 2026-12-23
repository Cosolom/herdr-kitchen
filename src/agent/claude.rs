//! Claude Code: today's launch, transcripts, commands and dialogs.

use std::path::PathBuf;

use super::{AgentKind, DialogOps, Launch, Lookup, PaneCommand, SessionInfo, UsageReader};
use crate::commands::Ctx;
use crate::ledger::Role;

pub struct Claude;

/// Claude Code's `AskUserQuestion` and permission dialogs (`crate::dialog`).
pub struct ClaudeDialog;

impl DialogOps for ClaudeDialog {
    fn parse(&self, screen: &str) -> crate::dialog::Parsed {
        crate::dialog::parse(screen)
    }
}

impl AgentKind for Claude {
    fn name(&self) -> &'static str {
        "claude"
    }
    fn default_cmd(&self) -> Option<Vec<String>> {
        Some(vec!["claude".to_string()])
    }
    /// The command with `--settings` (the agent settings for its directory) and `--name`, then
    /// `--model`, `--effort`, `--resume` and the first prompt: Claude sends it after any
    /// start-up dialog (folder trust, resume from summary), which a typed prompt could not get
    /// past. A kitchen skill goes in double quotes, any other text through `shell_quote`.
    fn line(&self, ctx: &Ctx, l: &Launch) -> anyhow::Result<String> {
        use crate::commands::{agent_settings::with_settings, shell_quote, with_name};
        let mut line = with_name(
            with_settings(ctx, l.cmd, l.tenant, l.dir, l.role == Role::Cook)?,
            l.name,
        );
        if let Some(m) = l.model {
            line.push_str(&format!(" --model {m}"));
        }
        if let Some(e) = l.effort {
            line.push_str(&format!(" --effort {e}"));
        }
        if let Some(s) = l.resume {
            line.push_str(&format!(" --resume {}", shell_quote(s)));
        }
        match l.first {
            Some(f) if f.starts_with("/kitchen-") && !f.contains(char::is_whitespace) => {
                line.push_str(&format!(" \"{f}\""))
            }
            Some(f) => line.push_str(&format!(" {}", shell_quote(f))),
            None => {}
        }
        Ok(line)
    }
    /// `<projects>/*/<id>.jsonl`; its cwd from the first record that has one.
    fn session(&self, lk: &Lookup, id: &str) -> Option<SessionInfo> {
        let path = crate::transcript::find(id, &lk.claude_projects)?;
        let cwd = crate::commands::adopt::session_cwd(&path);
        Some(SessionInfo {
            kind: "claude",
            path,
            cwd,
        })
    }
    fn subagent(&self, lk: &Lookup, session: &str, key: &str) -> Option<PathBuf> {
        crate::transcript::find_subagent(session, key, &lk.claude_projects)
    }
    fn usage_reader(&self, path: PathBuf) -> Option<Box<dyn UsageReader>> {
        Some(Box::new(crate::transcript::Cursor::new(path)))
    }
    fn thread(&self, path: PathBuf) -> Option<crate::thread::Thread> {
        Some(crate::thread::Thread::new(path))
    }
    fn command(&self, c: &PaneCommand) -> Option<String> {
        Some(match c {
            PaneCommand::Compact => "/compact".to_string(),
            PaneCommand::Clear => "/clear".to_string(),
            PaneCommand::Rename(n) => format!("/rename {n}"),
        })
    }
    fn dialog(&self) -> Option<&'static dyn DialogOps> {
        Some(&ClaudeDialog)
    }
    fn role_prompt(&self, role: Role) -> Option<&'static str> {
        match role {
            Role::Chef => Some("/kitchen-chef"),
            Role::Sous => Some("/kitchen-sous"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::agent_settings::with_settings;
    use crate::commands::testkit::Kit;
    use crate::commands::{shell_quote, with_name};

    /// Today's launch lines, composed as `spawn::launch`, `setup::start_sous_within`,
    /// `setup::start_chef_with` and `agent::resume_in` composed them before the adapter.
    fn today(ctx: &Ctx, l: &Launch) -> String {
        let mut cmd = with_name(
            with_settings(ctx, l.cmd, l.tenant, l.dir, l.role == Role::Cook).unwrap(),
            l.name,
        );
        if let Some(m) = l.model {
            cmd.push_str(&format!(" --model {m}"));
        }
        if let Some(s) = l.resume {
            cmd.push_str(&format!(" --resume {}", shell_quote(s)));
        }
        match l.first {
            Some(f) if f == "/kitchen-sous" || f == "/kitchen-chef" => {
                cmd.push_str(&format!(" \"{f}\""))
            }
            Some(f) => cmd.push_str(&format!(" {}", shell_quote(f))),
            None => {}
        }
        cmd
    }

    #[test]
    fn claude_line_is_todays_line() {
        for settings in [None, Some(toml::Table::new())] {
            let mut k = Kit::new();
            if let Some(s) = &settings {
                k.cfg.defaults.agent_settings = s.clone();
            }
            let ctx = k.ctx(None);
            let t = &k.cfg.tenants[0];
            let claude = vec!["claude".to_string()];
            let lean = vec!["claude".to_string(), "--model".into(), "lean".into()];
            let base = |role, tenant, cmd, name, dir| Launch {
                role,
                tenant,
                cmd,
                name,
                dir,
                model: None,
                effort: None,
                resume: None,
                first: None,
            };
            let brief = "Read C:/x/brief.md and follow it.";
            let cases = [
                Launch {
                    model: Some("opus"),
                    first: Some(brief),
                    ..base(Role::Cook, Some(t), &lean, "T-1 seo@t", &t.root)
                },
                Launch {
                    resume: Some("s-1"),
                    first: Some(brief),
                    ..base(Role::Cook, Some(t), &lean, "T-1 seo@t", &t.root)
                },
                Launch {
                    first: Some("/kitchen-sous"),
                    ..base(Role::Sous, Some(t), &claude, "sous@t", &t.root)
                },
                Launch {
                    first: Some("/kitchen-chef"),
                    ..base(Role::Chef, None, &claude, "chef", &k.cfg.home)
                },
                Launch {
                    first: Some("/kitchen-chef raise the sous"),
                    ..base(Role::Chef, None, &claude, "chef", &k.cfg.home)
                },
                Launch {
                    resume: Some("s-chef"),
                    ..base(Role::Chef, None, &claude, "chef", &k.cfg.home)
                },
                Launch {
                    resume: Some("s-2"),
                    ..base(Role::Cook, Some(t), &lean, "T-1 seo@t", &t.root)
                },
            ];
            for l in &cases {
                assert_eq!(
                    Claude.line(&ctx, l).unwrap(),
                    today(&ctx, l),
                    "{settings:?} {:?} {:?}",
                    l.name,
                    l.first
                );
            }
            let effort = Launch {
                effort: Some("high"),
                ..base(Role::Sous, Some(t), &claude, "sous@t", &t.root)
            };
            assert!(
                Claude
                    .line(&ctx, &effort)
                    .unwrap()
                    .ends_with(" --name 'sous@t' --effort high")
            );
        }
    }
}
