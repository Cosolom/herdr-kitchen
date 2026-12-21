//! Messages waiting for an agent's dialog to be answered (ledger v18). Herdr refuses a prompt
//! to a blocked pane (`agent_blocked`); the human's message to it, or the sous's notice of an
//! assignment, waits here and the bus sends it once the pane leaves the dialog.

use rusqlite::params;

use super::{Ledger, now};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queued {
    pub id: i64,
    pub agent_id: i64,
    pub sender: String,
    pub text: String,
    pub created_at: String,
}

impl Ledger {
    pub fn queue_prompt(&self, agent_id: i64, sender: &str, text: &str) -> anyhow::Result<i64> {
        self.conn.execute(
            "INSERT INTO outbox (agent_id, sender, text, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![agent_id, sender, text, now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Messages not yet sent, oldest first; of one agent or of all.
    pub fn queued_prompts(&self, agent_id: Option<i64>) -> anyhow::Result<Vec<Queued>> {
        let mut st = self.conn.prepare(
            "SELECT id, agent_id, sender, text, created_at FROM outbox
             WHERE delivered_at IS NULL AND dropped_at IS NULL AND (?1 IS NULL OR agent_id = ?1)
             ORDER BY id",
        )?;
        let rows = st.query_map(params![agent_id], |r| {
            Ok(Queued { id: r.get(0)?, agent_id: r.get(1)?, sender: r.get(2)?, text: r.get(3)?, created_at: r.get(4)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn mark_prompt_delivered(&self, id: i64) -> anyhow::Result<()> {
        self.conn.execute("UPDATE outbox SET delivered_at = ?2 WHERE id = ?1", params![id, now()])?;
        Ok(())
    }

    /// The agent is gone: its message will never be sent.
    pub fn drop_queued_prompt(&self, id: i64) -> anyhow::Result<()> {
        self.conn.execute("UPDATE outbox SET dropped_at = ?2 WHERE id = ?1", params![id, now()])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_prompts_wait_in_order_until_sent_or_dropped() {
        let l = Ledger::open_memory().unwrap();
        let a = l.queue_prompt(7, "human", "first").unwrap();
        let b = l.queue_prompt(7, "human", "second").unwrap();
        let c = l.queue_prompt(8, "chef", "other").unwrap();
        let texts = |v: Vec<Queued>| v.into_iter().map(|q| q.text).collect::<Vec<_>>();
        assert_eq!(texts(l.queued_prompts(Some(7)).unwrap()), ["first", "second"]);
        assert_eq!(texts(l.queued_prompts(None).unwrap()), ["first", "second", "other"]);
        l.mark_prompt_delivered(a).unwrap();
        l.drop_queued_prompt(c).unwrap();
        let left = l.queued_prompts(None).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!((left[0].id, left[0].agent_id, left[0].sender.as_str()), (b, 7, "human"));
    }
}
