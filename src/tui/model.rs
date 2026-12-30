//! What the board shows, computed from ledger rows and Herdr statuses. Pure: no I/O.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use crate::config::Autonomy;
use crate::herdr::AgentStatus;
use crate::ledger::{Agent, Question, Role, TaskRow};

/// Display state of a node; every state has its own glyph, not only a color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disp {
    Waiting,
    Working,
    /// Herdr reports the pane `done`: a finished turn nobody has looked at yet (canvas
    /// `Legend`, 2026-12-15). Over idle and done, under working, waiting and failed.
    Unread,
    Idle,
    Done,
    Failed,
    /// Its pane is there but Claude is not running in it; writing to it wakes it.
    Asleep,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NodeKey {
    Root,
    Tenant(String),
    Agent(i64),
    Inspector(String),
    /// A tenant's calm cooks folded into one row of its block (`▸ 3 at rest`); made for the
    /// table, never in `Model::tree`.
    Rest(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRole {
    /// Root when no chef is registered.
    Kitchen,
    Chef,
    /// A tenant whose sous is not running.
    Tenant,
    Sous,
    Cook,
    Commis,
    Inspector,
    /// `NodeKey::Rest`.
    Rest,
}

/// The node of a tenant's calm cooks, `cooks` under it.
pub fn rest_node(tenant: &str, cooks: Vec<Node>) -> Node {
    Node {
        tenant: Some(tenant.into()),
        children: cooks,
        ..blank(NodeKey::Rest(tenant.into()), NodeRole::Rest, "at rest")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub key: NodeKey,
    pub role: NodeRole,
    pub name: String,
    pub tenant: Option<String>,
    pub agent_id: Option<i64>,
    /// The agent's kind (`claude`, `codex`, `opencode`…); empty for a row with no agent.
    pub kind: String,
    pub task_id: Option<String>,
    pub title: String,
    pub disp: Disp,
    /// The status of the agent's newest task (`done` shows as idle until accepted).
    pub task_status: Option<String>,
    /// A question on the pass waits on the author for this row (spec 2026-12-13 brigade
    /// focus): an agent's own question or blocked pane (not one delegated to the sous), a
    /// sous's plan or proposal, a check's question on its tenant's inspector row.
    pub needs: bool,
    /// Nodes below this one that need the author (not counting itself).
    pub needs_below: u32,
    /// Messages waiting for this agent's dialog to be answered (`✉ N`).
    pub queued: u32,
    pub cost_own: Option<f64>,
    pub cost_tree: Option<f64>,
    pub tok_own: Option<i64>,
    pub tok_tree: Option<i64>,
    /// Tokens of children not drawn (a cook's finished commis): counted in `tok_tree`.
    pub tok_gone: Option<i64>,
    pub ctx_k: Option<i64>,
    /// The model's context window (thousands of tokens) when the agent's transcript reports it.
    pub ctx_window_k: Option<i64>,
    /// The model and effort of the agent's newest turn, as the transcript names them.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub age: String,
    pub retro: Option<String>,
    /// First line of this agent's open question on the pass.
    pub question: Option<String>,
    pub autonomy: Option<Autonomy>,
    /// (active, max) cooks of a tenant.
    pub cooks: Option<(u32, u32)>,
    /// (spent today, daily budget); spent `None` when unknown.
    pub budget: Option<(Option<f64>, f64)>,
    pub retro_k: Option<u32>,
    /// A tenant's `about` line and scheduled checks (`None` without jobs).
    pub about: Option<String>,
    pub checks: Option<Checks>,
    pub children: Vec<Node>,
}

/// One configured tenant as the board needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct TenantView {
    pub id: String,
    pub priority: u32,
    pub autonomy: Autonomy,
    pub max_cooks: u32,
    pub active_cooks: u32,
    pub budget_usd: f64,
    pub spent_today: Option<f64>,
    pub tokens_today: Option<i64>,
    pub retro_k: u32,
    /// Configured badge text and `#rrggbb` color, if any (see `Badge`).
    pub badge: Option<String>,
    pub color: Option<String>,
    /// The tenant's `about` line.
    pub about: Option<String>,
    /// The tenant's full name (`kitchen.toml` `title`), if set.
    pub title: Option<String>,
    /// The board group (`kitchen.toml` `group`, trimmed; `None` when unset or empty).
    pub group: Option<String>,
}

/// A tenant group: the brigade's top bar shows or hides its tenants (spec
/// 2026-12-09-kitchen-groups).
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    pub tenants: Vec<String>,
}

/// The groups in order of first appearance among the tenants (config order).
pub fn groups(tenants: &[TenantView]) -> Vec<Group> {
    let mut out: Vec<Group> = vec![];
    for t in tenants {
        let Some(name) = t.group.as_deref() else {
            continue;
        };
        match out.iter_mut().find(|g| g.name == name) {
            Some(g) => g.tenants.push(t.id.clone()),
            None => out.push(Group {
                name: name.into(),
                tenants: vec![t.id.clone()],
            }),
        }
    }
    out
}

/// A tenant's scheduled checks on its card: counts by verdict and the next run.
#[derive(Debug, Clone, PartialEq)]
pub struct Checks {
    /// (pass, warn, fail, unknown), as `InspData::counts`.
    pub counts: [u32; 4],
    pub next: Option<DateTime<Utc>>,
}

/// Scheduled jobs (inspector) as one refresh read them.
#[derive(Debug, Clone, Default)]
pub struct InspData {
    pub jobs: Vec<crate::ledger::JobRow>,
    pub files: Vec<crate::ledger::JobFile>,
    /// Each tenant's parsed job file (file order, kind, ladder, accept); `chef` included.
    pub defs: HashMap<String, Vec<crate::inspector::config::Job>>,
    pub states: Vec<crate::ledger::CheckState>,
    /// A job's runs, newest first (last 24).
    pub runs: HashMap<(String, String), Vec<crate::ledger::RunRow>>,
    /// Per-check results of each job's newest run, by run id.
    pub results: HashMap<i64, Vec<(crate::inspector::envelope::CheckResult, u32, Option<String>)>>,
    /// The checks a listed run started a new incident for after an ack, with the new keys.
    pub new_keys: HashMap<i64, Vec<(String, Vec<String>)>>,
    /// The escalation and report questions the states name, open or not, by id.
    pub questions: HashMap<i64, crate::ledger::Question>,
    /// What is paused above or below a job (all, a tenant, a check).
    pub holds: crate::ledger::Holds,
}

impl InspData {
    /// A tenant's checks by verdict: (pass, warn, fail, unknown). `N/A` is not counted.
    pub fn counts(&self, tenant: &str) -> [u32; 4] {
        use crate::inspector::envelope::Verdict;
        let mut c = [0; 4];
        for s in self.states.iter().filter(|s| s.tenant == tenant) {
            match s.verdict {
                Verdict::Pass => c[0] += 1,
                Verdict::Warn => c[1] += 1,
                Verdict::Fail => c[2] += 1,
                Verdict::Unknown => c[3] += 1,
                Verdict::NA => {}
            }
        }
        c
    }

    /// A tenant's checks and its next scheduled run (paused jobs aside); `None` without jobs.
    pub fn checks(&self, tenant: &str) -> Option<Checks> {
        let jobs: Vec<_> = self.jobs.iter().filter(|j| j.tenant == tenant).collect();
        if jobs.is_empty() {
            return None;
        }
        let next = jobs
            .iter()
            .filter(|j| !j.paused)
            .filter_map(|j| j.next_due)
            .min();
        Some(Checks {
            counts: self.counts(tenant),
            next,
        })
    }

    /// The inspector row's text (canvas `Main`): `14 ok · 1 warn · 0 fail · next 14:00`, with
    /// `· 2 unknown` when some are; `no checks` for a tenant without jobs.
    pub fn checks_line(&self, tenant: &str, now: DateTime<Utc>) -> String {
        let Some(c) = self.checks(tenant) else {
            return "no checks".into();
        };
        let [p, w, f, u] = c.counts;
        let mut s = if c.counts == [0; 4] {
            "no results yet".to_string()
        } else {
            format!("{p} ok · {w} warn · {f} fail")
        };
        if u > 0 {
            s.push_str(&format!(" · {u} unknown"));
        }
        if let Some(t) = c.next {
            s.push_str(&format!(" · next {}", super::inspector::clock(t, now)));
        }
        s
    }
}

/// Everything one refresh reads.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    /// Scheduled jobs, their runs and check states.
    pub insp: InspData,
    /// Live agents with a pane (chef, sous, cooks).
    pub agents: Vec<Agent>,
    /// Commis of live cooks, live or finished.
    pub commis: Vec<Agent>,
    /// Task rows of the live cooks.
    pub tasks: Vec<TaskRow>,
    pub human: Vec<Question>,
    pub sous_q: Vec<Question>,
    pub tenants: Vec<TenantView>,
    /// Herdr status per pane, when the snapshot is fresh.
    pub statuses: HashMap<String, AgentStatus>,
    /// Panes Herdr shows with no agent running in them.
    pub asleep: std::collections::HashSet<String>,
    /// Panes with a finished turn the author has not seen, and its `completion_seq`
    /// (`tui::seen`).
    pub unread: HashMap<String, u64>,
    /// Messages waiting for an agent's dialog (ledger `outbox`), by agent id.
    pub queued: HashMap<i64, u32>,
    /// Agents with a `kitchen ask` not settled (open, snoozed, handed, or its answer not yet
    /// delivered): they read waiting whatever their pane does.
    pub asking: std::collections::HashSet<i64>,
    pub now: DateTime<Utc>,
    /// Decided plans whose decision has not reached the sous.
    pub undelivered: Vec<Question>,
    pub snoozed: u32,
    /// Items of every plan shown on the pass, by question id.
    pub plan_items: HashMap<i64, Vec<crate::ledger::PlanItem>>,
    /// Unread notices (`kitchen notice`), newest first.
    pub notices: Vec<NoticeIn>,
    /// Open orders (`kitchen order`), oldest first, those closed today, and how long each tenant's
    /// may stay without news.
    pub orders: Vec<crate::ledger::Order>,
    pub orders_closed: Vec<crate::ledger::Order>,
    pub order_remind: HashMap<String, std::time::Duration>,
    /// Newest tasks first (history tab).
    pub history: Vec<TaskRow>,
    /// Subtask lists of live cooks' tasks, by (tenant, task id).
    pub subtasks: HashMap<(String, String), crate::ledger::SubtaskList>,
    /// Step lists of live cooks' open tasks, by agent id.
    pub steps: HashMap<i64, crate::ledger::StepList>,
    /// The kitchen home's folder name (`orcha`): the chef row's name.
    pub home: Option<String>,
}

