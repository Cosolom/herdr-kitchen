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
    /// The agent's session and task now are recorded (v21): the answer goes to that conversation.
    pub fn open_ask(&self, q: &NewAsk) -> anyhow::Result<i64> {
        let to = self.recipient_now(q.agent_id)?;
        Ok(self.conn.query_row(
            "INSERT INTO questions(tenant, agent_id, kind, text, options_json, type_option, multi, asked_at,
                                   ask_session, ask_task)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) RETURNING id",
            params![
                q.tenant,
                q.agent_id,
                QKind::Ask.as_str(),
                q.text,
                serde_json::to_string(&q.options)?,
                q.options.len() as i64 + 1,
                q.multi as i64,
                now(),
                to.session_id,
                to.task_id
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

    /// Mark an open `ask` answered and queue its delivery, in one transaction, to the session and
    /// task it was asked in. Only an open `ask` takes an answer: one that came back to the pass is
    /// resent, handed to the sous or dropped (spec §5.3).
    pub fn answer_ask(&self, id: i64, desc: &str, prompt: &str) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let (agent, session, task): (i64, Option<String>, Option<String>) = self
            .conn
            .query_row(
                "SELECT agent_id, ask_session, ask_task FROM questions
                 WHERE id = ?1 AND kind = 'ask' AND status = 'open'",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("#{id} is not an open question"))?;
        self.mark_answered(id, desc)?;
        self.conn.execute(
            "INSERT INTO outbox(agent_id, sender, text, created_at, question_id, session_id, task_id, state)
             VALUES (?1, 'you', ?2, ?3, ?4, ?5, ?6, 'queued')",
            params![agent, prompt, now(), id, session, task],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// An answered `ask` whose answer will not reach the agent: its row `dropped` (or `unknown`
    /// when it may have arrived) and the question back on the pass (`delivery_failed`), its
    /// answer kept, `why` in `raw`, the human's again (a sous's answer, a snooze, a notification
    /// sent are reset). One transaction: a crash leaves both or neither.
    pub fn answer_back(
        &self,
        row: i64,
        id: i64,
        why: &str,
        maybe_sent: bool,
    ) -> anyhow::Result<()> {
        let state = if maybe_sent { "unknown" } else { "dropped" };
        self.atomic(|| {
            self.conn.execute(
                "UPDATE outbox SET state = ?2, dropped_at = CASE WHEN ?2 = 'dropped' THEN ?3 END
                 WHERE id = ?1 AND state IN ('queued', 'sending')",
                params![row, state, now()],
            )?;
            self.ask_back_on_pass(id, why)
        })
    }

    fn ask_back_on_pass(&self, id: i64, why: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET status = 'delivery_failed', raw = ?2, owner = 'human',
                 snooze_until = NULL, notified_at = NULL
             WHERE id = ?1 AND kind = 'ask' AND status = 'answered'",
            params![id, why],
        )?;
        Ok(())
    }

    /// At bus start: rows left `sending` by a bus that died may or may not have arrived. A plain
    /// message is queued again (twice beats lost); an answer becomes `unknown` and its question
    /// goes back on the pass with `why`. Returns those questions.
    pub fn recover_sending(&self, why: &str) -> anyhow::Result<Vec<i64>> {
        self.atomic(|| {
            self.conn.execute(
                "UPDATE outbox SET state = 'queued' WHERE state = 'sending' AND question_id IS NULL",
                [],
            )?;
            let ids: Vec<i64> = {
                let mut st = self.conn.prepare(
                    "UPDATE outbox SET state = 'unknown' WHERE state = 'sending' RETURNING question_id",
                )?;
                st.query_map([], |r| r.get::<_, i64>(0))?.collect::<Result<_, _>>()?
            };
            for &id in &ids {
                self.ask_back_on_pass(id, why)?;
            }
            Ok(ids)
        })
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
        let sending: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE question_id = ?1 AND state = 'sending')",
            [id],
            |r| r.get(0),
        )?;
        anyhow::ensure!(!sending, "the answer to #{id} is being delivered right now");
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

    /// The task an `ask` was asked on (`None` before v21, or with no task).
    pub fn ask_task(&self, id: i64) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT ask_task FROM questions WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .flatten())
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
