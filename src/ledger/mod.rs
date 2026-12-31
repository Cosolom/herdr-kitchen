//! The kitchen ledger: agents, tasks, questions (the pass), assignments, retros
//! and an append-only event log, in one SQLite file.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::config::Tenant;

mod ask;
mod closing;
mod holds;
mod jobs;
mod migrate;
mod notices;
mod orders;
mod outbox;
mod steps;
mod subtasks;
mod trials;
mod worktrees;
pub use ask::{NewAsk, Recipient};
pub use closing::Rested;
pub use holds::{Hold, Holds};
pub use jobs::{CheckState, JobFile, JobRow, Phase, Purpose, RunRow, Triage, TriageDecision};
pub use migrate::SCHEMA_VERSION;
pub use notices::{NewNotice, Notice, NoticeState};
pub use orders::{NewOrder, Order, OrderChange, OrderState, Part};
pub use outbox::Queued;
pub use steps::{Step, StepIn, StepList};
pub use subtasks::SubtaskList;
pub use trials::{Trial, TrialRow};
pub use worktrees::{NewWorktree, WorktreeRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Chef,
    Sous,
    Cook,
    Commis,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Chef => "chef",
            Role::Sous => "sous",
            Role::Cook => "cook",
            Role::Commis => "commis",
        }
    }

    pub fn parse(s: &str) -> anyhow::Result<Self> {
        Ok(match s {
            "chef" => Role::Chef,
            "sous" => Role::Sous,
            "cook" => Role::Cook,
            "commis" => Role::Commis,
            other => anyhow::bail!("unknown role: {other}"),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QKind {
    /// A Claude `AskUserQuestion` dialog with parsed options.
    Dialog,
    /// A multiSelect `AskUserQuestion`: several options checked, then Submit.
    Multi,
    /// Any other blocked screen (permission, trust prompt, unparsed).
    Raw,
    /// A sous's staffing plan; answered on the pass, never by a pane leaving `blocked`.
    Plan,
    /// An escalated scheduled check (inspector): owned by the human, `agent_id` is the
    /// tenant's sous; never typed into a pane.
    Check,
    /// A sous proposes a cook for a task (`kitchen propose`): owned by the human,
    /// `agent_id` is the sous, `raw` holds the proposal as JSON; never typed into a pane.
    Proposal,
    /// An agent asked with `kitchen ask`: options (and `multi`) stored on the question, the
    /// answer delivered as a message through the outbox, never typed into a dialog. An agent may
    /// have several; the pane's status never closes them.
    Ask,
}

impl QKind {
    pub fn as_str(self) -> &'static str {
        match self {
            QKind::Dialog => "dialog",
            QKind::Multi => "multi",
            QKind::Raw => "raw",
            QKind::Plan => "plan",
            QKind::Check => "check",
            QKind::Proposal => "proposal",
            QKind::Ask => "ask",
        }
    }
}

/// Open questions per tenant: those waiting for the human, and those delegated to the sous.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PassCounts {
    pub human: BTreeMap<String, u32>,
    pub sous: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QStatus {
    Open,
    DeliveryFailed,
    Answered,
    Closed,
}

impl QStatus {
    /// Still waiting for the human (shown on the pass).
    pub fn is_open(self) -> bool {
        matches!(self, QStatus::Open | QStatus::DeliveryFailed)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Agent {
    pub id: i64,
    pub tenant: Option<String>,
    pub role: Role,
    pub parent_id: Option<i64>,
    pub pane_id: String,
    pub session_id: Option<String>,
    pub name: String,
    pub task_id: Option<String>,
    pub title: Option<String>,
    pub state: String,
    pub cost_usd: f64,
    pub created_at: String,
    pub closed_at: Option<String>,
    /// Transcript totals sampled by the bus (`None` until the first sample).
    pub tokens: Option<i64>,
    pub ctx_k: Option<i64>,
    pub ctx_peak_k: Option<i64>,
    /// The scheduled job a cook was hired for (inspector), if any.
    pub job: Option<String>,
    /// Model and reasoning effort of the agent's newest assistant turn, sampled from its
    /// transcript by the bus (`None` until the first turn; effort `None` on older Claude Code).
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The agent's adapter (`claude`, `codex`, or the name of an agent kitchen has no adapter
    /// for); rows from before v20 are `claude`.
    pub kind: String,
    /// The model's context window in tokens, when the agent's transcript reports it.
    pub ctx_window: Option<i64>,
}

/// A task the sous handed to a live cook (`kitchen spawn --to`), not yet delivered.
#[derive(Debug, Clone, PartialEq)]
pub struct Handoff {
    pub id: i64,
    pub tenant: String,
    pub agent_id: i64,
    pub task_id: String,
    pub title: String,
    /// The written brief (preamble included) the cook is told to read.
    pub brief: String,
    /// Who signs the prompt (the sous).
    pub sender: String,
    /// The new task's tracker number and short: the cook is renamed on delivery (v15).
    pub r#ref: Option<String>,
    pub short: Option<String>,
    /// The new task's steps as JSON `{"template": .., "items": [[title, required], ..]}` (v15).
    pub steps: Option<String>,
}

const HANDOFF_COLS: &str =
    "h.id, h.tenant, h.agent_id, h.task_id, h.title, h.brief, h.sender, h.ref, h.short, h.steps";

fn handoff_row(r: &rusqlite::Row) -> rusqlite::Result<Handoff> {
    Ok(Handoff {
        id: r.get(0)?,
        tenant: r.get(1)?,
        agent_id: r.get(2)?,
        task_id: r.get(3)?,
        title: r.get(4)?,
        brief: r.get(5)?,
        sender: r.get(6)?,
        r#ref: r.get(7)?,
        short: r.get(8)?,
        steps: r.get(9)?,
    })
}

/// An unconsumed `human` assignment that hands over an existing Claude session: the sous
/// hires it with `kitchen spawn --resume`.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionAssignment {
    pub id: i64,
    pub tenant: String,
    pub task_id: String,
    pub session_id: String,
    pub cook_name: String,
    pub cwd: std::path::PathBuf,
    /// The kind of agent the session is (`claude` for rows from before v20).
    pub kind: String,
}

#[derive(Debug, Clone, Default)]
pub struct NewAgent {
    pub tenant: Option<String>,
    pub role: Option<Role>,
    pub parent_id: Option<i64>,
    pub pane_id: String,
    pub session_id: Option<String>,
    pub name: String,
    pub task_id: Option<String>,
    pub title: Option<String>,
    /// The agent's kind; `None` is `claude`.
    pub kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub id: i64,
    pub tenant: String,
    pub agent_id: i64,
    pub owner: String,
    pub kind: QKind,
    pub text: String,
    pub options: Vec<String>,
    pub type_option: Option<u8>,
    pub raw: Option<String>,
    pub status: QStatus,
    pub answer: Option<String>,
    pub asked_at: String,
    pub snooze_until: Option<String>,
    pub notified_at: Option<String>,
    /// Plans: when the decision reached the sous.
    pub decision_delivered_at: Option<String>,
    /// An `ask` that takes several options (`kitchen ask --multi`).
    pub multi: bool,
}

impl Question {
    /// The kind the pass draws it as: an `ask` looks like a dialog, or like a multi question
    /// when it takes several options.
    pub fn shown_as(&self) -> QKind {
        match self.kind {
            QKind::Ask if self.multi => QKind::Multi,
            QKind::Ask => QKind::Dialog,
            k => k,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewQuestion {
    pub tenant: String,
    pub agent_id: i64,
    pub kind: QKind,
    pub text: String,
    pub options: Vec<String>,
    pub type_option: Option<u8>,
    pub raw: Option<String>,
}

pub struct Ledger {
    conn: Connection,
}

/// The human's decision on a staffing plan.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// Approve these items (1-based `idx`); empty = all of them.
    Approve(Vec<u32>),
    /// Reject the whole plan, with an optional comment for the sous.
    Reject(Option<String>),
    /// Send it back for changes with a comment.
    Return(String),
}

/// One cook in a staffing plan. `approved` is `None` until the human decides.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanItem {
    pub id: i64,
    pub idx: u32,
    pub task_id: String,
    pub title: Option<String>,
    pub name: String,
    pub model: Option<String>,
    pub note: Option<String>,
    pub approved: Option<bool>,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Put the file in WAL mode. Switching needs an exclusive lock, and SQLite reports BUSY at
/// once (no busy handler) when another connection opens the file at the same moment, so
/// retry until `busy` has passed.
fn set_wal(conn: &Connection, busy: std::time::Duration) -> rusqlite::Result<()> {
    let deadline = std::time::Instant::now() + busy;
    loop {
        match conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0)) {
            Ok(_) => return Ok(()),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::DatabaseBusy
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Today's local date, `YYYY-MM-DD` (the key of `spend_days`).
pub fn local_day() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskRow {
    pub tenant: String,
    pub task_id: String,
    pub title: Option<String>,
    pub status: String,
    pub agent_id: Option<i64>,
    pub retro: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub cost_usd: Option<f64>,
    pub tokens: Option<i64>,
    pub ctx_peak_k: Option<i64>,
    /// The tracker number the cook was hired with (v15).
    pub r#ref: Option<String>,
    /// The cook's short for this task (v15).
    pub short: Option<String>,
    /// When the sous accepted the finished task (`kitchen accept`, v16); work on the cook's
    /// pane afterwards lifts it.
    pub accepted_at: Option<String>,
}

/// What `accept_task` found.
#[derive(Debug, Clone, PartialEq)]
pub enum Accept {
    Accepted {
        agent_id: Option<i64>,
    },
    NoTask,
    /// The task's newest row is not `done` (its status).
    NotDone(String),
}

/// A task a live hand-hired cook finished that its sous has not been told of yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub row: i64,
    pub tenant: String,
    pub task_id: String,
    pub title: Option<String>,
    pub status: String,
    pub name: String,
    pub pane_id: String,
    /// Paths of the task's recorded worktrees (ledger v13).
    pub worktrees: Vec<String>,
}

/// A `fix-<job>` task that ended and was not yet looked at for a verification run.
#[derive(Debug, Clone, PartialEq)]
pub struct FixEnded {
    pub row: i64,
    pub tenant: String,
    pub task_id: String,
    pub status: String,
    pub agent_id: Option<i64>,
}

const TASK_COLS: &str = "tenant, task_id, title, status, agent_id, retro, started_at, ended_at, cost_usd, tokens, ctx_peak_k, ref, short, accepted_at";

fn task_row(r: &rusqlite::Row) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        tenant: r.get(0)?,
        task_id: r.get(1)?,
        title: r.get(2)?,
        status: r.get(3)?,
        agent_id: r.get(4)?,
        retro: r.get(5)?,
        started_at: r.get(6)?,
        ended_at: r.get(7)?,
        cost_usd: r.get(8)?,
        tokens: r.get(9)?,
        ctx_peak_k: r.get(10)?,
        r#ref: r.get(11)?,
        short: r.get(12)?,
        accepted_at: r.get(13)?,
    })
}

const AGENT_COLS: &str = "id, tenant, role, parent_id, pane_id, session_id, name, task_id, title, \
                          state, cost_usd, created_at, closed_at, tokens, ctx_k, ctx_peak_k, job, model, effort, kind, ctx_window";
const Q_COLS: &str = "q.id, q.tenant, q.agent_id, q.owner, q.kind, q.text, q.options_json, \
                      q.type_option, q.raw, q.status, q.answer, q.asked_at, q.snooze_until, \
                      q.notified_at, q.decision_delivered_at, q.multi";

/// The questions a pane's blocked state owns. Must match the `questions_one_open` index
/// predicate exactly (SQLite's upsert requires it).
const DIALOG: &str = "kind IN ('dialog', 'raw')";

/// A multi question is stored as kind `dialog` (it is the pane's one open dialog, and the
/// unique index knows no other kind) with this in `raw`.
const MULTI_RAW: &str = "multi-select";

fn agent_row(r: &rusqlite::Row) -> rusqlite::Result<Agent> {
    let role: String = r.get(2)?;
    Ok(Agent {
        id: r.get(0)?,
        tenant: r.get(1)?,
        role: Role::parse(&role).unwrap_or(Role::Cook),
        parent_id: r.get(3)?,
        pane_id: r.get(4)?,
        session_id: r.get(5)?,
        name: r.get(6)?,
        task_id: r.get(7)?,
        title: r.get(8)?,
        state: r.get(9)?,
        cost_usd: r.get(10)?,
        created_at: r.get(11)?,
        closed_at: r.get(12)?,
        tokens: r.get(13)?,
        ctx_k: r.get(14)?,
        ctx_peak_k: r.get(15)?,
        job: r.get(16)?,
        model: r.get(17)?,
        effort: r.get(18)?,
        kind: r.get(19)?,
        ctx_window: r.get(20)?,
    })
}

fn question_row(r: &rusqlite::Row) -> rusqlite::Result<Question> {
    let kind: String = r.get(4)?;
    let options: String = r.get(6)?;
    let status: String = r.get(9)?;
    let type_option: Option<i64> = r.get(7)?;
    let raw: Option<String> = r.get(8)?;
    Ok(Question {
        id: r.get(0)?,
        tenant: r.get(1)?,
        agent_id: r.get(2)?,
        owner: r.get(3)?,
        kind: match kind.as_str() {
            "dialog" if raw.as_deref() == Some(MULTI_RAW) => QKind::Multi,
            "dialog" => QKind::Dialog,
            "plan" => QKind::Plan,
            "check" => QKind::Check,
            "proposal" => QKind::Proposal,
            "ask" => QKind::Ask,
            _ => QKind::Raw,
        },
        text: r.get(5)?,
        options: serde_json::from_str(&options).unwrap_or_default(),
        type_option: type_option.map(|v| v as u8),
        raw: raw.filter(|r| r != MULTI_RAW),
        status: match status.as_str() {
            "open" => QStatus::Open,
            "delivery_failed" => QStatus::DeliveryFailed,
            "answered" => QStatus::Answered,
            _ => QStatus::Closed,
        },
        answer: r.get(10)?,
        asked_at: r.get(11)?,
        snooze_until: r.get(12)?,
        notified_at: r.get(13)?,
        decision_delivered_at: r.get(14)?,
        multi: r.get::<_, i64>(15)? != 0,
    })
}

impl Ledger {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        Self::open_with_timeout(path, std::time::Duration::from_secs(5))
    }

    /// Open with a custom lock wait (hooks use a short one so they never stall an agent).
    pub fn open_with_timeout(path: &Path, busy: std::time::Duration) -> anyhow::Result<Self> {
        use anyhow::Context;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(busy)?;
        set_wal(&conn, busy).context("switching the ledger to WAL")?;
        migrate::migrate(&conn).context("migrating the ledger")?;
        Ok(Self { conn })
    }

    pub fn open_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> anyhow::Result<Self> {
        migrate::migrate(&conn)?;
        Ok(Self { conn })
    }

    /// Run `f` in one `BEGIN IMMEDIATE` transaction: committed if it returns Ok, rolled
    /// back otherwise. Not reentrant: `f` must not call `immediate` again.
    pub fn immediate<T>(&self, f: impl FnOnce(&Ledger) -> anyhow::Result<T>) -> anyhow::Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Mirror the configured tenants (priority, autonomy) so processes without the config
    /// (the bus) can read them.
    pub fn sync_tenants(
        &self,
        tenants: &[Tenant],
        defaults: &crate::config::Defaults,
    ) -> anyhow::Result<()> {
        for t in tenants {
            self.conn.execute(
                "INSERT INTO tenants(id, priority, autonomy) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET priority = excluded.priority, autonomy = excluded.autonomy",
                params![t.id, t.priority, t.autonomy(defaults).as_str()],
            )?;
        }
        Ok(())
    }

    /// Autonomy now: the runtime override, else the mirrored config, else `command`.
    pub fn autonomy_of(&self, tenant: &str) -> anyhow::Result<crate::config::Autonomy> {
        if let Some(a) = self.autonomy_override(tenant)? {
            return Ok(a);
        }
        let s: Option<String> = self
            .conn
            .query_row(
                "SELECT autonomy FROM tenants WHERE id = ?1",
                [tenant],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(s.and_then(|s| s.parse().ok())
            .unwrap_or(crate::config::Autonomy::Command))
    }

    pub fn has_open_plan(&self, tenant: &str) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM questions WHERE tenant = ?1 AND kind = 'plan' AND status = 'open'",
            [tenant],
            |r| r.get::<_, i64>(0),
        )? > 0)
    }

    // ----- agents -----

    /// Insert a live agent, or return the live agent already bound to this pane.
    pub fn register_agent(&self, a: NewAgent) -> anyhow::Result<i64> {
        if let Some(existing) = self.agent_by_pane(&a.pane_id)? {
            return Ok(existing.id);
        }
        let role = a.role.unwrap_or(Role::Cook);
        self.conn.execute(
            "INSERT INTO agents(tenant, role, parent_id, pane_id, session_id, name, task_id, title, created_at, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                a.tenant, role.as_str(), a.parent_id, a.pane_id, a.session_id, a.name, a.task_id,
                a.title, now(), a.kind.as_deref().unwrap_or("claude")
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn agent_by_pane(&self, pane_id: &str) -> anyhow::Result<Option<Agent>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {AGENT_COLS} FROM agents WHERE pane_id = ?1 AND closed_at IS NULL"
                ),
                [pane_id],
                agent_row,
            )
            .optional()?)
    }

    pub fn agent(&self, id: i64) -> anyhow::Result<Option<Agent>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {AGENT_COLS} FROM agents WHERE id = ?1"),
                [id],
                agent_row,
            )
            .optional()?)
    }

    /// The live agent whose Claude session is `session_id`, if any.
    pub fn live_agent_by_session(&self, session_id: &str) -> anyhow::Result<Option<Agent>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {AGENT_COLS} FROM agents WHERE session_id = ?1 AND closed_at IS NULL"
                ),
                [session_id],
                agent_row,
            )
            .optional()?)
    }

    pub fn live_agents(&self) -> anyhow::Result<Vec<Agent>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {AGENT_COLS} FROM agents WHERE closed_at IS NULL ORDER BY id"
        ))?;
        let rows = st
            .query_map([], agent_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Live agents that own a real Herdr pane: not commis, and not a cook whose `spawn` has
    /// not bound its pane yet (placeholder `starting:…`).
    pub fn pane_agents(&self) -> anyhow::Result<Vec<Agent>> {
        Ok(self
            .live_agents()?
            .into_iter()
            .filter(|a| a.role != Role::Commis && !a.pane_id.starts_with("starting:"))
            .collect())
    }

    pub fn sous_of(&self, tenant: &str) -> anyhow::Result<Option<Agent>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {AGENT_COLS} FROM agents
                     WHERE role = 'sous' AND tenant = ?1 AND closed_at IS NULL ORDER BY id DESC"
                ),
                [tenant],
                agent_row,
            )
            .optional()?)
    }

    pub fn chef(&self) -> anyhow::Result<Option<Agent>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {AGENT_COLS} FROM agents WHERE role = 'chef' AND closed_at IS NULL ORDER BY id DESC"
                ),
                [],
                agent_row,
            )
            .optional()?)
    }

    pub fn set_state(&self, id: i64, state: &str) -> anyhow::Result<()> {
        // `rest_since`: idle and done are one rest (done turns idle once looked at).
        self.conn.execute(
            "UPDATE agents SET state = ?2,
                 rest_since = CASE WHEN ?2 IN ('idle', 'done') THEN COALESCE(rest_since, ?3) END,
                 rest_told_at = CASE WHEN ?2 IN ('idle', 'done') THEN rest_told_at END
             WHERE id = ?1",
            params![id, state, now()],
        )?;
        Ok(())
    }

    pub fn set_session(&self, id: i64, session_id: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET session_id = ?2 WHERE id = ?1",
            params![id, session_id],
        )?;
        Ok(())
    }

    pub fn set_cost(&self, id: i64, usd: f64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET cost_usd = ?2 WHERE id = ?1",
            params![id, usd],
        )?;
        Ok(())
    }

    /// Set a cost kitchen estimated from `total_tokens`. The agent's first known cost covers
    /// its whole session: what the tokens before `day` (or before its adoption) cost goes to
    /// the day's baseline, by their share, so today is not billed for the past.
    pub fn set_estimated_cost(
        &self,
        id: i64,
        day: &str,
        usd: f64,
        total_tokens: u64,
    ) -> anyhow::Result<()> {
        self.atomic(|| {
            self.conn.execute(
                "UPDATE spend_days SET cost_start = ?3 * MIN(1.0, COALESCE(tokens_start, 0) / ?4)
                 WHERE agent_id = ?1 AND day = ?2
                   AND (SELECT cost_usd FROM agents WHERE id = ?1) = 0",
                params![id, day, usd, total_tokens.max(1) as f64],
            )?;
            self.set_cost(id, usd)
        })
    }

    /// Run `f` as one unit: a savepoint, so it nests inside a caller's transaction.
    pub(crate) fn atomic<T>(&self, f: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
        self.conn.execute_batch("SAVEPOINT ledger_atomic")?;
        match f() {
            Ok(v) => {
                self.conn.execute_batch("RELEASE ledger_atomic")?;
                Ok(v)
            }
            Err(e) => {
                self.conn
                    .execute_batch("ROLLBACK TO ledger_atomic; RELEASE ledger_atomic")?;
                Err(e)
            }
        }
    }

    /// Its open `ask`s close with it (nobody to answer to); an answer already on its way comes
    /// back on the pass through the bus.
    pub fn close_agent(&self, id: i64, reason: &str) -> anyhow::Result<()> {
        self.atomic(|| {
            self.conn.execute(
                "UPDATE agents SET closed_at = ?2, close_reason = ?3 WHERE id = ?1 AND closed_at IS NULL",
                params![id, now(), reason],
            )?;
            self.conn.execute(
                "UPDATE questions SET status = 'closed', closed_reason = 'agent closed'
                 WHERE agent_id = ?1 AND kind = 'ask' AND status = 'open'",
                [id],
            )?;
            Ok(())
        })
    }

    fn commis_pane(cook: &Agent, key: &str) -> String {
        format!("commis:{}:{key}", cook.pane_id)
    }

    fn commis_row(&self, pane: &str) -> anyhow::Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM agents WHERE pane_id = ?1 ORDER BY id DESC",
                [pane],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// A subagent of `cook` started; one row per (cook, hook agent id), even if repeated.
    pub fn commis_start(&self, cook: &Agent, key: &str, name: &str) -> anyhow::Result<i64> {
        let pane = Self::commis_pane(cook, key);
        self.immediate(|l| {
            if let Some(id) = l.commis_row(&pane)? {
                return Ok(id);
            }
            l.register_agent(NewAgent {
                tenant: cook.tenant.clone(),
                role: Some(Role::Commis),
                parent_id: Some(cook.id),
                pane_id: pane.clone(),
                name: name.into(),
                task_id: cook.task_id.clone(),
                ..Default::default()
            })
        })
    }

    /// A subagent of `cook` stopped: record its tokens and close it. A Stop without a
    /// Start (hook missed or reordered) inserts the row closed.
    pub fn commis_stop(
        &self,
        cook: &Agent,
        key: &str,
        name: &str,
        tokens: Option<u64>,
    ) -> anyhow::Result<()> {
        let pane = Self::commis_pane(cook, key);
        self.immediate(|l| {
            let id = match l.commis_row(&pane)? {
                Some(id) => id,
                None => l.register_agent(NewAgent {
                    tenant: cook.tenant.clone(),
                    role: Some(Role::Commis),
                    parent_id: Some(cook.id),
                    pane_id: pane.clone(),
                    name: name.into(),
                    task_id: cook.task_id.clone(),
                    ..Default::default()
                })?,
            };
            if let Some(t) = tokens {
                l.conn.execute(
                    "UPDATE agents SET tokens = ?2 WHERE id = ?1",
                    params![id, t as i64],
                )?;
            }
            l.close_agent(id, "done")
        })
    }

    /// Commis (live or finished) of the live cooks: shown under their cook on the board.
    pub fn commis_of_live_cooks(&self) -> anyhow::Result<Vec<Agent>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {AGENT_COLS} FROM agents WHERE role = 'commis' AND parent_id IN
                 (SELECT id FROM agents WHERE role = 'cook' AND closed_at IS NULL)
             ORDER BY id"
        ))?;
        let rows = st
            .query_map([], agent_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    #[cfg(test)]
    pub(crate) fn all_commis_for_test(&self) -> Vec<Agent> {
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT {AGENT_COLS} FROM agents WHERE role = 'commis'"
            ))
            .unwrap();
        st.query_map([], agent_row)
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// Close the live commis of a cook; returns how many.
    pub fn close_children(&self, parent_id: i64, reason: &str) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "UPDATE agents SET closed_at = ?2, close_reason = ?3
             WHERE parent_id = ?1 AND role = 'commis' AND closed_at IS NULL",
            params![parent_id, now(), reason],
        )?)
    }

    pub fn active_cooks(&self, tenant: &str) -> anyhow::Result<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM agents a
             WHERE a.tenant = ?1 AND a.role = 'cook' AND a.closed_at IS NULL
               AND (EXISTS (SELECT 1 FROM tasks t WHERE t.agent_id = a.id AND t.ended_at IS NULL)
                    OR NOT EXISTS (SELECT 1 FROM tasks t WHERE t.agent_id = a.id))",
            [tenant],
            |r| r.get(0),
        )?)
    }

    /// Runtime autonomy set from the TUI or `kitchen autonomy`; beats `kitchen.toml`.
    pub fn autonomy_override(
        &self,
        tenant: &str,
    ) -> anyhow::Result<Option<crate::config::Autonomy>> {
        let s: Option<String> = self
            .conn
            .query_row(
                "SELECT autonomy FROM tenant_overrides WHERE tenant = ?1",
                [tenant],
                |r| r.get(0),
            )
            .optional()?;
        s.map(|s| s.parse()).transpose()
    }

    pub fn set_autonomy_override(
        &self,
        tenant: &str,
        mode: crate::config::Autonomy,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO tenant_overrides(tenant, autonomy, set_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(tenant) DO UPDATE SET autonomy = excluded.autonomy, set_at = excluded.set_at",
            params![tenant, mode.as_str(), now()],
        )?;
        self.log_event(
            "autonomy_changed",
            &serde_json::json!({"tenant": tenant, "autonomy": mode.as_str()}),
        )
    }

    pub fn set_usage(
        &self,
        id: i64,
        tokens: u64,
        ctx_k: u32,
        ctx_peak_k: u32,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET tokens = ?2, ctx_k = ?3, ctx_peak_k = ?4 WHERE id = ?1",
            params![id, tokens as i64, ctx_k, ctx_peak_k],
        )?;
        Ok(())
    }

    /// The model and effort of the agent's newest turn (the bus writes them on a change).
    pub fn set_model(&self, id: i64, model: &str, effort: Option<&str>) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET model = ?2, effort = ?3 WHERE id = ?1",
            params![id, model, effort],
        )?;
        Ok(())
    }

    /// The agent's kind, once its launch resolved it (a cook's row is reserved before).
    pub fn set_kind(&self, id: i64, kind: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET kind = ?2 WHERE id = ?1",
            params![id, kind],
        )?;
        Ok(())
    }

    /// The context window the agent's transcript reports (tokens), `None` when it reports none.
    pub fn set_ctx_window(&self, id: i64, window: Option<i64>) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET ctx_window = ?2 WHERE id = ?1",
            params![id, window],
        )?;
        Ok(())
    }

    /// Record the agent's cumulative cost and tokens at the start of `day` (local
    /// `YYYY-MM-DD`), once. An agent created that day starts from zero.
    pub fn ensure_spend_baseline(&self, agent_id: i64, day: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO spend_days(agent_id, day, cost_start, tokens_start)
             SELECT id, ?2,
                    CASE WHEN date(created_at, 'localtime') = ?2 THEN 0 ELSE cost_usd END,
                    CASE WHEN date(created_at, 'localtime') = ?2 THEN 0 ELSE tokens END
             FROM agents WHERE id = ?1",
            params![agent_id, day],
        )?;
        Ok(())
    }

    /// Set the agent's baseline for `day` outright: an adopted session counts only what it
    /// spends after the adoption.
    pub fn set_spend_baseline(
        &self,
        agent_id: i64,
        day: &str,
        cost_start: f64,
        tokens_start: i64,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO spend_days(agent_id, day, cost_start, tokens_start) VALUES (?1, ?2, ?3, ?4)",
            params![agent_id, day, cost_start, tokens_start],
        )?;
        Ok(())
    }

    /// Today's spend of a tenant: per agent, current minus its baseline for `day`; agents
    /// created that day without a baseline count in full. `None` when nothing is known.
    pub fn spend_today(&self, tenant: &str, day: &str) -> anyhow::Result<Option<f64>> {
        self.today(
            tenant,
            day,
            // A restarted session starts its counters over: never count below zero.
            "MAX(a.cost_usd - COALESCE(s.cost_start, 0), 0)",
            // An agent other than Claude with no cost has an unknown one, not zero.
            "CASE WHEN a.kind <> 'claude' AND a.cost_usd = 0 THEN NULL
             ELSE COALESCE(s.cost_start, CASE WHEN date(a.created_at, 'localtime') = ?2 THEN a.cost_usd END) END",
        )
    }

    pub fn tokens_today(&self, tenant: &str, day: &str) -> anyhow::Result<Option<i64>> {
        Ok(self
            .today(
                tenant,
                day,
                "MAX(a.tokens - COALESCE(s.tokens_start, 0), 0)",
                "a.tokens",
            )?
            .map(|v| v as i64))
    }

    fn today(
        &self,
        tenant: &str,
        day: &str,
        delta: &str,
        known: &str,
    ) -> anyhow::Result<Option<f64>> {
        let (n, sum): (i64, Option<f64>) = self.conn.query_row(
            &format!(
                "SELECT COUNT(*), SUM({delta}) FROM agents a
                 LEFT JOIN spend_days s ON s.agent_id = a.id AND s.day = ?2
                 WHERE a.tenant = ?1 AND {known} IS NOT NULL
                   AND (s.agent_id IS NOT NULL OR date(a.created_at, 'localtime') = ?2)"
            ),
            params![tenant, day],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(if n == 0 {
            None
        } else {
            Some(sum.unwrap_or(0.0))
        })
    }

    #[cfg(test)]
    pub(crate) fn backdate_for_test(&self, id: i64) {
        let y = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
        self.conn
            .execute(
                "UPDATE agents SET created_at = ?2 WHERE id = ?1",
                params![id, y],
            )
            .unwrap();
    }

    // ----- questions -----

    /// File a question; if the agent already has one open, return that one.
    pub fn open_question(&self, q: NewQuestion) -> anyhow::Result<i64> {
        self.insert_question(&q)
    }

    /// Atomic insert-or-get: the partial unique index on open questions makes a
    /// concurrent second insert a no-op, then the existing id is returned.
    pub(crate) fn insert_question(&self, q: &NewQuestion) -> anyhow::Result<i64> {
        if q.kind == QKind::Plan {
            anyhow::bail!("plans are filed with `kitchen plan submit`");
        }
        if q.kind == QKind::Proposal {
            anyhow::bail!("proposals are filed with `kitchen propose`");
        }
        self.conn.execute(
            &format!(
                "INSERT INTO questions(tenant, agent_id, kind, text, options_json, type_option, raw, asked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(agent_id) WHERE status IN ('open', 'delivery_failed') AND {DIALOG}
                 DO NOTHING"
            ),
            params![
                q.tenant,
                q.agent_id,
                if q.kind == QKind::Multi { QKind::Dialog.as_str() } else { q.kind.as_str() },
                q.text,
                serde_json::to_string(&q.options)?,
                q.type_option,
                if q.kind == QKind::Multi { Some(MULTI_RAW) } else { q.raw.as_deref() },
                now()
            ],
        )?;
        Ok(self.conn.query_row(
            &format!(
                "SELECT id FROM questions
                 WHERE agent_id = ?1 AND status IN ('open', 'delivery_failed') AND {DIALOG}"
            ),
            [q.agent_id],
            |r| r.get(0),
        )?)
    }

    /// The agent's open question whose screen was not read as a dialog.
    pub fn open_raw_question(&self, agent_id: i64) -> anyhow::Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM questions
                 WHERE agent_id = ?1 AND status IN ('open', 'delivery_failed') AND kind = 'raw'",
                [agent_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The agent's open question that was read from a dialog on its screen.
    pub fn open_dialog_question(&self, agent_id: i64) -> anyhow::Result<Option<Question>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {Q_COLS} FROM questions q
                     WHERE q.agent_id = ?1 AND q.status IN ('open', 'delivery_failed')
                       AND q.kind = 'dialog'"
                ),
                [agent_id],
                question_row,
            )
            .optional()?)
    }

    /// Close a question whose dialog left the screen. False when it is not open any more: an
    /// answer claimed it meanwhile, and whoever sends that answer reads the screen.
    pub fn close_if_open(&self, id: i64, reason: &str) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE questions SET status = 'closed', closed_reason = ?2
             WHERE id = ?1 AND status IN ('open', 'delivery_failed')",
            params![id, reason],
        )? > 0)
    }

    /// A raw question's screen shows a dialog now: the same question (its age, owner and
    /// snooze kept) gets the dialog's text and options.
    pub fn requestion(&self, id: i64, q: &NewQuestion) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET kind = ?2, text = ?3, options_json = ?4, type_option = ?5, raw = ?6
             WHERE id = ?1 AND status IN ('open', 'delivery_failed') AND kind = 'raw'",
            params![
                id,
                if q.kind == QKind::Multi { QKind::Dialog.as_str() } else { q.kind.as_str() },
                q.text,
                serde_json::to_string(&q.options)?,
                q.type_option,
                if q.kind == QKind::Multi { Some(MULTI_RAW) } else { q.raw.as_deref() },
            ],
        )?;
        Ok(())
    }

    /// Whether the agent's blocked screen is already on the pass (plans do not count).
    pub fn has_open_question(&self, agent_id: i64) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM questions
                 WHERE agent_id = ?1 AND status IN ('open', 'delivery_failed', 'answered') AND {DIALOG}"
            ),
            [agent_id],
            |r| r.get::<_, i64>(0),
        )? > 0)
    }

    /// File a sous's proposal (`kitchen propose`) on the pass; `raw` is the proposal as JSON
    /// with its `task`. An open proposal of the same tenant and task is returned instead
    /// (`true`: filed now).
    pub fn open_proposal(&self, q: &NewQuestion, task: &str) -> anyhow::Result<(i64, bool)> {
        self.file_proposal(q, task, |_, _| Ok(()))
    }

    /// `open_proposal`, then `then` with the new question's id, in one transaction: a proposal
    /// the human's `allow = ["hire"]` answers is never seen open. Not run for one already open.
    pub fn file_proposal(
        &self,
        q: &NewQuestion,
        task: &str,
        then: impl FnOnce(&Ledger, i64) -> anyhow::Result<()>,
    ) -> anyhow::Result<(i64, bool)> {
        self.immediate(|l| {
            let open: Option<i64> = l
                .conn
                .query_row(
                    "SELECT id FROM questions
                     WHERE tenant = ?1 AND kind = 'proposal' AND status IN ('open', 'delivery_failed')
                       AND json_extract(raw, '$.task') = ?2",
                    params![q.tenant, task],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = open {
                return Ok((id, false));
            }
            l.conn.execute(
                "INSERT INTO questions(tenant, agent_id, kind, text, options_json, type_option, raw, asked_at)
                 VALUES (?1, ?2, 'proposal', ?3, ?4, ?5, ?6, ?7)",
                params![q.tenant, q.agent_id, q.text, serde_json::to_string(&q.options)?, q.type_option, q.raw, now()],
            )?;
            let id = l.conn.last_insert_rowid();
            then(l, id)?;
            Ok((id, true))
        })
    }

    /// Close every still-open dialog of an agent (it is no longer blocked). Answered ones
    /// also close, their delivery is confirmed. Plans are never touched.
    pub fn close_open_questions(&self, agent_id: i64, reason: &str) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            &format!(
                "UPDATE questions SET status = 'closed', closed_reason = ?2
                 WHERE agent_id = ?1 AND status IN ('open', 'delivery_failed', 'answered') AND {DIALOG}"
            ),
            params![agent_id, reason],
        )?)
    }

    fn queue(&self, filter: &str) -> anyhow::Result<Vec<Question>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {Q_COLS} FROM questions q LEFT JOIN tenants t ON t.id = q.tenant
             WHERE q.status IN ('open', 'delivery_failed') AND {filter}
             ORDER BY COALESCE(t.priority, 1000), q.asked_at, q.id"
        ))?;
        let rows = st
            .query_map([now()], question_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Questions waiting for the human: tenant priority, then age; snoozed ones hidden.
    pub fn human_queue(&self) -> anyhow::Result<Vec<Question>> {
        self.queue("q.owner = 'human' AND (q.snooze_until IS NULL OR q.snooze_until <= ?1)")
    }

    /// Questions delegated to a sous ("let sous decide").
    pub fn sous_queue(&self) -> anyhow::Result<Vec<Question>> {
        self.queue("q.owner = 'sous' AND ?1 IS NOT NULL")
    }

    /// Alias of `human_queue` for phase-1 callers.
    pub fn open_questions(&self) -> anyhow::Result<Vec<Question>> {
        self.human_queue()
    }

    pub fn snoozed_count(&self) -> anyhow::Result<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM questions
             WHERE status IN ('open', 'delivery_failed') AND owner = 'human' AND snooze_until > ?1",
            [now()],
            |r| r.get(0),
        )?)
    }

    pub fn question(&self, id: i64) -> anyhow::Result<Option<Question>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {Q_COLS} FROM questions q WHERE q.id = ?1"),
                [id],
                question_row,
            )
            .optional()?)
    }

    /// Open human questions not yet notified (and not snoozed): the bus notifies these.
    pub fn to_notify(&self) -> anyhow::Result<Vec<Question>> {
        Ok(self
            .human_queue()?
            .into_iter()
            .filter(|q| q.notified_at.is_none())
            .collect())
    }

    pub fn mark_notified(&self, qid: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET notified_at = ?2 WHERE id = ?1",
            params![qid, now()],
        )?;
        Ok(())
    }

    /// Open human questions whose snooze has passed: clear the snooze and mark them for a
    /// new notification. Returns how many woke.
    pub fn wake_snoozed(&self) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "UPDATE questions SET snooze_until = NULL, notified_at = NULL
             WHERE status IN ('open', 'delivery_failed') AND owner = 'human' AND snooze_until <= ?1",
            [now()],
        )?)
    }

    /// Per-tenant counts of the human queue (not snoozed) and the sous queue.
    pub fn pass_counts(&self) -> anyhow::Result<PassCounts> {
        let count = |rows: Vec<Question>| {
            let mut m = BTreeMap::new();
            for q in rows {
                *m.entry(q.tenant).or_insert(0) += 1;
            }
            m
        };
        Ok(PassCounts {
            human: count(self.human_queue()?),
            sous: count(self.sous_queue()?),
        })
    }

    pub fn mark_answered(&self, id: i64, answer: &str) -> anyhow::Result<()> {
        let n = self.conn.execute(
            "UPDATE questions SET status = 'answered', answer = ?2, answered_at = ?3
             WHERE id = ?1 AND status IN ('open', 'delivery_failed')",
            params![id, answer, now()],
        )?;
        if n == 0 {
            anyhow::bail!("question already closed: #{id}");
        }
        Ok(())
    }

    /// Questions delegated to a tenant's sous go back to the human (the sous is gone).
    pub fn return_delegated(&self, tenant: &str) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "UPDATE questions SET owner = 'human', notified_at = NULL
             WHERE tenant = ?1 AND owner = 'sous' AND status IN ('open', 'delivery_failed')",
            [tenant],
        )?)
    }

    /// An answer recorded more than `secs` ago while the agent still waits never arrived
    /// (the sender died between claiming and confirming): put it back on the pass.
    pub fn revive_stale_answers(&self, agent_id: i64, secs: i64) -> anyhow::Result<usize> {
        let before = (chrono::Utc::now() - chrono::Duration::seconds(secs)).to_rfc3339();
        Ok(self.conn.execute(
            &format!(
                "UPDATE questions SET status = 'delivery_failed'
                 WHERE agent_id = ?1 AND status = 'answered' AND answered_at < ?2 AND {DIALOG}"
            ),
            params![agent_id, before],
        )?)
    }

    /// The agent's answered pane question older than `secs`, if any (the newest one).
    pub fn stale_answer(&self, agent_id: i64, secs: i64) -> anyhow::Result<Option<Question>> {
        let before = (chrono::Utc::now() - chrono::Duration::seconds(secs)).to_rfc3339();
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {Q_COLS} FROM questions q
                     WHERE q.agent_id = ?1 AND q.status = 'answered' AND q.answered_at < ?2 AND q.{DIALOG}
                     ORDER BY q.id DESC LIMIT 1"
                ),
                params![agent_id, before],
                question_row,
            )
            .optional()?)
    }

    /// Close one answered question: the agent moved on to its next question.
    pub fn close_answered(&self, id: i64, reason: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET status = 'closed', closed_reason = ?2 WHERE id = ?1 AND status = 'answered'",
            params![id, reason],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn backdate_answer_for_test(&self, id: i64, secs: i64) {
        let t = (chrono::Utc::now() - chrono::Duration::seconds(secs)).to_rfc3339();
        self.conn
            .execute(
                "UPDATE questions SET answered_at = ?2 WHERE id = ?1",
                params![id, t],
            )
            .unwrap();
    }

    pub fn mark_delivery_failed(&self, id: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET status = 'delivery_failed' WHERE id = ?1 AND status = 'answered'",
            [id],
        )?;
        Ok(())
    }

    pub fn snooze(&self, id: i64, minutes: i64) -> anyhow::Result<()> {
        let until = (chrono::Utc::now() + chrono::Duration::minutes(minutes)).to_rfc3339();
        self.conn.execute(
            "UPDATE questions SET snooze_until = ?2 WHERE id = ?1",
            params![id, until],
        )?;
        Ok(())
    }

    pub fn set_owner(&self, id: i64, owner: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET owner = ?2 WHERE id = ?1",
            params![id, owner],
        )?;
        Ok(())
    }

    // ----- staffing plans -----

    /// File a plan question with its items, closing the tenant's open plan (superseded).
    /// Returns the new question id and the replaced one.
    pub fn submit_plan(
        &self,
        tenant: &str,
        sous_id: i64,
        items: &[crate::plan::PlanItemIn],
    ) -> anyhow::Result<(i64, Option<i64>)> {
        self.immediate(|l| {
            let old: Option<i64> = l
                .conn
                .query_row(
                    "SELECT id FROM questions WHERE tenant = ?1 AND kind = 'plan' AND status = 'open'",
                    [tenant],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(old) = old {
                l.conn.execute(
                    "UPDATE questions SET status = 'closed', closed_reason = 'superseded' WHERE id = ?1",
                    [old],
                )?;
            }
            l.conn.execute(
                "INSERT INTO questions(tenant, agent_id, kind, text, asked_at)
                 VALUES (?1, ?2, 'plan', ?3, ?4)",
                params![tenant, sous_id, format!("staffing plan · {} items", items.len()), now()],
            )?;
            let qid = l.conn.last_insert_rowid();
            for (i, it) in items.iter().enumerate() {
                l.conn.execute(
                    "INSERT INTO plan_items(question_id, idx, task_id, title, name, model, note)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![qid, i as i64 + 1, it.task, it.title, it.name, it.model, it.note],
                )?;
            }
            Ok((qid, old))
        })
    }

    /// Record the human's decision on an open plan, in one transaction. Approve writes one
    /// `plan` assignment per approved item (unique per item). Refused unless the plan is
    /// still open: a superseded or already decided plan cannot be decided again.
    pub fn decide_plan(&self, qid: i64, d: &Decision) -> anyhow::Result<()> {
        self.immediate(|l| {
            let q = l.question(qid)?.filter(|q| q.kind == QKind::Plan).ok_or_else(|| anyhow::anyhow!("no plan #{qid}"))?;
            if q.status != QStatus::Open {
                if l.close_reason(qid)?.as_deref() == Some("superseded") {
                    anyhow::bail!("plan #{qid} was replaced by a newer one; reload");
                }
                anyhow::bail!("plan #{qid} was already decided");
            }
            let items = l.plan_items(qid)?;
            match d {
                Decision::Approve(sel) => {
                    if let Some(bad) = sel.iter().find(|n| **n == 0 || **n as usize > items.len()) {
                        anyhow::bail!("item {bad} out of range 1..={}", items.len());
                    }
                    let mut n = 0;
                    for it in &items {
                        let ok = sel.is_empty() || sel.contains(&it.idx);
                        l.conn.execute("UPDATE plan_items SET approved = ?2 WHERE id = ?1", params![it.id, ok])?;
                        if ok {
                            n += 1;
                            l.conn.execute(
                                "INSERT INTO assignments(tenant, task_id, source, created_at, plan_item_id)
                                 VALUES (?1, ?2, 'plan', ?3, ?4)",
                                params![q.tenant, it.task_id, now(), it.id],
                            )?;
                        }
                    }
                    l.conn.execute(
                        "UPDATE questions SET status = 'answered', answer = ?2, answered_at = ?3 WHERE id = ?1",
                        params![qid, format!("approved {n} of {}", items.len()), now()],
                    )?;
                }
                Decision::Reject(comment) => {
                    l.conn.execute("UPDATE plan_items SET approved = 0 WHERE question_id = ?1", [qid])?;
                    l.close_decided(qid, "rejected", comment.as_deref())?;
                }
                Decision::Return(comment) => l.close_decided(qid, "returned", Some(comment))?,
            }
            Ok(())
        })
    }

    fn close_decided(&self, qid: i64, reason: &str, comment: Option<&str>) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET status = 'closed', closed_reason = ?2, answer = ?3, answered_at = ?4
             WHERE id = ?1",
            params![qid, reason, comment, now()],
        )?;
        Ok(())
    }

    pub fn close_reason(&self, qid: i64) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT closed_reason FROM questions WHERE id = ?1",
                [qid],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    pub fn mark_decision_delivered(&self, qid: i64) -> anyhow::Result<()> {
        self.claim_decision_delivery(qid).map(|_| ())
    }

    /// Take the right to send a plan decision; false when someone already did.
    pub fn claim_decision_delivery(&self, qid: i64) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE questions SET decision_delivered_at = ?2 WHERE id = ?1 AND decision_delivered_at IS NULL",
            params![qid, now()],
        )? > 0)
    }

    pub fn release_decision_delivery(&self, qid: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET decision_delivered_at = NULL WHERE id = ?1",
            [qid],
        )?;
        Ok(())
    }

    /// Decided plans whose decision has not reached the sous yet.
    pub fn undelivered_plans(&self) -> anyhow::Result<Vec<Question>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {Q_COLS} FROM questions q
             WHERE q.kind = 'plan' AND q.status IN ('answered', 'closed')
               AND COALESCE(q.closed_reason, '') != 'superseded' AND q.decision_delivered_at IS NULL
             ORDER BY q.id"
        ))?;
        let rows = st
            .query_map([], question_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn plan_items(&self, qid: i64) -> anyhow::Result<Vec<PlanItem>> {
        let mut st = self.conn.prepare(
            "SELECT id, idx, task_id, title, name, model, note, approved FROM plan_items
             WHERE question_id = ?1 ORDER BY idx",
        )?;
        let rows = st
            .query_map([qid], |r| {
                Ok(PlanItem {
                    id: r.get(0)?,
                    idx: r.get(1)?,
                    task_id: r.get(2)?,
                    title: r.get(3)?,
                    name: r.get(4)?,
                    model: r.get(5)?,
                    note: r.get(6)?,
                    approved: r.get::<_, Option<i64>>(7)?.map(|v| v != 0),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ----- assignments, tasks, retros -----

    pub fn add_assignment(&self, tenant: &str, task_id: &str, source: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO assignments(tenant, task_id, source, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![tenant, task_id, source, now()],
        )?;
        Ok(())
    }

    /// The next intake id of `tenant`: one more than its highest `intake-N` in assignments
    /// and tasks (spec 2026-12-12-kitchen-intake).
    pub fn next_intake(&self, tenant: &str) -> anyhow::Result<String> {
        let mut st = self.conn.prepare(
            "SELECT task_id FROM assignments WHERE tenant = ?1 AND task_id LIKE 'intake-%'
             UNION SELECT task_id FROM tasks WHERE tenant = ?1 AND task_id LIKE 'intake-%'",
        )?;
        let ids = st
            .query_map(params![tenant], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let max = ids
            .iter()
            .filter(|id| crate::intake::is_intake(id))
            .filter_map(|id| id[crate::intake::PREFIX.len()..].parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        Ok(format!("{}{}", crate::intake::PREFIX, max + 1))
    }

    /// A `human` assignment that hands over session `session_id` as cook `cook_name`.
    pub fn add_session_assignment(
        &self,
        tenant: &str,
        task_id: &str,
        session_id: &str,
        session_kind: &str,
        cook_name: &str,
        cwd: &Path,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO assignments(tenant, task_id, source, created_at, session_id, cook_name, cwd, session_kind)
             VALUES (?1, ?2, 'human', ?3, ?4, ?5, ?6, ?7)",
            params![tenant, task_id, now(), session_id, cook_name, cwd.to_string_lossy(), session_kind],
        )?;
        Ok(())
    }

    /// The oldest unconsumed assignment of the task that carries a session.
    pub fn session_assignment(
        &self,
        tenant: &str,
        task_id: &str,
    ) -> anyhow::Result<Option<SessionAssignment>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, tenant, task_id, session_id, cook_name, cwd, COALESCE(session_kind, 'claude') FROM assignments
                 WHERE tenant = ?1 AND task_id = ?2 AND consumed_by IS NULL AND session_id IS NOT NULL
                 ORDER BY id LIMIT 1",
                params![tenant, task_id],
                |r| {
                    Ok(SessionAssignment {
                        id: r.get(0)?,
                        tenant: r.get(1)?,
                        task_id: r.get(2)?,
                        session_id: r.get(3)?,
                        cook_name: r.get(4)?,
                        cwd: std::path::PathBuf::from(r.get::<_, String>(5)?),
                        kind: r.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    /// The unconsumed assignment that already hands over `session_id`, if any: `(tenant, task)`.
    pub fn pending_session(&self, session_id: &str) -> anyhow::Result<Option<(String, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT tenant, task_id FROM assignments WHERE session_id = ?1 AND consumed_by IS NULL
                 ORDER BY id LIMIT 1",
                [session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Consume exactly assignment `id` if it is still unconsumed.
    pub fn reserve_assignment_id(&self, id: i64, agent_id: i64) -> anyhow::Result<bool> {
        let n = self.conn.execute(
            "UPDATE assignments SET consumed_by = ?2 WHERE id = ?1 AND consumed_by IS NULL",
            params![id, agent_id],
        )?;
        Ok(n > 0)
    }

    /// Remove the task's unconsumed assignments (the sous declined it); how many.
    pub fn drop_assignments(&self, tenant: &str, task_id: &str) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM assignments WHERE tenant = ?1 AND task_id = ?2 AND consumed_by IS NULL",
            params![tenant, task_id],
        )?)
    }

    /// Plain assignments only: a row carrying a session is staffed by `spawn --resume`.
    pub fn has_assignment(
        &self,
        tenant: &str,
        task_id: &str,
        source: &str,
    ) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM assignments
             WHERE tenant = ?1 AND task_id = ?2 AND source = ?3 AND consumed_by IS NULL
               AND session_id IS NULL",
            params![tenant, task_id, source],
            |r| r.get::<_, i64>(0),
        )? > 0)
    }

    /// Consume the oldest unconsumed assignment of exactly `source`; false when none.
    pub fn reserve_assignment(
        &self,
        tenant: &str,
        task_id: &str,
        source: &str,
        agent_id: i64,
    ) -> anyhow::Result<bool> {
        let n = self.conn.execute(
            "UPDATE assignments SET consumed_by = ?4 WHERE id = (
                 SELECT id FROM assignments
                 WHERE tenant = ?1 AND task_id = ?2 AND source = ?3 AND consumed_by IS NULL
                   AND session_id IS NULL
                 ORDER BY id LIMIT 1)",
            params![tenant, task_id, source, agent_id],
        )?;
        Ok(n > 0)
    }

    /// The plan item behind the assignment this agent consumed, if any.
    pub fn reserved_plan_item(&self, agent_id: i64) -> anyhow::Result<Option<PlanItem>> {
        self.plan_item_where(agent_id, None)
    }

    /// The plan item `agent_id` consumed for `task_id` (a cook may have consumed several).
    pub fn reserved_plan_item_for(
        &self,
        agent_id: i64,
        task_id: &str,
    ) -> anyhow::Result<Option<PlanItem>> {
        self.plan_item_where(agent_id, Some(task_id))
    }

    fn plan_item_where(
        &self,
        agent_id: i64,
        task_id: Option<&str>,
    ) -> anyhow::Result<Option<PlanItem>> {
        let qid: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT p.question_id, p.id FROM assignments a JOIN plan_items p ON p.id = a.plan_item_id
                 WHERE a.consumed_by = ?1 AND (?2 IS NULL OR a.task_id = ?2) ORDER BY a.id DESC",
                params![agent_id, task_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match qid {
            Some((q, item)) => self.plan_items(q)?.into_iter().find(|i| i.id == item),
            None => None,
        })
    }

    pub fn set_pane(&self, agent_id: i64, pane_id: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET pane_id = ?2 WHERE id = ?1",
            params![agent_id, pane_id],
        )?;
        Ok(())
    }

    /// Release spawn reservations older than `secs` whose pane was never bound: the
    /// spawning process died between reserving and launching. Returns how many.
    pub fn reap_abandoned_spawns(&self, secs: i64) -> anyhow::Result<usize> {
        let before = (chrono::Utc::now() - chrono::Duration::seconds(secs)).to_rfc3339();
        let mut st = self.conn.prepare(
            "SELECT id FROM agents
             WHERE state = 'starting' AND pane_id LIKE 'starting:%' AND closed_at IS NULL AND created_at < ?1",
        )?;
        let ids: Vec<i64> = st
            .query_map([before], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in &ids {
            self.delete_starting_agent(*id)?;
        }
        Ok(ids.len())
    }

    /// Undo a spawn reservation: delete a cook still in state `starting`, its task row,
    /// and release the assignment it consumed. No-op for any other agent.
    pub fn delete_starting_agent(&self, agent_id: i64) -> anyhow::Result<()> {
        self.immediate(|l| {
            let starting: bool = l
                .conn
                .query_row("SELECT state = 'starting' FROM agents WHERE id = ?1", [agent_id], |r| r.get(0))
                .optional()?
                .unwrap_or(false);
            if starting {
                l.conn.execute("UPDATE assignments SET consumed_by = NULL WHERE consumed_by = ?1", [agent_id])?;
                l.conn.execute("DELETE FROM steps WHERE task_row IN (SELECT id FROM tasks WHERE agent_id = ?1)", [agent_id])?;
                l.conn.execute("DELETE FROM tasks WHERE agent_id = ?1", [agent_id])?;
                // SQLite may reuse the id: the next agent must not inherit a baseline.
                l.conn.execute("DELETE FROM spend_days WHERE agent_id = ?1", [agent_id])?;
                l.conn.execute("DELETE FROM agents WHERE id = ?1", [agent_id])?;
            }
            Ok(())
        })
    }

    pub fn create_task(
        &self,
        tenant: &str,
        task_id: &str,
        title: &str,
        agent_id: i64,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO tasks(tenant, task_id, title, status, agent_id, started_at)
             VALUES (?1, ?2, ?3, 'in progress', ?4, ?5)",
            params![tenant, task_id, title, agent_id, now()],
        )?;
        // SQLite may reuse a deleted row's id: a new task starts without steps.
        self.conn.execute(
            "DELETE FROM steps WHERE task_row = ?1",
            [self.conn.last_insert_rowid()],
        )?;
        Ok(())
    }

    pub fn finish_task(
        &self,
        agent_id: i64,
        status: &str,
        ctx_peak_k: Option<u32>,
        tokens: Option<u64>,
        retro: &str,
    ) -> anyhow::Result<()> {
        let cost: f64 = self
            .conn
            .query_row(
                "SELECT cost_usd FROM agents WHERE id = ?1",
                [agent_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0.0);
        // A cook may carry several tasks in turn: this task gets what the earlier ones did not.
        let (cost_before, tokens_before) = self.ended_totals(agent_id)?;
        self.conn.execute(
            "UPDATE tasks SET status = ?2, ended_at = ?3, cost_usd = ?4, tokens = ?5, ctx_peak_k = ?6, retro = ?7
             WHERE agent_id = ?1 AND ended_at IS NULL",
            params![
                agent_id,
                status,
                now(),
                cost - cost_before,
                tokens.map(|t| t as i64 - tokens_before),
                ctx_peak_k,
                retro
            ],
        )?;
        Ok(())
    }

    /// The cook ran `kitchen done` again with no open task: its newest task is handed in anew
    /// (status, end, cost and tokens up to now), to be told to the sous and accepted again.
    /// False when the agent has no task.
    pub fn refinish_task(
        &self,
        agent_id: i64,
        status: &str,
        ctx_peak_k: Option<u32>,
        tokens: Option<u64>,
        retro: &str,
    ) -> anyhow::Result<bool> {
        let Some(row) = self
            .conn
            .query_row(
                "SELECT id FROM tasks WHERE agent_id = ?1 AND ended_at IS NOT NULL ORDER BY id DESC LIMIT 1",
                [agent_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        else {
            return Ok(false);
        };
        let cost: f64 = self.conn.query_row(
            "SELECT cost_usd FROM agents WHERE id = ?1",
            [agent_id],
            |r| r.get(0),
        )?;
        // The agent's other finished tasks keep what they recorded.
        let (cost_before, tokens_before): (f64, i64) = self.conn.query_row(
            "SELECT COALESCE(SUM(cost_usd), 0), COALESCE(SUM(tokens), 0) FROM tasks
             WHERE agent_id = ?1 AND ended_at IS NOT NULL AND id <> ?2",
            params![agent_id, row],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        self.conn.execute(
            "UPDATE tasks SET status = ?2, ended_at = ?3, cost_usd = ?4, tokens = COALESCE(?5, tokens),
                 ctx_peak_k = COALESCE(?6, ctx_peak_k), retro = ?7, accepted_at = NULL, reported_at = NULL,
                 keep = NULL, accept_reminded_at = NULL
             WHERE id = ?1",
            params![row, status, now(), cost - cost_before, tokens.map(|t| t as i64 - tokens_before), ctx_peak_k, retro],
        )?;
        Ok(true)
    }

    /// The sous accepts the tenant's newest `task_id`: done, checked, nothing left open.
    pub fn accept_task(&self, tenant: &str, task_id: &str) -> anyhow::Result<Accept> {
        let found: Option<(i64, String, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT id, status, agent_id FROM tasks WHERE tenant = ?1 AND task_id = ?2 ORDER BY id DESC LIMIT 1",
                params![tenant, task_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((row, status, agent_id)) = found else {
            return Ok(Accept::NoTask);
        };
        if status != "done" {
            return Ok(Accept::NotDone(status));
        }
        self.conn.execute(
            "UPDATE tasks SET accepted_at = ?2, keep = NULL WHERE id = ?1",
            params![row, now()],
        )?;
        Ok(Accept::Accepted { agent_id })
    }

    /// The cook's pane works again: an acceptance of its newest task no longer holds, and its
    /// sous is to be told of the task anew once the cook rests. True when one was lifted.
    pub fn lift_acceptance(&self, agent_id: i64) -> anyhow::Result<bool> {
        let n = self.conn.execute(
            "UPDATE tasks SET accepted_at = NULL, keep = NULL, reported_at = NULL,
                 accept_reminded_at = NULL
             WHERE id = (SELECT MAX(id) FROM tasks WHERE agent_id = ?1) AND accepted_at IS NOT NULL",
            [agent_id],
        )?;
        Ok(n > 0)
    }

    /// Cost and tokens the agent's finished tasks recorded.
    fn ended_totals(&self, agent_id: i64) -> anyhow::Result<(f64, i64)> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(SUM(cost_usd), 0), COALESCE(SUM(tokens), 0) FROM tasks
             WHERE agent_id = ?1 AND ended_at IS NOT NULL",
            [agent_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Mark the agent's unfinished task `canceled` (cost frozen); false when none was open.
    pub fn cancel_open_task(&self, agent_id: i64) -> anyhow::Result<bool> {
        let (cost_before, tokens_before) = self.ended_totals(agent_id)?;
        let n = self.conn.execute(
            "UPDATE tasks SET status = 'canceled', ended_at = ?2,
                 cost_usd = (SELECT cost_usd FROM agents WHERE id = ?1) - ?3,
                 tokens = (SELECT tokens FROM agents WHERE id = ?1) - ?4,
                 ctx_peak_k = (SELECT ctx_peak_k FROM agents WHERE id = ?1)
             WHERE agent_id = ?1 AND ended_at IS NULL",
            params![agent_id, now(), cost_before, tokens_before],
        )?;
        Ok(n > 0)
    }

    /// Queue `task_id` for the live cook `agent_id`; at most one queued per cook (the
    /// `handoffs_one_queued` index refuses a second).
    pub fn add_handoff(
        &self,
        tenant: &str,
        agent_id: i64,
        task_id: &str,
        title: &str,
        brief: &str,
        sender: &str,
    ) -> anyhow::Result<i64> {
        self.conn.execute(
            "INSERT INTO handoffs(tenant, agent_id, task_id, title, brief, sender, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![tenant, agent_id, task_id, title, brief, sender, now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The names and steps (JSON) the cook takes on delivery.
    pub fn set_handoff_names(
        &self,
        id: i64,
        r#ref: Option<&str>,
        short: &str,
        steps: Option<&str>,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE handoffs SET ref = ?2, short = ?3, steps = ?4 WHERE id = ?1",
            params![id, r#ref, short, steps],
        )?;
        Ok(())
    }

    /// The cook's handoff that is neither delivered nor dropped.
    pub fn queued_handoff(&self, agent_id: i64) -> anyhow::Result<Option<Handoff>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {HANDOFF_COLS} FROM handoffs h
                     WHERE h.agent_id = ?1 AND h.delivered_at IS NULL AND h.dropped_at IS NULL"
                ),
                [agent_id],
                handoff_row,
            )
            .optional()?)
    }

    /// Finished tasks of live cooks the sous has not been told of, oldest first. Scheduled
    /// cooks (with a job) are the inspector's and are left out.
    pub fn finished_unreported(&self) -> anyhow::Result<Vec<Finished>> {
        let mut st = self.conn.prepare(
            "SELECT t.id, t.tenant, t.task_id, t.title, t.status, a.name, a.pane_id
             FROM tasks t JOIN agents a ON a.id = t.agent_id
             WHERE t.ended_at IS NOT NULL AND t.reported_at IS NULL AND a.closed_at IS NULL
               AND a.role = 'cook' AND a.job IS NULL
             ORDER BY t.id",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok(Finished {
                    row: r.get(0)?,
                    tenant: r.get(1)?,
                    task_id: r.get(2)?,
                    title: r.get(3)?,
                    status: r.get(4)?,
                    name: r.get(5)?,
                    pane_id: r.get(6)?,
                    worktrees: Vec::new(),
                })
            })?
            .collect::<Result<Vec<Finished>, _>>()?;
        rows.into_iter()
            .map(|mut f| {
                f.worktrees = self
                    .task_worktrees(&f.tenant, &f.task_id)?
                    .into_iter()
                    .map(|w| w.path)
                    .collect();
                Ok(f)
            })
            .collect()
    }

    /// Ended `fix-<job>` tasks not yet looked at for a verification run, oldest first.
    pub fn fix_tasks_ended(&self) -> anyhow::Result<Vec<FixEnded>> {
        let mut st = self.conn.prepare(
            "SELECT id, tenant, task_id, status, agent_id FROM tasks
             WHERE task_id LIKE 'fix-%' AND ended_at IS NOT NULL AND fix_checked_at IS NULL
             ORDER BY id",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok(FixEnded {
                    row: r.get(0)?,
                    tenant: r.get(1)?,
                    task_id: r.get(2)?,
                    status: r.get(3)?,
                    agent_id: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// A finished fix task was looked at: it never asks for a verification run again.
    pub fn mark_fix_checked(&self, row: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE tasks SET fix_checked_at = ?2 WHERE id = ?1",
            params![row, now()],
        )?;
        Ok(())
    }

    /// The sous has been told of these finished tasks.
    pub fn mark_reported(&self, rows: &[i64]) -> anyhow::Result<()> {
        for row in rows {
            self.conn.execute(
                "UPDATE tasks SET reported_at = ?2 WHERE id = ?1",
                params![row, now()],
            )?;
        }
        Ok(())
    }

    /// Queued handoffs whose cook is live and has no open task, oldest first.
    pub fn deliverable_handoffs(&self) -> anyhow::Result<Vec<Handoff>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {HANDOFF_COLS} FROM handoffs h JOIN agents a ON a.id = h.agent_id
             WHERE h.delivered_at IS NULL AND h.dropped_at IS NULL AND a.closed_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.agent_id = h.agent_id AND t.ended_at IS NULL)
             ORDER BY h.id"
        ))?;
        let rows = st
            .query_map([], handoff_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Claim a queued handoff for delivery; false when it was already delivered or dropped.
    pub fn mark_handoff_delivered(&self, id: i64) -> anyhow::Result<bool> {
        let n = self.conn.execute(
            "UPDATE handoffs SET delivered_at = ?2 WHERE id = ?1 AND delivered_at IS NULL AND dropped_at IS NULL",
            params![id, now()],
        )?;
        Ok(n > 0)
    }

    /// Drop the cook's queued handoffs (its tab closed first) and give each one's assignment
    /// back: the sous can hire or hand the task again.
    pub fn drop_handoffs(&self, agent_id: i64) -> anyhow::Result<Vec<Handoff>> {
        self.immediate(|l| {
            let mut st = l.conn.prepare(&format!(
                "SELECT {HANDOFF_COLS} FROM handoffs h
                 WHERE h.agent_id = ?1 AND h.delivered_at IS NULL AND h.dropped_at IS NULL"
            ))?;
            let queued = st
                .query_map([agent_id], handoff_row)?
                .collect::<Result<Vec<_>, _>>()?;
            for h in &queued {
                l.conn.execute(
                    "UPDATE handoffs SET dropped_at = ?2 WHERE id = ?1",
                    params![h.id, now()],
                )?;
                l.conn.execute(
                    "UPDATE assignments SET consumed_by = NULL
                     WHERE tenant = ?1 AND task_id = ?2 AND consumed_by = ?3",
                    params![h.tenant, h.task_id, agent_id],
                )?;
            }
            Ok(queued)
        })
    }

    /// Open the cook's next task (it finished the previous one) and make it the agent's
    /// current task: the board, the pass and `kitchen done` read `agents.task_id`.
    pub fn start_next_task(&self, agent_id: i64, task_id: &str, title: &str) -> anyhow::Result<()> {
        let tenant: Option<String> =
            self.conn
                .query_row("SELECT tenant FROM agents WHERE id = ?1", [agent_id], |r| {
                    r.get(0)
                })?;
        self.create_task(
            tenant.as_deref().unwrap_or_default(),
            task_id,
            title,
            agent_id,
        )?;
        self.conn.execute(
            // The context stays, so a task begun above a threshold is warned of it anew.
            "UPDATE agents SET task_id = ?2, title = ?3, ctx_warned_k = 0 WHERE id = ?1",
            params![agent_id, task_id, title],
        )?;
        Ok(())
    }

    pub fn task_of(&self, agent_id: i64) -> anyhow::Result<Option<TaskRow>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {TASK_COLS} FROM tasks WHERE agent_id = ?1 ORDER BY id DESC"),
                [agent_id],
                task_row,
            )
            .optional()?)
    }

    /// The tenant's newest row of `task_id`.
    pub fn latest_task(&self, tenant: &str, task_id: &str) -> anyhow::Result<Option<TaskRow>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {TASK_COLS} FROM tasks WHERE tenant = ?1 AND task_id = ?2 ORDER BY id DESC LIMIT 1"),
                params![tenant, task_id],
                task_row,
            )
            .optional()?)
    }

    /// The newest `limit` tasks, newest first (history view).
    pub fn tasks_recent(&self, limit: u32) -> anyhow::Result<Vec<TaskRow>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {TASK_COLS} FROM tasks ORDER BY id DESC LIMIT ?1"
        ))?;
        let rows = st
            .query_map([limit], task_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_retro(&self, agent_id: i64, path: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO retros(agent_id, path, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(agent_id) DO UPDATE SET path = excluded.path, created_at = excluded.created_at",
            params![agent_id, path, now()],
        )?;
        Ok(())
    }

    /// When the agent's first task with no retro written since its start began: the context
    /// peak from then on decides whether `done` needs a retro. An earlier task that grew past
    /// the threshold after its `done` still counts; one whose retro is written does not. None:
    /// a retro covers the newest task.
    pub fn retro_due_since(&self, agent_id: i64) -> anyhow::Result<Option<String>> {
        Ok(self.conn.query_row(
            "SELECT MIN(started_at) FROM tasks WHERE agent_id = ?1 AND started_at > COALESCE(
                 (SELECT created_at FROM retros WHERE agent_id = ?1), '')",
            [agent_id],
            |r| r.get(0),
        )?)
    }

    /// Tests only: when the agent's tasks (oldest first) started and its retro was written.
    #[cfg(test)]
    pub fn backdate(
        &self,
        agent_id: i64,
        starts: &[String],
        retro: Option<String>,
    ) -> anyhow::Result<()> {
        for (i, at) in starts.iter().enumerate() {
            self.conn.execute(
                "UPDATE tasks SET started_at = ?2 WHERE id =
                     (SELECT id FROM tasks WHERE agent_id = ?1 ORDER BY id LIMIT 1 OFFSET ?3)",
                params![agent_id, at, i as i64],
            )?;
        }
        if let Some(at) = retro {
            self.conn.execute(
                "UPDATE retros SET created_at = ?2 WHERE agent_id = ?1",
                params![agent_id, at],
            )?;
        }
        Ok(())
    }

    /// The highest context threshold (k tokens) the cook was warned of on its task; 0: none.
    pub fn ctx_warned(&self, agent_id: i64) -> anyhow::Result<u32> {
        Ok(self.conn.query_row(
            "SELECT ctx_warned_k FROM agents WHERE id = ?1",
            [agent_id],
            |r| r.get(0),
        )?)
    }

    pub fn set_ctx_warned(&self, agent_id: i64, k: u32) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET ctx_warned_k = ?2 WHERE id = ?1",
            params![agent_id, k],
        )?;
        Ok(())
    }

    /// Session of the newest agent of `role` that had one (open or closed): the conversation a
    /// restarted chef continues.
    pub fn last_session(&self, role: Role) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT session_id FROM agents WHERE role = ?1 AND session_id IS NOT NULL ORDER BY id DESC LIMIT 1",
                params![role.as_str()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Prompts kitchen sent to an agent, oldest first: (sender, text). See `Ctx::prompt`.
    pub fn prompts_to(&self, agent: i64) -> anyhow::Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare(
            "SELECT json_extract(detail, '$.from'), json_extract(detail, '$.text') FROM events
             WHERE kind = 'prompt' AND json_extract(detail, '$.agent') = ?1 ORDER BY id",
        )?;
        let rows = st.query_map(params![agent], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The statements `run` executes that read a table growing with history from end to end:
    /// (plan line, SQL). A `LIMIT` read in id order stops early and is fine.
    #[cfg(test)]
    pub fn full_scans(&mut self, run: impl FnOnce(&Ledger)) -> Vec<(String, String)> {
        thread_local!(static SEEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) });
        SEEN.take();
        self.conn
            .trace(Some(|sql| SEEN.with_borrow_mut(|v| v.push(sql.into()))));
        run(self);
        self.conn.trace(None);
        let seen = SEEN.take();
        assert!(!seen.is_empty(), "nothing traced");
        let mut found = vec![];
        for sql in seen {
            let Ok(mut st) = self.conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")) else {
                continue;
            };
            let plan: Vec<String> = st
                .query_map([], |r| r.get(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            for line in plan {
                // `q` and `t` are how the queries call questions and tasks.
                let table = line.strip_prefix("SCAN ").and_then(|l| l.split(' ').next());
                if matches!(table, Some("questions" | "q" | "events" | "tasks" | "t"))
                    && !sql.contains("LIMIT")
                {
                    found.push((line, sql.clone()));
                }
            }
        }
        found
    }

    /// Details of every event of `kind`, oldest first (tests).
    #[cfg(test)]
    pub fn events_of_kind(&self, kind: &str) -> anyhow::Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare("SELECT detail FROM events WHERE kind = ?1 ORDER BY id")?;
        let rows = st
            .query_map([kind], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(rows)
    }

    pub fn log_event(&self, kind: &str, detail: &serde_json::Value) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO events(at, kind, detail) VALUES (?1, ?2, ?3)",
            params![now(), kind, detail.to_string()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn cook_on(l: &Ledger, pane: &str) -> i64 {
        l.register_agent(NewAgent {
            tenant: Some("t".into()),
            role: Some(Role::Cook),
            pane_id: pane.into(),
            name: pane.into(),
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn acceptance_holds_until_the_cook_works_again() {
        let l = Ledger::open_memory().unwrap();
        let cook = cook_on(&l, "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        assert_eq!(
            l.accept_task("t", "T-1").unwrap(),
            Accept::NotDone("in progress".into())
        );
        assert_eq!(l.accept_task("t", "T-9").unwrap(), Accept::NoTask);
        l.finish_task(cook, "done", None, None, "—").unwrap();
        assert_eq!(
            l.task_of(cook).unwrap().unwrap().accepted_at,
            None,
            "done is not accepted"
        );
        assert_eq!(
            l.accept_task("t", "T-1").unwrap(),
            Accept::Accepted {
                agent_id: Some(cook)
            }
        );
        assert!(l.task_of(cook).unwrap().unwrap().accepted_at.is_some());
        assert!(l.lift_acceptance(cook).unwrap());
        assert_eq!(l.task_of(cook).unwrap().unwrap().accepted_at, None);
        assert!(!l.lift_acceptance(cook).unwrap(), "nothing to lift twice");
    }

    #[test]
    fn a_second_done_hands_the_task_in_again() {
        let l = Ledger::open_memory().unwrap();
        let cook = cook_on(&l, "p1");
        assert!(
            !l.refinish_task(cook, "done", None, None, "—").unwrap(),
            "no task"
        );
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.set_cost(cook, 2.0).unwrap();
        l.finish_task(cook, "done", Some(50), Some(100), "—")
            .unwrap();
        let row = l.finished_unreported().unwrap()[0].row;
        l.mark_reported(&[row]).unwrap();
        l.accept_task("t", "T-1").unwrap();
        // More work in chat, then `kitchen done` again.
        l.set_cost(cook, 5.0).unwrap();
        assert!(
            l.refinish_task(cook, "done", Some(80), Some(300), "skipped <200k")
                .unwrap()
        );
        let t = l.task_of(cook).unwrap().unwrap();
        assert_eq!(
            (t.status.as_str(), t.cost_usd, t.tokens, t.ctx_peak_k),
            ("done", Some(5.0), Some(300), Some(80))
        );
        assert_eq!(t.accepted_at, None, "to be accepted again");
        assert_eq!(
            l.finished_unreported().unwrap().len(),
            1,
            "the sous hears of it again"
        );
    }

    fn tenant(id: &str, priority: u32) -> Tenant {
        Tenant {
            id: id.into(),
            workspace: id.into(),
            root: PathBuf::from("C:/x"),
            priority,
            daily_budget_usd: 10.0,
            max_cooks: 3,
            autonomy: None,
            allow: None,
            retro_ctx_threshold_k: None,
            ctx_warn_k: None,
            tracker_skill: None,
            task_prefix: None,
            group: None,
            about: None,
            title: None,
            badge: None,
            color: None,
            checks: None,
            cook_cmd: None,
            subtasks_cmd: None,
            subtasks_every: None,
            agent_settings: None,
            language: None,
            notice_remind: None,
            order_remind: None,
            close_accepted: None,
            repos: vec![],
            step_templates: Default::default(),
            profiles: Default::default(),
            agent: None,
            model: None,
            effort: None,
            cook: None,
        }
    }

    fn cook(l: &Ledger, tenant: &str, pane: &str) -> i64 {
        l.register_agent(NewAgent {
            tenant: Some(tenant.into()),
            role: Some(Role::Cook),
            pane_id: pane.into(),
            name: format!("cook-{pane}"),
            ..Default::default()
        })
        .unwrap()
    }

    fn q(tenant: &str, agent_id: i64) -> NewQuestion {
        NewQuestion {
            tenant: tenant.into(),
            agent_id,
            kind: QKind::Dialog,
            text: "Pick a color".into(),
            options: vec!["red".into(), "blue".into()],
            type_option: Some(3),
            raw: None,
        }
    }

    /// A multi question is a pane's dialog to the ledger (one open per agent, no migration):
    /// kind `dialog`, marked in `raw`; it reads back as `Multi` with no raw screen.
    #[test]
    fn a_multi_question_reads_back_and_counts_as_the_agents_dialog() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let id = l
            .open_question(NewQuestion {
                kind: QKind::Multi,
                ..q("t", a)
            })
            .unwrap();
        let got = l.question(id).unwrap().unwrap();
        assert_eq!((got.kind, got.raw), (QKind::Multi, None));
        assert_eq!(
            l.open_question(q("t", a)).unwrap(),
            id,
            "one open dialog per agent"
        );
        assert!(l.has_open_question(a).unwrap());
    }

    fn plan_row(l: &Ledger, tenant: &str, agent_id: i64) -> i64 {
        l.conn
            .execute(
                "INSERT INTO questions(tenant, agent_id, kind, text, asked_at)
                 VALUES (?1, ?2, 'plan', 'staffing plan · 1 items', ?3)",
                params![tenant, agent_id, now()],
            )
            .unwrap();
        l.conn.last_insert_rowid()
    }

    #[test]
    fn plan_and_dialog_coexist_for_one_agent() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let plan = plan_row(&l, "t", a);
        let dialog = l.open_question(q("t", a)).unwrap();
        assert_ne!(plan, dialog);
        assert!(l.has_open_question(a).unwrap());
        assert_eq!(l.close_open_questions(a, "unblocked").unwrap(), 1);
        assert!(l.question(plan).unwrap().unwrap().status.is_open());
        assert!(!l.has_open_question(a).unwrap(), "a plan is not a dialog");
        assert_eq!(l.question(plan).unwrap().unwrap().kind, QKind::Plan);
    }

    #[test]
    fn queues_split_by_owner_and_snooze() {
        let l = Ledger::open_memory().unwrap();
        let (a, b, c) = (
            cook(&l, "t", "p1"),
            cook(&l, "t", "p2"),
            cook(&l, "t", "p3"),
        );
        l.open_question(q("t", a)).unwrap();
        let delegated = l.open_question(q("t", b)).unwrap();
        l.set_owner(delegated, "sous").unwrap();
        let snoozed = l.open_question(q("t", c)).unwrap();
        l.snooze(snoozed, 30).unwrap();
        assert_eq!(l.human_queue().unwrap().len(), 1);
        assert_eq!(l.sous_queue().unwrap().len(), 1);
        assert_eq!(l.snoozed_count().unwrap(), 1);
        let counts = l.pass_counts().unwrap();
        assert_eq!(counts.human.get("t"), Some(&1));
        assert_eq!(counts.sous.get("t"), Some(&1));
    }

    #[test]
    fn pane_agents_skip_commis() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        l.register_agent(NewAgent {
            tenant: Some("t".into()),
            role: Some(Role::Commis),
            parent_id: Some(c),
            pane_id: "commis:p1:a1".into(),
            name: "explore".into(),
            ..Default::default()
        })
        .unwrap();
        cook(&l, "t", "starting:123");
        let panes: Vec<_> = l
            .pane_agents()
            .unwrap()
            .into_iter()
            .map(|a| a.pane_id)
            .collect();
        assert_eq!(
            panes,
            vec!["p1".to_string()],
            "no commis, no cook still being spawned"
        );
    }

    #[test]
    fn register_is_upsert_by_pane() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let b = cook(&l, "t", "p1");
        assert_eq!(a, b);
        assert_eq!(l.live_agents().unwrap().len(), 1);
        assert_eq!(l.agent_by_pane("p1").unwrap().unwrap().role, Role::Cook);
    }

    #[test]
    fn open_question_is_idempotent() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let q1 = l.open_question(q("t", a)).unwrap();
        let q2 = l.open_question(q("t", a)).unwrap();
        assert_eq!(q1, q2);
        assert_eq!(l.open_questions().unwrap().len(), 1);
        let got = l.question(q1).unwrap().unwrap();
        assert_eq!(got.options, vec!["red".to_string(), "blue".to_string()]);
        assert_eq!(got.type_option, Some(3));
    }

    #[test]
    fn concurrent_insert_returns_the_existing_question() {
        // Another process filed the question between our check and our insert.
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let first = l.insert_question(&q("t", a)).unwrap();
        let second = l.insert_question(&q("t", a)).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn close_then_reopen_creates_new() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let q1 = l.open_question(q("t", a)).unwrap();
        assert_eq!(l.close_open_questions(a, "unblocked").unwrap(), 1);
        let q2 = l.open_question(q("t", a)).unwrap();
        assert_ne!(q1, q2);
        assert_eq!(l.question(q1).unwrap().unwrap().status, QStatus::Closed);
    }

    #[test]
    fn ordering_by_priority_then_age() {
        let l = Ledger::open_memory().unwrap();
        l.sync_tenants(&[tenant("a", 2), tenant("b", 1)], &Default::default())
            .unwrap();
        let ca = cook(&l, "a", "pa");
        let cb = cook(&l, "b", "pb");
        let qa = l.open_question(q("a", ca)).unwrap();
        let qb = l.open_question(q("b", cb)).unwrap();
        let ids: Vec<i64> = l.open_questions().unwrap().iter().map(|q| q.id).collect();
        assert_eq!(ids, vec![qb, qa]);
    }

    #[test]
    fn snoozed_questions_are_hidden() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let id = l.open_question(q("t", a)).unwrap();
        l.snooze(id, 30).unwrap();
        assert!(l.open_questions().unwrap().is_empty());
        assert_eq!(l.snoozed_count().unwrap(), 1);
        assert_eq!(
            l.pass_counts().unwrap().human.get("t"),
            None,
            "snoozed: not waiting now"
        );
    }

    #[test]
    fn mark_answered_twice_errors() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let id = l.open_question(q("t", a)).unwrap();
        l.mark_answered(id, "option 2").unwrap();
        let e = l.mark_answered(id, "option 1").unwrap_err().to_string();
        assert!(e.contains("question already closed"), "{e}");
    }

    #[test]
    fn delivery_failed_stays_on_the_pass_and_can_be_answered() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let id = l.open_question(q("t", a)).unwrap();
        l.mark_answered(id, "option 2").unwrap();
        l.mark_delivery_failed(id).unwrap();
        assert_eq!(l.open_questions().unwrap().len(), 1);
        l.mark_answered(id, "option 1").unwrap();
        assert!(l.open_questions().unwrap().is_empty());
    }

    #[test]
    fn assignment_consumed_once() {
        let l = Ledger::open_memory().unwrap();
        l.add_assignment("t", "T-1", "human").unwrap();
        assert!(
            !l.reserve_assignment("t", "T-1", "plan", 7).unwrap(),
            "source must match"
        );
        assert!(l.reserve_assignment("t", "T-1", "human", 7).unwrap());
        assert!(!l.reserve_assignment("t", "T-1", "human", 8).unwrap());
        assert!(!l.reserve_assignment("t", "T-2", "human", 8).unwrap());
    }

    #[test]
    fn spend_today_sums_live_and_closed() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let b = cook(&l, "t", "p2");
        let other = cook(&l, "u", "p3");
        l.set_cost(a, 1.5).unwrap();
        l.set_cost(b, 2.0).unwrap();
        l.set_cost(other, 9.0).unwrap();
        l.close_agent(b, "done").unwrap();
        let day = local_day();
        assert!((l.spend_today("t", &day).unwrap().unwrap() - 3.5).abs() < 1e-9);
        assert_eq!(l.active_cooks("t").unwrap(), 1);
    }

    fn yesterday(l: &Ledger, id: i64) {
        let y = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
        l.conn
            .execute(
                "UPDATE agents SET created_at = ?2 WHERE id = ?1",
                params![id, y],
            )
            .unwrap();
    }

    #[test]
    fn canceled_task_keeps_cost_tokens_and_ctx_peak() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.create_task("t", "T-1", "x", a).unwrap();
        l.set_cost(a, 0.75).unwrap();
        l.set_usage(a, 166_000, 56, 60).unwrap();
        assert!(l.cancel_open_task(a).unwrap());
        let t = l.task_of(a).unwrap().unwrap();
        assert_eq!(
            (t.status.as_str(), t.cost_usd, t.tokens, t.ctx_peak_k),
            ("canceled", Some(0.75), Some(166_000), Some(60))
        );
    }

    #[test]
    fn spend_today_counts_only_todays_delta() {
        let l = Ledger::open_memory().unwrap();
        let s = cook(&l, "t", "ps");
        yesterday(&l, s);
        let day = local_day();
        l.set_cost(s, 5.0).unwrap();
        l.set_usage(s, 1000, 10, 20).unwrap();
        l.ensure_spend_baseline(s, &day).unwrap();
        l.set_cost(s, 7.5).unwrap();
        l.set_usage(s, 1600, 12, 20).unwrap();
        assert!((l.spend_today("t", &day).unwrap().unwrap() - 2.5).abs() < 1e-9);
        assert_eq!(l.tokens_today("t", &day).unwrap(), Some(600));
    }

    #[test]
    fn spend_today_never_negative_after_a_session_restart() {
        let l = Ledger::open_memory().unwrap();
        let s = cook(&l, "t", "ps");
        yesterday(&l, s);
        let day = local_day();
        l.set_cost(s, 2.0).unwrap();
        l.set_usage(s, 40_000, 10, 20).unwrap();
        l.ensure_spend_baseline(s, &day).unwrap();
        // Claude restarted in the pane: its counters start over.
        l.set_cost(s, 0.10).unwrap();
        l.set_usage(s, 3_000, 1, 1).unwrap();
        assert_eq!(l.spend_today("t", &day).unwrap(), Some(0.0));
        assert_eq!(l.tokens_today("t", &day).unwrap(), Some(0));
    }

    #[test]
    fn model_and_effort_are_kept_per_agent() {
        let l = Ledger::open_memory().unwrap();
        let s = cook(&l, "t", "ps");
        let a = |l: &Ledger| l.agent(s).unwrap().unwrap();
        assert_eq!((a(&l).model, a(&l).effort), (None, None));
        l.set_model(s, "claude-opus-5-5", Some("xhigh")).unwrap();
        assert_eq!(
            (a(&l).model.as_deref(), a(&l).effort.as_deref()),
            (Some("claude-opus-5-5"), Some("xhigh"))
        );
        l.set_model(s, "claude-haiku-5-5", None).unwrap();
        assert_eq!(
            (a(&l).model.as_deref(), a(&l).effort),
            (Some("claude-haiku-5-5"), None)
        );
    }

    #[test]
    fn spend_today_unknown_is_none() {
        let l = Ledger::open_memory().unwrap();
        let s = cook(&l, "t", "ps");
        yesterday(&l, s);
        assert_eq!(l.spend_today("t", &local_day()).unwrap(), None);
    }

    #[test]
    fn baseline_is_written_once_and_starts_at_zero_for_new_agents() {
        let l = Ledger::open_memory().unwrap();
        let old = cook(&l, "t", "p1");
        yesterday(&l, old);
        let new = cook(&l, "t", "p2");
        let day = local_day();
        l.set_cost(old, 4.0).unwrap();
        l.set_cost(new, 1.0).unwrap();
        l.ensure_spend_baseline(old, &day).unwrap();
        l.ensure_spend_baseline(new, &day).unwrap();
        l.set_cost(old, 6.0).unwrap();
        l.ensure_spend_baseline(old, &day).unwrap();
        // old: 6 - 4; new: created today, counts from 0.
        assert!((l.spend_today("t", &day).unwrap().unwrap() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn active_cooks_counts_a_cook_on_its_second_task() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.create_task("t", "T-1", "x", a).unwrap();
        l.finish_task(a, "done", None, None, "—").unwrap();
        assert_eq!(l.active_cooks("t").unwrap(), 0);
        l.start_next_task(a, "T-2", "y").unwrap();
        assert_eq!(l.active_cooks("t").unwrap(), 1);
        let ag = l.agent(a).unwrap().unwrap();
        assert_eq!(
            (ag.task_id.as_deref(), ag.title.as_deref()),
            (Some("T-2"), Some("y"))
        );
        let t = l.task_of(a).unwrap().unwrap();
        assert_eq!(
            (t.tenant.as_str(), t.task_id.as_str(), t.status.as_str()),
            ("t", "T-2", "in progress")
        );
    }

    #[test]
    fn second_task_records_only_its_own_cost_and_tokens() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.create_task("t", "T-1", "x", a).unwrap();
        l.set_cost(a, 1.0).unwrap();
        l.finish_task(a, "done", None, Some(1000), "—").unwrap();
        l.start_next_task(a, "T-2", "y").unwrap();
        l.set_cost(a, 1.5).unwrap();
        l.finish_task(a, "done", None, Some(1600), "—").unwrap();
        let t = l.task_of(a).unwrap().unwrap();
        assert_eq!(t.task_id, "T-2");
        assert!((t.cost_usd.unwrap() - 0.5).abs() < 1e-9, "{:?}", t.cost_usd);
        assert_eq!(t.tokens, Some(600));
    }

    #[test]
    fn canceled_second_task_records_only_its_own_cost() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.create_task("t", "T-1", "x", a).unwrap();
        l.set_cost(a, 1.0).unwrap();
        l.finish_task(a, "done", None, Some(1000), "—").unwrap();
        l.start_next_task(a, "T-2", "y").unwrap();
        l.set_cost(a, 1.5).unwrap();
        assert!(l.cancel_open_task(a).unwrap());
        let t = l.task_of(a).unwrap().unwrap();
        assert_eq!(t.status, "canceled");
        assert!((t.cost_usd.unwrap() - 0.5).abs() < 1e-9, "{:?}", t.cost_usd);
    }

    #[test]
    fn a_retro_of_the_first_task_does_not_cover_the_second() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.create_task("t", "T-1", "x", a).unwrap();
        l.set_retro(a, "r1.md").unwrap();
        assert!(l.retro_due_since(a).unwrap().is_none());
        l.finish_task(a, "done", None, None, "✓").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5)); // distinct timestamps
        l.start_next_task(a, "T-2", "y").unwrap();
        assert!(l.retro_due_since(a).unwrap().is_some());
        l.set_retro(a, "r2.md").unwrap();
        assert!(l.retro_due_since(a).unwrap().is_none());
    }

    #[test]
    fn reserved_plan_item_for_reads_the_item_of_that_task() {
        let l = Ledger::open_memory().unwrap();
        let sous = l
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Sous),
                pane_id: "ps".into(),
                name: "sous".into(),
                ..Default::default()
            })
            .unwrap();
        let item = |task: &str, name: &str| crate::plan::PlanItemIn {
            task: task.into(),
            title: None,
            name: name.into(),
            model: None,
            note: None,
        };
        let (qid, _) = l
            .submit_plan("t", sous, &[item("T-1", "fixer"), item("T-2", "other")])
            .unwrap();
        l.decide_plan(qid, &Decision::Approve(vec![])).unwrap();
        let a = cook(&l, "t", "p1");
        assert!(l.reserve_assignment("t", "T-1", "plan", a).unwrap());
        assert!(l.reserve_assignment("t", "T-2", "plan", a).unwrap());
        assert_eq!(
            l.reserved_plan_item_for(a, "T-1").unwrap().unwrap().name,
            "fixer"
        );
        assert_eq!(
            l.reserved_plan_item_for(a, "T-2").unwrap().unwrap().name,
            "other"
        );
        assert!(l.reserved_plan_item_for(a, "T-3").unwrap().is_none());
    }

    #[test]
    fn one_queued_handoff_per_cook() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.add_handoff("t", a, "T-2", "y", "b.md", "sous t").unwrap();
        assert!(l.add_handoff("t", a, "T-3", "z", "c.md", "sous t").is_err());
        let h = l.queued_handoff(a).unwrap().unwrap();
        assert_eq!(
            (
                h.task_id.as_str(),
                h.title.as_str(),
                h.brief.as_str(),
                h.sender.as_str()
            ),
            ("T-2", "y", "b.md", "sous t")
        );
    }

    #[test]
    fn handoff_is_deliverable_once_the_cook_has_no_open_task() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.create_task("t", "T-1", "x", a).unwrap();
        let id = l.add_handoff("t", a, "T-2", "y", "b.md", "sous t").unwrap();
        assert!(l.deliverable_handoffs().unwrap().is_empty(), "busy cook");
        l.finish_task(a, "done", None, None, "—").unwrap();
        let d = l.deliverable_handoffs().unwrap();
        assert_eq!(d.iter().map(|h| h.id).collect::<Vec<_>>(), vec![id]);
        assert!(l.mark_handoff_delivered(id).unwrap());
        assert!(!l.mark_handoff_delivered(id).unwrap(), "claimed once");
        assert!(l.deliverable_handoffs().unwrap().is_empty());
        assert!(l.queued_handoff(a).unwrap().is_none());
        l.add_handoff("t", a, "T-3", "z", "c.md", "sous t").unwrap();
        l.close_agent(a, "gone").unwrap();
        assert!(l.deliverable_handoffs().unwrap().is_empty(), "closed cook");
    }

    #[test]
    fn dropped_handoff_returns_its_assignment() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let b = cook(&l, "t", "p2");
        l.add_assignment("t", "T-2", "human").unwrap();
        assert!(l.reserve_assignment("t", "T-2", "human", a).unwrap());
        l.add_assignment("t", "T-9", "human").unwrap();
        assert!(l.reserve_assignment("t", "T-9", "human", b).unwrap());
        l.add_handoff("t", a, "T-2", "y", "b.md", "sous t").unwrap();
        let dropped = l.drop_handoffs(a).unwrap();
        assert_eq!(
            dropped
                .iter()
                .map(|h| h.task_id.as_str())
                .collect::<Vec<_>>(),
            vec!["T-2"]
        );
        assert!(
            l.has_assignment("t", "T-2", "human").unwrap(),
            "back to the sous"
        );
        assert!(
            !l.has_assignment("t", "T-9", "human").unwrap(),
            "another cook's assignment untouched"
        );
        assert!(l.queued_handoff(a).unwrap().is_none());
        assert!(l.drop_handoffs(a).unwrap().is_empty());
    }

    #[test]
    fn active_cooks_excludes_finished_tasks() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let b = cook(&l, "t", "p2");
        l.create_task("t", "T-1", "x", a).unwrap();
        l.create_task("t", "T-2", "y", b).unwrap();
        assert_eq!(l.active_cooks("t").unwrap(), 2);
        l.finish_task(a, "done", None, None, "—").unwrap();
        assert_eq!(
            l.active_cooks("t").unwrap(),
            1,
            "a finished cook frees its slot"
        );
    }

    #[test]
    fn closing_agent_frees_its_pane_for_a_new_agent() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.close_agent(a, "pane_closed").unwrap();
        assert!(l.agent_by_pane("p1").unwrap().is_none());
        let b = cook(&l, "t", "p1");
        assert_ne!(a, b);
    }

    #[test]
    fn sous_and_chef_lookup() {
        let l = Ledger::open_memory().unwrap();
        let s = l
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Sous),
                pane_id: "ps".into(),
                name: "sous".into(),
                ..Default::default()
            })
            .unwrap();
        let c = l
            .register_agent(NewAgent {
                role: Some(Role::Chef),
                pane_id: "pc".into(),
                name: "chef".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(l.sous_of("t").unwrap().unwrap().id, s);
        assert_eq!(l.chef().unwrap().unwrap().id, c);
        assert!(l.sous_of("other").unwrap().is_none());
    }

    #[test]
    fn task_lifecycle_and_retro() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.create_task("t", "T-1", "Do it", a).unwrap();
        assert!(l.retro_due_since(a).unwrap().is_some());
        l.set_retro(a, "C:/r.md").unwrap();
        assert!(l.retro_due_since(a).unwrap().is_none());
        l.finish_task(a, "done", Some(12), Some(34_000), "✓")
            .unwrap();
        let t = l.task_of(a).unwrap().unwrap();
        assert_eq!(t.status, "done");
        assert_eq!(t.retro.as_deref(), Some("✓"));
    }

    #[test]
    fn file_ledger_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("ledger.sqlite");
        {
            let l = Ledger::open(&p).unwrap();
            cook(&l, "t", "p1");
            l.log_event("test", &serde_json::json!({"k": 1})).unwrap();
        }
        let l = Ledger::open(&p).unwrap();
        assert_eq!(l.live_agents().unwrap().len(), 1);
    }

    fn ask(l: &Ledger, agent: i64, text: &str) -> i64 {
        l.open_ask(&NewAsk {
            tenant: "t".into(),
            agent_id: agent,
            text: text.into(),
            options: vec!["a".into(), "b".into()],
            multi: false,
        })
        .unwrap()
    }

    #[test]
    fn asks_are_many_per_agent_and_outlive_the_pane() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let (a, b) = (ask(&l, c, "one?"), ask(&l, c, "two?"));
        assert_ne!(a, b);
        l.close_open_questions(c, "unblocked").unwrap();
        for id in [a, b] {
            let q = l.question(id).unwrap().unwrap();
            assert_eq!(
                (q.kind, q.status, q.type_option),
                (QKind::Ask, QStatus::Open, Some(3))
            );
        }
        assert_eq!(l.open_asks_of(None).unwrap(), vec![c]);
    }

    #[test]
    fn answering_an_ask_queues_one_delivery() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        l.set_session(c, "s1").unwrap();
        l.create_task("t", "T-1", "title", c).unwrap();
        let id = ask(&l, c, "one?");
        let to = l.recipient_now(c).unwrap();
        assert_eq!(
            (to.session_id.as_deref(), to.task_id.as_deref()),
            (Some("s1"), Some("T-1"))
        );
        l.answer_ask(id, "option 2: b", "Answer to #1: b").unwrap();
        assert_eq!(l.question(id).unwrap().unwrap().status, QStatus::Answered);
        let rows = l.queued_prompts(None).unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(
            (r.question_id, r.session_id.as_deref(), r.task_id.as_deref()),
            (Some(id), Some("s1"), Some("T-1"))
        );
        assert_eq!(
            (r.state.as_str(), r.text.as_str()),
            ("queued", "Answer to #1: b")
        );
    }

    #[test]
    fn an_answer_goes_to_the_conversation_as_it_was_when_asked() {
        // Asked on T-1 in s1; by the time the human answers the cook is on T-2 in s2.
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        l.set_session(c, "s1").unwrap();
        l.create_task("t", "T-1", "title", c).unwrap();
        let id = ask(&l, c, "one?");
        l.cancel_open_task(c).unwrap();
        l.set_session(c, "s2").unwrap();
        l.create_task("t", "T-2", "title", c).unwrap();
        l.answer_ask(id, "x", "Answer").unwrap();
        let r = &l.queued_prompts(None).unwrap()[0];
        assert_eq!(
            (r.session_id.as_deref(), r.task_id.as_deref()),
            (Some("s1"), Some("T-1"))
        );
    }

    #[test]
    fn only_an_open_ask_takes_an_answer() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let id = ask(&l, c, "one?");
        l.answer_ask(id, "x", "Answer").unwrap();
        let row = l.queued_prompts(None).unwrap()[0].id;
        assert!(l.answer_ask(id, "y", "Answer y").is_err(), "answered");
        // Back on the pass (maybe delivered): resend, the sous or drop decide; no new answer.
        assert!(l.mark_sending(row).unwrap());
        l.answer_back(row, id, "maybe", true).unwrap();
        assert!(
            l.answer_ask(id, "y", "Answer y").is_err(),
            "back on the pass"
        );
        assert!(l.queued_prompts(None).unwrap().is_empty());
    }

    #[test]
    fn an_answer_back_on_the_pass_is_the_human_s() {
        // The sous answered; the delivery failed: the human decides, now, with a notification.
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let id = ask(&l, c, "one?");
        l.conn
            .execute("UPDATE questions SET owner = 'sous', snooze_until = '2999-01-01', notified_at = 'x' WHERE id = ?1", [id])
            .unwrap();
        l.answer_ask(id, "x", "Answer").unwrap();
        let row = l.queued_prompts(None).unwrap()[0].id;
        l.answer_back(row, id, "undelivered: agent closed", false)
            .unwrap();
        let q = l.question(id).unwrap().unwrap();
        assert_eq!(q.status, QStatus::DeliveryFailed);
        assert_eq!(q.raw.as_deref(), Some("undelivered: agent closed"));
        assert_eq!(
            (q.owner.as_str(), q.snooze_until, q.notified_at),
            ("human", None, None)
        );
        let state: String = l
            .conn
            .query_row("SELECT state FROM outbox WHERE id = ?1", [row], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(state, "dropped");
    }

    #[test]
    fn a_delivery_closes_its_question_in_the_same_step() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let id = ask(&l, c, "one?");
        l.answer_ask(id, "x", "Answer").unwrap();
        let row = l.queued_prompts(None).unwrap()[0].id;
        assert!(l.mark_sending(row).unwrap());
        l.prompt_delivered(row, Some(id)).unwrap();
        assert_eq!(l.question(id).unwrap().unwrap().status, QStatus::Closed);
        assert!(l.open_asks_of(None).unwrap().is_empty());
    }

    #[test]
    fn withdraw_closes_an_ask_and_drops_its_row() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let id = ask(&l, c, "one?");
        l.answer_ask(id, "x", "Answer").unwrap();
        let row = l.queued_prompts(None).unwrap()[0].id;
        l.withdraw_ask(id, "withdrawn").unwrap();
        assert_eq!(l.question(id).unwrap().unwrap().status, QStatus::Closed);
        assert!(l.queued_prompts(None).unwrap().is_empty());
        assert!(l.open_asks_of(None).unwrap().is_empty());
        // The bus read the row before the withdrawal: it may not claim it now.
        assert!(!l.mark_sending(row).unwrap());
    }

    #[test]
    fn an_answer_being_sent_is_not_withdrawn() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let id = ask(&l, c, "one?");
        l.answer_ask(id, "x", "Answer").unwrap();
        let row = l.queued_prompts(None).unwrap()[0].id;
        assert!(l.mark_sending(row).unwrap());
        assert!(l.withdraw_ask(id, "withdrawn").is_err());
        assert_eq!(l.question(id).unwrap().unwrap().status, QStatus::Answered);
    }

    #[test]
    fn recovery_requeues_messages_and_returns_answers_to_the_pass() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let id = ask(&l, c, "one?");
        l.answer_ask(id, "x", "Answer").unwrap();
        let msg = l.queue_prompt(c, "you", "a message").unwrap();
        for r in l.queued_prompts(None).unwrap() {
            assert!(l.mark_sending(r.id).unwrap());
        }
        assert!(l.queued_prompts(None).unwrap().is_empty());
        assert_eq!(l.recover_sending("maybe").unwrap(), vec![id]);
        // A message is sent again (twice is better than lost); an answer waits for the human.
        let left: Vec<i64> = l
            .queued_prompts(None)
            .unwrap()
            .into_iter()
            .map(|q| q.id)
            .collect();
        assert_eq!(left, vec![msg]);
        let q = l.question(id).unwrap().unwrap();
        assert_eq!(
            (q.status, q.raw.as_deref()),
            (QStatus::DeliveryFailed, Some("maybe"))
        );
        assert!(l.recover_sending("maybe").unwrap().is_empty());
    }

    #[test]
    fn an_undelivered_answer_keeps_its_images() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let id = ask(&l, c, "one?");
        l.answer_ask(id, "x", "Answer [image: a.png]").unwrap();
        let row = l.queued_prompts(None).unwrap()[0].id;
        l.answer_back(row, id, "undelivered", false).unwrap();
        assert_eq!(
            l.pending_outbox_texts().unwrap(),
            vec!["Answer [image: a.png]".to_string()]
        );
        l.withdraw_ask(id, "dropped").unwrap();
        assert!(l.pending_outbox_texts().unwrap().is_empty());
    }

    #[test]
    fn a_closed_agent_s_open_asks_close() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l, "t", "p1");
        let open = ask(&l, c, "one?");
        let answered = ask(&l, c, "two?");
        l.answer_ask(answered, "x", "Answer").unwrap();
        l.close_agent(c, "stopped").unwrap();
        assert_eq!(l.question(open).unwrap().unwrap().status, QStatus::Closed);
        // An answer on its way comes back on the pass through the bus, not lost here.
        assert_eq!(
            l.question(answered).unwrap().unwrap().status,
            QStatus::Answered
        );
    }

    #[test]
    fn session_assignment_roundtrip() {
        let l = Ledger::open_memory().unwrap();
        l.add_session_assignment(
            "t",
            "T-1",
            "sess-1",
            "claude",
            "umbrella",
            Path::new("C:/repo"),
        )
        .unwrap();
        let a = l.session_assignment("t", "T-1").unwrap().expect("row");
        assert_eq!(
            (
                a.tenant.as_str(),
                a.task_id.as_str(),
                a.session_id.as_str(),
                a.cook_name.as_str()
            ),
            ("t", "T-1", "sess-1", "umbrella")
        );
        assert_eq!(a.cwd, std::path::PathBuf::from("C:/repo"));
        let c = cook(&l, "t", "p1");
        assert!(l.reserve_assignment_id(a.id, c).unwrap());
        assert!(!l.reserve_assignment_id(a.id, c).unwrap(), "consumed once");
        assert!(l.session_assignment("t", "T-1").unwrap().is_none());
    }

    #[test]
    fn plain_assignment_queries_ignore_session_rows() {
        let l = Ledger::open_memory().unwrap();
        l.add_session_assignment(
            "t",
            "T-1",
            "sess-1",
            "claude",
            "umbrella",
            Path::new("C:/repo"),
        )
        .unwrap();
        assert!(!l.has_assignment("t", "T-1", "human").unwrap());
        let c = cook(&l, "t", "p1");
        assert!(!l.reserve_assignment("t", "T-1", "human", c).unwrap());
        l.add_assignment("t", "T-1", "human").unwrap();
        assert!(
            l.session_assignment("t", "T-1").unwrap().is_some(),
            "a plain row is not a session row"
        );
    }

    #[test]
    fn live_agent_by_session_skips_closed_agents() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        l.set_session(a, "s-1").unwrap();
        assert_eq!(
            l.live_agent_by_session("s-1").unwrap().map(|x| x.id),
            Some(a)
        );
        l.close_agent(a, "done").unwrap();
        assert!(l.live_agent_by_session("s-1").unwrap().is_none());
    }

    #[test]
    fn adopted_tokens_count_from_the_baseline() {
        let l = Ledger::open_memory().unwrap();
        let a = cook(&l, "t", "p1");
        let day = local_day();
        l.set_spend_baseline(a, &day, 0.0, 50_000).unwrap();
        l.set_usage(a, 52_000, 1, 1).unwrap();
        assert_eq!(l.tokens_today("t", &day).unwrap(), Some(2_000));
    }
}