/// One line of the pass list.
#[derive(Debug, Clone, PartialEq)]
pub struct PassRow {
    pub qid: i64,
    pub tenant: String,
    pub who: String,
    pub agent_id: i64,
    pub task: Option<String>,
    pub age: String,
    pub first_line: String,
    pub kind: crate::ledger::QKind,
    pub delegated: bool,
    /// A decided plan whose decision did not reach the sous.
    pub undelivered: bool,
}

/// An unread notice as the refresh read it.
#[derive(Debug, Clone, PartialEq)]
pub struct NoticeIn {
    pub notice: crate::ledger::Notice,
    /// Its sender's name, kept when the sender has closed since.
    pub who: String,
    /// The tenant's language: the button's label.
    pub lang: crate::lang::Lang,
}

/// An unread notice on the pass (canvas `PassNotice`): nobody waits on it.
#[derive(Debug, Clone, PartialEq)]
pub struct NoticeRow {
    pub notice: crate::ledger::Notice,
    pub who: String,
    pub lang: crate::lang::Lang,
    pub age: String,
    /// Unread past the tenant's `notice_remind`: on top of the pass, amber.
    pub overdue: bool,
}

/// What the pass lists: a question (its qid) or a notice (its own number).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassItem {
    Question(i64),
    Notice(i64),
}

/// One line of the history tab.
#[derive(Debug, Clone, PartialEq)]
pub struct HistRow {
    pub tenant: String,
    pub task_id: String,
    pub title: String,
    pub status: String,
    pub cost: Option<f64>,
    pub tokens: Option<i64>,
    pub ctx_peak_k: Option<i64>,
    pub retro: String,
    pub started: String,
    pub duration: String,
}

/// Header totals.
#[derive(Debug, Clone, PartialEq)]
pub struct Totals {
    pub spent: Option<f64>,
    pub budget: f64,
    pub tokens: Option<i64>,
    pub cooks: u32,
    pub on_pass: u32,
}

/// The display state of an agent. A waiting question or a blocked pane wins; then a live
/// working pane (a cook resumed or given more after `kitchen done` is at work again); then a
/// failed task; then a finished turn the author has not seen (`unread`, `tui::seen`; over an
/// accepted task too, as Herdr's sidebar shows it); then a finished task; then Herdr's status
/// (the ledger's last state when Herdr is stale; Herdr's own `done` reads idle, since its
/// sidebar keeps the badge per client and the API's may differ). `task` is the newest task's status
/// and whether it counts as accepted: a `done` task shows done only once the sous accepted it
/// (`kitchen accept`); before that the cook rests idle.
pub fn disp_of(
    herdr: Option<AgentStatus>,
    ledger_state: &str,
    task: Option<(&str, bool)>,
    waiting: bool,
    unread: bool,
) -> Disp {
    if waiting || herdr == Some(AgentStatus::Blocked) {
        return Disp::Waiting;
    }
    if herdr == Some(AgentStatus::Working) {
        return Disp::Working;
    }
    match task {
        Some(("failed", _)) => return Disp::Failed,
        _ if unread => return Disp::Unread,
        Some(("done", true)) => return Disp::Done,
        // The cook said done, the sous has not accepted it: no stale `working` revives it.
        Some(("done", false)) if herdr.is_none() => return Disp::Idle,
        _ => {}
    }
    let status = herdr.unwrap_or_else(|| {
        serde_json::from_value(serde_json::Value::String(ledger_state.into())).unwrap_or_default()
    });
    match status {
        AgentStatus::Blocked => Disp::Waiting,
        AgentStatus::Working => Disp::Working,
        _ => Disp::Idle,
    }
}

/// `"6m"`, `"2h"`, `"3d"` since an RFC 3339 timestamp.
pub fn age(since: &str, now: DateTime<Utc>) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(since) else {
        return String::new();
    };
    let m = (now - t.with_timezone(&Utc)).num_minutes().max(0);
    match m {
        0..60 => format!("{m}m"),
        60..1440 => format!("{}h", m / 60),
        _ => format!("{}d", m / 1440),
    }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_string()
}

fn sum_f(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (None, None) => None,
        (x, y) => Some(x.unwrap_or(0.0) + y.unwrap_or(0.0)),
    }
}

fn sum_i(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (None, None) => None,
        (x, y) => Some(x.unwrap_or(0) + y.unwrap_or(0)),
    }
}

fn blank(key: NodeKey, role: NodeRole, name: &str) -> Node {
    Node {
        key,
        role,
        name: name.into(),
        tenant: None,
        agent_id: None,
        kind: String::new(),
        task_id: None,
        title: String::new(),
        disp: Disp::Idle,
        task_status: None,
        needs: false,
        needs_below: 0,
        queued: 0,
        cost_own: None,
        cost_tree: None,
        tok_own: None,
        tok_tree: None,
        tok_gone: None,
        ctx_k: None,
        ctx_window_k: None,
        model: None,
        effort: None,
        age: String::new(),
        retro: None,
        question: None,
        autonomy: None,
        cooks: None,
        budget: None,
        retro_k: None,
        about: None,
        checks: None,
        children: vec![],
    }
}

fn agent_node(a: &Agent, role: NodeRole, i: &Inputs) -> Node {
    let task = i.tasks.iter().rfind(|t| t.agent_id == Some(a.id));
    use crate::ledger::QKind;
    // A plan or a check question names the sous but never blocks its pane.
    let q = i
        .human
        .iter()
        .find(|q| q.agent_id == a.id && !matches!(q.kind, QKind::Plan | QKind::Check));
    let disp = if role == NodeRole::Commis {
        if a.closed_at.is_some() {
            Disp::Done
        } else {
            Disp::Working
        }
    } else if a.session_id.is_some() && i.asleep.contains(&a.pane_id) && q.is_none() {
        // Claude ran here (it has a session) and is gone: asleep, not starting.
        Disp::Asleep
    } else {
        // A scheduled cook's task is the inspector's: nobody accepts it, its `done` is final.
        let accepted = |t: &TaskRow| t.accepted_at.is_some() || a.job.is_some();
        disp_of(
            i.statuses.get(&a.pane_id).copied(),
            &a.state,
            task.map(|t| (t.status.as_str(), accepted(t))),
            q.is_some() || i.asking.contains(&a.id),
            i.unread.contains_key(&a.pane_id),
        )
    };
    let mut n = blank(NodeKey::Agent(a.id), role, &a.name);
    n.tenant = a.tenant.clone();
    n.agent_id = Some(a.id);
    n.kind = a.kind.clone();
    n.task_id = a.task_id.clone();
    n.title = clean_title(
        a.title
            .as_deref()
            .or_else(|| task.and_then(|t| t.title.as_deref()))
            .unwrap_or_default(),
    );
    n.disp = disp;
    n.queued = i.queued.get(&a.id).copied().unwrap_or(0);
    // Needs the author: its own question on the pass (a sous's plan or proposal too), or a
    // blocked pane whose question the sous was not handed.
    let own = i
        .human
        .iter()
        .any(|q| q.agent_id == a.id && q.kind != QKind::Check);
    let delegated = i.sous_q.iter().any(|q| q.agent_id == a.id);
    // An `ask` alone (snoozed, handed, or answered) waits without needing the author.
    let ask_only = q.is_none()
        && i.asking.contains(&a.id)
        && i.statuses.get(&a.pane_id) != Some(&AgentStatus::Blocked);
    n.needs = own || (disp == Disp::Waiting && !delegated && !ask_only);
    n.task_status = task.map(|t| t.status.clone());
    // Herdr's cost covers the whole Claude session; a commis has none of its own, and a
    // pane that never published one reads as unknown, not $0.
    n.cost_own = (role != NodeRole::Commis && a.cost_usd > 0.0).then_some(a.cost_usd);
    n.tok_own = a.tokens;
    n.ctx_k = a.ctx_k;
    n.ctx_window_k = a.ctx_window.map(|w| w / 1000);
    n.model = a.model.clone();
    n.effort = a.effort.clone();
    n.age = age(&a.created_at, i.now);
    n.retro = task.and_then(|t| t.retro.clone());
    n.question = q.map(|q| first_line(&q.text));
    n
}

