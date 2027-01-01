//! Tells a cook at once that its background commands died with its session. Claude Code notes them in
//! the conversation when it resumes but starts no turn, so the cook waits for a result that never
//! comes. Read from the transcript: whoever restarted the session (kitchen, Herdr, the human), the
//! note is the same.

use std::collections::HashMap;

use super::log;
use crate::herdr::Snapshot;
use crate::ledger::{Agent, Ledger, Role};
use crate::transcript::Lost;

/// What the newest samples say, and the notes already passed on.
#[derive(Default)]
pub(super) struct LostCommands {
    now: HashMap<i64, Lost>,
    /// Per agent the time of the last note told: the transcript shows the new turn a little later.
    told: HashMap<i64, String>,
}

fn text(commands: u32) -> String {
    let what = match commands {
        1 => "a background command you had started".to_string(),
        n => format!("{n} background commands you had started"),
    };
    format!(
        "Your session was restarted and {what} died with it (the notice above): nothing will wake you \
         for it any more. Look at what it left (its output or log file); start again what you still need, \
         then go on with your task. If you need none of it and wait for something else, just end \
         your turn."
    )
}

impl LostCommands {
    pub fn sampled(&mut self, agent: i64, lost: Option<Lost>) {
        match lost {
            Some(l) => self.now.insert(agent, l),
            None => self.now.remove(&agent),
        };
    }

    pub fn keep(&mut self, agents: &[Agent]) {
        let live = |id: &i64| agents.iter().any(|a| a.id == *id);
        self.now.retain(|id, _| live(id));
        self.told.retain(|id, _| live(id));
    }

    /// Queue the word to every resting cook with an open task; `deliver_queued` sends it. Not while
    /// another message waits for the cook: that one wakes it, and the notice is in its context.
    pub fn tell(
        &mut self,
        ledger: &Ledger,
        snap: &Snapshot,
        agents: &[Agent],
    ) -> anyhow::Result<()> {
        for a in agents.iter().filter(|a| a.role == Role::Cook) {
            let Some(lost) = self.now.get(&a.id) else {
                continue;
            };
            let rests = snap.pane(&a.pane_id).is_some_and(|p| {
                p.agent.is_some() && crate::commands::handoff::ready(p.agent_status)
            });
            if !rests
                || self.told.get(&a.id) == Some(&lost.at)
                || ledger.task_of(a.id)?.is_none_or(|t| t.ended_at.is_some())
                || !ledger.queued_prompts(Some(a.id))?.is_empty()
            {
                continue;
            }
            ledger.queue_prompt(a.id, "kitchen", &text(lost.commands))?;
            ledger.log_event(
                "lost_commands",
                &serde_json::json!({"agent": a.id, "commands": lost.commands}),
            )?;
            log(format!(
                "cook {}: {} background command(s) died with its session",
                a.name, lost.commands
            ));
            self.told.insert(a.id, lost.at.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Sampler, tick_with};
    use crate::herdr::AgentStatus;
    use crate::herdr::fake::FakeHerdr;
    use crate::ledger::{Ledger, NewAgent, Role};

    const NOTE: &str = "<task-notification>\n<status>stopped</status>\n<summary>Background shell \
                        command didn't finish before the previous session ended</summary>";

    struct Bus {
        dir: tempfile::TempDir,
        f: FakeHerdr,
        l: Ledger,
        s: Sampler,
        cook: i64,
    }

    /// An idle agent of `role` whose session was restarted with a command in the background.
    fn restarted(role: Role) -> Bus {
        let dir = tempfile::tempdir().unwrap();
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let cook = l
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(role),
                pane_id: "p1".into(),
                name: "T-1 x".into(),
                ..Default::default()
            })
            .unwrap();
        l.set_session(cook, "s1").unwrap();
        let s = Sampler::new(crate::agent::Lookup::under(dir.path()));
        let b = Bus { dir, f, l, s, cook };
        b.write(&[turn("m1"), note("t1")]);
        b
    }

    fn turn(id: &str) -> String {
        serde_json::json!({"type": "assistant",
            "message": {"id": id, "usage": {"input_tokens": 5, "output_tokens": 1}}})
        .to_string()
    }

    fn note(at: &str) -> String {
        serde_json::json!({"type": "user", "timestamp": at, "message": {"content": NOTE}})
            .to_string()
    }

    impl Bus {
        fn write(&self, lines: &[String]) {
            use std::io::Write;
            let proj = self.dir.path().join("C--repo");
            std::fs::create_dir_all(&proj).unwrap();
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(proj.join("s1.jsonl"))
                .unwrap();
            for l in lines {
                writeln!(f, "{l}").unwrap();
            }
        }

        /// Words about lost commands sent so far, after one more tick.
        fn told(&mut self) -> usize {
            tick_with(&self.f, &self.l, &["p1".to_string()], &mut self.s).unwrap();
            self.f
                .calls()
                .iter()
                .filter(|c| c.starts_with("agent_prompt") && c.contains("died with it"))
                .count()
        }
    }

    #[test]
    fn a_cook_hears_of_its_lost_command_once_per_restart() {
        let mut b = restarted(Role::Cook);
        b.l.create_task("t", "T-1", "x", b.cook).unwrap();
        assert_eq!(b.told(), 1, "within the same tick");
        assert_eq!(b.told(), 1, "its turn is not in the transcript yet");
        b.write(&[turn("m2")]);
        assert_eq!(b.told(), 1);
        b.write(&[note("t2")]);
        assert_eq!(b.told(), 2, "restarted again");
    }

    #[test]
    fn nobody_is_woken_for_nothing() {
        let mut b = restarted(Role::Cook);
        assert_eq!(b.told(), 0, "no task");
        b.l.create_task("t", "T-1", "x", b.cook).unwrap();
        b.write(&[turn("m2")]);
        assert_eq!(b.told(), 0, "it went on by itself");

        let mut done = restarted(Role::Cook);
        done.l.create_task("t", "T-1", "x", done.cook).unwrap();
        done.l
            .finish_task(done.cook, "done", None, None, "—")
            .unwrap();
        assert_eq!(done.told(), 0, "its task is done");

        let mut sous = restarted(Role::Sous);
        assert_eq!(sous.told(), 0, "only cooks");
    }

    #[test]
    fn a_cook_at_work_or_in_a_dialog_is_told_once_it_rests() {
        let mut b = restarted(Role::Cook);
        b.l.create_task("t", "T-1", "x", b.cook).unwrap();
        b.f.set_status("p1", AgentStatus::Working);
        assert_eq!(b.told(), 0);
        b.f.set_status("p1", AgentStatus::Blocked);
        assert_eq!(b.told(), 0);
        b.f.set_status("p1", AgentStatus::Idle);
        assert_eq!(b.told(), 1);
    }

    #[test]
    fn a_message_already_waiting_wakes_the_cook_instead() {
        let mut b = restarted(Role::Cook);
        b.l.create_task("t", "T-1", "x", b.cook).unwrap();
        b.l.queue_prompt(b.cook, "sous t", "go on").unwrap();
        assert_eq!(b.told(), 0);
        b.write(&[turn("m2")]);
        assert_eq!(b.told(), 0);
    }
}
