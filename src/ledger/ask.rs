//! Questions an agent asks with `kitchen ask` (spec: any agent §5.3). Unlike a pane's dialog an
//! `ask` is not the pane's one open question: an agent may have several, and the pane's status
//! never closes them. Its answer becomes a delivery row in `outbox` naming the recipient as it was
//! when asked; the bus delivers it only to that conversation.

use rusqlite::{OptionalExtension, params};

use super::{Ledger, QKind, now};

#[derive(Debug, Clone)]
pub struct NewAsk {
    pub tenant: String,
    pub agent_id: i64,
    pub text: String,
    pub options: Vec<String>,
    pub multi: bool,
}

/// Who an answer goes to: the agent, and the session and task it held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    pub agent_id: i64,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
}

impl Ledger {
    /// File an `ask`; a free text is always allowed (`type_option` after the options).
    pub fn open_ask(&self, q: &NewAsk) -> anyhow::Result<i64> {
        Ok(self.conn.query_row(
            "INSERT INTO questions(tenant, agent_id, kind, text, options_json, type_option, multi, asked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) RETURNING id",
            params![
                q.tenant,
                q.agent_id,
                QKind::Ask.as_str(),
                q.text,
                serde_json::to_string(&q.options)?,
                q.options.len() as i64 + 1,
                q.multi as i64,
                now()
            ],
            |r| r.get(0),
        )?)
    }

    /// The agent's session and the task it holds now (its newest task while it is not ended).
    pub fn recipient_now(&self, agent_id: i64) -> anyhow::Result<Recipient> {
        let session_id = self.agent(agent_id)?.and_then(|a| a.session_id);
        let task_id = self
            .conn
            .query_row(
                "SELECT task_id FROM tasks WHERE agent_id = ?1 ORDER BY id DESC LIMIT 1",
                [agent_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(Recipient {
            agent_id,
            session_id,
            task_id,
        })
    }

    /// Mark the `ask` answered and queue its delivery, in one transaction. An undelivered row of
    /// the same question (the answer came back to the pass, the human answers again) is replaced:
    /// the new text, the recipient as given.
    pub fn answer_ask(
        &self,
        id: i64,
        desc: &str,
        prompt: &str,
        to: &Recipient,
    ) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        self.mark_answered(id, desc)?;
        let n = self.conn.execute(
            "INSERT INTO outbox(agent_id, sender, text, created_at, question_id, session_id, task_id, state)
             VALUES (?1, 'you', ?2, ?3, ?4, ?5, ?6, 'queued')
             ON CONFLICT(question_id) WHERE question_id IS NOT NULL DO UPDATE SET
                 agent_id = excluded.agent_id, text = excluded.text, created_at = excluded.created_at,
                 session_id = excluded.session_id, task_id = excluded.task_id, state = 'queued',
                 delivered_at = NULL, dropped_at = NULL
             WHERE outbox.state != 'delivered'",
            params![to.agent_id, prompt, now(), id, to.session_id, to.task_id],
        )?;
        if n == 0 {
            anyhow::bail!("the answer to #{id} was delivered already");
        }
        tx.commit()?;
        Ok(())
    }

    /// An answered `ask` whose answer will not reach the agent: back on the pass
    /// (`delivery_failed`), its answer kept, `why` in `raw`.
    pub fn ask_back_on_pass(&self, id: i64, why: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET status = 'delivery_failed', raw = ?2
             WHERE id = ?1 AND kind = 'ask' AND status = 'answered'",
            params![id, why],
        )?;
        Ok(())
    }

    /// Send an undelivered answer (back on the pass) again: the kept text plus `note`, to the
    /// agent's session and task as they are now.
    pub fn resend_ask(&self, id: i64, note: &str) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let agent: i64 = self
            .conn
            .query_row(
                "SELECT agent_id FROM questions WHERE id = ?1 AND kind = 'ask' AND status = 'delivery_failed'",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("#{id} has no undelivered answer to resend"))?;
        let to = self.recipient_now(agent)?;
        let n = self.conn.execute(
            "UPDATE outbox SET text = text || ?2, session_id = ?3, task_id = ?4, created_at = ?5,
                 state = 'queued', dropped_at = NULL
             WHERE question_id = ?1 AND state != 'delivered'",
            params![id, note, to.session_id, to.task_id, now()],
        )?;
        anyhow::ensure!(n == 1, "#{id} has no undelivered answer to resend");
        self.conn.execute(
            "UPDATE questions SET status = 'answered' WHERE id = ?1",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Close an `ask` that still waits (open, answered and undelivered, or back on the pass) and
    /// drop its undelivered row.
    pub fn withdraw_ask(&self, id: i64, reason: &str) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        self.conn.execute(
            "UPDATE questions SET status = 'closed', closed_reason = ?2
             WHERE id = ?1 AND kind = 'ask' AND status IN ('open', 'answered', 'delivery_failed')",
            params![id, reason],
        )?;
        self.conn.execute(
            "UPDATE outbox SET state = 'dropped', dropped_at = ?2
             WHERE question_id = ?1 AND state IN ('queued', 'unknown')",
            params![id, now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Agents (of all, or one) with an `ask` not settled: open (snoozed or handed included),
    /// answered but not delivered, or back on the pass.
    pub fn open_asks_of(&self, agent_id: Option<i64>) -> anyhow::Result<Vec<i64>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT agent_id FROM questions
             WHERE kind = 'ask' AND status IN ('open', 'answered', 'delivery_failed')
               AND (?1 IS NULL OR agent_id = ?1)
             ORDER BY agent_id",
        )?;
        let rows = st.query_map(params![agent_id], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