/// A sous row's summary (canvas `Main`): `1 on the pass · 3 cooks`, the pass left out when
/// nothing waits.
fn sous_line(on_pass: usize, cooks: usize) -> String {
    let cooks = match cooks {
        0 => "no cooks".to_string(),
        1 => "1 cook".to_string(),
        n => format!("{n} cooks"),
    };
    if on_pass == 0 {
        cooks
    } else {
        format!("{on_pass} on the pass · {cooks}")
    }
}

/// A title as the board draws it. Older scheduled cooks carry `⏲ ` in front, which terminals
/// draw two columns wide while it counts as one, so the row would shift.
fn clean_title(t: &str) -> String {
    t.strip_prefix('⏲').map_or(t, str::trim_start).to_string()
}

/// Fill `needs_below` and the subtree sums, bottom-up.
fn roll_up(n: &mut Node) {
    let mut needs = 0;
    let (mut cost, mut tok) = (n.cost_own, sum_i(n.tok_own, n.tok_gone));
    for c in &mut n.children {
        roll_up(c);
        needs += c.needs_below + u32::from(c.needs);
        cost = sum_f(cost, c.cost_tree);
        tok = sum_i(tok, c.tok_tree);
    }
    n.needs_below = needs;
    n.cost_tree = cost;
    n.tok_tree = tok;
}

/// The brigade as a logical tree: chef (or a "kitchen" root) → one node per configured
/// tenant (its sous, or "not started") → that tenant's live cooks → their commis, plus an
/// inspector placeholder per tenant. `parent_id` is used only for commis → cook: phase-1
/// rows do not link sous to the chef, and a restarted sous leaves cooks on a closed row.
pub fn build_tree(i: &Inputs) -> Node {
    let mut root = match i.agents.iter().find(|a| a.role == Role::Chef) {
        Some(chef) => {
            let mut n = agent_node(chef, NodeRole::Chef, i);
            n.key = NodeKey::Root;
            if let Some(home) = i.home.as_deref().filter(|h| !h.is_empty()) {
                n.name = home.into();
            }
            n
        }
        None => blank(NodeKey::Root, NodeRole::Kitchen, "kitchen"),
    };
    let budget: f64 = i.tenants.iter().map(|t| t.budget_usd).sum();
    let spent = i
        .tenants
        .iter()
        .fold(None, |acc, t| sum_f(acc, t.spent_today));
    root.budget = Some((spent, budget));
    root.title = format!("{} tenants", i.tenants.len());
    for t in &i.tenants {
        let mut node = match i
            .agents
            .iter()
            .rfind(|a| a.role == Role::Sous && a.tenant.as_deref() == Some(&t.id))
        {
            Some(s) => {
                let mut n = agent_node(s, NodeRole::Sous, i);
                n.name = t.id.clone();
                n
            }
            None => {
                let mut n = blank(NodeKey::Tenant(t.id.clone()), NodeRole::Tenant, &t.id);
                n.title = "sous not started (S to start)".into();
                n
            }
        };
        node.tenant = Some(t.id.clone());
        node.autonomy = Some(t.autonomy);
        node.cooks = Some((t.active_cooks, t.max_cooks));
        node.budget = Some((t.spent_today, t.budget_usd));
        node.about = t.about.clone();
        node.checks = i.insp.checks(&t.id);
        let cooks: Vec<&Agent> = i
            .agents
            .iter()
            .filter(|a| a.role == Role::Cook && a.tenant.as_deref() == Some(&t.id))
            .collect();
        if node.role == NodeRole::Sous {
            let on_pass = i.human.iter().filter(|q| q.tenant == t.id).count();
            node.title = sous_line(on_pass, cooks.len());
        }
        for c in cooks {
            let mut cn = agent_node(c, NodeRole::Cook, i);
            cn.retro_k = Some(t.retro_k);
            // A finished commis is gone from the tree; its tokens stay in the cook's.
            for m in i.commis.iter().filter(|m| m.parent_id == Some(c.id)) {
                if m.closed_at.is_some() {
                    cn.tok_gone = sum_i(cn.tok_gone, m.tokens);
                } else {
                    cn.children.push(agent_node(m, NodeRole::Commis, i));
                }
            }
            node.children.push(cn);
        }
        let mut insp = blank(
            NodeKey::Inspector(t.id.clone()),
            NodeRole::Inspector,
            "checks",
        );
        insp.tenant = Some(t.id.clone());
        insp.checks = i.insp.checks(&t.id);
        insp.needs = i
            .human
            .iter()
            .any(|q| q.tenant == t.id && q.kind == crate::ledger::QKind::Check);
        insp.title = i.insp.checks_line(&t.id, i.now);
        node.children.push(insp);
        root.children.push(node);
    }
    roll_up(&mut root);
    root
}

/// A tenant's chip on the board: a few letters on the tenant's own color.
#[derive(Debug, Clone, PartialEq)]
pub struct Badge {
    pub text: String,
    /// The tenant's full name: its configured `title`, else its id (the strip's full style).
    pub title: String,
    pub color: ratatui::style::Color,
}

fn is_vowel(c: char) -> bool {
    "aeiouy".contains(c.to_ascii_lowercase())
}

/// A tenant's default three-letter code: a short word as is (`market` → `MRK`); one word: its
/// first letter and next two consonants (`acme` → `ACM`, `harbor` → `HRB`); two words: the
/// first word's first letter and next consonant, then the second word's initial (`bot-c`
/// → `BTC`); more words: the first three initials.
pub fn default_badge(id: &str) -> String {
    let words: Vec<Vec<char>> = id
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.chars().collect())
        .collect();
    // First letter, then the word's consonants, then the earliest letters left; in word order.
    let pick = |w: &[char], n: usize| -> Vec<char> {
        let mut idx: Vec<usize> = std::iter::once(0)
            .chain((1..w.len()).filter(|&i| !is_vowel(w[i])).take(n - 1))
            .collect();
        for i in 1..w.len() {
            if idx.len() >= n {
                break;
            }
            if !idx.contains(&i) {
                idx.push(i);
            }
        }
        idx.sort_unstable();
        idx.into_iter().map(|i| w[i]).collect()
    };
    let code: String = match words.as_slice() {
        [] => "?".into(),
        [w] if w.len() <= 3 => w.iter().collect(),
        [w] => pick(w, 3).into_iter().collect(),
        [a, b] => pick(a, 2).into_iter().chain(b.first().copied()).collect(),
        many => many.iter().take(3).map(|w| w[0]).collect(),
    };
    code.to_uppercase()
}

/// Badge of every tenant: the configured text and color, else `default_badge` and a palette
/// color by tenant order. Default codes never clash: a taken one gets a digit at the end.
pub fn badges(tenants: &[TenantView]) -> HashMap<String, Badge> {
    let mut taken: std::collections::HashSet<String> = tenants
        .iter()
        .filter_map(|t| t.badge.as_ref())
        .map(|b| b.trim().to_uppercase())
        .collect();
    tenants
        .iter()
        .enumerate()
        .map(|(n, t)| {
            let text = match t.badge.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
                Some(b) => b.to_uppercase().chars().take(3).collect(),
                None => {
                    let base = default_badge(&t.id);
                    let mut code = base.clone();
                    let mut k = 2;
                    while taken.contains(&code) {
                        code = format!("{}{k}", base.chars().take(2).collect::<String>());
                        k += 1;
                    }
                    taken.insert(code.clone());
                    code
                }
            };
            let color = t
                .color
                .as_deref()
                .and_then(super::theme::parse_hex)
                .unwrap_or(super::theme::PALETTE[n % super::theme::PALETTE.len()]);
            let title = t
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&t.id)
                .to_string();
            (t.id.clone(), Badge { text, title, color })
        })
        .collect()
}

