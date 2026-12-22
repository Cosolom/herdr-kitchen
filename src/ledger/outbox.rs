//! Messages waiting for their agent (ledger v18, states v20). Herdr refuses a prompt to a blocked
//! pane (`agent_blocked`); the human's message to it, or the sous's notice of an assignment, waits
//! here and the bus sends it once the pane leaves the dialog. An answer to a `kitchen ask` waits
//! here too, naming the session and task it is for (`question_id`).
//!
//! States: `queued` → `sending` (set before the Herdr call) → `delivered`; `dropped` when it will
//! never be sent; `unknown` when an answer may have arrived (a bus died while sending it, a Herdr
//! error other than a refusal): never resent by itself. A plain message left `sending` is queued
//! again.

use rusqlite::params;

use super::{Ledger, now};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queued {
    pub id: i64,
    pub agent_id: i64,
    pub sender: String,
    pub text: String,
    pub created_at: String,
    /// The `ask` this row answers.
    pub question_id: Option<i64>,
    /// The recipient's session and task when it asked (answers only).
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub state: String,
}

impl Ledger {
    pub fn queue_prompt(&self, agent_id: i64, sender: &str, text: &str) -> anyhow::Result<i64> {
        self.conn.execute(
            "INSERT INTO outbox (agent_id, sender, text, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![agent_id, sender, text, now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Messages not yet sent (`queued`), oldest first; of one agent or of all.
    pub fn queued_prompts(&self, agent_id: Option<i64>) -> anyhow::Result<Vec<Queued>> {
        let mut st = self.conn.prepare(
            "SELECT id, agent_id, sender, text, created_at, question_id, session_id, task_id, state FROM outbox
             WHERE state = 'queued' AND (?1 IS NULL OR agent_id = ?1)
             ORDER BY id",
        )?;
        let rows = st.query_map(params![agent_id], |r| {
            Ok(Queued {
                id: r.get(0)?,
                agent_id: r.get(1)?,
                sender: r.get(2)?,
                text: r.get(3)?,
                created_at: r.get(4)?,
                question_id: r.get(5)?,
                session_id: r.get(6)?,
                task_id: r.get(7)?,
                state: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Texts of rows not settled (`queued`, `sending`, `unknown`), and of answers back on the pass
    /// (offered for resend): their images are kept.
    pub fn pending_outbox_texts(&self) -> anyhow::Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT text FROM outbox WHERE state IN ('queued', 'sending', 'unknown')
                OR question_id IN (SELECT id FROM questions WHERE status = 'delivery_failed')",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// About to hand the row to Herdr: a bus that dies now leaves it `sending`. False when the
    /// row is no longer queued (withdrawn, back on the pass since it was read): not to be sent.
    pub fn mark_sending(&self, id: i64) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE outbox SET state = 'sending' WHERE id = ?1 AND state = 'queued'",
            [id],
        )? == 1)
    }

    /// Herdr took the row: delivered, and the question it answers closed, in one transaction.
    pub fn prompt_delivered(&self, id: i64, question: Option<i64>) -> anyhow::Result<()> {
        self.atomic(|| {
            self.mark_prompt_delivered(id)?;
            if let Some(q) = question {
                self.close_question(q, "delivered")?;
            }
            Ok(())
        })
    }

    /// Herdr refused the row (the pane went blocked): it waits again.
    pub fn requeue_prompt(&self, id: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE outbox SET state = 'queued' WHERE id = ?1 AND state = 'sending'",
            [id],
        )?;
        Ok(())
    }

    pub fn mark_prompt_delivered(&self, id: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE outbox SET delivered_at = ?2, state = 'delivered' WHERE id = ?1",
            params![id, now()],
        )?;
        Ok(())
    }

    /// The message will never be sent (its agent is gone, or its answer goes back to the pass).
    pub fn drop_queued_prompt(&self, id: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE outbox SET dropped_at = ?2, state = 'dropped' WHERE id = ?1",
            params![id, now()],
        )?;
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
        assert_eq!(
            texts(l.queued_prompts(Some(7)).unwrap()),
            ["first", "second"]
        );
        assert_eq!(
            texts(l.queued_prompts(None).unwrap()),
            ["first", "second", "other"]
        );
        l.mark_prompt_delivered(a).unwrap();
        l.drop_queued_prompt(c).unwrap();
        let left = l.queued_prompts(None).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(
            (left[0].id, left[0].agent_id, left[0].sender.as_str()),
            (b, 7, "human")
        );
    }
}
