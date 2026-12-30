//! Cooks at rest that may go (accepted, a scheduled one that ended, one whose task went to another
//! cook), those nobody accepted yet, and those that stopped with their task open
//! (spec 2026-12-26-kitchen-close-accepted).

use rusqlite::{OptionalExtension, params};

use super::{Ledger, now};

/// A live cook and its newest task.
#[derive(Debug, Clone, PartialEq)]
pub struct Rested {
    pub agent_id: i64,
    pub tenant: String,
    pub name: String,
    pub pane_id: String,
    /// The task's row.
    pub row: i64,
    pub task_id: String,
    /// When its wait began: accepted, ended, handed over, its sous last told, or at rest.
    pub since: String,
}

const NEWEST: &str = "FROM agents a JOIN tasks t
     ON t.id = (SELECT MAX(n.id) FROM tasks n WHERE n.agent_id = a.id)
     WHERE a.role = 'cook' AND a.closed_at IS NULL AND a.tenant IS NOT NULL
       AND NOT EXISTS (SELECT 1 FROM questions q
                       WHERE q.agent_id = a.id AND q.status IN ('open', 'delivery_failed'))";

/// Nothing is on its way to the cook or from it.
const NOTHING_WAITS: &str =
    "NOT EXISTS (SELECT 1 FROM notices n WHERE n.agent_id = a.id AND n.state = 'unread')
     AND NOT EXISTS (SELECT 1 FROM outbox o WHERE o.agent_id = a.id
                     AND o.delivered_at IS NULL AND o.dropped_at IS NULL)
     AND NOT EXISTS (SELECT 1 FROM handoffs h WHERE h.agent_id = a.id
                     AND h.delivered_at IS NULL AND h.dropped_at IS NULL)";

/// When another cook got the same task after this one; NULL: none did.
const TAKEN_OVER: &str = "(SELECT MIN(o.started_at) FROM tasks o
     WHERE o.tenant = t.tenant AND o.task_id = t.task_id AND o.id > t.id
       AND o.agent_id <> a.id AND o.status <> 'canceled')";

impl Ledger {
    fn rested(&self, since: &str, filter: &str) -> anyhow::Result<Vec<Rested>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT a.id, a.tenant, a.name, a.pane_id, t.id, t.task_id, {since}
             {NEWEST} AND {filter} ORDER BY t.id"
        ))?;
        let rows = st.query_map([], |r| {
            Ok(Rested {
                agent_id: r.get(0)?,
                tenant: r.get(1)?,
                name: r.get(2)?,
                pane_id: r.get(3)?,
                row: r.get(4)?,
                task_id: r.get(5)?,
                since: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Accepted cooks nobody asked to keep, with nothing in the ledger waiting on them.
    pub fn closable(&self) -> anyhow::Result<Vec<Rested>> {
        self.rested(
            "t.accepted_at",
            &format!(
                "a.job IS NULL AND t.status = 'done' AND t.accepted_at IS NOT NULL
                 AND t.keep IS NULL AND {NOTHING_WAITS}"
            ),
        )
    }

    /// Scheduled cooks whose run ended, however it ended: nobody accepts them, the inspector
    /// keeps the verdict. The wait starts anew when one worked again (the human wrote to it).
    pub fn ended_scheduled(&self) -> anyhow::Result<Vec<Rested>> {
        self.rested(
            "MAX(t.ended_at, COALESCE(a.rest_since, t.ended_at))",
            &format!("a.job IS NOT NULL AND t.ended_at IS NOT NULL AND {NOTHING_WAITS}"),
        )
    }

    /// Hand-hired cooks at rest with their task open while another cook got the same task: they
    /// handed the rest over (a full context) and have nothing left to do.
    pub fn taken_over(&self) -> anyhow::Result<Vec<Rested>> {
        self.rested(
            &format!("MAX(a.rest_since, {TAKEN_OVER})"),
            &format!(
                "a.job IS NULL AND t.ended_at IS NULL AND a.rest_since IS NOT NULL
                 AND {TAKEN_OVER} IS NOT NULL AND {NOTHING_WAITS}"
            ),
        )
    }

    /// Hand-hired cooks at rest with their task open and nothing waiting, whose sous was not told
    /// of this rest yet.
    pub fn stalled(&self) -> anyhow::Result<Vec<Rested>> {
        self.rested(
            "a.rest_since",
            &format!(
                "a.job IS NULL AND t.ended_at IS NULL AND a.rest_since IS NOT NULL
                 AND a.rest_told_at IS NULL AND {NOTHING_WAITS}"
            ),
        )
    }

    pub fn mark_rest_told(&self, agents: &[i64]) -> anyhow::Result<()> {
        for id in agents {
            self.conn.execute(
                "UPDATE agents SET rest_told_at = ?2 WHERE id = ?1",
                params![id, now()],
            )?;
        }
        Ok(())
    }

    /// Done cooks their sous was told of and has not accepted, not reminded of yet.
    pub fn unaccepted(&self) -> anyhow::Result<Vec<Rested>> {
        self.rested(
            "t.reported_at",
            "a.job IS NULL AND t.status = 'done' AND t.accepted_at IS NULL AND t.reported_at IS NOT NULL
             AND t.accept_reminded_at IS NULL AND t.ended_at IS NOT NULL",
        )
    }

    #[cfg(test)]
    pub fn set_task_times(&self, row: i64, ended: &str, reported: &str) {
        self.conn
            .execute(
                "UPDATE tasks SET ended_at = ?2, reported_at = ?3 WHERE id = ?1",
                params![row, ended, reported],
            )
            .unwrap();
    }

    #[cfg(test)]
    pub fn set_job(&self, agent_id: i64, job: &str) {
        self.conn
            .execute(
                "UPDATE agents SET job = ?2 WHERE id = ?1",
                params![agent_id, job],
            )
            .unwrap();
    }

    #[cfg(test)]
    pub fn task_row(&self, agent_id: i64) -> i64 {
        self.conn
            .query_row(
                "SELECT MAX(id) FROM tasks WHERE agent_id = ?1",
                [agent_id],
                |r| r.get(0),
            )
            .unwrap()
    }

    pub fn mark_accept_reminded(&self, rows: &[i64]) -> anyhow::Result<()> {
        for row in rows {
            self.conn.execute(
                "UPDATE tasks SET accept_reminded_at = ?2 WHERE id = ?1",
                params![row, now()],
            )?;
        }
        Ok(())
    }

    /// The sous keeps the cook of the tenant's newest `task_id` open, and why.
    pub fn keep_cook(&self, tenant: &str, task_id: &str, why: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE tasks SET keep = ?3
             WHERE id = (SELECT MAX(id) FROM tasks WHERE tenant = ?1 AND task_id = ?2)",
            params![tenant, task_id, why],
        )?;
        Ok(())
    }

    /// Why the agent stays open after its newest task was accepted.
    pub fn kept(&self, agent_id: i64) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT keep FROM tasks WHERE agent_id = ?1 ORDER BY id DESC LIMIT 1",
                [agent_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }
}