/// One refresh, ready to draw: what the UI thread receives.
#[derive(Debug, Clone)]
pub struct Model {
    pub badges: HashMap<String, Badge>,
    pub tree: Node,
    pub pass: Vec<PassRow>,
    pub delegated: Vec<PassRow>,
    /// Unread notices, newest first. Apart from `pass`: nothing counts them as questions.
    pub notices: Vec<NoticeRow>,
    /// Open orders, oldest first, and those closed today (the orders tab).
    pub orders: Vec<super::orders::OrderRow>,
    pub orders_closed: Vec<crate::ledger::Order>,
    pub history: Vec<HistRow>,
    pub totals: Totals,
    pub snoozed: u32,
    /// Full rows of everything on the pass, by id (options, kind, raw screen).
    pub questions: HashMap<i64, Question>,
    pub plan_items: HashMap<i64, Vec<crate::ledger::PlanItem>>,
    pub bus_up: bool,
    /// How long Herdr has not answered, when the snapshot is stale.
    pub herdr_stale: Option<std::time::Duration>,
    /// Scheduled jobs for the inspector tab.
    pub insp: InspData,
    /// Tenant ids in config order (the inspector's tenant list), `chef` last when it has jobs.
    pub insp_tenants: Vec<String>,
    /// Subtask lists of live cooks' tasks, by (tenant, task id).
    pub subtasks: HashMap<(String, String), crate::ledger::SubtaskList>,
    /// Step lists of live cooks' open tasks, by agent id.
    pub steps: HashMap<i64, crate::ledger::StepList>,
    /// Tenant groups in config order (the brigade's group segments).
    pub groups: Vec<Group>,
    /// All kitchen's agents as one Herdr state: what the board reports on its own pane.
    pub rollup: crate::tui::presence::Rollup,
    /// Agents with a finished turn the author has not seen, and its `completion_seq`
    /// (`tui::seen`): the row's and the strip's blue.
    pub unread: HashMap<i64, u64>,
    pub now: DateTime<Utc>,
}

/// Progress of a cook's task: `done` counts skipped steps too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub skipped: usize,
    pub total: usize,
}

/// A strip item's rolled-up state (`Model::dot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    /// Something needs the author, or an agent waits: red `●`.
    Waiting,
    /// An agent works: amber `●`.
    Working,
    /// An agent's finish nobody has read (Herdr `done`): blue `●`.
    Unread,
    /// A cook rests without acceptance: green `○`.
    Idle,
    /// Every cook accepted, or none: dim `✓`.
    AllDone,
}

/// What a tenant row tells (`Model::summary`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Summary {
    /// Everything under the tenant that needs the author (cooks, a check's question).
    pub needs: u32,
    /// Cooks that wait on someone else (a question handed to the sous).
    pub waiting: u32,
    pub failed: u32,
    pub working: u32,
    /// Cooks with a finished turn the author has not seen.
    pub unread: u32,
    /// Cooks that said done and wait for the sous's acceptance.
    pub done: u32,
    /// Cooks that rest with their task open, or asleep.
    pub idle: u32,
    pub accepted: u32,
    pub cooks: u32,
    /// The tenant's scheduled checks by verdict.
    pub pass: u32,
    pub fail: u32,
    pub warn: u32,
    pub unknown: u32,
    /// Done (+ skipped) and total over the cooks with progress; `None` when none has any.
    pub prog: Option<(usize, usize)>,
    /// The largest context among the tenant's agents (itself, its cooks, their commis).
    pub ctx_k: Option<i64>,
}

pub fn build_model(i: &Inputs, bus_up: bool, herdr_stale: Option<std::time::Duration>) -> Model {
    let (pass, delegated) = pass_rows(i);
    let questions = i
        .human
        .iter()
        .chain(i.sous_q.iter())
        .chain(i.undelivered.iter())
        .map(|q| (q.id, q.clone()))
        .collect();
    let rollup = crate::tui::presence::Rollup::of(
        pass.len(),
        i.agents
            .iter()
            .chain(i.commis.iter())
            .filter_map(|a| i.statuses.get(&a.pane_id).copied()),
    );
    Model {
        badges: badges(&i.tenants),
        tree: build_tree(i),
        pass,
        delegated,
        notices: i
            .notices
            .iter()
            .map(|n| NoticeRow {
                age: age(&n.notice.created_at, i.now),
                overdue: n.notice.overdue(i.now),
                notice: n.notice.clone(),
                who: n.who.clone(),
                lang: n.lang,
            })
            .collect(),
        orders: super::orders::rows(i),
        orders_closed: i.orders_closed.clone(),
        history: history_rows(&i.history, i.now),
        totals: totals(i),
        snoozed: i.snoozed,
        questions,
        plan_items: i.plan_items.clone(),
        bus_up,
        herdr_stale,
        insp: i.insp.clone(),
        insp_tenants: {
            let mut ids: Vec<String> = i.tenants.iter().map(|t| t.id.clone()).collect();
            // The chef home: with jobs, or a job file (a first jobs section that does not parse).
            let chef = crate::inspector::sched::CHEF;
            if i.insp.jobs.iter().any(|j| j.tenant == chef)
                || i.insp.files.iter().any(|f| f.tenant == chef)
            {
                ids.push(crate::inspector::sched::CHEF.into());
            }
            ids
        },
        subtasks: i.subtasks.clone(),
        steps: i.steps.clone(),
        groups: groups(&i.tenants),
        rollup,
        unread: i
            .agents
            .iter()
            .filter_map(|a| Some((a.id, *i.unread.get(&a.pane_id)?)))
            .collect(),
        now: i.now,
    }
}

impl Model {
    /// The pass in the order it is listed: overdue notices, the questions, other notices.
    pub fn pass_items(&self) -> Vec<PassItem> {
        let notices = |overdue: bool| {
            self.notices
                .iter()
                .filter(move |n| n.overdue == overdue)
                .map(|n| PassItem::Notice(n.notice.id))
        };
        notices(true)
            .chain(self.pass.iter().map(|r| PassItem::Question(r.qid)))
            .chain(notices(false))
            .collect()
    }

    /// The group `tenant` belongs to, if any.
    pub fn group_of(&self, tenant: &str) -> Option<&str> {
        self.groups
            .iter()
            .find(|g| g.tenants.iter().any(|t| t == tenant))
            .map(|g| g.name.as_str())
    }

    /// The subtask list of a cook node's task, if the bus has stored one.
    pub fn subtasks_of(&self, n: &Node) -> Option<&crate::ledger::SubtaskList> {
        if n.role != NodeRole::Cook {
            return None;
        }
        // The poller keys lists by the trimmed task id.
        self.subtasks
            .get(&(n.tenant.clone()?, n.task_id.as_deref()?.trim().to_string()))
    }

    /// The step list of a cook node's open task, when it has steps.
    pub fn steps_of(&self, n: &Node) -> Option<&crate::ledger::StepList> {
        if n.role != NodeRole::Cook {
            return None;
        }
        self.steps.get(&n.agent_id?).filter(|l| !l.items.is_empty())
    }

    /// A cook's progress: its tracker subtasks when the list has items, else its steps
    /// (spec 2026-12-10-kitchen-names-and-steps §6).
    pub fn progress_of(&self, n: &Node) -> Option<Progress> {
        if let Some(l) = self.subtasks_of(n).filter(|l| !l.items.is_empty()) {
            let (done, total) = crate::subtasks::progress(&l.items);
            return Some(Progress {
                done,
                skipped: 0,
                total,
            });
        }
        let l = self.steps_of(n)?;
        let count = |s: &str| l.items.iter().filter(|i| i.state == s).count();
        Some(Progress {
            done: count("done") + count("skipped"),
            skipped: count("skipped"),
            total: l.items.len(),
        })
    }

    /// A tenant row's summary (spec 2026-12-13 brigade focus, goal 4): its cooks by state,
    /// its checks, their progress summed and the largest context among its agents.
    pub fn summary(&self, tenant: &Node) -> Summary {
        let mut s = Summary {
            needs: tenant.needs_below,
            ..Default::default()
        };
        // The table's tree holds the calm cooks under one node (`rest_node`).
        let cooks = tenant
            .children
            .iter()
            .flat_map(|c| match c.role {
                NodeRole::Rest => c.children.as_slice(),
                _ => std::slice::from_ref(c),
            })
            .filter(|c| c.role == NodeRole::Cook);
        for c in cooks {
            s.cooks += 1;
            match c.disp {
                // Counted in `needs`.
                _ if c.needs => {}
                Disp::Waiting => s.waiting += 1,
                Disp::Failed => s.failed += 1,
                Disp::Working => s.working += 1,
                Disp::Unread => s.unread += 1,
                // Said done, not yet accepted by the sous.
                Disp::Idle if c.task_status.as_deref() == Some("done") => s.done += 1,
                Disp::Done => s.accepted += 1,
                Disp::Idle | Disp::Asleep => s.idle += 1,
            }
            if let Some(p) = self.progress_of(c) {
                let (d, t) = s.prog.unwrap_or((0, 0));
                s.prog = Some((d + p.done, t + p.total));
            }
        }
        if let Some(counts) = tenant.checks.as_ref().map(|c| c.counts) {
            [s.pass, s.warn, s.fail, s.unknown] = counts;
        }
        fn max_ctx(n: &Node) -> Option<i64> {
            n.children
                .iter()
                .map(max_ctx)
                .fold(n.ctx_k, |a, b| a.max(b))
        }
        s.ctx_k = max_ctx(tenant);
        s
    }

