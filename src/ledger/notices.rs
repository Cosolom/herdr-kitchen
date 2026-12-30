//! Notices (ledger v22, spec 2026-12-23-kitchen-notice): information a sous or a cook puts in
//! front of the human with `kitchen notice`. A table of its own, so nothing that counts the
//! pass's questions counts them.

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};

use super::{Ledger, now};

#[derive(Debug, Clone)]
pub struct NewNotice {
    pub tenant: String,
    pub agent_id: i64,
    pub task_id: String,
    pub title: String,
    pub body: String,
    pub options: Vec<String>,
    pub links: Vec<String>,
    /// Still unread after this long: it goes to the top of the pass.
    pub remind_after: std::time::Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeState {
    Unread,
    Read,
    Answered,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub id: i64,
    pub tenant: String,
    pub agent_id: i64,
    pub task_id: String,
    pub title: String,
    pub body: String,
    pub options: Vec<String>,
    pub links: Vec<String>,
    pub state: NoticeState,
    /// What the human chose or wrote.
    pub answer: Option<String>,
    pub created_at: String,
    pub remind_at: String,
    /// When it was read or answered.
    pub settled_at: Option<String>,
    /// The order it carries the answer of (`kitchen order ready`).
    pub order_id: Option<i64>,
}

impl Notice {
    /// Unread for longer than its tenant's `notice_remind`.
    pub fn overdue(&self, now: DateTime<Utc>) -> bool {
        self.state == NoticeState::Unread
            && DateTime::parse_from_rfc3339(&self.remind_at).is_ok_and(|t| t <= now)
    }
}

const COLS: &str = "id, tenant, agent_id, task_id, title, body, options_json, links_json, state, \
                    answer, created_at, remind_at, settled_at, order_id";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Notice> {
    let list = |s: String| serde_json::from_str(&s).unwrap_or_default();
    let state: String = r.get(8)?;
    Ok(Notice {
        id: r.get(0)?,
        tenant: r.get(1)?,
        agent_id: r.get(2)?,
        task_id: r.get(3)?,
        title: r.get(4)?,
        body: r.get(5)?,
        options: list(r.get(6)?),
        links: list(r.get(7)?),
        state: match state.as_str() {
            "read" => NoticeState::Read,
            "answered" => NoticeState::Answered,
            _ => NoticeState::Unread,
        },
        answer: r.get(9)?,
        created_at: r.get(10)?,
        remind_at: r.get(11)?,
        settled_at: r.get(12)?,
        order_id: r.get(13)?,
    })
}

impl Ledger {
    pub fn add_notice(&self, n: &NewNotice) -> anyhow::Result<i64> {
        let at = Utc::now();
        let remind = at + chrono::Duration::from_std(n.remind_after)?;
        self.conn.execute(
            "INSERT INTO notices(tenant, agent_id, task_id, title, body, options_json, links_json,
                                 created_at, remind_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                n.tenant,
                n.agent_id,
                n.task_id,
                n.title,
                n.body,
                serde_json::to_string(&n.options)?,
                serde_json::to_string(&n.links)?,
                at.to_rfc3339(),
                remind.to_rfc3339()
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn notice(&self, id: i64) -> anyhow::Result<Option<Notice>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM notices WHERE id = ?1"),
                [id],
                row,
            )
            .optional()?)
    }

    /// Newest first; of one tenant or of all.
    pub fn notices(&self, tenant: Option<&str>, unread: bool) -> anyhow::Result<Vec<Notice>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLS} FROM notices
             WHERE (?1 IS NULL OR tenant = ?1) AND (NOT ?2 OR state = 'unread')
             ORDER BY id DESC"
        ))?;
        let rows = st.query_map(params![tenant, unread], row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The human read the notice, or answered it (`answer`), and `tell` (agent, text) hears of
    /// it: one transaction, once. The bus delivers the message as any queued one. The order whose
    /// answer it carries closes with a reading and goes on with an answer.
    pub fn settle_notice(
        &self,
        id: i64,
        answer: Option<&str>,
        tell: Option<(i64, &str)>,
    ) -> anyhow::Result<()> {
        self.atomic(|| {
            let n = self.conn.execute(
                "UPDATE notices SET state = ?2, answer = ?3, settled_at = ?4
                 WHERE id = ?1 AND state = 'unread'",
                params![
                    id,
                    if answer.is_some() { "answered" } else { "read" },
                    answer,
                    now()
                ],
            )?;
            anyhow::ensure!(n == 1, "notice #{id} is read already");
            if let Some(order) = self.notice(id)?.and_then(|n| n.order_id) {
                self.settle_order_answer(order, answer)?;
            }
            if let Some((agent, text)) = tell {
                self.queue_prompt(agent, "you", text)?;
            }
            Ok(())
        })
    }
}
