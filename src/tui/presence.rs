//! The board as a Herdr agent (spec 2026-12-10-kitchen-board-agent): it reports itself as
//! agent `kitchen` on its own pane in the state of all kitchen's agents together (blocked while
//! questions wait on the pass, working while any agent works, done while any agent's finish is
//! unread, else idle), with a command that lets Herdr start it again after a restart.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::herdr::{AgentStatus, HerdrApi};

/// The agent name the sidebar shows.
pub const AGENT: &str = "kitchen";

/// Report again at least this often: Herdr may have dropped the report (a restart).
pub const EVERY: Duration = Duration::from_secs(60);

/// What the board reports: all kitchen's agents rolled up into one Herdr state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rollup {
    /// Questions on the pass.
    pub pass: usize,
    /// Agents whose pane is blocked (a question not on the pass yet, or one the bus skips).
    pub blocked: usize,
    pub working: usize,
    /// Agents that finished and whose pane nobody has looked at since (Herdr's `done`).
    pub done: usize,
}

impl Rollup {
    /// Count the Herdr states of kitchen's agents' panes (never the board's own pane, which
    /// carries this very report).
    pub fn of(pass: usize, states: impl IntoIterator<Item = AgentStatus>) -> Rollup {
        let mut r = Rollup {
            pass,
            ..Rollup::default()
        };
        for s in states {
            match s {
                AgentStatus::Blocked => r.blocked += 1,
                AgentStatus::Working => r.working += 1,
                AgentStatus::Done => r.done += 1,
                AgentStatus::Idle | AgentStatus::Unknown => {}
            }
        }
        r
    }

    /// Red over amber over blue over nothing, as Herdr rolls up a workspace.
    pub fn state(&self) -> AgentStatus {
        if self.pass > 0 || self.blocked > 0 {
            AgentStatus::Blocked
        } else if self.working > 0 {
            AgentStatus::Working
        } else if self.done > 0 {
            AgentStatus::Done
        } else {
            AgentStatus::Idle
        }
    }

    /// `2 on the pass · 3 working · 1 done`, the empty parts left out: the terminal title the
    /// sidebar shows after `kitchen`, and the report's message.
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        if self.pass > 0 {
            parts.push(format!("{} on the pass", self.pass));
        } else if self.blocked > 0 {
            parts.push(format!("{} waiting", self.blocked));
        }
        if self.working > 0 {
            parts.push(format!("{} working", self.working));
        }
        if self.done > 0 {
            parts.push(format!("{} done", self.done));
        }
        parts.join(" · ")
    }
}

/// The board's pane and how Herdr may restart it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presence {
    pub pane: String,
    pub resume: Option<Vec<String>>,
}

/// Report the board in the state of all kitchen's agents. Herdr takes no `done` (it refuses the
/// whole report, so the last state would stay): unread finishes are sent as `idle`, and the
/// message and the title still count them.
pub fn report(api: &dyn HerdrApi, p: &Presence, r: &Rollup) -> anyhow::Result<()> {
    let msg = r.text();
    let state = match r.state() {
        AgentStatus::Done => AgentStatus::Idle,
        s => s,
    };
    api.report_agent(
        &p.pane,
        AGENT,
        state,
        (!msg.is_empty()).then_some(msg.as_str()),
        p.resume.as_deref(),
    )
}

/// Whether to report now: first time, on a change, or after `EVERY`.
pub fn due(last: Option<(Rollup, Instant)>, r: &Rollup, now: Instant) -> bool {
    last.is_none_or(|(m, at)| m != *r || now.duration_since(at) >= EVERY)
}

/// `["kitchen", "tui"]` when `kitchen` on `path` (a `PATH` value) is `exe` itself: Herdr's
/// resume command must start with a plain command name. Otherwise `None` (then `ensure`
/// reopens the board after a restart).
pub fn resume_argv(exe: &Path, path: &std::ffi::OsStr) -> Option<Vec<String>> {
    let me = std::fs::canonicalize(exe).ok()?;
    let name = if cfg!(windows) {
        "kitchen.exe"
    } else {
        "kitchen"
    };
    let first = std::env::split_paths(path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())?;
    (std::fs::canonicalize(first).ok()? == me).then(|| vec![AGENT.to_string(), "tui".to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::herdr::fake::FakeHerdr;
    use AgentStatus::*;

    fn presence(resume: bool) -> Presence {
        Presence {
            pane: "pk".into(),
            resume: resume.then(|| vec!["kitchen".into(), "tui".into()]),
        }
    }

    #[test]
    fn questions_on_the_pass_turn_the_board_red() {
        let api = FakeHerdr::default();
        report(&api, &presence(true), &Rollup::of(2, [Working, Done])).unwrap();
        report(&api, &presence(false), &Rollup::of(0, [Idle])).unwrap();
        assert_eq!(
            api.calls(),
            vec![
                "report_agent pk kitchen blocked msg=2 on the pass · 1 working · 1 done resume=kitchen tui".to_string(),
                "report_agent pk kitchen idle msg=- resume=-".to_string(),
            ]
        );
    }

    /// Herdr refuses a reported `done`: the board stayed amber with no agent at work
    /// (found live 2026-12-22).
    #[test]
    fn unread_finishes_are_reported_as_idle() {
        let api = FakeHerdr::default();
        report(&api, &presence(false), &Rollup::of(0, [Done, Done])).unwrap();
        assert_eq!(
            api.calls(),
            vec!["report_agent pk kitchen idle msg=2 done resume=-".to_string()]
        );
    }

    #[test]
    fn red_over_amber_over_blue_over_nothing() {
        assert_eq!(Rollup::of(1, [Idle]).state(), Blocked);
        // A blocked pane counts before its question reaches the pass.
        assert_eq!(Rollup::of(0, [Blocked, Working]).state(), Blocked);
        assert_eq!(Rollup::of(0, [Blocked]).text(), "1 waiting");
        assert_eq!(Rollup::of(0, [Working, Done, Idle]).state(), Working);
        assert_eq!(Rollup::of(0, [Done, Idle, Done]).state(), Done);
        assert_eq!(Rollup::of(0, [Done, Idle, Done]).text(), "2 done");
        assert_eq!(Rollup::of(0, [Idle, Unknown]).state(), Idle);
        assert_eq!(Rollup::of(0, []).text(), "");
    }

    #[test]
    fn reports_on_start_on_change_and_each_minute() {
        let t = Instant::now();
        let one = Rollup::of(1, []);
        assert!(due(None, &one, t));
        assert!(!due(Some((one, t)), &one, t + Duration::from_secs(5)));
        assert!(due(
            Some((one, t)),
            &Rollup::of(1, [Working]),
            t + Duration::from_secs(5)
        ));
        assert!(due(Some((one, t)), &one, t + EVERY));
    }

    #[test]
    fn resume_only_when_path_finds_this_exe() {
        let name = if cfg!(windows) {
            "kitchen.exe"
        } else {
            "kitchen"
        };
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(a.path().join(name), "a").unwrap();
        std::fs::write(b.path().join(name), "b").unwrap();
        let me = a.path().join(name);
        let path = |dirs: &[&Path]| std::env::join_paths(dirs).unwrap();
        assert_eq!(
            resume_argv(&me, &path(&[a.path()])),
            Some(vec!["kitchen".into(), "tui".into()])
        );
        // Another kitchen comes first on PATH: Herdr would start that one.
        assert_eq!(resume_argv(&me, &path(&[b.path(), a.path()])), None);
        assert_eq!(resume_argv(&me, &path(&[])), None);
    }
}