    /// A strip item's dot (spec 2026-12-14 tenant strip): `n` and everything under it rolled
    /// up, as Herdr rolls up a workspace, then green while a cook rests unaccepted.
    pub fn dot(&self, n: &Node) -> Dot {
        fn all(n: &Node) -> Vec<&Node> {
            std::iter::once(n)
                .chain(n.children.iter().flat_map(all))
                .collect()
        }
        let nodes = all(n);
        let any = |f: &dyn Fn(&Node) -> bool| nodes.iter().any(|x| f(x));
        if any(&|x| x.needs || x.disp == Disp::Waiting) {
            Dot::Waiting
        } else if any(&|x| x.disp == Disp::Working) {
            Dot::Working
        } else if any(&|x| x.disp == Disp::Unread) {
            Dot::Unread
        } else if any(&|x| x.role == NodeRole::Cook && matches!(x.disp, Disp::Idle | Disp::Asleep))
        {
            Dot::Idle
        } else {
            Dot::AllDone
        }
    }

    /// A model with nothing in it (before the first refresh).
    pub fn empty() -> Self {
        build_model(
            &Inputs {
                now: Utc::now(),
                ..Default::default()
            },
            true,
            None,
        )
    }
}

fn pass_row(q: &Question, i: &Inputs) -> PassRow {
    let asker = i
        .agents
        .iter()
        .chain(i.commis.iter())
        .find(|a| a.id == q.agent_id);
    PassRow {
        qid: q.id,
        tenant: q.tenant.clone(),
        who: asker.map_or_else(|| "?".into(), |a| a.name.clone()),
        agent_id: q.agent_id,
        task: asker.and_then(|a| a.task_id.clone()),
        age: age(&q.asked_at, i.now),
        first_line: first_line(&q.text),
        kind: q.kind,
        delegated: q.owner == "sous",
        undelivered: false,
    }
}

/// The pass: the human queue in ledger order (priority, then age), then decided plans not
/// yet delivered; and, separately, the questions delegated to a sous.
pub fn pass_rows(i: &Inputs) -> (Vec<PassRow>, Vec<PassRow>) {
    let mut rows: Vec<PassRow> = i.human.iter().map(|q| pass_row(q, i)).collect();
    rows.extend(i.undelivered.iter().map(|q| PassRow {
        undelivered: true,
        ..pass_row(q, i)
    }));
    (rows, i.sous_q.iter().map(|q| pass_row(q, i)).collect())
}

fn matches(n: &Node, q: &str) -> bool {
    [
        Some(n.name.as_str()),
        n.tenant.as_deref(),
        n.task_id.as_deref(),
        Some(n.title.as_str()),
    ]
    .into_iter()
    .flatten()
    .any(|s| s.to_lowercase().contains(q))
}

/// The subtree of nodes matching `q` (case-insensitive over name, tenant, task, title),
/// with their ancestors; a matching node keeps all its children. `None` if nothing matches.
pub fn filter_tree(n: &Node, q: &str) -> Option<Node> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Some(n.clone());
    }
    fn go(n: &Node, q: &str, root: bool) -> Option<Node> {
        if !root && matches(n, q) {
            return Some(n.clone());
        }
        let kids: Vec<Node> = n.children.iter().filter_map(|c| go(c, q, false)).collect();
        if kids.is_empty() {
            return None;
        }
        Some(Node {
            children: kids,
            ..n.clone()
        })
    }
    go(n, &q, true)
}

fn duration(from: &str, to: Option<&str>, now: DateTime<Utc>) -> String {
    let parse = |s: &str| {
        DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|t| t.with_timezone(&Utc))
    };
    let Some(start) = parse(from) else {
        return String::new();
    };
    let end = to.and_then(parse);
    let m = (end.unwrap_or(now) - start).num_minutes().max(0);
    let text = if m < 60 {
        format!("{m}m")
    } else {
        format!("{}h {:02}m", m / 60, m % 60)
    };
    if end.is_none() {
        format!("{text}…")
    } else {
        text
    }
}

pub fn history_rows(tasks: &[TaskRow], now: DateTime<Utc>) -> Vec<HistRow> {
    tasks
        .iter()
        .map(|t| HistRow {
            tenant: t.tenant.clone(),
            task_id: t.task_id.clone(),
            title: t.title.clone().unwrap_or_default(),
            status: t.status.clone(),
            cost: t.cost_usd,
            tokens: t.tokens,
            ctx_peak_k: t.ctx_peak_k,
            retro: t.retro.clone().unwrap_or_else(|| "—".into()),
            started: age(&t.started_at, now),
            duration: duration(&t.started_at, t.ended_at.as_deref(), now),
        })
        .collect()
}

