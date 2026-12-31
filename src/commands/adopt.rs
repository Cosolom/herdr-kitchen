//! Adopting an existing session (Claude Code's or Codex's) as a cook: the checks `kitchen assign --session` and
//! `kitchen spawn --resume` share.

use std::path::{Path, PathBuf};

use super::Ctx;
use crate::config::{Config, Tenant};

/// An agent's session on disk: its kind, its transcript and the directory it ran in.
#[derive(Debug, Clone)]
pub struct Session {
    pub id: String,
    pub kind: &'static str,
    pub transcript: PathBuf,
    pub cwd: PathBuf,
}

/// Find the session's transcript, whichever agent made it, and read its cwd.
pub fn locate(ctx: &Ctx, session_id: &str) -> anyhow::Result<Session> {
    // The id goes into a shell command line: letters, digits, `-` and `_` only (a UUID).
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        anyhow::bail!("invalid session id {session_id:?}");
    }
    let s = crate::agent::session_any(&ctx.lookup, session_id).ok_or_else(|| {
        anyhow::anyhow!(
            "no transcript for session {session_id} under {} (Claude Code) or {} (Codex)",
            ctx.lookup.claude_projects.display(),
            ctx.lookup.codex_home.join("sessions").display()
        )
    })?;
    let cwd = s
        .cwd
        .ok_or_else(|| anyhow::anyhow!("transcript {} has no cwd", s.path.display()))?;
    Ok(Session {
        id: session_id.into(),
        kind: s.kind,
        transcript: s.path,
        cwd,
    })
}

/// The `cwd` of the first JSONL record that has one (summary records and broken lines are
/// skipped).
pub fn session_cwd(transcript: &Path) -> Option<PathBuf> {
    use std::io::BufRead;
    let f = std::fs::File::open(transcript).ok()?;
    std::io::BufReader::new(f)
        .lines()
        .map_while(Result::ok)
        .find_map(|line| {
            let v: serde_json::Value = serde_json::from_str(&line).ok()?;
            v.get("cwd")?
                .as_str()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
}

/// The tenant a session's cwd belongs to: inside its root, or in a git worktree whose
/// common git dir is the root's.
pub fn tenant_of<'c>(cfg: &'c Config, cwd: &Path) -> anyhow::Result<&'c Tenant> {
    if let Some(t) = cfg.tenant_for_dir(cwd) {
        return Ok(t);
    }
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output();
    let common = out
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    let main = common
        .as_ref()
        .and_then(|git_dir| git_dir.parent().map(Path::to_path_buf));
    if let Some(t) = main.as_deref().and_then(|m| cfg.tenant_for_dir(m)) {
        return Ok(t);
    }
    // A repo of the tenant's code (`repos`), or a worktree of one.
    if let Some(c) = common {
        let c = crate::config::normalize(&crate::worktrees::repos::canonical(&c));
        if let Some(t) = cfg.tenants.iter().find(|t| {
            crate::worktrees::tenant_repos(t)
                .iter()
                .any(|r| r.common == c)
        }) {
            return Ok(t);
        }
    }
    anyhow::bail!("session cwd {} is not inside any tenant", cwd.display())
}

