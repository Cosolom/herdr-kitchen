//! The profile each cook started with, and trials of a profile: every other cook its sous asked it
//! for starts as `full`, the control group (spec 2027-01-01-kitchen-cook-profiles).

use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};

use super::{Ledger, now};

#[derive(Debug, Clone, PartialEq)]
pub struct Trial {
    pub profile: String,
    pub started_at: String,
    pub due_at: String,
    pub periods: u32,
    pub reported_at: Option<String>,
}

/// The first task of a cook on trial.
#[derive(Debug, Clone, PartialEq)]
pub struct TrialRow {
    /// It got the profile; else it is of the control group.
    pub got: bool,
    /// `in progress`, `done`, `failed` or `canceled`.
    pub status: String,
    pub accepted: bool,
    /// Taken up again after `kitchen done` or after its acceptance.
    pub reworked: bool,
    /// Questions it asked the human.
    pub questions: u32,
    pub cost_usd: Option<f64>,
    pub ctx_peak_k: Option<i64>,
    pub minutes: Option<f64>,
}

const COLS: &str = "profile, started_at, due_at, periods, reported_at";

fn trial_row(r: &rusqlite::Row) -> rusqlite::Result<Trial> {
    Ok(Trial {
        profile: r.get(0)?,
        started_at: r.get(1)?,
        due_at: r.get(2)?,
        periods: r.get(3)?,
        reported_at: r.get(4)?,
    })
}