pub fn totals(i: &Inputs) -> Totals {
    Totals {
        spent: i
            .tenants
            .iter()
            .fold(None, |acc, t| sum_f(acc, t.spent_today)),
        budget: i.tenants.iter().map(|t| t.budget_usd).sum(),
        tokens: i
            .tenants
            .iter()
            .fold(None, |acc, t| sum_i(acc, t.tokens_today)),
        cooks: i.tenants.iter().map(|t| t.active_cooks).sum(),
        on_pass: i.human.len() as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{QKind, QStatus};

    /// `super::disp_of` with nothing unread.
    fn disp_of(
        herdr: Option<AgentStatus>,
        ledger_state: &str,
        task: Option<(&str, bool)>,
        waiting: bool,
    ) -> Disp {
        super::disp_of(herdr, ledger_state, task, waiting, false)
    }

    fn agent(id: i64, role: Role, tenant: Option<&str>, parent: Option<i64>) -> Agent {
        Agent {
            id,
            tenant: tenant.map(String::from),
            role,
            parent_id: parent,
            pane_id: format!("p{id}"),
            session_id: None,
            name: format!("{}{id}", role.as_str()),
            task_id: (role == Role::Cook).then(|| format!("T-{id}")),
            title: (role == Role::Cook).then(|| format!("task {id}")),
            state: "idle".into(),
            cost_usd: 0.0,
            created_at: "2026-11-21T10:00:00+00:00".into(),
            closed_at: None,
            tokens: None,
            ctx_k: None,
            ctx_peak_k: None,
            job: None,
            model: None,
            effort: None,
            kind: "claude".into(),
            ctx_window: None,
        }
    }

    fn tenant(id: &str) -> TenantView {
        TenantView {
            id: id.into(),
            priority: 1,
            autonomy: Autonomy::Command,
            max_cooks: 3,
            active_cooks: 0,
            budget_usd: 50.0,
            spent_today: None,
            tokens_today: None,
            retro_k: 200,
            badge: None,
            color: None,
            about: None,
            title: None,
            group: None,
        }
    }

    #[test]
    fn groups_follow_first_appearance() {
        let mut ts = vec![tenant("a"), tenant("b"), tenant("c"), tenant("d")];
        ts[0].group = Some("work".into());
        ts[1].group = Some("home".into());
        ts[3].group = Some("work".into());
        let m = build_model(
            &Inputs {
                tenants: ts,
                ..Default::default()
            },
            true,
            None,
        );
        assert_eq!(
            m.groups,
            vec![
                Group {
                    name: "work".into(),
                    tenants: vec!["a".into(), "d".into()]
                },
                Group {
                    name: "home".into(),
                    tenants: vec!["b".into()]
                },
            ]
        );
        assert_eq!(m.group_of("c"), None);
        assert_eq!(m.group_of("d"), Some("work"));
    }

    #[test]
    fn tenant_badges_default_to_initials_and_the_palette_and_follow_config() {
        let mut i = Inputs {
            tenants: vec![
                tenant("acme"),
                tenant("bot-b"),
                tenant("nova"),
                tenant("market"),
            ],
            ..Default::default()
        };
        i.tenants[2].badge = Some("v".into());
        i.tenants[2].color = Some("#112233".into());
        i.tenants[3].color = Some("not a color".into());
        i.tenants[3].title = Some(" Marketplace ".into());
        let m = build_model(&i, true, None);
        let b = |text: &str, title: &str, color| Badge {
            text: text.into(),
            title: title.into(),
            color,
        };
        assert_eq!(
            m.badges["acme"],
            b("ACM", "acme", crate::tui::theme::PALETTE[0]),
            "the title defaults to the id"
        );
        assert_eq!(
            m.badges["bot-b"],
            b("BTB", "bot-b", crate::tui::theme::PALETTE[1])
        );
        assert_eq!(
            m.badges["nova"],
            b("V", "nova", ratatui::style::Color::Rgb(0x11, 0x22, 0x33))
        );
        assert_eq!(
            m.badges["market"].color,
            crate::tui::theme::PALETTE[3],
            "a bad color falls back to the palette"
        );
        assert_eq!(
            m.badges["market"].title, "Marketplace",
            "a configured title, trimmed"
        );
    }

    #[test]
    fn default_badges_are_three_letters_and_unique() {
        for (id, want) in [
            ("acme", "ACM"),
            ("nova", "NOV"),
            ("market", "MRK"),
            ("harbor", "HRB"),
            ("beacon", "BCN"),
            ("bot-c", "BTC"),
            ("bot-a", "BTA"),
            ("a-b-c-d", "ABC"),
            ("audio", "AUD"),
        ] {
            assert_eq!(default_badge(id), want, "{id}");
        }
        let i = Inputs {
            tenants: vec![tenant("acme"), tenant("acm"), tenant("a-c-m")],
            ..Default::default()
        };
        let m = build_model(&i, true, None);
        let codes: std::collections::HashSet<_> =
            m.badges.values().map(|b| b.text.clone()).collect();
        assert_eq!(
            codes.len(),
            3,
            "clashing defaults are told apart: {:?}",
            m.badges
        );
        assert_eq!(m.badges["acme"].text, "ACM", "the first keeps its code");
    }

    fn question(id: i64, agent_id: i64, tenant: &str) -> Question {
        Question {
            id,
            tenant: tenant.into(),
            agent_id,
            owner: "human".into(),
            kind: QKind::Dialog,
            text: "Block the IPs?\nmore".into(),
            options: vec!["yes".into()],
            type_option: None,
            raw: None,
            status: QStatus::Open,
            answer: None,
            asked_at: "2026-11-21T10:30:00+00:00".into(),
            snooze_until: None,
            notified_at: None,
            decision_delivered_at: None,
            multi: false,
        }
    }

    fn inputs(agents: Vec<Agent>, tenants: &[&str]) -> Inputs {
        Inputs {
            agents,
            tenants: tenants.iter().map(|t| tenant(t)).collect(),
            now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
            ..Default::default()
        }
    }

    fn find<'a>(n: &'a Node, key: &NodeKey) -> Option<&'a Node> {
        if &n.key == key {
            return Some(n);
        }
        n.children.iter().find_map(|c| find(c, key))
    }

    /// An agent with a `kitchen ask` not settled waits, whatever its pane does; a snoozed one
    /// does not need the author.
    #[test]
    fn an_agent_with_an_open_ask_reads_waiting() {
        let mut i = inputs(
            vec![
                agent(5, Role::Sous, Some("a"), None),
                agent(7, Role::Cook, Some("a"), Some(5)),
            ],
            &["a"],
        );
        i.statuses.insert("p7".into(), AgentStatus::Working);
        i.asking.insert(7);
        let m = build_model(&i, true, None);
        let n = find(&m.tree, &NodeKey::Agent(7)).unwrap();
        assert_eq!((n.disp, n.needs), (Disp::Waiting, false));
        // Not snoozed: it is on the pass, the author's.
        let mut q = question(1, 7, "a");
        q.kind = crate::ledger::QKind::Ask;
        i.human.push(q);
        let m = build_model(&i, true, None);
        let n = find(&m.tree, &NodeKey::Agent(7)).unwrap();
        assert_eq!((n.disp, n.needs), (Disp::Waiting, true));
    }

    #[test]
    fn a_strip_dot_rolls_up_the_items_agents() {
        let dot_of = |setup: &dyn Fn(&mut Inputs)| {
            let mut i = inputs(
                vec![
                    agent(1, Role::Chef, None, None),
                    agent(5, Role::Sous, Some("a"), None),
                    agent(7, Role::Cook, Some("a"), None),
                ],
                &["a", "b"],
            );
            i.statuses.insert("p5".into(), AgentStatus::Idle);
            setup(&mut i);
            let m = build_model(&i, true, None);
            (
                m.dot(find(&m.tree, &NodeKey::Agent(5)).unwrap()),
                m.dot(find(&m.tree, &NodeKey::Tenant("b".into())).unwrap()),
            )
        };
        let done = |i: &mut Inputs, accepted: bool| {
            let mut t = task(
                "T-7",
                "done",
                "2026-11-21T10:00:00Z",
                Some("2026-11-21T10:30:00Z"),
            );
            t.agent_id = Some(7);
            t.accepted_at = accepted.then(|| "2026-11-21T10:40:00Z".into());
            i.tasks.push(t);
        };
        assert_eq!(
            dot_of(&|i| i.human = vec![question(1, 7, "a")]).0,
            Dot::Waiting
        );
        assert_eq!(
            dot_of(&|i| _ = i.statuses.insert("p7".into(), AgentStatus::Working)).0,
            Dot::Working
        );
        assert_eq!(
            dot_of(&|i| _ = i.statuses.insert("p5".into(), AgentStatus::Working)).0,
            Dot::Working,
            "the sous counts"
        );
        assert_eq!(
            dot_of(&|i| _ = i.unread.insert("p7".into(), 3)).0,
            Dot::Unread
        );
        assert_ne!(
            dot_of(&|i| _ = i.statuses.insert("p7".into(), AgentStatus::Done)).0,
            Dot::Unread,
            "Herdr's API `done` is not the sidebar's"
        );
        assert_eq!(
            dot_of(&|i| _ = i.statuses.insert("p7".into(), AgentStatus::Idle)).0,
            Dot::Idle,
            "a cook rests"
        );
        let (accepted, none) = dot_of(&|i| {
            i.statuses.insert("p7".into(), AgentStatus::Idle);
            done(i, true);
        });
        assert_eq!(
            (accepted, none),
            (Dot::AllDone, Dot::AllDone),
            "every cook accepted; no cooks at all"
        );
        assert_eq!(
            dot_of(&|i| {
                i.statuses.insert("p7".into(), AgentStatus::Idle);
                done(i, false);
            })
            .0,
            Dot::Idle,
            "done, not accepted"
        );
    }

    fn task(id: &str, status: &str, started: &str, ended: Option<&str>) -> TaskRow {
        TaskRow {
            tenant: "a".into(),
            task_id: id.into(),
            title: Some(format!("title {id}")),
            status: status.into(),
            agent_id: None,
            retro: Some("skipped <200k".into()),
            started_at: started.into(),
            ended_at: ended.map(String::from),
            cost_usd: Some(1.5),
            tokens: Some(12_000),
            ctx_peak_k: Some(40),
            r#ref: None,
            short: None,
            accepted_at: None,
        }
    }

    #[test]
    fn pass_rows_keep_queue_order_and_mark_delegated_and_undelivered() {
        let mut i = inputs(
            vec![
                agent(7, Role::Cook, Some("a"), None),
                agent(8, Role::Cook, Some("a"), None),
            ],
            &["a"],
        );
        let mut d = question(3, 8, "a");
        d.owner = "sous".into();
        i.human = vec![question(2, 7, "a"), question(1, 8, "a")];
        i.sous_q = vec![d];
        let mut plan = question(4, 5, "a");
        plan.kind = QKind::Plan;
        plan.status = QStatus::Answered;
        i.undelivered = vec![plan];
        let (rows, delegated) = pass_rows(&i);
        assert_eq!(
            rows.iter().map(|r| r.qid).collect::<Vec<_>>(),
            vec![2, 1, 4]
        );
        assert_eq!(rows[0].who, "cook7");
        assert_eq!(rows[0].task.as_deref(), Some("T-7"));
        assert_eq!(rows[0].age, "30m");
        assert_eq!(rows[0].first_line, "Block the IPs?");
        assert!(rows[2].undelivered && !rows[0].undelivered);
        assert_eq!(
            delegated
                .iter()
                .map(|r| (r.qid, r.delegated))
                .collect::<Vec<_>>(),
            vec![(3, true)]
        );
    }

    #[test]
    fn filter_keeps_ancestors() {
        let t = build_tree(&inputs(
            vec![
                agent(5, Role::Sous, Some("a"), None),
                agent(7, Role::Cook, Some("a"), None),
                agent(8, Role::Cook, Some("a"), None),
            ],
            &["a", "b"],
        ));
        let f = filter_tree(&t, "T-8").unwrap();
        assert_eq!(f.children.len(), 1, "tenant b dropped");
        let cooks: Vec<_> = f.children[0].children.iter().map(|c| c.agent_id).collect();
        assert_eq!(cooks, vec![Some(8)]);
        assert!(filter_tree(&t, "zzz").is_none());
        assert_eq!(filter_tree(&t, "").unwrap(), t);
        let by_tenant = filter_tree(&t, "B").unwrap();
        assert_eq!(by_tenant.children.len(), 1);
        assert_eq!(by_tenant.children[0].name, "b");
    }

    #[test]
    fn history_newest_first_with_duration() {
        let now: DateTime<Utc> = "2026-11-21T12:00:00+00:00".parse().unwrap();
        let rows = history_rows(
            &[
                task("T-2", "in progress", "2026-11-21T11:30:00+00:00", None),
                task(
                    "T-1",
                    "done",
                    "2026-11-21T09:00:00+00:00",
                    Some("2026-11-21T10:05:00+00:00"),
                ),
            ],
            now,
        );
        assert_eq!(rows[0].duration, "30m…");
        assert_eq!(rows[1].duration, "1h 05m");
        assert_eq!(rows[1].retro, "skipped <200k");
        assert_eq!(rows[1].started, "3h");
    }

    #[test]
    fn totals_sum_tenants() {
        let mut i = inputs(vec![], &["a", "b"]);
        i.tenants[0].spent_today = Some(2.0);
        i.tenants[0].active_cooks = 2;
        i.tenants[1].tokens_today = Some(500);
        i.human = vec![question(1, 7, "a")];
        let t = totals(&i);
        assert_eq!(
            t,
            Totals {
                spent: Some(2.0),
                budget: 100.0,
                tokens: Some(500),
                cooks: 2,
                on_pass: 1
            }
        );
    }

    #[test]
    fn age_formats() {
        let now: DateTime<Utc> = "2026-11-21T12:00:00+00:00".parse().unwrap();
        assert_eq!(age("2026-11-21T11:54:00+00:00", now), "6m");
        assert_eq!(age("2026-11-21T10:00:00+00:00", now), "2h");
        assert_eq!(age("2026-11-18T12:00:00+00:00", now), "3d");
        assert_eq!(age("garbage", now), "");
    }

    #[test]
    fn tree_without_chef_has_kitchen_root() {
        let t = build_tree(&inputs(vec![], &["a", "b"]));
        assert_eq!(t.role, NodeRole::Kitchen);
        assert_eq!(t.key, NodeKey::Root);
        let names: Vec<_> = t.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b"]);
    }

    #[test]
    fn chef_is_the_root_when_registered() {
        let t = build_tree(&inputs(vec![agent(1, Role::Chef, None, None)], &["a"]));
        assert_eq!((t.role, t.agent_id), (NodeRole::Chef, Some(1)));
    }

    #[test]
    fn tenant_without_sous_shows_not_started() {
        let t = build_tree(&inputs(vec![], &["a"]));
        let a = &t.children[0];
        assert_eq!(a.role, NodeRole::Tenant);
        assert_eq!(a.key, NodeKey::Tenant("a".into()));
        assert_eq!(a.tenant.as_deref(), Some("a"));
        assert!(a.title.contains("sous not started"), "{}", a.title);
        assert_eq!(a.children.last().unwrap().role, NodeRole::Inspector);
    }

    #[test]
    fn restarted_sous_keeps_cooks_under_tenant() {
        // The cook's parent_id points at a sous row that is closed now.
        let t = build_tree(&inputs(
            vec![
                agent(5, Role::Sous, Some("a"), None),
                agent(7, Role::Cook, Some("a"), Some(2)),
            ],
            &["a"],
        ));
        let sous = find(&t, &NodeKey::Agent(5)).unwrap();
        assert_eq!(sous.role, NodeRole::Sous);
        assert!(sous.children.iter().any(|c| c.key == NodeKey::Agent(7)));
    }

    #[test]
    fn commis_under_their_cook() {
        let mut i = inputs(vec![agent(7, Role::Cook, Some("a"), None)], &["a"]);
        let mut done = agent(9, Role::Commis, Some("a"), Some(7));
        done.closed_at = Some("2026-11-21T10:50:00+00:00".into());
        i.commis = vec![agent(8, Role::Commis, Some("a"), Some(7)), done];
        let t = build_tree(&i);
        let cook = find(&t, &NodeKey::Agent(7)).unwrap();
        let kids: Vec<_> = cook.children.iter().map(|c| (c.agent_id, c.disp)).collect();
        assert_eq!(
            kids,
            vec![(Some(8), Disp::Working)],
            "a finished commis is gone from the tree"
        );
    }

    #[test]
    fn a_finished_commis_keeps_its_tokens_in_the_cooks_tree() {
        let mut cook = agent(7, Role::Cook, Some("a"), None);
        cook.tokens = Some(1000);
        let mut i = inputs(vec![cook], &["a"]);
        let mut done = agent(9, Role::Commis, Some("a"), Some(7));
        done.closed_at = Some("2026-11-21T10:50:00+00:00".into());
        done.tokens = Some(400);
        i.commis = vec![done];
        let t = build_tree(&i);
        let c = find(&t, &NodeKey::Agent(7)).unwrap();
        assert!(c.children.is_empty());
        assert_eq!((c.tok_own, c.tok_tree), (Some(1000), Some(1400)));
    }

    #[test]
    fn an_agent_whose_claude_is_gone_from_its_pane_is_asleep() {
        let mut sous = agent(5, Role::Sous, Some("a"), None);
        sous.session_id = Some("s-5".into());
        let fresh = agent(6, Role::Sous, Some("b"), None);
        let i = Inputs {
            agents: vec![sous, fresh],
            asleep: ["p5".to_string(), "p6".to_string()].into(),
            tenants: vec![tenant("a"), tenant("b")],
            ..Default::default()
        };
        let t = build_tree(&i);
        assert_eq!(find(&t, &NodeKey::Agent(5)).unwrap().disp, Disp::Asleep);
        assert_ne!(
            find(&t, &NodeKey::Agent(6)).unwrap().disp,
            Disp::Asleep,
            "no session yet: still starting"
        );
    }

    #[test]
    fn herdr_done_is_idle_task_done_is_done() {
        assert_eq!(
            disp_of(Some(AgentStatus::Done), "done", None, false),
            Disp::Idle,
            "the API's done is not the sidebar's"
        );
        assert_eq!(
            disp_of(Some(AgentStatus::Working), "idle", None, false),
            Disp::Working
        );
        assert_eq!(
            disp_of(Some(AgentStatus::Blocked), "idle", None, false),
            Disp::Waiting
        );
        assert_eq!(
            disp_of(None, "working", None, false),
            Disp::Working,
            "ledger state when stale"
        );
        assert_eq!(
            disp_of(Some(AgentStatus::Idle), "idle", None, true),
            Disp::Waiting
        );
        assert_eq!(
            disp_of(Some(AgentStatus::Idle), "idle", Some(("done", true)), false),
            Disp::Done
        );
        assert_eq!(
            disp_of(
                Some(AgentStatus::Idle),
                "idle",
                Some(("failed", false)),
                false
            ),
            Disp::Failed
        );
        assert_eq!(
            disp_of(
                Some(AgentStatus::Unknown),
                "unknown",
                Some(("in progress", false)),
                false
            ),
            Disp::Idle
        );
    }

    #[test]
    fn a_done_cook_at_work_again_shows_its_pane() {
        // Resumed or given more work after `kitchen done`: the live pane wins.
        assert_eq!(
            disp_of(
                Some(AgentStatus::Working),
                "idle",
                Some(("done", true)),
                false
            ),
            Disp::Working
        );
        assert_eq!(
            disp_of(
                Some(AgentStatus::Blocked),
                "idle",
                Some(("done", true)),
                false
            ),
            Disp::Waiting
        );
        assert_eq!(
            disp_of(Some(AgentStatus::Idle), "idle", Some(("done", true)), true),
            Disp::Waiting
        );
        assert_eq!(
            disp_of(
                Some(AgentStatus::Working),
                "idle",
                Some(("failed", false)),
                false
            ),
            Disp::Working
        );
        assert_eq!(
            disp_of(None, "working", Some(("done", true)), false),
            Disp::Done,
            "a stale ledger state does not revive it"
        );
    }

    #[test]
    fn a_done_task_shows_done_only_once_accepted() {
        // `kitchen done` alone is the cook's word; ✓ needs the sous's `kitchen accept`.
        assert_eq!(
            disp_of(
                Some(AgentStatus::Idle),
                "idle",
                Some(("done", false)),
                false
            ),
            Disp::Idle
        );
        assert_eq!(
            disp_of(
                Some(AgentStatus::Done),
                "done",
                Some(("done", false)),
                false
            ),
            Disp::Idle
        );
        assert_eq!(
            disp_of(Some(AgentStatus::Idle), "idle", Some(("done", true)), false),
            Disp::Done
        );
        assert_eq!(
            disp_of(
                Some(AgentStatus::Idle),
                "idle",
                Some(("failed", false)),
                false
            ),
            Disp::Failed
        );
    }

    #[test]
    fn an_unread_finish_shows_over_idle_and_done() {
        // Herdr's `done` (a finished turn not yet looked at) wins over resting and accepted,
        // gives way to working, waiting and a failed task (canvas `Main`, `Legend`).
        let unread = |h, t, w| super::disp_of(Some(h), "idle", t, w, true);
        assert_eq!(
            unread(AgentStatus::Idle, Some(("done", true)), false),
            Disp::Unread
        );
        assert_eq!(
            unread(AgentStatus::Idle, Some(("done", false)), false),
            Disp::Unread
        );
        assert_eq!(
            unread(AgentStatus::Idle, Some(("in progress", false)), false),
            Disp::Unread
        );
        assert_eq!(unread(AgentStatus::Idle, None, false), Disp::Unread);
        assert_eq!(
            unread(AgentStatus::Idle, Some(("failed", false)), false),
            Disp::Failed
        );
        assert_eq!(unread(AgentStatus::Idle, None, true), Disp::Waiting);
        assert_eq!(unread(AgentStatus::Working, None, false), Disp::Working);
    }

    #[test]
    fn a_cook_with_a_done_unaccepted_task_rests_idle() {
        let mut i = inputs(
            vec![
                agent(1, Role::Chef, None, None),
                agent(2, Role::Sous, Some("a"), Some(1)),
                agent(3, Role::Cook, Some("a"), Some(2)),
            ],
            &["a"],
        );
        i.statuses.insert("p3".into(), AgentStatus::Idle);
        let mut t = task(
            "T-1",
            "done",
            "2026-12-11T10:00:00Z",
            Some("2026-12-11T10:05:00Z"),
        );
        t.agent_id = Some(3);
        i.tasks.push(t.clone());
        assert_eq!(
            find(&build_tree(&i), &NodeKey::Agent(3)).unwrap().disp,
            Disp::Idle
        );
        i.tasks[0].accepted_at = Some("2026-12-11T10:06:00Z".into());
        assert_eq!(
            find(&build_tree(&i), &NodeKey::Agent(3)).unwrap().disp,
            Disp::Done
        );
    }

    fn brigade_a() -> Inputs {
        inputs(
            vec![
                agent(1, Role::Chef, None, None),
                agent(5, Role::Sous, Some("a"), None),
                agent(7, Role::Cook, Some("a"), None),
            ],
            &["a", "b"],
        )
    }

    #[test]
    fn cook_with_a_question_needs_you() {
        let mut i = brigade_a();
        i.human = vec![question(1, 7, "a")];
        let t = build_tree(&i);
        assert!(!t.needs);
        assert_eq!(t.needs_below, 1);
        let sous = find(&t, &NodeKey::Agent(5)).unwrap();
        assert_eq!((sous.needs, sous.needs_below), (false, 1));
        let cook = find(&t, &NodeKey::Agent(7)).unwrap();
        assert_eq!(
            (cook.disp, cook.needs, cook.needs_below),
            (Disp::Waiting, true, 0)
        );
        assert_eq!(cook.question.as_deref(), Some("Block the IPs?"));
        assert_eq!(
            find(&t, &NodeKey::Tenant("b".into())).unwrap().needs_below,
            0
        );
    }

    #[test]
    fn check_question_marks_the_inspector_not_the_sous() {
        let mut i = brigade_a();
        let mut q = question(1, 5, "a");
        q.kind = QKind::Check;
        i.human = vec![q];
        let t = build_tree(&i);
        assert!(
            find(&t, &NodeKey::Inspector("a".into())).unwrap().needs,
            "the check's row"
        );
        let sous = find(&t, &NodeKey::Agent(5)).unwrap();
        assert!(!sous.needs, "the sous only relays it");
        assert_ne!(
            sous.disp,
            Disp::Waiting,
            "its pane is not blocked by a check"
        );
        assert_eq!(sous.needs_below, 1);
        assert_eq!(t.needs_below, 1);
    }

    #[test]
    fn proposal_and_plan_mark_the_sous() {
        for kind in [QKind::Proposal, QKind::Plan] {
            let mut i = brigade_a();
            let mut q = question(1, 5, "a");
            q.kind = kind;
            i.human = vec![q];
            let t = build_tree(&i);
            assert!(find(&t, &NodeKey::Agent(5)).unwrap().needs, "{kind:?}");
            assert_eq!(t.needs_below, 1, "{kind:?}");
        }
    }

    #[test]
    fn delegated_question_does_not_need_you() {
        let mut i = brigade_a();
        i.statuses.insert("p7".into(), AgentStatus::Blocked);
        let mut q = question(1, 7, "a");
        q.owner = "sous".into();
        i.sous_q = vec![q];
        let t = build_tree(&i);
        assert!(
            !find(&t, &NodeKey::Agent(7)).unwrap().needs,
            "the sous decides it"
        );
        assert_eq!(t.needs_below, 0);
    }

    #[test]
    fn summary_counts_cooks_checks_progress_and_ctx() {
        let mut sous = agent(5, Role::Sous, Some("a"), None);
        sous.ctx_k = Some(100);
        let mut working = agent(8, Role::Cook, Some("a"), None);
        working.ctx_k = Some(300);
        let mut i = inputs(
            vec![
                agent(1, Role::Chef, None, None),
                sous,
                agent(7, Role::Cook, Some("a"), None),
                working,
                agent(10, Role::Cook, Some("a"), None),
                agent(11, Role::Cook, Some("a"), None),
                agent(12, Role::Cook, Some("a"), None),
            ],
            &["a"],
        );
        i.human = vec![question(1, 7, "a")];
        i.statuses.insert("p8".into(), AgentStatus::Working);
        i.statuses.insert("p12".into(), AgentStatus::Idle);
        i.unread.insert("p12".into(), 9);
        for (id, accepted) in [(10, None), (11, Some("2026-11-21T10:40:00Z"))] {
            i.statuses.insert(format!("p{id}"), AgentStatus::Idle);
            let mut t = task(
                &format!("T-{id}"),
                "done",
                "2026-11-21T10:00:00Z",
                Some("2026-11-21T10:30:00Z"),
            );
            t.agent_id = Some(id);
            t.accepted_at = accepted.map(String::from);
            i.tasks.push(t);
        }
        let mut m = build_model(&i, true, None);
        let step = |idx, state: &str| crate::ledger::Step {
            idx,
            title: format!("s{idx}"),
            required: false,
            own: false,
            state: state.into(),
            why: None,
            split: false,
            group: None,
        };
        let states = ["done", "done", "open", "open", "open"];
        m.steps.insert(
            8,
            crate::ledger::StepList {
                template: None,
                why: None,
                items: states
                    .iter()
                    .enumerate()
                    .map(|(k, s)| step(k as u32, s))
                    .collect(),
            },
        );
        let mut tenant = find(&m.tree, &NodeKey::Agent(5)).unwrap().clone();
        tenant.checks = Some(Checks {
            counts: [3, 1, 1, 0],
            next: None,
        });
        assert_eq!(
            m.summary(&tenant),
            Summary {
                needs: 1,
                working: 1,
                unread: 1,
                done: 1,
                accepted: 1,
                cooks: 5,
                pass: 3,
                fail: 1,
                warn: 1,
                prog: Some((2, 5)),
                ctx_k: Some(300),
                ..Default::default()
            }
        );
        assert_eq!(
            m.summary(&blank(NodeKey::Tenant("x".into()), NodeRole::Tenant, "x")),
            Summary::default()
        );
    }

    #[test]
    fn a_blocked_pane_without_a_question_needs_you() {
        let mut i = brigade_a();
        i.statuses.insert("p7".into(), AgentStatus::Blocked);
        assert!(find(&build_tree(&i), &NodeKey::Agent(7)).unwrap().needs);
    }

    #[test]
    fn tree_sums_tokens_and_unknown_money() {
        let mut sous = agent(5, Role::Sous, Some("a"), None);
        sous.cost_usd = 1.0;
        sous.tokens = Some(100);
        let mut cook = agent(7, Role::Cook, Some("a"), None);
        cook.cost_usd = 2.5;
        cook.tokens = Some(1000);
        let nocost = agent(8, Role::Cook, Some("a"), None);
        let mut i = inputs(vec![sous, cook, nocost], &["a"]);
        let mut commis = agent(9, Role::Commis, Some("a"), Some(7));
        commis.tokens = Some(400);
        i.commis = vec![commis];
        let t = build_tree(&i);
        let c = find(&t, &NodeKey::Agent(7)).unwrap();
        assert_eq!((c.tok_own, c.tok_tree), (Some(1000), Some(1400)));
        assert_eq!(
            (c.cost_own, c.cost_tree),
            (Some(2.5), Some(2.5)),
            "commis money is in the cook's"
        );
        assert_eq!(find(&t, &NodeKey::Agent(9)).unwrap().cost_own, None);
        assert_eq!(
            find(&t, &NodeKey::Agent(8)).unwrap().cost_own,
            None,
            "no cost published yet"
        );
        let s = find(&t, &NodeKey::Agent(5)).unwrap();
        assert_eq!((s.cost_own, s.cost_tree), (Some(1.0), Some(3.5)));
        assert_eq!(s.tok_tree, Some(1500));
        assert_eq!(t.cost_tree, Some(3.5));
        let b = build_tree(&inputs(vec![], &["b"]));
        assert_eq!(b.cost_tree, None, "nothing known anywhere");
    }
}
