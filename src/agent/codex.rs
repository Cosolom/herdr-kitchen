//! Codex: launched as `codex`, its sessions are rollouts under `$CODEX_HOME/sessions`.

use std::path::PathBuf;

use super::{AgentKind, DialogOps, Launch, Lookup, PaneCommand, SessionInfo, UsageReader};
use crate::commands::Ctx;
use crate::ledger::Role;

pub struct Codex;

/// Codex's home: `$CODEX_HOME`, else `~/.codex`.
pub fn default_home() -> PathBuf {
    match std::env::var_os("CODEX_HOME") {
        Some(h) if !h.is_empty() => h.into(),
        _ => dirs::home_dir().unwrap_or_default().join(".codex"),
    }
}

/// `<home>/sessions/YYYY/MM/DD/rollout-<local time>-<id>.jsonl`, the newest of the id's.
fn find(id: &str, home: &std::path::Path) -> Option<PathBuf> {
    // The id goes into a glob: a plain token only.
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let pattern = format!(
        "{}/*/*/*/rollout-????-??-??T??-??-??-{id}.jsonl",
        glob::Pattern::escape(&home.join("sessions").to_string_lossy())
    );
    // Year, month, day and time are all zero-padded, so the last path is the newest.
    glob::glob(&pattern).ok()?.flatten().max()
}