/// Refuse a session that a live kitchen agent or any Herdr pane already holds: two processes
/// on one session fork its history.
pub fn ensure_free(ctx: &Ctx, session_id: &str) -> anyhow::Result<()> {
    if let Some(a) = ctx.ledger.live_agent_by_session(session_id)? {
        anyhow::bail!("session {session_id} is already {} (#{})", a.name, a.id);
    }
    let snap = ctx.api.snapshot()?;
    // Only a pane with Claude running holds the session; an exited one may still report it.
    let open = snap.panes.iter().find(|p| {
        p.agent.is_some()
            && p.agent_session
                .as_ref()
                .is_some_and(|s| s.kind == "id" && s.value == session_id)
    });
    if let Some(p) = open {
        anyhow::bail!(
            "session {session_id} is open in Herdr pane {}; close it first",
            p.pane_id
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::Role;
    use std::path::Path;

    fn transcript(k: &Kit, id: &str, lines: &[String]) -> std::path::PathBuf {
        let dir = k.dir.path().join("projects").join("some-project");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{id}.jsonl"));
        std::fs::write(&p, lines.join("\n")).unwrap();
        p
    }

    fn cwd_line(cwd: &Path) -> String {
        serde_json::json!({"type": "user", "cwd": cwd.to_string_lossy()}).to_string()
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn locate_reads_the_cwd() {
        let k = Kit::new();
        let root = k.cfg.tenants[0].root.clone();
        let path = transcript(&k, "s-1", &[cwd_line(&root)]);
        let s = locate(&k.ctx(None), "s-1").unwrap();
        assert_eq!(
            (s.id.as_str(), s.transcript.as_path(), s.cwd.as_path()),
            ("s-1", path.as_path(), root.as_path())
        );
    }

    #[test]
    fn a_codex_thread_is_adopted_as_codex() {
        use crate::agent::codex::tests::{ID, ROLLOUT, rollout};
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let c = k.ctx(None);
        let root = k.cfg.tenants[0].root.to_string_lossy().replace('\\', "/");
        let body = ROLLOUT.replace("C:/work/repo-t", &root);
        let path = rollout(&c.lookup.codex_home, "2026-12-21", ID, &body);
        let s = locate(&c, ID).unwrap();
        assert_eq!((s.kind, s.transcript), ("codex", path));
        crate::commands::assign::assign_with(
            &c,
            &crate::commands::assign::AssignArgs {
                tenant: Some("t"),
                task: "T-9",
                note: None,
                session: Some(ID),
                short: Some("umbrella"),
                r#ref: None,
            },
        )
        .unwrap();
        let a = k.ledger.session_assignment("t", "T-9").unwrap().unwrap();
        assert_eq!(a.kind, "codex");
        crate::commands::spawn::spawn(
            &k.ctx(Some("ps")),
            &crate::commands::spawn::SpawnArgs {
                tenant: "t".into(),
                task: "T-9".into(),
                title: "Umbrella".into(),
                r#ref: None,
                short: String::new(),
                steps: None,
                prompt_file: None,
                worktree: false,
                model: None,
                profile: None,
                allow_commis: false,
                force: false,
                resume: true,
                to: None,
            },
        )
        .unwrap();
        let cook = k
            .ledger
            .live_agent_by_session(ID)
            .unwrap()
            .expect("the cook holds the session");
        assert_eq!(cook.kind, "codex");
    }

    #[test]
    fn locate_unknown_session_is_an_error() {
        let k = Kit::new();
        let e = locate(&k.ctx(None), "nope").unwrap_err().to_string();
        assert!(e.contains("no transcript for session nope"), "{e}");
    }

    #[test]
    fn locate_refuses_an_id_that_is_not_a_plain_token() {
        let k = Kit::new();
        let root = k.cfg.tenants[0].root.clone();
        for id in ["a;b", "a b", "$(x)", "a'b"] {
            transcript(&k, id, &[cwd_line(&root)]);
            let e = locate(&k.ctx(None), id).unwrap_err().to_string();
            assert!(e.contains("invalid session id"), "{id}: {e}");
        }
    }

    #[test]
    fn session_cwd_skips_records_without_cwd() {
        let k = Kit::new();
        let root = k.cfg.tenants[0].root.clone();
        let p = transcript(
            &k,
            "s-2",
            &[
                r#"{"type":"summary"}"#.into(),
                "not json".into(),
                cwd_line(&root),
            ],
        );
        assert_eq!(session_cwd(&p), Some(root));
        let none = transcript(&k, "s-3", &[r#"{"type":"summary"}"#.into()]);
        assert_eq!(session_cwd(&none), None);
    }

    #[test]
    fn tenant_from_root_subdir() {
        let k = Kit::new();
        let sub = k.cfg.tenants[0].root.join("src");
        assert_eq!(tenant_of(&k.cfg, &sub).unwrap().id, "t");
    }

    #[test]
    fn tenant_from_a_worktree_of_the_root() {
        let k = Kit::new();
        let root = k.cfg.tenants[0].root.clone();
        git(&root, &["init", "-q"]);
        git(
            &root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "init",
            ],
        );
        let wt = k.dir.path().join("elsewhere-wt");
        git(
            &root,
            &["worktree", "add", "-q", &wt.to_string_lossy(), "-b", "wt"],
        );
        assert_eq!(tenant_of(&k.cfg, &wt).unwrap().id, "t");
    }

    #[test]
    fn a_session_in_a_code_repo_worktree_belongs_to_its_tenant() {
        let mut k = Kit::new();
        let code = crate::worktrees::testgit::init(&k.dir.path().join("code"));
        k.cfg.tenants[0].repos = vec![code.to_string_lossy().into_owned()];
        let wt = code.join(".claude").join("worktrees").join("x");
        git(
            &code,
            &["worktree", "add", "-q", &wt.to_string_lossy(), "-b", "x"],
        );
        assert_eq!(tenant_of(&k.cfg, &wt).unwrap().id, "t");
        assert_eq!(
            tenant_of(&k.cfg, &code).unwrap().id,
            "t",
            "the code repo itself too"
        );
    }

    #[test]
    fn cwd_outside_every_tenant_is_refused() {
        let k = Kit::new();
        let other = k.dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        let e = tenant_of(&k.cfg, &other).unwrap_err().to_string();
        assert!(e.contains("is not inside any tenant"), "{e}");
    }

    #[test]
    fn ensure_free_refuses_a_live_agent_session() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.set_session(cook, "s-1").unwrap();
        let e = ensure_free(&k.ctx(None), "s-1").unwrap_err().to_string();
        assert!(e.contains("already cook-p1"), "{e}");
        assert!(ensure_free(&k.ctx(None), "s-2").is_ok());
    }

    #[test]
    fn ensure_free_refuses_a_pane_with_the_session() {
        let k = Kit::new();
        k.api.add_pane("px", "w1", crate::herdr::AgentStatus::Idle);
        k.api.set_session("px", "id", "s-9");
        let e = ensure_free(&k.ctx(None), "s-9").unwrap_err().to_string();
        assert!(
            e.contains("open in Herdr pane px") && e.contains("close it first"),
            "{e}"
        );
        k.api.set_agent("px", None);
        assert!(
            ensure_free(&k.ctx(None), "s-9").is_ok(),
            "Claude exited in that pane"
        );
    }
}