impl Ledger {
    /// The profile the agent started with; `None`: `full`.
    pub fn profile_of(&self, agent: i64) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT profile FROM agents WHERE id = ?1", [agent], |r| {
                r.get(0)
            })
            .optional()?
            .flatten())
    }

    pub fn set_profile(&self, agent: i64, profile: Option<&str>) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET profile = ?2 WHERE id = ?1",
            params![agent, profile],
        )?;
        Ok(())
    }

    /// A new cook of `tenant` was asked for with `profile`, which is on trial for `period`s: record
    /// what it gets. The tenant's first, third, ... get the profile (`true`), the others `full`.
    /// After the report all get it, outside the trial. Inside the hiring transaction: a failed
    /// launch deletes the agent and with it its turn.
    pub fn take_turn(
        &self,
        agent: i64,
        tenant: &str,
        profile: &str,
        period: Duration,
    ) -> anyhow::Result<bool> {
        let at = Utc::now();
        self.conn.execute(
            "INSERT OR IGNORE INTO trials(profile, started_at, due_at) VALUES (?1, ?2, ?3)",
            params![
                profile,
                at.to_rfc3339(),
                (at + chrono::Duration::from_std(period)?).to_rfc3339()
            ],
        )?;
        if self
            .trial(profile)?
            .is_some_and(|t| t.reported_at.is_some())
        {
            self.set_profile(agent, Some(profile))?;
            return Ok(true);
        }
        let before: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM agents WHERE tenant = ?1 AND profile_asked = ?2 AND id <> ?3",
            params![tenant, profile, agent],
            |r| r.get(0),
        )?;
        let got = before % 2 == 0;
        self.conn.execute(
            "UPDATE agents SET profile = ?2, profile_asked = ?3 WHERE id = ?1",
            params![agent, got.then_some(profile), profile],
        )?;
        Ok(got)
    }

    pub fn trial(&self, profile: &str) -> anyhow::Result<Option<Trial>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM trials WHERE profile = ?1"),
                [profile],
                trial_row,
            )
            .optional()?)
    }

    pub fn trials(&self) -> anyhow::Result<Vec<Trial>> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT {COLS} FROM trials ORDER BY started_at"))?;
        let rows = st.query_map([], trial_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Too few cooks yet: the trial runs one more period from `at`.
    pub fn extend_trial(
        &self,
        profile: &str,
        at: DateTime<Utc>,
        period: Duration,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE trials SET due_at = ?2, periods = periods + 1 WHERE profile = ?1",
            params![
                profile,
                (at + chrono::Duration::from_std(period)?).to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn mark_trial_reported(&self, profile: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE trials SET reported_at = ?2 WHERE profile = ?1",
            params![profile, now()],
        )?;
        Ok(())
    }

    /// The first task of every cook on trial. A later one (`spawn --to`) starts from the context
    /// of the first, so it says little about the profile.
    pub fn trial_rows(&self, profile: &str) -> anyhow::Result<Vec<TrialRow>> {
        let mut st = self.conn.prepare(
            "WITH c AS (
                 SELECT a.id AS agent, a.profile AS profile, MIN(t.id) AS row
                 FROM agents a JOIN tasks t ON t.agent_id = a.id
                 WHERE a.profile_asked = ?1 GROUP BY a.id),
             w AS (
                 SELECT c.*, t.*, COALESCE((SELECT MIN(n.started_at) FROM tasks n
                     WHERE n.agent_id = c.agent AND n.id > c.row), '9') AS until
                 FROM c JOIN tasks t ON t.id = c.row)
             SELECT w.profile IS NOT NULL, w.status, w.accepted_at IS NOT NULL,
                 EXISTS (SELECT 1 FROM events e
                     WHERE e.kind IN ('acceptance_lifted', 'task_finished')
                       AND e.at >= w.started_at AND e.at < w.until
                       AND json_extract(e.detail, '$.agent') = w.agent
                       AND (e.kind = 'acceptance_lifted' OR json_extract(e.detail, '$.again'))),
                 (SELECT COUNT(*) FROM questions q
                     WHERE q.agent_id = w.agent AND q.kind IN ('dialog', 'ask')
                       AND q.asked_at >= w.started_at AND q.asked_at < w.until),
                 w.cost_usd, w.ctx_peak_k,
                 (julianday(w.ended_at) - julianday(w.started_at)) * 1440
             FROM w ORDER BY w.row",
        )?;
        let rows = st.query_map([profile], |r| {
            Ok(TrialRow {
                got: r.get(0)?,
                status: r.get(1)?,
                accepted: r.get(2)?,
                reworked: r.get(3)?,
                questions: r.get(4)?,
                cost_usd: r.get(5)?,
                ctx_peak_k: r.get(6)?,
                minutes: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{NewAgent, Role};

    const WEEK: Duration = Duration::from_secs(7 * 86_400);

    fn cook(l: &Ledger, tenant: &str) -> i64 {
        l.register_agent(NewAgent {
            tenant: Some(tenant.into()),
            role: Some(Role::Cook),
            pane_id: format!("p{}", l.live_agents().unwrap().len()),
            name: "c".into(),
            ..Default::default()
        })
        .unwrap()
    }

    fn turn(l: &Ledger, tenant: &str) -> (i64, bool) {
        let c = cook(l, tenant);
        (c, l.take_turn(c, tenant, "lean", WEEK).unwrap())
    }

    #[test]
    fn each_tenant_alternates_on_its_own() {
        let l = Ledger::open_memory().unwrap();
        let got: Vec<_> = ["a", "b", "a", "b", "a"]
            .iter()
            .map(|t| turn(&l, t).1)
            .collect();
        assert_eq!(got, [true, true, false, false, true]);
        let (c, got) = turn(&l, "a");
        assert!(!got);
        assert_eq!(l.profile_of(c).unwrap(), None, "the control group is full");
    }

    #[test]
    fn a_failed_launch_gives_its_turn_back() {
        let l = Ledger::open_memory().unwrap();
        let (c, got) = turn(&l, "a");
        assert!(got);
        l.set_state(c, "starting").unwrap();
        l.delete_starting_agent(c).unwrap();
        assert!(turn(&l, "a").1);
    }

    #[test]
    fn after_the_report_everyone_gets_it_outside_the_trial() {
        let l = Ledger::open_memory().unwrap();
        turn(&l, "a");
        l.mark_trial_reported("lean").unwrap();
        for _ in 0..2 {
            let (c, got) = turn(&l, "a");
            assert!(got);
            l.create_task("a", "T-9", "x", c).unwrap();
        }
        assert!(l.trial_rows("lean").unwrap().is_empty());
    }

    #[test]
    fn a_row_is_the_cooks_first_task() {
        let l = Ledger::open_memory().unwrap();
        let (c, _) = turn(&l, "a");
        l.create_task("a", "T-1", "one", c).unwrap();
        let ask = |l: &Ledger| {
            l.conn
                .execute(
                    "INSERT INTO questions(tenant, agent_id, kind, text, status, asked_at)
                     VALUES ('a', ?1, 'dialog', 'q', 'answered', ?2)",
                    params![c, now()],
                )
                .unwrap();
        };
        ask(&l);
        l.finish_task(c, "done", Some(120), Some(1000), "—")
            .unwrap();
        l.log_event(
            "task_finished",
            &serde_json::json!({"agent": c, "again": false}),
        )
        .unwrap();
        let one = |l: &Ledger| l.trial_rows("lean").unwrap().remove(0);
        let r = one(&l);
        assert_eq!((r.got, r.status.as_str(), r.questions), (true, "done", 1));
        assert!(!r.reworked && !r.accepted && r.minutes.is_some(), "{r:?}");
        // What happens on its next task is not the first one's.
        std::thread::sleep(Duration::from_millis(5));
        l.start_next_task(c, "T-2", "two").unwrap();
        ask(&l);
        l.log_event("acceptance_lifted", &serde_json::json!({"agent": c}))
            .unwrap();
        let r = one(&l);
        assert_eq!((r.questions, r.reworked), (1, false));
        assert_eq!(l.trial_rows("lean").unwrap().len(), 1);
    }

    #[test]
    fn work_after_acceptance_counts_as_reworked() {
        let l = Ledger::open_memory().unwrap();
        let (c, _) = turn(&l, "a");
        l.create_task("a", "T-1", "one", c).unwrap();
        l.finish_task(c, "done", None, None, "—").unwrap();
        l.log_event("acceptance_lifted", &serde_json::json!({"agent": c}))
            .unwrap();
        assert!(l.trial_rows("lean").unwrap()[0].reworked);
    }
}