/// `session_meta.payload.cwd` of the rollout's first such record.
fn session_cwd(rollout: &std::path::Path) -> Option<PathBuf> {
    use std::io::BufRead;
    let f = std::fs::File::open(rollout).ok()?;
    std::io::BufReader::new(f)
        .lines()
        .map_while(Result::ok)
        .find_map(|line| {
            let v: serde_json::Value = serde_json::from_str(&line).ok()?;
            if v.get("type")?.as_str()? != "session_meta" {
                return None;
            }
            v.pointer("/payload/cwd")?
                .as_str()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
}

impl AgentKind for Codex {
    fn name(&self) -> &'static str {
        "codex"
    }
    fn default_cmd(&self) -> Option<Vec<String>> {
        Some(vec!["codex".to_string()])
    }
    /// `<cmd> [resume '<id>'] [-m M] [-c model_reasoning_effort=E] --add-dir '<home>'
    /// ['<first prompt>']`. Codex's sandbox writes only in its own directory, and `kitchen`
    /// writes the ledger from inside it: the home (and a state dir elsewhere) is added. The
    /// approval and sandbox modes stay the user's. A new session gets its name by `/rename`
    /// (the bus): Codex has no flag for it.
    fn line(&self, ctx: &Ctx, l: &Launch) -> anyhow::Result<String> {
        use crate::commands::{safe_token, shell_quote};
        let mut line = l.cmd.join(" ");
        if let Some(id) = l.resume {
            line.push_str(&format!(" resume {}", shell_quote(id)));
        }
        for (what, flag, value) in [
            ("model", "-m ", l.model),
            ("effort", "-c model_reasoning_effort=", l.effort),
        ] {
            if let Some(v) = value {
                anyhow::ensure!(safe_token(v), "invalid {what} {v:?}");
                line.push_str(&format!(" {flag}{v}"));
            }
        }
        // The agent runs in another directory: absolute paths only.
        let abs = |p: &std::path::Path| std::path::absolute(p).unwrap_or_else(|_| p.into());
        let (home, state) = (abs(&ctx.cfg.home), abs(&ctx.state_dir));
        let outside = !state.starts_with(&home);
        for dir in [Some(home), outside.then_some(state)].into_iter().flatten() {
            line.push_str(&format!(
                " --add-dir {}",
                shell_quote(&dir.display().to_string())
            ));
        }
        if let Some(first) = l.first {
            line.push_str(&format!(" {}", shell_quote(first)));
        }
        Ok(line)
    }
    fn session(&self, lk: &Lookup, id: &str) -> Option<SessionInfo> {
        let path = find(id, &lk.codex_home)?;
        let cwd = session_cwd(&path);
        Some(SessionInfo {
            kind: "codex",
            path,
            cwd,
        })
    }
    /// Codex's own subagents are not watched.
    fn subagent(&self, _lk: &Lookup, _session: &str, _key: &str) -> Option<PathBuf> {
        None
    }
    fn usage_reader(&self, path: PathBuf) -> Option<Box<dyn UsageReader>> {
        Some(Box::new(super::codex_usage::Reader::of_rollout(&path)?))
    }
    fn thread(&self, path: PathBuf) -> Option<crate::thread::Thread> {
        Some(crate::thread::Thread::with(
            path,
            super::codex_thread::parse,
        ))
    }
    fn command(&self, c: &PaneCommand) -> Option<String> {
        Some(match c {
            PaneCommand::Compact => "/compact".to_string(),
            PaneCommand::Clear => "/new".to_string(),
            PaneCommand::Rename(n) => format!("/rename {n}"),
        })
    }
    /// In a git repo `/new` asks where the new conversation runs; `1` is the current directory.
    fn clear_menu(&self, screen: &str) -> Option<&'static str> {
        screen
            .contains("Where should the new conversation run?")
            .then_some("1")
    }
    fn dialog(&self) -> Option<&'static dyn DialogOps> {
        Some(&super::codex_dialog::CodexDialog)
    }
    /// Its role comes as a file (`super::role_opening`).
    fn role_prompt(&self, _role: Role) -> Option<&'static str> {
        None
    }
    fn estimates_cost(&self) -> bool {
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const ID: &str = "01a2aaaa-0000-7000-8000-000000000001";
    pub const ROLLOUT: &str = include_str!("../../tests/fixtures/codex_rollout_1.jsonl");

    /// Put a rollout of session `id` under a Codex home.
    pub fn rollout(home: &std::path::Path, day: &str, id: &str, body: &str) -> PathBuf {
        let dir = home.join("sessions").join(day.replace('-', "/"));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("rollout-{day}T20-34-27-{id}.jsonl"));
        std::fs::write(&p, body).unwrap();
        p
    }

    fn lookup(dir: &std::path::Path) -> Lookup {
        Lookup {
            claude_projects: dir.join("projects"),
            codex_home: dir.join("codex"),
        }
    }

    fn launch<'a>(cmd: &'a [String], dir: &'a std::path::Path) -> Launch<'a> {
        Launch {
            role: Role::Cook,
            tenant: None,
            cmd,
            name: "T-1 seo@t",
            dir,
            model: None,
            effort: None,
            resume: None,
            first: None,
        }
    }

    /// A kit whose state dir is in its home, as by default.
    fn kit() -> crate::commands::testkit::Kit {
        let mut k = crate::commands::testkit::Kit::new();
        k.cfg.home = k.dir.path().to_path_buf();
        k
    }

    fn q(p: &std::path::Path) -> String {
        crate::commands::shell_quote(&p.display().to_string())
    }

    #[test]
    fn codex_line_fresh() {
        let k = kit();
        let cmd = ["codex".to_string(), "--search".into()];
        let l = Launch {
            model: Some("gpt-6.2-astra"),
            effort: Some("high"),
            first: Some("Read C:/x/brief.md and follow it."),
            ..launch(&cmd, k.dir.path())
        };
        assert_eq!(
            Codex.line(&k.ctx(None), &l).unwrap(),
            format!(
                "codex --search -m gpt-6.2-astra -c model_reasoning_effort=high --add-dir {} 'Read C:/x/brief.md and follow it.'",
                q(&k.cfg.home)
            )
        );
    }

    #[test]
    fn codex_line_resume() {
        let k = kit();
        let cmd = ["codex".to_string(), "--search".into()];
        let l = Launch {
            resume: Some(ID),
            ..launch(&cmd, k.dir.path())
        };
        assert_eq!(
            Codex.line(&k.ctx(None), &l).unwrap(),
            format!("codex --search resume '{ID}' --add-dir {}", q(&k.cfg.home))
        );
    }

    #[test]
    fn codex_line_names_no_mode() {
        let k = kit();
        let cmd = ["codex".to_string()];
        let l = Launch {
            first: Some("hi"),
            ..launch(&cmd, k.dir.path())
        };
        let line = Codex.line(&k.ctx(None), &l).unwrap();
        for flag in [" -s", " -a", "--dangerously", "--settings", "--name"] {
            assert!(!line.contains(flag), "{flag}: {line}");
        }
    }

    #[test]
    fn a_state_dir_outside_the_home_is_added_too() {
        let k = crate::commands::testkit::Kit::new(); // home and state side by side
        let cmd = ["codex".to_string()];
        let c = k.ctx(None);
        let line = Codex.line(&c, &launch(&cmd, k.dir.path())).unwrap();
        assert_eq!(
            line,
            format!(
                "codex --add-dir {} --add-dir {}",
                q(&k.cfg.home),
                q(&c.state_dir)
            )
        );
    }

    #[test]
    fn an_unsafe_model_is_refused() {
        let k = kit();
        let cmd = ["codex".to_string()];
        let l = Launch {
            model: Some("x; rm"),
            ..launch(&cmd, k.dir.path())
        };
        let e = Codex.line(&k.ctx(None), &l).unwrap_err().to_string();
        assert!(e.contains("invalid model"), "{e}");
    }

    #[test]
    fn a_codex_session_is_found_by_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let lk = lookup(dir.path());
        let p = rollout(&lk.codex_home, "2026-12-21", ID, ROLLOUT);
        let s = Codex.session(&lk, ID).expect("found");
        assert_eq!(s.kind, "codex");
        assert_eq!(s.path, p);
        assert_eq!(s.cwd, Some(PathBuf::from("C:/work/repo-t")));
        assert_eq!(Codex.session(&lk, "000000000001"), None, "a part of an id");
    }

    #[test]
    fn the_newest_rollout_of_an_id_wins() {
        let dir = tempfile::tempdir().unwrap();
        let lk = lookup(dir.path());
        let new = rollout(&lk.codex_home, "2027-01-02", ID, ROLLOUT);
        rollout(&lk.codex_home, "2026-12-21", ID, ROLLOUT);
        assert_eq!(Codex.session(&lk, ID).unwrap().path, new);
    }

    #[test]
    fn an_id_with_a_glob_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let lk = lookup(dir.path());
        rollout(&lk.codex_home, "2026-12-21", ID, ROLLOUT);
        for id in ["*", "../x", "", "01a2aaaa-0000-7000-8000-00000000000?"] {
            assert_eq!(Codex.session(&lk, id), None, "{id}");
        }
    }
}
