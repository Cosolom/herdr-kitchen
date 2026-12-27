//! Finished cooks that may go (accepted, nothing waits on them) and those nobody accepted yet
//! (spec 2026-12-26-kitchen-close-accepted). Scheduled cooks are left out: their job's next run
//! replaces them.

use rusqlite::{OptionalExtension, params};

use super::{Ledger, now};

/// A live hand-hired cook whose newest task is done.
#[derive(Debug, Clone, PartialEq)]
pub struct Rested {
    pub agent_id: i64,
    pub tenant: String,
    pub name: String,
    pub pane_id: String,
    /// The task's row.
    pub row: i64,
    pub task_id: String,
    /// When it was accepted (`closable`) or its sous last told of it (`unaccepted`).
    pub since: String,
}

const NEWEST: &str = "FROM agents a JOIN tasks t
     ON t.id = (SELECT MAX(n.id) FROM tasks n WHERE n.agent_id = a.id)
     WHERE a.role = 'cook' AND a.closed_at IS NULL AND a.job IS NULL AND a.tenant IS NOT NULL
       AND t.status = 'done'
       AND NOT EXISTS (SELECT 1 FROM questions q
                       WHERE q.agent_id = a.id AND q.status IN ('open', 'delivery_failed'))";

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
            "t.accepted_at IS NOT NULL AND t.keep IS NULL
             AND NOT EXISTS (SELECT 1 FROM notices n WHERE n.agent_id = a.id AND n.state = 'unread')
             AND NOT EXISTS (SELECT 1 FROM outbox o WHERE o.agent_id = a.id
                             AND o.delivered_at IS NULL AND o.dropped_at IS NULL)
             AND NOT EXISTS (SELECT 1 FROM handoffs h WHERE h.agent_id = a.id
                             AND h.delivered_at IS NULL AND h.dropped_at IS NULL)",
        )
    }

    /// Done cooks their sous was told of and has not accepted, not reminded of yet.
    pub fn unaccepted(&self) -> anyhow::Result<Vec<Rested>> {
        self.rested(
            "t.reported_at",
            "t.accepted_at IS NULL AND t.reported_at IS NOT NULL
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
