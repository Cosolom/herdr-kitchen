//! The bus: subscribes to Herdr, files questions on the pass, keeps sous/chef
//! labels in sync and samples cost. One instance per Herdr session.

mod closing;
mod context;
pub mod logic;
mod lost;
mod orders;
mod trials;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::herdr::{AgentStatus, HerdrApi};
use crate::ledger::Ledger;
use logic::Action;

/// The bus's tick: it starts due and requested jobs (and samples cost) this often.
pub const TICK: Duration = Duration::from_secs(10);
/// See `BusOpts::settle`: a moment for the pane's screen to settle after its status.
pub const SETTLE: Duration = Duration::from_secs(1);
/// How often the bus looks for a wake request (`wake`) between events.
const WAKE_POLL: Duration = Duration::from_millis(250);

/// The file that asks the running bus for a tick now, beside its lock in the state dir.
pub fn wake_path(state_dir: &Path) -> std::path::PathBuf {
    state_dir.join("bus.wake")
}

/// Ask the running bus for a tick now (a requested run or verification starts at once, not
/// within `TICK`). Best effort: without it the tick comes anyway.
pub fn wake(state_dir: &Path) {
    let _ = std::fs::write(wake_path(state_dir), b"");
}

/// Take a wake request: true once per `wake`.
fn take_wake(lock_path: &Path) -> bool {
    lock_path
        .parent()
        .is_some_and(|d| std::fs::remove_file(wake_path(d)).is_ok())
}

pub struct BusOpts {
    /// How often to sample cost and look for newly managed panes.
    pub tick: Duration,
    /// A managed pane coming to rest (idle, done) brings the next tick this close: what waits
    /// on a resting pane (a finished cook's report, a queued message, a handoff) goes out
    /// within it, not within `tick`.
    pub settle: Duration,
    /// Upper bound of the reconnect backoff.
    pub max_backoff: Duration,
    /// Test hook: return after this many (re)subscriptions.
    pub max_cycles: Option<u32>,
    /// Where the agents keep their sessions (live token sampling).
    pub lookup: crate::agent::Lookup,
    /// The kitchen home: scheduled jobs (inspector) run on every tick. `None`: no jobs.
    pub home: Option<std::path::PathBuf>,
}

impl Default for BusOpts {
    fn default() -> Self {
        Self {
            tick: TICK,
            settle: SETTLE,
            max_backoff: Duration::from_secs(30),
            max_cycles: None,
            lookup: Default::default(),
            home: None,
        }
    }
}

/// How often the bus removes old saved clipboard images (`clipboard::KEEP`).
const PRUNE_IMAGES: Duration = Duration::from_secs(3600);

/// Lines asked of a pane's screen: more than any pane has, so the whole visible screen comes.
/// A dialog is known by its header, and a long question pushes that far up.
pub const CAPTURE_LINES: u32 = 1000;

/// Hold this for the lifetime of the bus; a second bus fails to acquire it.
pub fn acquire_lock(path: &Path) -> anyhow::Result<std::fs::File> {
    use fs4::fs_std::FileExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match f.try_lock_exclusive() {
        Ok(()) => Ok(f),
        Err(_) => anyhow::bail!("bus already running (lock {})", path.display()),
    }
}

fn is_contended(e: &std::io::Error) -> bool {
    let c = fs4::lock_contended_error();
    e.kind() == std::io::ErrorKind::WouldBlock
        || (e.raw_os_error().is_some() && e.raw_os_error() == c.raw_os_error())
}

/// Whether a bus holds `lock_path`: `Ok(true)` only on lock contention. A free lock is taken
/// and released at once; any other I/O error is returned, not read as "running".
pub fn lock_held(lock_path: &Path) -> anyhow::Result<bool> {
    use fs4::fs_std::FileExt;
    if let Some(dir) = lock_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)?;
    match f.try_lock_exclusive() {
        Ok(()) => {
            let _ = FileExt::unlock(&f);
            Ok(false)
        }
        Err(e) if is_contended(&e) => Ok(true),
        Err(e) => {
            Err(anyhow::Error::new(e).context(format!("cannot check {}", lock_path.display())))
        }
    }
}

/// Record the bus's own pane in `<state>/bus.json`, so `kitchen shutdown` closes that pane
/// and nothing else.
pub fn record_pane(state_dir: &Path, pane_id: Option<&str>) -> anyhow::Result<()> {
    std::fs::create_dir_all(state_dir)?;
    let v = serde_json::json!({
        "pane_id": pane_id,
        "pid": std::process::id(),
        "started_at": chrono::Utc::now().to_rfc3339(),
    });
    std::fs::write(state_dir.join("bus.json"), v.to_string())?;
    Ok(())
}

/// Record a bus `ensure` is launching in `pane_id` (no pid yet). Until the bus overwrites it,
/// `shutdown` treats that pane as a bus still starting.
pub fn record_launch(state_dir: &Path, pane_id: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(state_dir)?;
    let v = serde_json::json!({"pane_id": pane_id, "pid": null, "started_at": chrono::Utc::now().to_rfc3339()});
    std::fs::write(state_dir.join("bus.json"), v.to_string())?;
    Ok(())
}

/// What `bus.json` says: the bus's pane, and whether the bus itself wrote it (`started`) or
/// `ensure` did while launching it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusRecord {
    pub pane_id: String,
    pub started: bool,
}

pub fn recorded(state_dir: &Path) -> Option<BusRecord> {
    let text = std::fs::read_to_string(state_dir.join("bus.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let pane_id = v.get("pane_id")?.as_str()?.to_string();
    Some(BusRecord {
        pane_id,
        started: v.get("pid").is_some_and(|p| !p.is_null()),
    })
}

/// The pane the running (or last) bus recorded.
pub fn recorded_pane(state_dir: &Path) -> Option<String> {
    recorded(state_dir).map(|r| r.pane_id)
}

/// Write the bus heartbeat next to its lock. The board reads it to show "bus down"
/// without touching the lock (taking it, even briefly, could make a starting bus fail).
pub fn beat(lock_path: &Path) {
    let _ = std::fs::write(
        lock_path.with_file_name("bus.heartbeat"),
        chrono::Utc::now().to_rfc3339(),
    );
}

/// Seconds after which a claimed answer to a still-blocked pane counts as lost
/// (delivery is confirmed within 10 s).
pub const STALE_ANSWER_S: i64 = 30;

/// A spawn reservation whose pane is still unbound after this long was abandoned.
pub const ABANDONED_SPAWN_S: i64 = 120;

/// A heartbeat older than this means the bus is down.
pub const HEARTBEAT_MAX_AGE_S: i64 = 35;

fn log(msg: impl std::fmt::Display) {
    crate::logline::emit(
        crate::logline::Out::Stdout,
        &format!("{} {msg}", chrono::Local::now().format("%H:%M:%S")),
    );
}

/// Bring the ledger in line with a fresh snapshot. Returns the current status of
/// every managed pane (the `prev` map for event handling); its keys are the panes
/// to subscribe to.
pub fn reconcile(
    api: &dyn HerdrApi,
    ledger: &Ledger,
) -> anyhow::Result<HashMap<String, AgentStatus>> {
    // Agents first, then the snapshot: a cook that `spawn` binds in between is not judged
    // against a snapshot taken before its pane existed.
    let agents = ledger.pane_agents()?;
    let snap = api.snapshot()?;
    // A pane is gone only if a second snapshot agrees (one incomplete answer is a hiccup).
    let second = if agents.iter().any(|a| snap.pane(&a.pane_id).is_none()) {
        Some(api.snapshot()?)
    } else {
        None
    };
    let mut statuses = HashMap::new();
    let mut actions = vec![];
    for a in agents {
        let found = snap
            .pane(&a.pane_id)
            .or_else(|| second.as_ref().and_then(|s| s.pane(&a.pane_id)));
        let Some(pane) = found else {
            actions.extend(logic::gone(&a));
            continue;
        };
        statuses.insert(a.pane_id.clone(), pane.agent_status);
        actions.push(Action::SetState {
            agent_id: a.id,
            state: pane.agent_status,
        });
        actions.extend(logic::on_tick(&a, pane));
        if pane.agent_status == AgentStatus::Blocked {
            if !ledger.has_open_question(a.id)? {
                let screen = api
                    .read_visible(&a.pane_id, CAPTURE_LINES)
                    .unwrap_or_default();
                actions.extend(logic::on_event(
                    &crate::herdr::Event::StatusChanged {
                        pane_id: a.pane_id.clone(),
                        status: AgentStatus::Blocked,
                    },
                    Some(&a),
                    None,
                    Some(&screen),
                ));
            } else {
                reread_raw(api, ledger, &a)?;
            }
        } else if logic::closes_question(pane.agent_status) {
            actions.push(Action::CloseQuestions {
                agent_id: a.id,
                reason: "unblocked",
            });
        }
    }
    actions.push(Action::SyncLabels);
    apply(api, ledger, actions);
    Ok(statuses)
}

/// Herdr may report a pane blocked before Claude Code has drawn its dialog: the screen read
/// then was no dialog. While the pane stays blocked, its raw question is read again (on each
/// tick and on a reconnect) until the screen shows one.
fn reread_raw(api: &dyn HerdrApi, ledger: &Ledger, a: &crate::ledger::Agent) -> anyhow::Result<()> {
    let Some(qid) = ledger.open_raw_question(a.id)? else {
        return Ok(());
    };
    let screen = api
        .read_visible(&a.pane_id, CAPTURE_LINES)
        .unwrap_or_default();
    let parsed = crate::agent::parse_screen(&a.kind, &screen);
    if !matches!(parsed, crate::dialog::Parsed::Dialog(_)) {
        return Ok(());
    }
    let tenant = a.tenant.clone().unwrap_or_default();
    ledger.requestion(qid, &new_question(tenant, a.id, &parsed))?;
    log(format!(
        "pass: question #{qid} of agent #{} is a dialog now",
        a.id
    ));
    ledger.log_event(
        "question_reread",
        &serde_json::json!({"id": qid, "agent": a.id}),
    )
}

/// Between the two reads that must agree before a question is replaced.
const REREAD_MS: u64 = 200;

/// A multi-question dialog keeps its pane blocked from tab to tab, so no event says that a
/// tab was answered in the pane, or that an answer given up as undelivered arrived late. When
/// the screen shows another dialog than the agent's open question (the same on two reads, not
/// one half drawn), that question closes and the screen's goes on the pass.
fn replace_moved_on(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    a: &crate::ledger::Agent,
) -> anyhow::Result<()> {
    let Some(ops) = crate::agent::of(a).dialog() else {
        return Ok(());
    };
    let Some(q) = ledger.open_dialog_question(a.id)? else {
        return Ok(());
    };
    let other = || {
        let screen = api.read_visible(&a.pane_id, CAPTURE_LINES).ok()?;
        let parsed = ops.parse(&screen);
        (matches!(parsed, crate::dialog::Parsed::Dialog(_)) && !ops.still(&screen, &q))
            .then_some(parsed)
    };
    let Some(parsed) = other() else {
        return Ok(());
    };
    if !cfg!(test) {
        std::thread::sleep(Duration::from_millis(REREAD_MS));
    }
    if other().as_ref() != Some(&parsed) || !ledger.close_if_open(q.id, "dialog_changed")? {
        return Ok(());
    }
    let id = ledger.open_question(new_question(q.tenant.clone(), a.id, &parsed))?;
    log(format!(
        "pass: agent #{} shows another dialog than #{}; question #{id}",
        a.id, q.id
    ));
    ledger.log_event(
        "question_opened",
        &serde_json::json!({"id": id, "agent": a.id, "after": q.id}),
    )
}

/// The pane still waits after an answer. A multi-question dialog moves to its next tab and
/// stays blocked, so a waiting pane does not prove the answer was lost: when the screen now
/// shows another dialog, the answer arrived. Then the answered question is closed and the
/// new one goes on the pass; returns its id. The same dialog (or no dialog) returns None, also
/// with the answer left as a draft in its text field: that answer did not arrive.
pub fn next_question(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    agent: &crate::ledger::Agent,
    answered: &crate::ledger::Question,
) -> anyhow::Result<Option<i64>> {
    let screen = api.read_visible(&agent.pane_id, CAPTURE_LINES)?;
    let parsed = crate::agent::parse_screen(&agent.kind, &screen);
    if !matches!(parsed, crate::dialog::Parsed::Dialog(_)) {
        return Ok(None);
    }
    let next = new_question(answered.tenant.clone(), agent.id, &parsed);
    use crate::dialog::{same_text, without_draft};
    if same_text(&without_draft(&next.text), &without_draft(&answered.text))
        && next.options == answered.options
    {
        return Ok(None);
    }
    ledger.close_answered(answered.id, "next_question")?;
    let id = ledger.open_question(next)?;
    log(format!(
        "pass: agent #{} moved on after #{}; question #{id}",
        agent.id, answered.id
    ));
    ledger.log_event(
        "question_opened",
        &serde_json::json!({"id": id, "agent": agent.id, "after": answered.id}),
    )?;
    Ok(Some(id))
}

pub fn new_question(
    tenant: String,
    agent_id: i64,
    parsed: &crate::dialog::Parsed,
) -> crate::ledger::NewQuestion {
    use crate::dialog::Parsed;
    use crate::ledger::{NewQuestion, QKind};
    match parsed {
        Parsed::Dialog(d) => NewQuestion {
            tenant,
            agent_id,
            kind: if d.multi { QKind::Multi } else { QKind::Dialog },
            text: if d.body.is_empty() {
                d.title.clone()
            } else {
                format!("{}\n{}", d.title, d.body)
            },
            options: d.options.clone(),
            type_option: d.type_option,
            raw: None,
        },
        Parsed::Raw(text) => NewQuestion {
            tenant,
            agent_id,
            kind: QKind::Raw,
            text: crate::dialog::raw_summary(text),
            options: vec![],
            type_option: None,
            raw: Some(text.clone()),
        },
    }
}

/// Apply actions. Herdr failures are logged, never fatal: the next reconcile
/// repairs anything that did not land.
pub fn apply(api: &dyn HerdrApi, ledger: &Ledger, actions: Vec<Action>) {
    for act in actions {
        let res: anyhow::Result<()> = (|| {
            match &act {
                Action::OpenQuestion {
                    agent_id,
                    tenant,
                    parsed,
                } => {
                    let id =
                        ledger.open_question(new_question(tenant.clone(), *agent_id, parsed))?;
                    log(format!(
                        "pass: question #{id} from agent #{agent_id} ({tenant})"
                    ));
                    ledger.log_event(
                        "question_opened",
                        &serde_json::json!({"id": id, "agent": agent_id}),
                    )?;
                }
                Action::CloseQuestions { agent_id, reason } => {
                    let n = ledger.close_open_questions(*agent_id, reason)?;
                    if n > 0 {
                        log(format!(
                            "pass: closed {n} question(s) of agent #{agent_id} ({reason})"
                        ));
                        apply(api, ledger, vec![Action::SyncLabels]);
                    }
                }
                Action::CloseAgent { agent_id, reason } => {
                    ledger.close_agent(*agent_id, reason)?;
                    log(format!("agent #{agent_id} closed ({reason})"));
                    match ledger.agent(*agent_id)? {
                        Some(a) if a.role == crate::ledger::Role::Cook => {
                            ledger.close_children(a.id, "parent_closed")?;
                            handoffs_dropped(api, ledger, &a);
                            slot_freed(api, ledger, a.tenant.as_deref().unwrap_or_default());
                        }
                        Some(a) if a.role == crate::ledger::Role::Sous => {
                            let n =
                                ledger.return_delegated(a.tenant.as_deref().unwrap_or_default())?;
                            if n > 0 {
                                log(format!(
                                    "pass: sous gone; {n} delegated question(s) back to the human"
                                ));
                            }
                        }
                        _ => {}
                    }
                }
                Action::CancelTask { agent_id } => {
                    if ledger.cancel_open_task(*agent_id)? {
                        log(format!(
                            "agent #{agent_id}: unfinished task canceled (pane gone)"
                        ));
                    }
                }
                Action::SetCost { agent_id, usd } => ledger.set_cost(*agent_id, *usd)?,
                Action::SetSession {
                    agent_id,
                    session_id,
                } => ledger.set_session(*agent_id, session_id)?,
                Action::SetState { agent_id, state } => {
                    ledger.set_state(*agent_id, state.as_str())?;
                    // Work after the sous accepted the task (more given in chat, a resume):
                    // the task is handed in again with `kitchen done` and accepted anew.
                    if *state == AgentStatus::Working && ledger.lift_acceptance(*agent_id)? {
                        ledger.log_event(
                            "acceptance_lifted",
                            &serde_json::json!({"agent": agent_id}),
                        )?;
                        log(format!(
                            "agent #{agent_id} at work again: its task's acceptance is lifted"
                        ));
                    }
                }
                Action::NotifyPending => notify_pending(api, ledger)?,
                Action::SyncLabels => {
                    let counts = ledger.pass_counts()?;
                    let agents = ledger.pane_agents()?;
                    // What Herdr runs in each pane, asked only when a labeled row (chef, sous)
                    // has no adapter.
                    let plain = agents.iter().any(|a| {
                        matches!(
                            a.role,
                            crate::ledger::Role::Chef | crate::ledger::Role::Sous
                        ) && crate::agent::of(a).name() == "plain"
                    });
                    let reported: HashMap<String, String> = match plain.then(|| api.snapshot()) {
                        Some(Ok(s)) => s
                            .panes
                            .into_iter()
                            .filter_map(|p| Some((p.pane_id, p.agent?)))
                            .collect(),
                        _ => HashMap::new(),
                    };
                    for meta in logic::labels(&counts, &agents, &reported) {
                        if let Err(e) = api.report_metadata(&meta) {
                            log(format!("labels: {}: {e:#}", meta.pane_id));
                        }
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = res {
            log(format!("action {act:?} failed: {e:#}"));
        }
    }
}

/// A cook closed with a task still queued for it: the assignment goes back and the sous
/// hears of it (a sous only acts on a prompt).
fn handoffs_dropped(api: &dyn HerdrApi, ledger: &Ledger, cook: &crate::ledger::Agent) {
    let res = (|| -> anyhow::Result<()> {
        for h in ledger.drop_handoffs(cook.id)? {
            log(format!(
                "handoff: {} dropped, cook #{} closed first",
                h.task_id, cook.id
            ));
            if let Some(sous) = ledger.sous_of(&h.tenant)? {
                let text = format!(
                    "{} closed before taking {}; the assignment is back: hire a cook or hand it to \
                     another one.",
                    cook.name, h.task_id
                );
                api.agent_prompt(&sous.pane_id, &text)?;
                crate::commands::log_prompt(ledger, sous.id, "kitchen", &text)?;
            }
        }
        Ok(())
    })();
    if let Err(e) = res {
        log(format!("handoffs of agent #{}: {e:#}", cook.id));
    }
}

/// Tell each sous which of its cooks finished a task, once the cook's pane is idle (its
/// summary written), one prompt per tenant. A sous only acts on a prompt: without this a done
/// cook hangs, unchecked, its tracker task untouched. A tenant without a live sous waits. A cook
/// that worked again after its acceptance is told of anew (`Ledger::lift_acceptance`).
fn report_finished(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    snap: &crate::herdr::Snapshot,
) -> anyhow::Result<()> {
    let mut by_tenant: std::collections::BTreeMap<String, Vec<crate::ledger::Finished>> =
        Default::default();
    for f in ledger.finished_unreported()? {
        if snap
            .pane(&f.pane_id)
            .is_some_and(|p| crate::commands::handoff::ready(p.agent_status))
        {
            by_tenant.entry(f.tenant.clone()).or_default().push(f);
        }
    }
    for (tenant, done) in by_tenant {
        let Some(sous) = ledger.sous_of(&tenant)? else {
            continue;
        };
        // Herdr refuses a prompt to a pane in a dialog; its end brings the next tick forward.
        if snap
            .pane(&sous.pane_id)
            .is_some_and(|p| p.agent_status == AgentStatus::Blocked)
        {
            continue;
        }
        let lines: Vec<String> = done
            .iter()
            .map(|f| {
                let title = f
                    .title
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .map_or(String::new(), |t| format!(" {t}"));
                let wts = if f.worktrees.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; worktrees (kitchen removes them after merge): {}",
                        f.worktrees.join(", ")
                    )
                };
                format!(
                    "- {}: {}{title} ({}), pane {}{wts}",
                    f.name, f.task_id, f.status, f.pane_id
                )
            })
            .collect();
        let text = format!(
            "Cooks finished their tasks in {tenant}:\n{}\nFor each: read its summary (`herdr agent read <pane>`), \
             compare every item of the summary with the original request (promised messages and \
             drafts too), check the result if it is cheap to check, update the tracker. When it is \
             done and nothing is left open (no question to the human, every promised message \
             sent or its draft on the pass, no follow-up), run `kitchen accept --task <ID>`: \
             the board shows a cook done only then. If something holds acceptance on the human (a \
             check only they can make, a decision), ask it {} (for example: \
             checked, works / does not work / accept without it), never in chat: only that reaches \
             the pass. Kitchen closes an accepted cook by itself some hours later; if more work on \
             its topic is coming, accept with `--keep \"<why>\"`. One you had accepted before has \
             worked again since: look at what is new, then accept it anew.",
            lines.join("\n"),
            crate::agent::ask_with(&sous.kind)
        );
        match api.agent_prompt(&sous.pane_id, &text) {
            Ok(()) => {
                ledger.mark_reported(&done.iter().map(|f| f.row).collect::<Vec<_>>())?;
                crate::commands::log_prompt(ledger, sous.id, "kitchen", &text)?;
                log(format!(
                    "finished: told sous {tenant} of {} task(s)",
                    done.len()
                ));
            }
            Err(e) => log(format!("finished: sous {tenant}: {e:#}")),
        }
    }
    Ok(())
}

/// Hand each queued task to its cook once the cook has finished its current one and its
/// pane is idle (a cook still writing its summary waits for the next tick).
fn deliver_handoffs(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    snap: &crate::herdr::Snapshot,
) -> anyhow::Result<()> {
    for h in ledger.deliverable_handoffs()? {
        let Some(cook) = ledger.agent(h.agent_id)? else {
            continue;
        };
        let idle = snap
            .pane(&cook.pane_id)
            .is_some_and(|p| crate::commands::handoff::ready(p.agent_status));
        if !idle {
            continue;
        }
        match crate::commands::handoff::deliver(api, ledger, &h) {
            Ok(true) => log(format!("handoff: {} → agent #{}", h.task_id, h.agent_id)),
            Ok(false) => {}
            Err(e) => log(format!(
                "handoff: {} → agent #{} failed: {e:#}",
                h.task_id, h.agent_id
            )),
        }
    }
    Ok(())
}

/// Messages that waited for an agent's dialog (ledger `outbox`): sent, oldest first, once its
/// pane has left the dialog; an agent's later ones wait while an earlier one cannot go. A
/// closed agent's are dropped. An asleep pane (Claude gone) keeps them.
fn deliver_queued(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    snap: &crate::herdr::Snapshot,
) -> anyhow::Result<()> {
    let mut held = std::collections::HashSet::new();
    for q in ledger.queued_prompts(None)? {
        if held.contains(&q.agent_id) {
            continue;
        }
        let alive = ledger.agent(q.agent_id)?.filter(|a| a.closed_at.is_none());
        // An answer to `kitchen ask` goes only to the conversation that asked (spec §5.3).
        let mut text = q.text.clone();
        if let Some(qid) = q.question_id {
            let Some(a) = &alive else {
                answer_back(ledger, q.id, qid, ASK_CLOSED, false)?;
                continue;
            };
            let now = ledger.recipient_now(a.id)?;
            if now.task_id != q.task_id {
                answer_back(ledger, q.id, qid, ASK_MOVED, false)?;
                continue;
            }
            // The session Herdr reports in this snapshot: the ledger learns it only after this.
            let session = snap
                .pane(&a.pane_id)
                .and_then(|p| p.agent_session.as_ref())
                .filter(|s| s.kind == "id")
                .map(|s| s.value.clone())
                .or(now.session_id);
            if q.session_id.is_some() && session != q.session_id {
                text.push_str("\n(asked in an earlier session of this task)");
            }
        }
        let Some(a) = alive else {
            ledger.drop_queued_prompt(q.id)?;
            log(format!(
                "queued message #{} dropped: agent #{} is gone",
                q.id, q.agent_id
            ));
            continue;
        };
        let ready = snap
            .pane(&a.pane_id)
            .is_some_and(|p| p.agent.is_some() && p.agent_status != AgentStatus::Blocked);
        if !ready {
            held.insert(q.agent_id);
            continue;
        }
        // Withdrawn or put back since the list was read: not to be sent.
        if !ledger.mark_sending(q.id)? {
            continue;
        }
        match api.agent_prompt(&a.pane_id, &text) {
            Ok(()) => {
                ledger.prompt_delivered(q.id, q.question_id)?;
                crate::commands::log_prompt(ledger, a.id, &q.sender, &text)?;
                log(format!("queued message #{} sent to agent #{}", q.id, a.id));
            }
            // Herdr refused it (the pane went into a dialog): nothing arrived, it waits again.
            Err(e) if crate::commands::is_blocked(&e) => {
                ledger.requeue_prompt(q.id)?;
                held.insert(q.agent_id);
            }
            // Any other error (a timeout) may come after the prompt reached the pane. An answer
            // goes back on the pass ("maybe delivered"); a message is tried again.
            Err(e) => {
                held.insert(q.agent_id);
                log(format!(
                    "queued message #{} to agent #{}: {e:#}",
                    q.id, a.id
                ));
                match q.question_id {
                    Some(qid) => answer_back(ledger, q.id, qid, ASK_UNKNOWN, true)?,
                    None => ledger.requeue_prompt(q.id)?,
                }
            }
        }
    }
    Ok(())
}

/// Why an `ask`'s answer came back to the pass (kept in the question's `raw`; the pass words it).
pub const ASK_CLOSED: &str = "undelivered: agent closed";
pub const ASK_MOVED: &str = "undelivered: the agent moved to another task";
pub const ASK_UNKNOWN: &str = "maybe delivered: the send was cut off";

/// The answer will not be sent (or may have arrived, `maybe_sent`): the question goes back on the
/// pass with its answer kept, for the human to resend, hand to the sous or drop.
fn answer_back(
    ledger: &Ledger,
    row: i64,
    qid: i64,
    why: &str,
    maybe_sent: bool,
) -> anyhow::Result<()> {
    ledger.answer_back(row, qid, why, maybe_sent)?;
    log(format!("answer to #{qid} not delivered: {why}"));
    ledger.log_event(
        "ask_undelivered",
        &serde_json::json!({"id": qid, "why": why}),
    )?;
    Ok(())
}

/// At bus start: deliveries a dead bus left `sending` may or may not have arrived. Answers go
/// back on the pass ("resend?"); messages are queued again.
pub fn recover_sending(ledger: &Ledger) -> anyhow::Result<()> {
    for qid in ledger.recover_sending(ASK_UNKNOWN)? {
        log(format!(
            "answer to #{qid}: the bus stopped while sending it; back on the pass"
        ));
    }
    Ok(())
}

/// A cook of `tenant` closed. In `plan` autonomy with no plan pending, ask the sous for
/// one: a sous only acts on a prompt, so without this an idle sous would never propose.
pub fn slot_freed(api: &dyn HerdrApi, ledger: &Ledger, tenant: &str) {
    let res = (|| -> anyhow::Result<()> {
        if ledger.autonomy_of(tenant)? != crate::config::Autonomy::Plan
            || ledger.has_open_plan(tenant)?
        {
            return Ok(());
        }
        if let Some(sous) = ledger.sous_of(tenant)? {
            let text = format!(
                "A cook slot is free in {tenant}. If there is work, submit a staffing plan with \
                 `kitchen plan submit`."
            );
            api.agent_prompt(&sous.pane_id, &text)?;
            crate::commands::log_prompt(ledger, sous.id, "kitchen", &text)?;
        }
        Ok(())
    })();
    if let Err(e) = res {
        log(format!("plan nudge for {tenant}: {e:#}"));
    }
}

/// The only place kitchen notifies about the pass: by qid, after the row exists, marked
/// only when Herdr accepted the notification (a failure retries on the next tick).
fn notify_pending(api: &dyn HerdrApi, ledger: &Ledger) -> anyhow::Result<()> {
    let woke = ledger.wake_snoozed()?;
    if woke > 0 {
        log(format!("pass: {woke} snoozed question(s) woke up"));
    }
    for q in ledger.to_notify()? {
        let who = ledger
            .agent(q.agent_id)?
            .map_or("?".to_string(), |a| a.name);
        let body = q.text.lines().next().unwrap_or_default();
        match api.notify(&format!("{} › {who}", q.tenant), body) {
            Ok(()) => ledger.mark_notified(q.id)?,
            Err(e) => log(format!("notify #{}: {e:#}", q.id)),
        }
    }
    Ok(())
}

enum Step {
    Event(anyhow::Result<crate::herdr::Event>),
    Tick,
    Reconnect,
}

/// What a bus run did; used by tests and the shutdown log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunStats {
    pub backoff_sleeps: u32,
}

pub fn run(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    lock_path: &Path,
    stop: &AtomicBool,
    opts: &BusOpts,
) -> anyhow::Result<RunStats> {
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::{RecvTimeoutError, channel};

    let _lock = acquire_lock(lock_path)?;
    if let Some(dir) = lock_path.parent()
        && let Err(e) = record_pane(dir, std::env::var("HERDR_PANE_ID").ok().as_deref())
    {
        log(format!("cannot record the bus pane: {e:#}"));
    }
    log("bus started");
    if let Err(e) = recover_sending(ledger) {
        log(format!("cannot recover deliveries left sending: {e:#}"));
    }
    let initial = Duration::from_secs(1).min(opts.max_backoff);
    let mut backoff = initial;
    let mut stats = RunStats::default();
    let mut sampler = Sampler::new(opts.lookup.clone());
    let mut inspector = opts.home.as_ref().map(|home| {
        crate::inspector::exec::Inspector::new(
            home.clone(),
            crate::config::state_dir(home),
            Box::new(crate::inspector::runner::OsProcs::default()),
            std::env::current_exe().unwrap_or_else(|_| "kitchen".into()),
            ledger,
        )
    });
    // Cook tasks' subtask lists, on a runner of their own.
    let mut subtasks = opts.home.as_ref().map(|home| {
        crate::subtasks::poller::Poller::new(
            crate::config::state_dir(home),
            Box::new(crate::inspector::runner::OsProcs::default()),
        )
    });
    // Saved clipboard images are pruned on start and then hourly.
    let mut pruned_at: Option<std::time::Instant> = None;
    // Set when the previous connection was lost or failed; the next attempt waits first.
    let mut lost = false;
    let mut cycles = 0u32;
    while !stop.load(Ordering::Relaxed) {
        if opts.max_cycles.is_some_and(|m| cycles >= m) {
            return Ok(stats);
        }
        cycles += 1;
        if lost {
            log(format!("reconnecting in {backoff:?}"));
            std::thread::sleep(backoff);
            stats.backoff_sleeps += 1;
            backoff = (backoff * 2).min(opts.max_backoff);
        }
        lost = true;
        let connected = (|| -> anyhow::Result<_> {
            let prev = reconcile(api, ledger)?;
            let mut panes: Vec<String> = prev.keys().cloned().collect();
            panes.sort();
            let events = api.subscribe(&panes)?;
            Ok((prev, panes, events))
        })();
        let (mut prev, panes, events) = match connected {
            Ok(c) => c,
            Err(e) => {
                log(format!("herdr unavailable: {e:#}"));
                continue;
            }
        };
        log(format!("subscribed to {} managed pane(s)", panes.len()));
        beat(lock_path);

        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for ev in events {
                if tx.send(ev).is_err() {
                    break;
                }
            }
        });

        // Ticks run on a fixed schedule: a steady event stream must not postpone them.
        let mut next_tick = std::time::Instant::now() + opts.tick;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(stats);
            }
            let now = std::time::Instant::now();
            if take_wake(lock_path) {
                next_tick = now;
            }
            let step = if now >= next_tick {
                next_tick = if now - next_tick > opts.tick {
                    now + opts.tick
                } else {
                    next_tick + opts.tick
                };
                Step::Tick
            } else {
                match rx.recv_timeout((next_tick - now).min(WAKE_POLL)) {
                    Ok(ev) => Step::Event(ev),
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => Step::Reconnect,
                }
            };
            match step {
                Step::Event(Ok(crate::herdr::Event::Lost)) => {
                    log("events lost; resyncing");
                    break;
                }
                Step::Event(Err(e)) => {
                    log(format!("subscription error: {e:#}"));
                    break;
                }
                Step::Reconnect => {
                    log("subscription ended; reconnecting");
                    break;
                }
                Step::Event(Ok(ev)) => {
                    backoff = initial; // the connection delivers: it is stable
                    // At rest: a report, a queued message or a handoff may go. Blocked: a
                    // dialog drawn just after the event is read again (`reread_raw`).
                    if let crate::herdr::Event::StatusChanged {
                        status: AgentStatus::Idle | AgentStatus::Done | AgentStatus::Blocked,
                        ..
                    } = ev
                    {
                        next_tick = next_tick.min(std::time::Instant::now() + opts.settle);
                    }
                    handle_event(api, ledger, &mut prev, &ev)
                }
                Step::Tick => {
                    backoff = initial;
                    beat(lock_path);
                    if let Some(home) = opts.home.as_ref()
                        && pruned_at.is_none_or(|t| t.elapsed() >= PRUNE_IMAGES)
                    {
                        pruned_at = Some(std::time::Instant::now());
                        let dir = crate::clipboard::images_dir(&crate::config::state_dir(home));
                        // An answer still on its way keeps its image.
                        match ledger.pending_outbox_texts() {
                            Ok(texts) => crate::clipboard::keep_named(
                                &dir,
                                &texts,
                                std::time::SystemTime::now(),
                            ),
                            Err(e) => log(format!("images to keep: {e:#}")),
                        }
                        crate::clipboard::prune(&dir, std::time::SystemTime::now());
                    }
                    // Scheduled jobs; never fails the bus (it logs its own errors).
                    if let Some(i) = inspector.as_mut() {
                        i.tick(api, ledger, chrono::Local::now());
                    }
                    // The inspector has just loaded kitchen.toml; the sampler and the poller
                    // use that copy.
                    if let Some(cfg) = inspector.as_ref().and_then(|i| i.config()) {
                        sampler.prices = cfg.prices.clone();
                    }
                    if let (Some(p), Some(cfg)) = (
                        subtasks.as_mut(),
                        inspector.as_ref().and_then(|i| i.config()),
                    ) {
                        p.tick(ledger, cfg, chrono::Local::now());
                    }
                    // Before the tick, which subscribes anew once a cook is gone.
                    if let (Some(cfg), Some(dir)) = (
                        inspector.as_ref().and_then(|i| i.config()),
                        lock_path.parent(),
                    ) && let Err(e) = closing::run(api, ledger, cfg, dir, chrono::Utc::now())
                    {
                        log(format!("closing accepted cooks: {e:#}"));
                    }
                    if let Some(cfg) = inspector.as_ref().and_then(|i| i.config())
                        && let Err(e) = orders::run(ledger, cfg, chrono::Utc::now())
                    {
                        log(format!("silent orders: {e:#}"));
                    }
                    if let Some(cfg) = inspector.as_ref().and_then(|i| i.config())
                        && let Err(e) = trials::run(ledger, cfg, chrono::Utc::now())
                    {
                        log(format!("profile trials: {e:#}"));
                    }
                    if let Some(cfg) = inspector.as_ref().and_then(|i| i.config())
                        && let Err(e) = ledger
                            .pane_agents()
                            .and_then(|a| context::warn(ledger, cfg, &a))
                    {
                        log(format!("context warnings: {e:#}"));
                    }
                    // A failed tick (the ledger held past its busy timeout by another
                    // process) is logged and tried again on the next one: the bus must not end.
                    match tick_with(api, ledger, &panes, &mut sampler) {
                        Ok(true) => {
                            log("managed panes changed; resubscribing");
                            lost = false;
                            break;
                        }
                        Ok(false) => {}
                        Err(e) => log(format!("tick: {e:#}")),
                    }
                }
            }
        }
    }
    Ok(stats)
}

fn event_pane(ev: &crate::herdr::Event) -> Option<&str> {
    use crate::herdr::Event;
    match ev {
        Event::StatusChanged { pane_id, .. }
        | Event::PaneClosed { pane_id }
        | Event::PaneExited { pane_id } => Some(pane_id),
        _ => None,
    }
}

fn handle_event(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    prev: &mut HashMap<String, AgentStatus>,
    ev: &crate::herdr::Event,
) {
    use crate::herdr::Event;
    let Some(pane) = event_pane(ev) else { return };
    let agent = match ledger.agent_by_pane(pane) {
        Ok(a) => a,
        Err(e) => {
            log(format!("ledger: {e:#}"));
            return;
        }
    };
    let before = prev.get(pane).copied();
    let screen = match ev {
        Event::StatusChanged {
            status: AgentStatus::Blocked,
            ..
        } if agent.is_some() && before != Some(AgentStatus::Blocked) => {
            Some(api.read_visible(pane, CAPTURE_LINES).unwrap_or_default())
        }
        _ => None,
    };
    let actions = logic::on_event(ev, agent.as_ref(), before, screen.as_deref());
    match ev {
        Event::StatusChanged { status, .. } => {
            prev.insert(pane.to_string(), *status);
        }
        _ => {
            prev.remove(pane);
        }
    }
    apply(api, ledger, actions);
}

/// Live transcript usage per agent. Totals are recounted from the file after a restart or a
/// session change and always *replace* the stored value, so nothing is counted twice.
pub struct Sampler {
    lookup: crate::agent::Lookup,
    /// Per agent: the session being read and its kind's reader.
    cursors: HashMap<i64, (String, Box<dyn crate::agent::UsageReader>)>,
    /// Session names last read from each agent's transcript.
    titles: HashMap<i64, Option<String>>,
    /// `/rename` sent per agent: the name and when, so it is not typed again every tick.
    renamed: HashMap<i64, (String, std::time::Instant)>,
    /// `[prices]` as `kitchen.toml` has them now.
    prices: crate::config::Prices,
    lost: lost::LostCommands,
}

/// How long a sent `/rename` waits for the transcript to show it before it is sent again.
const RENAME_RETRY: Duration = Duration::from_secs(300);

impl Sampler {
    pub fn new(lookup: crate::agent::Lookup) -> Self {
        Self {
            lookup,
            cursors: HashMap::new(),
            titles: HashMap::new(),
            renamed: HashMap::new(),
            prices: Default::default(),
            lost: Default::default(),
        }
    }

    /// A resting agent whose Claude session is named otherwise than kitchen names it (the
    /// cook was renamed, or it started before `--name`) gets `/rename <name>` typed in its
    /// pane. Not while it works or waits on a dialog: the text would land in its input.
    fn rename_stale(
        &mut self,
        api: &dyn HerdrApi,
        snap: &crate::herdr::Snapshot,
        agents: &[crate::ledger::Agent],
    ) {
        for a in agents {
            let Some(want) = crate::commands::session_name(a) else {
                continue;
            };
            let Some(have) = self.titles.get(&a.id) else {
                continue;
            };
            if have.as_deref() == Some(want.as_str()) {
                self.renamed.remove(&a.id);
                continue;
            }
            let resting = snap.pane(&a.pane_id).is_some_and(|p| {
                p.agent.is_some() && crate::commands::handoff::ready(p.agent_status)
            });
            if !resting
                || self
                    .renamed
                    .get(&a.id)
                    .is_some_and(|(n, at)| *n == want && at.elapsed() < RENAME_RETRY)
            {
                continue;
            }
            let Some(cmd) =
                crate::agent::of(a).command(&crate::agent::PaneCommand::Rename(want.clone()))
            else {
                continue;
            };
            match api.agent_prompt(&a.pane_id, &cmd) {
                Ok(()) => {
                    log(format!("renamed agent #{}'s session to {want}", a.id));
                    self.renamed.insert(a.id, (want, std::time::Instant::now()));
                }
                Err(e) => log(format!("rename of agent #{}: {e:#}", a.id)),
            }
        }
    }

    pub fn sample(&mut self, ledger: &Ledger, agents: &[crate::ledger::Agent]) {
        let lk = self.lookup.clone();
        for a in agents {
            let Some(session) = a.session_id.as_deref() else {
                continue;
            };
            let k = crate::agent::of(a);
            let Some(u) =
                self.advance(a, session, || k.usage_reader(k.session(&lk, session)?.path))
            else {
                continue;
            };
            if u.total_tokens > 0 {
                let k = |v: u64| (v / 1000) as u32;
                if let Err(e) = ledger.set_usage(a.id, u.total_tokens, k(u.last_ctx), k(u.ctx_peak))
                {
                    log(format!("usage of agent #{}: {e:#}", a.id));
                }
            }
            if let Some(usd) = self.prices.cost(&u)
                && (usd - a.cost_usd).abs() > 0.004
                && let Err(e) = ledger.set_estimated_cost(
                    a.id,
                    &crate::ledger::local_day(),
                    usd,
                    u.total_tokens,
                )
            {
                log(format!("cost of agent #{}: {e:#}", a.id));
            }
            Self::record_model(ledger, a, &u);
            self.titles.insert(a.id, u.title);
            self.lost.sampled(a.id, u.lost);
        }
        self.lost.keep(agents);
        // Live commis: only their model and effort. Their tokens are recorded once, when
        // they stop (`hook subagent`), and the cook's tree sums them from there.
        let commis = ledger.commis_of_live_cooks().unwrap_or_else(|e| {
            log(format!("commis: {e:#}"));
            vec![]
        });
        let commis: Vec<_> = commis
            .into_iter()
            .filter(|c| c.closed_at.is_none())
            .collect();
        for c in &commis {
            let Some(cook) = agents.iter().find(|a| Some(a.id) == c.parent_id) else {
                continue;
            };
            let Some(session) = cook.session_id.as_deref() else {
                continue;
            };
            let Some((_, key)) = c.pane_id.rsplit_once(':') else {
                continue;
            };
            let k = crate::agent::of(cook);
            let found = || k.usage_reader(k.subagent(&lk, session, key)?);
            if let Some(u) = self.advance(c, session, found) {
                Self::record_model(ledger, c, &u);
            }
        }
        self.cursors
            .retain(|id, _| agents.iter().chain(&commis).any(|a| a.id == *id));
        self.titles
            .retain(|id, _| agents.iter().any(|a| a.id == *id));
        self.renamed
            .retain(|id, _| agents.iter().any(|a| a.id == *id));
    }

    /// Read what the agent's transcript gained since the last call; a new session (or the
    /// first call) opens it from the start.
    fn advance(
        &mut self,
        a: &crate::ledger::Agent,
        session: &str,
        open: impl FnOnce() -> Option<Box<dyn crate::agent::UsageReader>>,
    ) -> Option<crate::transcript::Usage> {
        if self.cursors.get(&a.id).is_none_or(|(s, _)| s != session) {
            self.cursors.insert(a.id, (session.to_string(), open()?));
        }
        let (_, cursor) = self.cursors.get_mut(&a.id)?;
        cursor
            .advance()
            .map_err(|e| log(format!("transcript of agent #{}: {e}", a.id)))
            .ok()
    }

    /// Write the newest turn's model and effort when they differ from the ledger's.
    fn record_model(ledger: &Ledger, a: &crate::ledger::Agent, u: &crate::transcript::Usage) {
        let window = u.window.map(|w| w as i64);
        if window.is_some()
            && window != a.ctx_window
            && let Err(e) = ledger.set_ctx_window(a.id, window)
        {
            log(format!("context window of agent #{}: {e:#}", a.id));
        }
        let Some(model) = u.model.as_deref() else {
            return;
        };
        if a.model.as_deref() == Some(model) && a.effort == u.effort {
            return;
        }
        if let Err(e) = ledger.set_model(a.id, model, u.effort.as_deref()) {
            log(format!("model of agent #{}: {e:#}", a.id));
        }
    }
}

/// A lookup that finds no session.
#[cfg(test)]
fn no_sessions() -> crate::agent::Lookup {
    crate::agent::Lookup::under(&std::env::temp_dir().join("kitchen-no-projects"))
}

#[cfg(test)]
fn tick(api: &dyn HerdrApi, ledger: &Ledger, subscribed: &[String]) -> anyhow::Result<bool> {
    tick_with(api, ledger, subscribed, &mut Sampler::new(no_sessions()))
}

/// Record spend baselines, sample cost/session and transcript usage, notify pending
/// questions (CLI-filed plans, woken snoozes) and resync labels (plans, delegations and
/// snoozes change counts without an event). Returns true when the managed panes changed.
fn tick_with(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    subscribed: &[String],
    sampler: &mut Sampler,
) -> anyhow::Result<bool> {
    let n = ledger.reap_abandoned_spawns(ABANDONED_SPAWN_S)?;
    if n > 0 {
        log(format!("released {n} abandoned spawn reservation(s)"));
    }
    let agents = ledger.pane_agents()?;
    let mut live: Vec<String> = agents.iter().map(|a| a.pane_id.clone()).collect();
    live.sort();
    if live != subscribed {
        return Ok(true);
    }
    // Baselines before new samples: the first tick of a day records where it started.
    let day = crate::ledger::local_day();
    for a in &agents {
        ledger.ensure_spend_baseline(a.id, &day)?;
    }
    sampler.sample(ledger, &agents);
    let mut actions = vec![];
    if let Ok(snap) = api.snapshot() {
        sampler.rename_stale(api, &snap, &agents);
        for a in &agents {
            if let Some(p) = snap.pane(&a.pane_id)
                && p.agent_status == AgentStatus::Blocked
            {
                reread_raw(api, ledger, a)?;
                replace_moved_on(api, ledger, a)?;
                // Delivery is confirmed within 10 s; an older claim with the pane still
                // blocked means the answer never arrived, unless the dialog moved on.
                let moved_on = match ledger.stale_answer(a.id, STALE_ANSWER_S)? {
                    Some(q) => next_question(api, ledger, a, &q).unwrap_or_else(|e| {
                        log(format!("pass: reading agent #{}: {e:#}", a.id));
                        None
                    }),
                    None => None,
                };
                if moved_on.is_some() {
                    actions.push(Action::SyncLabels);
                } else if ledger.revive_stale_answers(a.id, STALE_ANSWER_S)? > 0 {
                    log(format!(
                        "pass: answer to agent #{} never arrived; back on the pass",
                        a.id
                    ));
                    actions.push(Action::SyncLabels);
                }
            }
            match snap.pane(&a.pane_id) {
                Some(p) => actions.extend(logic::on_tick(a, p)),
                None => return Ok(true),
            }
        }
        // Before handoffs: a delivered handoff makes the cook busy again.
        if let Err(e) = report_finished(api, ledger, &snap) {
            log(format!("finished cooks: {e:#}"));
        }
        if let Err(e) = deliver_handoffs(api, ledger, &snap) {
            log(format!("handoffs: {e:#}"));
        }
        if let Err(e) = sampler.lost.tell(ledger, &snap, &agents) {
            log(format!("lost background commands: {e:#}"));
        }
        if let Err(e) = deliver_queued(api, ledger, &snap) {
            log(format!("queued messages: {e:#}"));
        }
    }
    actions.push(Action::NotifyPending);
    actions.push(Action::SyncLabels);
    apply(api, ledger, actions);
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::herdr::Event;
    use crate::herdr::fake::FakeHerdr;
    use crate::ledger::{NewAgent, NewQuestion, QKind, QStatus, Role};

    const ASK: &str = include_str!("../../tests/fixtures/dialog_ask.txt");

    fn add(l: &Ledger, role: Role, tenant: &str, pane: &str) -> i64 {
        l.register_agent(NewAgent {
            tenant: Some(tenant.into()),
            role: Some(role),
            pane_id: pane.into(),
            name: format!("{}-{pane}", role.as_str()),
            ..Default::default()
        })
        .unwrap()
    }

    fn quick() -> BusOpts {
        BusOpts {
            tick: Duration::from_millis(5),
            settle: Duration::from_millis(5),
            max_backoff: Duration::from_millis(5),
            max_cycles: Some(2),
            lookup: no_sessions(),
            home: None,
        }
    }

    /// The bus ticks every 10 s and whenever a pane rests: its reads must not grow with history.
    #[test]
    fn a_tick_reads_no_history_table_whole() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let mut l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "x", cook).unwrap();
        let scans = l.full_scans(|l| {
            assert!(!tick(&f, l, &["p1".to_string()]).unwrap(), "a whole tick");
        });
        assert!(scans.is_empty(), "{scans:#?}");
    }

    #[test]
    fn bus_records_its_pane() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(recorded_pane(dir.path()), None);
        record_pane(dir.path(), Some("w1:p3")).unwrap();
        assert_eq!(recorded_pane(dir.path()).as_deref(), Some("w1:p3"));
        record_pane(dir.path(), None).unwrap();
        assert_eq!(recorded_pane(dir.path()), None);
    }

    #[test]
    fn bus_lock_state_reports_contention_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bus.lock");
        assert!(!lock_held(&path).unwrap(), "free");
        let held = acquire_lock(&path).unwrap();
        assert!(lock_held(&path).unwrap(), "held");
        drop(held);
        assert!(!lock_held(&path).unwrap(), "free again");
        // A path that cannot be opened is an error, not "running".
        let bad = dir.path().join("bus.lock").join("x");
        assert!(lock_held(&bad).is_err());
    }

    #[test]
    fn resync_does_not_duplicate() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        f.screens.borrow_mut().insert("p1".into(), ASK.into());
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        reconcile(&f, &l).unwrap();
        reconcile(&f, &l).unwrap();
        let open = l.open_questions().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].kind, QKind::Dialog);
        assert_eq!(open[0].options.len(), 2);
        assert_eq!(f.count("notify"), 1);
    }

    #[test]
    fn reconcile_closes_missing_panes() {
        let f = FakeHerdr::new();
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "gone");
        l.open_question(NewQuestion {
            tenant: "t".into(),
            agent_id: a,
            kind: QKind::Raw,
            text: "x".into(),
            options: vec![],
            type_option: None,
            raw: None,
        })
        .unwrap();
        reconcile(&f, &l).unwrap();
        assert!(l.live_agents().unwrap().is_empty());
        assert!(l.open_questions().unwrap().is_empty());
    }

    #[test]
    fn reconcile_closes_questions_of_unblocked_panes() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        l.open_question(NewQuestion {
            tenant: "t".into(),
            agent_id: a,
            kind: QKind::Raw,
            text: "x".into(),
            options: vec![],
            type_option: None,
            raw: None,
        })
        .unwrap();
        reconcile(&f, &l).unwrap();
        assert!(l.open_questions().unwrap().is_empty());
    }

    #[test]
    fn sync_labels_calls_report_metadata() {
        let f = FakeHerdr::new();
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        let c = add(&l, Role::Cook, "t", "p1");
        l.open_question(NewQuestion {
            tenant: "t".into(),
            agent_id: c,
            kind: QKind::Raw,
            text: "x".into(),
            options: vec![],
            type_option: None,
            raw: None,
        })
        .unwrap();
        apply(&f, &l, vec![Action::SyncLabels]);
        let calls = f.calls();
        assert!(
            calls.iter().any(
                |c| c.starts_with("report_metadata ps title=sous · t") && c.ends_with("pass=1")
            ),
            "{calls:#?}"
        );
    }

    #[test]
    fn events_lost_triggers_resync() {
        let f = FakeHerdr::new();
        f.event_batches
            .borrow_mut()
            .push_back(vec![Ok(Event::Lost)]);
        f.event_batches.borrow_mut().push_back(vec![]);
        let l = Ledger::open_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &quick(),
        )
        .unwrap();
        assert!(f.count("snapshot") >= 2, "{:#?}", f.calls());
        assert_eq!(f.count("subscribe"), 2);
    }

    #[test]
    fn lost_subscription_backs_off_before_reconnecting() {
        let f = FakeHerdr::new();
        for _ in 0..3 {
            f.event_batches
                .borrow_mut()
                .push_back(vec![Ok(Event::Lost)]);
        }
        let l = Ledger::open_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut opts = quick();
        opts.max_cycles = Some(3);
        let stats = run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        )
        .unwrap();
        assert_eq!(
            stats.backoff_sleeps, 2,
            "every reconnect after a loss waits"
        );
    }

    #[test]
    fn subscription_error_backs_off_and_retries() {
        let f = FakeHerdr::new(); // no batches: every subscribe fails
        let l = Ledger::open_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &quick(),
        )
        .unwrap();
        assert_eq!(f.count("subscribe"), 2);
    }

    #[test]
    fn blocked_event_files_question_and_subscribes_managed_panes() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.screens.borrow_mut().insert("p1".into(), ASK.into());
        f.event_batches
            .borrow_mut()
            .push_back(vec![Ok(Event::StatusChanged {
                pane_id: "p1".into(),
                status: AgentStatus::Blocked,
            })]);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        let dir = tempfile::tempdir().unwrap();
        let mut opts = quick();
        opts.max_cycles = Some(1);
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        )
        .unwrap();
        assert!(
            f.calls().contains(&"subscribe p1".to_string()),
            "{:#?}",
            f.calls()
        );
        assert_eq!(l.open_questions().unwrap().len(), 1);
        assert_eq!(f.count("notify t › cook-p1 | Цвет"), 1);
    }

    fn raw_q(l: &Ledger, agent_id: i64) -> i64 {
        l.open_question(NewQuestion {
            tenant: "t".into(),
            agent_id,
            kind: QKind::Raw,
            text: "Allow write?\nmore".into(),
            options: vec![],
            type_option: None,
            raw: None,
        })
        .unwrap()
    }

    #[test]
    fn blocked_event_notifies_once_by_qid() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        f.screens.borrow_mut().insert("p1".into(), ASK.into());
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        let mut prev = HashMap::from([("p1".to_string(), AgentStatus::Working)]);
        handle_event(
            &f,
            &l,
            &mut prev,
            &Event::StatusChanged {
                pane_id: "p1".into(),
                status: AgentStatus::Blocked,
            },
        );
        reconcile(&f, &l).unwrap();
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert_eq!(f.count("notify"), 1, "{:#?}", f.calls());
        assert!(l.question(1).unwrap().unwrap().notified_at.is_some());
        let _ = a;
    }

    #[test]
    fn notify_failure_retries_next_tick() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        let q = raw_q(&l, a);
        f.fail.borrow_mut().insert("notify");
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert!(l.question(q).unwrap().unwrap().notified_at.is_none());
        f.fail.borrow_mut().clear();
        tick(&f, &l, &["p1".to_string()]).unwrap();
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert_eq!(
            f.count("notify t › cook-p1 | Allow write?"),
            2,
            "one failed, one delivered"
        );
    }

    #[test]
    fn snooze_expiry_renotifies() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        let q = raw_q(&l, a);
        tick(&f, &l, &["p1".to_string()]).unwrap();
        l.snooze(q, -1).unwrap(); // already expired
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert_eq!(f.count("notify"), 2);
        assert!(l.question(q).unwrap().unwrap().snooze_until.is_none());
    }

    #[test]
    fn answered_snoozed_question_is_not_notified() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        let q = raw_q(&l, a);
        tick(&f, &l, &["p1".to_string()]).unwrap();
        l.snooze(q, -1).unwrap();
        l.close_open_questions(a, "unblocked").unwrap();
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert_eq!(f.count("notify"), 1);
    }

    #[test]
    fn plan_submit_is_notified_by_tick() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let s = add(&l, Role::Sous, "t", "ps");
        let items = crate::plan::parse("[[item]]\ntask = \"T-1\"\nshort = \"a\"\n").unwrap();
        l.submit_plan("t", s, &items).unwrap();
        tick(&f, &l, &["ps".to_string()]).unwrap();
        assert_eq!(
            f.count("notify t › sous-ps | staffing plan · 1 items"),
            1,
            "{:#?}",
            f.calls()
        );
        assert!(
            f.calls()
                .iter()
                .any(|c| c.starts_with("report_metadata ps") && c.ends_with("pass=1"))
        );
    }

    #[test]
    fn delegated_question_counts_for_the_sous_not_the_chef() {
        let f = FakeHerdr::new();
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        let chef = l
            .register_agent(NewAgent {
                role: Some(Role::Chef),
                pane_id: "pc".into(),
                name: "chef".into(),
                ..Default::default()
            })
            .unwrap();
        let c = add(&l, Role::Cook, "t", "p1");
        let q = raw_q(&l, c);
        l.set_owner(q, "sous").unwrap();
        apply(&f, &l, vec![Action::SyncLabels]);
        let calls = f.calls();
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("report_metadata ps") && c.contains("1 to decide")),
            "{calls:#?}"
        );
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("report_metadata pc") && c.ends_with("pass=-")),
            "{calls:#?}"
        );
        let _ = chef;
    }

    fn transcript(dir: &std::path::Path, session: &str, lines: &[(&str, u64)]) {
        let proj = dir.join("C--repo");
        std::fs::create_dir_all(&proj).unwrap();
        let body: Vec<String> = lines
            .iter()
            .map(|(id, ctx)| {
                serde_json::json!({"message": {"id": id, "usage": {
                    "input_tokens": 0, "cache_read_input_tokens": ctx, "output_tokens": 0
                }}})
                .to_string()
            })
            .collect();
        std::fs::write(
            proj.join(format!("{session}.jsonl")),
            body.join("\n") + "\n",
        )
        .unwrap();
    }

    #[test]
    fn a_queued_message_goes_once_the_dialog_is_answered() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        f.add_pane("p2", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let sous = add(&l, Role::Sous, "t", "p1");
        let gone = add(&l, Role::Cook, "t", "p2");
        l.queue_prompt(sous, "you", "first").unwrap();
        l.queue_prompt(sous, "you", "second").unwrap();
        l.queue_prompt(gone, "you", "never").unwrap();
        l.close_agent(gone, "test").unwrap();
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert_eq!(f.count("agent_prompt"), 0, "still in the dialog");
        assert_eq!(
            l.queued_prompts(None).unwrap().len(),
            2,
            "the closed agent's is dropped"
        );
        f.set_status("p1", AgentStatus::Idle);
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        let sent: Vec<_> = f
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt"))
            .collect();
        assert_eq!(sent, ["agent_prompt p1 first", "agent_prompt p1 second"]);
        assert!(l.queued_prompts(None).unwrap().is_empty());
        assert_eq!(
            l.prompts_to(sous).unwrap()[0],
            ("you".to_string(), "first".to_string()),
            "in the thread as yours"
        );
    }

    /// A cook on `p1` (session s1, task T-1) with an answered `ask`; returns (agent, question).
    fn answered_ask(f: &FakeHerdr, l: &Ledger) -> (i64, i64) {
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let a = add(l, Role::Cook, "t", "p1");
        l.set_session(a, "s1").unwrap();
        l.create_task("t", "T-1", "title", a).unwrap();
        let q = l
            .open_ask(&crate::ledger::NewAsk {
                tenant: "t".into(),
                agent_id: a,
                text: "Which?".into(),
                options: vec!["a".into(), "b".into()],
                multi: false,
            })
            .unwrap();
        l.answer_ask(q, "option 1: a", "Answer to #1 (Which?): a")
            .unwrap();
        (a, q)
    }

    fn prompts(f: &FakeHerdr) -> Vec<String> {
        f.calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt"))
            .collect()
    }

    #[test]
    fn an_answer_reaches_its_agent_in_the_same_session() {
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        let (a, q) = answered_ask(&f, &l);
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert_eq!(prompts(&f), ["agent_prompt p1 Answer to #1 (Which?): a"]);
        assert_eq!(l.question(q).unwrap().unwrap().status, QStatus::Closed);
        assert_eq!(l.prompts_to(a).unwrap().len(), 1);
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert_eq!(prompts(&f).len(), 1, "once");
    }

    #[test]
    fn an_answer_in_a_new_session_of_the_same_task_says_so() {
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        let (a, _) = answered_ask(&f, &l);
        l.set_session(a, "s2").unwrap();
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        let sent = prompts(&f);
        assert_eq!(sent.len(), 1);
        assert!(
            sent[0].contains("(asked in an earlier session of this task)"),
            "{sent:?}"
        );
    }

    #[test]
    fn an_answer_after_a_new_session_herdr_reports_now_says_so() {
        // Herdr reports s2 in this tick's snapshot; the ledger learns it only after delivery.
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        answered_ask(&f, &l);
        f.set_session("p1", "id", "s2");
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        let sent = prompts(&f);
        assert!(
            sent[0].contains("(asked in an earlier session of this task)"),
            "{sent:?}"
        );
    }

    #[test]
    fn a_read_notice_reaches_the_pane_that_sent_it() {
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let sous = add(&l, Role::Sous, "t", "p1");
        let id = l
            .add_notice(&crate::ledger::NewNotice {
                tenant: "t".into(),
                agent_id: sous,
                task_id: "T-1".into(),
                title: "done".into(),
                body: "b".into(),
                options: vec![],
                links: vec![],
                remind_after: Duration::from_secs(60),
            })
            .unwrap();
        l.settle_notice(id, None, Some((sous, "The human read notice #1 (done).")))
            .unwrap();
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert!(prompts(&f).is_empty(), "the sous waits on its own dialog");
        f.set_status("p1", AgentStatus::Idle);
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        let sent = prompts(&f);
        assert_eq!(sent.len(), 1);
        assert!(sent[0].contains("The human read notice #1"), "{sent:?}");
    }

    #[test]
    fn a_failed_send_of_an_answer_may_have_arrived_and_goes_back_on_the_pass() {
        // A Herdr timeout is no refusal: the prompt may be in the pane. Not sent twice.
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        let (a, q) = answered_ask(&f, &l);
        let msg = l.queue_prompt(a, "you", "a message").unwrap();
        f.fail.borrow_mut().insert("agent_prompt");
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        let back = l.question(q).unwrap().unwrap();
        assert_eq!(
            (back.status, back.raw.as_deref()),
            (QStatus::DeliveryFailed, Some(ASK_UNKNOWN))
        );
        // A plain message waits for the next try (held behind the failure this tick).
        let left: Vec<i64> = l
            .queued_prompts(None)
            .unwrap()
            .into_iter()
            .map(|q| q.id)
            .collect();
        assert_eq!(left, vec![msg]);
        f.fail.borrow_mut().clear();
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert_eq!(
            prompts(&f)
                .iter()
                .filter(|p| p.contains("Answer to #1"))
                .count(),
            1,
            "the answer once"
        );
        assert!(l.queued_prompts(None).unwrap().is_empty());
    }

    #[test]
    fn an_answer_to_an_agent_on_another_task_goes_back_on_the_pass() {
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        let (a, q) = answered_ask(&f, &l);
        l.start_next_task(a, "T-2", "next").unwrap();
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert!(prompts(&f).is_empty());
        let back = l.question(q).unwrap().unwrap();
        assert_eq!(
            (back.status, back.answer.as_deref()),
            (QStatus::DeliveryFailed, Some("option 1: a"))
        );
        assert_eq!(back.raw.as_deref(), Some(ASK_MOVED));
        assert!(l.queued_prompts(None).unwrap().is_empty());
    }

    #[test]
    fn a_resent_answer_goes_to_the_agent_as_it_is_now() {
        // Canvas `Pass` prop `ask = moved`: "Resend to the agent", which reads it was asked
        // in an earlier task.
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        let (a, q) = answered_ask(&f, &l);
        l.start_next_task(a, "T-2", "next").unwrap();
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        l.resend_ask(q, "\n(asked in an earlier task)").unwrap();
        assert_eq!(l.question(q).unwrap().unwrap().status, QStatus::Answered);
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert_eq!(
            prompts(&f),
            ["agent_prompt p1 Answer to #1 (Which?): a\n(asked in an earlier task)"]
        );
        assert_eq!(l.question(q).unwrap().unwrap().status, QStatus::Closed);
        assert!(l.resend_ask(q, "").is_err(), "delivered: nothing to resend");
    }

    #[test]
    fn an_answer_to_a_closed_agent_goes_back_on_the_pass() {
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        let (a, q) = answered_ask(&f, &l);
        l.close_agent(a, "test").unwrap();
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert!(prompts(&f).is_empty());
        let back = l.question(q).unwrap().unwrap();
        assert_eq!(
            (back.status, back.raw.as_deref()),
            (QStatus::DeliveryFailed, Some(ASK_CLOSED))
        );
    }

    #[test]
    fn a_sending_row_after_a_crash_is_unknown_not_resent() {
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        let (a, q) = answered_ask(&f, &l);
        l.queue_prompt(a, "you", "a message").unwrap();
        for r in l.queued_prompts(None).unwrap() {
            assert!(l.mark_sending(r.id).unwrap());
        }
        recover_sending(&l).unwrap();
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        // The message is sent again; the answer waits for the human.
        assert_eq!(prompts(&f), ["agent_prompt p1 a message"]);
        let back = l.question(q).unwrap().unwrap();
        assert_eq!(
            (back.status, back.raw.as_deref()),
            (QStatus::DeliveryFailed, Some(ASK_UNKNOWN))
        );
    }

    #[test]
    fn an_answer_waits_while_the_pane_is_blocked() {
        let (f, l) = (FakeHerdr::new(), Ledger::open_memory().unwrap());
        let (_, q) = answered_ask(&f, &l);
        f.set_status("p1", AgentStatus::Blocked);
        deliver_queued(&f, &l, &f.snapshot().unwrap()).unwrap();
        assert!(prompts(&f).is_empty());
        assert_eq!(l.queued_prompts(None).unwrap()[0].state, "queued");
        // Herdr refuses it as blocked (the pane went into a dialog after the snapshot): it
        // waits again, the question stays answered.
        f.set_status("p1", AgentStatus::Idle);
        let snap = f.snapshot().unwrap();
        f.set_status("p1", AgentStatus::Blocked);
        deliver_queued(&f, &l, &snap).unwrap();
        assert_eq!(l.queued_prompts(None).unwrap()[0].state, "queued");
        assert_eq!(l.question(q).unwrap().unwrap().status, QStatus::Answered);
    }

    #[test]
    fn tick_sets_usage_from_transcript() {
        let dir = tempfile::tempdir().unwrap();
        transcript(
            dir.path(),
            "s1",
            &[("m1", 40_000), ("m1", 40_000), ("m2", 90_000)],
        );
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        l.set_session(a, "s1").unwrap();
        let mut s = Sampler::new(crate::agent::Lookup::under(dir.path()));
        tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        let ag = l.agent(a).unwrap().unwrap();
        assert_eq!(ag.tokens, Some(130_000));
        assert_eq!((ag.ctx_k, ag.ctx_peak_k), (Some(90), Some(90)));
    }

    #[test]
    fn sampler_reads_through_the_adapter() {
        let dir = tempfile::tempdir().unwrap();
        transcript(dir.path(), "s1", &[("m1", 40_000)]);
        transcript(dir.path(), "s2", &[("m1", 40_000)]);
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.add_pane("p2", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let claude = add(&l, Role::Cook, "t", "p1");
        l.set_session(claude, "s1").unwrap();
        // An agent kitchen has no adapter for: a file of the same name is not its transcript.
        let other = add(&l, Role::Cook, "t", "p2");
        l.set_kind(other, "opencode").unwrap();
        l.set_session(other, "s2").unwrap();
        let mut s = Sampler::new(crate::agent::Lookup::under(dir.path()));
        tick_with(&f, &l, &["p1".to_string(), "p2".to_string()], &mut s).unwrap();
        assert_eq!(l.agent(claude).unwrap().unwrap().tokens, Some(40_000));
        assert_eq!(l.agent(other).unwrap().unwrap().tokens, None);
    }

    fn turn(model: &str, effort: &str) -> String {
        serde_json::json!({"type": "assistant", "effort": effort,
            "message": {"id": "x", "model": model, "usage": {"input_tokens": 1, "output_tokens": 1}}})
        .to_string()
    }

    #[test]
    fn tick_sets_model_and_effort_of_agents_and_live_commis() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("C--example");
        std::fs::create_dir_all(proj.join("s1").join("subagents")).unwrap();
        std::fs::write(
            proj.join("s1.jsonl"),
            turn("claude-opus-5-5", "xhigh") + "\n",
        )
        .unwrap();
        // A subagent's transcript sits under its cook's session.
        std::fs::write(
            proj.join("s1").join("subagents").join("agent-k1.jsonl"),
            turn("claude-haiku-5-5", "low") + "\n",
        )
        .unwrap();
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        l.set_session(a, "s1").unwrap();
        let cook = l.agent(a).unwrap().unwrap();
        let c = l.commis_start(&cook, "k1", "Explore").unwrap();
        let mut s = Sampler::new(crate::agent::Lookup::under(dir.path()));
        tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        let me = |id| {
            let ag = l.agent(id).unwrap().unwrap();
            (ag.model, ag.effort)
        };
        assert_eq!(
            me(a),
            (Some("claude-opus-5-5".into()), Some("xhigh".into()))
        );
        assert_eq!(me(c), (Some("claude-haiku-5-5".into()), Some("low".into())));
        // `/model` in the pane: the next turn's model replaces it.
        std::fs::write(
            proj.join("s1.jsonl"),
            turn("claude-opus-5-5", "xhigh") + "\n" + &turn("claude-sonnet-5-5", "medium") + "\n",
        )
        .unwrap();
        tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        assert_eq!(
            me(a),
            (Some("claude-sonnet-5-5".into()), Some("medium".into()))
        );
    }

    #[test]
    fn tick_renames_a_resting_session_whose_name_is_stale() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("C--example");
        std::fs::create_dir_all(&proj).unwrap();
        let title = |t: &str| {
            serde_json::json!({"type": "custom-title", "customTitle": t}).to_string() + "\n"
        };
        std::fs::write(
            proj.join("s1.jsonl"),
            turn("claude-opus-5-5", "high") + "\n" + &title("T-1 old@t"),
        )
        .unwrap();
        std::fs::write(
            proj.join("s2.jsonl"),
            turn("claude-opus-5-5", "high") + "\n" + &title("sous@t"),
        )
        .unwrap();
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.add_pane("p2", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.set_session(cook, "s1").unwrap();
        let sous = add(&l, Role::Sous, "t", "p2");
        l.set_session(sous, "s2").unwrap();
        let panes = ["p1".to_string(), "p2".to_string()];
        let mut s = Sampler::new(crate::agent::Lookup::under(dir.path()));
        tick_with(&f, &l, &panes, &mut s).unwrap();
        assert_eq!(
            f.count("agent_prompt"),
            0,
            "the cook works; the sous's name is right: {:?}",
            f.calls()
        );
        // The cook rests: its session takes its kitchen name, once.
        f.set_status("p1", AgentStatus::Done);
        tick_with(&f, &l, &panes, &mut s).unwrap();
        tick_with(&f, &l, &panes, &mut s).unwrap();
        let sent: Vec<_> = f
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt"))
            .collect();
        assert_eq!(sent, vec!["agent_prompt p1 /rename cook-p1@t".to_string()]);
        assert!(
            l.prompts_to(cook).unwrap().is_empty(),
            "a rename is no message to the agent"
        );
        // Claude wrote the name: nothing more to send, even after the retry wait.
        let old = std::fs::read_to_string(proj.join("s1.jsonl")).unwrap();
        std::fs::write(proj.join("s1.jsonl"), old + &title("cook-p1@t")).unwrap();
        s.renamed.clear();
        tick_with(&f, &l, &panes, &mut s).unwrap();
        assert_eq!(f.count("agent_prompt"), 1);
    }

    #[test]
    fn the_sampler_reads_a_codex_agent() {
        use crate::agent::codex::tests::{ID, ROLLOUT, rollout};
        let dir = tempfile::tempdir().unwrap();
        let lk = crate::agent::Lookup::under(dir.path());
        rollout(&lk.codex_home, "2026-12-21", ID, ROLLOUT);
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.set_kind(cook, "codex").unwrap();
        l.set_session(cook, ID).unwrap();
        let mut s = Sampler::new(lk);
        tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        let a = l.agent(cook).unwrap().unwrap();
        assert_eq!(a.tokens, Some(5060));
        assert_eq!(a.ctx_window, Some(258_400));
        assert_eq!(
            (a.model.as_deref(), a.effort.as_deref()),
            (Some("gpt-6.3-astra"), Some("low"))
        );
    }

    fn prices(models: &[&str]) -> crate::config::Prices {
        let p = crate::config::Price {
            input: 1000.0,
            cached_input: 100.0,
            output: 10_000.0,
        };
        crate::config::Prices(models.iter().map(|m| (m.to_string(), p.clone())).collect())
    }

    /// A Codex cook on pane p1 whose rollout is the fixture's first `lines` lines.
    fn codex_cook(dir: &Path, lines: usize) -> (FakeHerdr, Ledger, i64, Sampler) {
        let lk = crate::agent::Lookup::under(dir);
        codex_grows_to(dir, lines);
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.set_kind(cook, "codex").unwrap();
        l.set_session(cook, crate::agent::codex::tests::ID).unwrap();
        (f, l, cook, Sampler::new(lk))
    }

    fn codex_grows_to(dir: &Path, lines: usize) {
        use crate::agent::codex::tests::{ID, ROLLOUT, rollout};
        let body: String = ROLLOUT
            .lines()
            .take(lines)
            .map(|l| format!("{l}\n"))
            .collect();
        rollout(
            &crate::agent::Lookup::under(dir).codex_home,
            "2026-12-21",
            ID,
            &body,
        );
    }

    #[test]
    fn an_unpriced_model_leaves_the_cost_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let (f, l, cook, mut s) = codex_cook(dir.path(), 99);
        s.prices = prices(&["gpt-6.2-astra"]);
        tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        assert_eq!(l.agent(cook).unwrap().unwrap().cost_usd, 0.0);
        let day = crate::ledger::local_day();
        assert_eq!(l.spend_today("t", &day).unwrap(), None, "unknown, not zero");
        // Its price comes: the whole session of a cook hired today counts today.
        s.prices = prices(&["gpt-6.2-astra", "gpt-6.3-astra"]);
        tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        // 3700 input, 4400 cached, 360 output.
        let want = 3.7 + 0.44 + 3.6;
        let cost = l.agent(cook).unwrap().unwrap().cost_usd;
        assert!((cost - want).abs() < 1e-9, "{cost}");
        let today = l.spend_today("t", &day).unwrap().unwrap();
        assert!((today - want).abs() < 1e-9, "{today}");
    }

    #[test]
    fn an_adopted_codex_session_starts_at_its_cost() {
        let dir = tempfile::tempdir().unwrap();
        let (f, l, cook, mut s) = codex_cook(dir.path(), 6);
        s.prices = prices(&["gpt-6.2-astra", "gpt-6.3-astra"]);
        let day = crate::ledger::local_day();
        // As `spawn --resume` leaves it: 1050 tokens were there before the adoption.
        l.set_spend_baseline(cook, &day, 0.0, 1050).unwrap();
        let panes = ["p1".to_string()];
        tick_with(&f, &l, &panes, &mut s).unwrap();
        let today = || l.spend_today("t", &day).unwrap().unwrap();
        assert!(today().abs() < 1e-9, "{}", today());
        codex_grows_to(dir.path(), 8);
        tick_with(&f, &l, &panes, &mut s).unwrap();
        // resp_2 alone: 2000 input, 1000 cached, 100 output.
        assert!((today() - 3.1).abs() < 1e-9, "{}", today());
    }

    #[test]
    fn a_price_added_later_does_not_bill_the_past_to_today() {
        let dir = tempfile::tempdir().unwrap();
        let (f, l, cook, mut s) = codex_cook(dir.path(), 6);
        l.backdate_for_test(cook);
        let panes = ["p1".to_string()];
        let day = crate::ledger::local_day();
        l.set_usage(cook, 1050, 1, 1).unwrap(); // sampled yesterday
        tick_with(&f, &l, &panes, &mut s).unwrap();
        s.prices = prices(&["gpt-6.2-astra", "gpt-6.3-astra"]);
        tick_with(&f, &l, &panes, &mut s).unwrap();
        let today = l.spend_today("t", &day).unwrap().unwrap();
        assert!(today.abs() < 1e-9, "{today}");
    }

    #[test]
    fn a_claude_agents_cost_still_comes_from_herdr() {
        let dir = tempfile::tempdir().unwrap();
        transcript(dir.path(), "s1", &[("m1", 40_000)]);
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.snapshot.borrow_mut().panes[0]
            .tokens
            .insert("cost".into(), "$1.25".into());
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        l.set_session(a, "s1").unwrap();
        let mut s = Sampler::new(crate::agent::Lookup::under(dir.path()));
        s.prices = prices(&["claude-opus-5-5", "unknown"]);
        tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        assert_eq!(l.agent(a).unwrap().unwrap().cost_usd, 1.25);
    }

    #[test]
    fn a_codex_session_named_otherwise_gets_rename() {
        use crate::agent::codex::tests::{ID, ROLLOUT, rollout};
        let dir = tempfile::tempdir().unwrap();
        let lk = crate::agent::Lookup::under(dir.path());
        rollout(&lk.codex_home, "2026-12-21", ID, ROLLOUT);
        let index = lk.codex_home.join("session_index.jsonl");
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.set_kind(cook, "codex").unwrap();
        l.set_session(cook, ID).unwrap();
        let mut s = Sampler::new(lk);
        for _ in 0..2 {
            tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        }
        let sent = |f: &FakeHerdr| -> Vec<String> {
            f.calls()
                .into_iter()
                .filter(|c| c.starts_with("agent_prompt"))
                .collect()
        };
        assert_eq!(sent(&f), vec!["agent_prompt p1 /rename cook-p1@t"]);
        // Codex wrote the name into its index: nothing more to send.
        std::fs::write(
            &index,
            format!("{{\"id\":\"{ID}\",\"thread_name\":\"cook-p1@t\"}}\n"),
        )
        .unwrap();
        s.renamed.clear();
        tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        assert_eq!(sent(&f).len(), 1);
    }

    #[test]
    fn rename_skips_an_agent_without_rename() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.set_kind(cook, "opencode").unwrap();
        let a = l.agent(cook).unwrap().unwrap();
        let mut s = Sampler::new(no_sessions());
        s.titles.insert(cook, Some("old@t".into()));
        s.rename_stale(&f, &f.snapshot().unwrap(), &[a]);
        assert_eq!(f.count("agent_prompt"), 0, "{:?}", f.calls());
    }

    #[test]
    fn bus_restart_does_not_double_tokens() {
        let dir = tempfile::tempdir().unwrap();
        transcript(dir.path(), "s1", &[("m1", 1000), ("m2", 2000)]);
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        l.set_session(a, "s1").unwrap();
        for _ in 0..2 {
            let mut s = Sampler::new(crate::agent::Lookup::under(dir.path()));
            tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
            tick_with(&f, &l, &["p1".to_string()], &mut s).unwrap();
        }
        assert_eq!(l.agent(a).unwrap().unwrap().tokens, Some(3000));
    }

    #[test]
    fn first_tick_of_day_writes_baseline() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        l.backdate_for_test(a);
        l.set_cost(a, 4.0).unwrap();
        tick(&f, &l, &["p1".to_string()]).unwrap();
        l.set_cost(a, 5.5).unwrap();
        assert_eq!(
            l.spend_today("t", &crate::ledger::local_day()).unwrap(),
            Some(1.5)
        );
    }

    #[test]
    fn cook_close_closes_commis() {
        let f = FakeHerdr::new();
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "gone");
        let c = l
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Commis),
                parent_id: Some(cook),
                pane_id: "commis:gone:a1".into(),
                name: "explore".into(),
                ..Default::default()
            })
            .unwrap();
        reconcile(&f, &l).unwrap();
        assert!(l.agent(c).unwrap().unwrap().closed_at.is_some());
    }

    #[test]
    fn plan_mode_cook_close_nudges_sous_once() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        l.set_autonomy_override("t", crate::config::Autonomy::Plan)
            .unwrap();
        add(&l, Role::Sous, "t", "ps");
        add(&l, Role::Cook, "t", "gone");
        reconcile(&f, &l).unwrap();
        reconcile(&f, &l).unwrap();
        assert_eq!(
            f.count("agent_prompt ps A cook slot is free in t"),
            1,
            "{:#?}",
            f.calls()
        );
    }

    #[test]
    fn no_nudge_with_an_open_plan_or_outside_plan_mode() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let s = add(&l, Role::Sous, "t", "ps");
        add(&l, Role::Cook, "t", "gone1");
        reconcile(&f, &l).unwrap();
        l.set_autonomy_override("t", crate::config::Autonomy::Plan)
            .unwrap();
        let items = crate::plan::parse("[[item]]\ntask = \"T-1\"\nshort = \"a\"\n").unwrap();
        l.submit_plan("t", s, &items).unwrap();
        add(&l, Role::Cook, "t", "gone2");
        reconcile(&f, &l).unwrap();
        assert_eq!(f.count("agent_prompt"), 0, "{:#?}", f.calls());
    }

    #[test]
    fn plan_item_survives_unblock() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let s = add(&l, Role::Sous, "t", "ps");
        let items = crate::plan::parse("[[item]]\ntask = \"T-1\"\nshort = \"a\"\n").unwrap();
        let (qid, _) = l.submit_plan("t", s, &items).unwrap();
        let mut prev = HashMap::from([("ps".to_string(), AgentStatus::Blocked)]);
        handle_event(
            &f,
            &l,
            &mut prev,
            &Event::StatusChanged {
                pane_id: "ps".into(),
                status: AgentStatus::Idle,
            },
        );
        reconcile(&f, &l).unwrap();
        assert!(l.question(qid).unwrap().unwrap().status.is_open());
    }

    #[test]
    fn abandoned_spawn_reservation_is_released() {
        let f = FakeHerdr::new();
        let l = Ledger::open_memory().unwrap();
        l.add_assignment("t", "T-1", "human").unwrap();
        let id = add(&l, Role::Cook, "t", "starting:1");
        l.set_state(id, "starting").unwrap();
        assert!(l.reserve_assignment("t", "T-1", "human", id).unwrap());
        l.create_task("t", "T-1", "x", id).unwrap();
        tick(&f, &l, &[]).unwrap();
        assert!(
            l.agent(id).unwrap().is_some(),
            "a fresh reservation is kept"
        );
        l.backdate_for_test(id);
        tick(&f, &l, &[]).unwrap();
        assert!(l.agent(id).unwrap().is_none());
        assert!(
            l.has_assignment("t", "T-1", "human").unwrap(),
            "assignment released"
        );
        assert_eq!(l.active_cooks("t").unwrap(), 0);
    }

    #[test]
    fn closed_sous_hands_its_delegated_questions_back() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "gone-sous");
        let c = add(&l, Role::Cook, "t", "p1");
        let q = raw_q(&l, c);
        l.mark_notified(q).unwrap();
        l.set_owner(q, "sous").unwrap();
        reconcile(&f, &l).unwrap();
        let back = l.question(q).unwrap().unwrap();
        assert_eq!(back.owner, "human");
        assert!(back.notified_at.is_none(), "notified again");
    }

    #[test]
    fn answered_but_still_blocked_returns_to_the_pass() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        let q = raw_q(&l, a);
        tick(&f, &l, &["p1".to_string()]).unwrap();
        l.mark_answered(q, "option 1").unwrap();
        l.backdate_answer_for_test(q, 60);
        // The process that sent the answer died before confirming; the cook still waits.
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert!(
            l.question(q).unwrap().unwrap().status.is_open(),
            "back on the pass"
        );
        assert_eq!(l.human_queue().unwrap().len(), 1);
    }

    /// Found live (acme estates): a multi-question dialog moved to its next tab after the
    /// answer; the bus revived the answered tab, its old text back on the pass.
    #[test]
    fn a_stale_answer_on_a_dialog_that_moved_on_opens_the_next_question() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        let tab1 = include_str!("../../tests/fixtures/dialog_tabs_1.txt");
        let q = l
            .open_question(new_question("t".into(), a, &crate::dialog::parse(tab1)))
            .unwrap();
        l.mark_answered(q, "option 1").unwrap();
        l.backdate_answer_for_test(q, 60);
        f.screens.borrow_mut().insert(
            "p1".into(),
            include_str!("../../tests/fixtures/dialog_tabs_3.txt").into(),
        );
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert!(
            !l.question(q).unwrap().unwrap().status.is_open(),
            "the answered tab is not revived"
        );
        let open = l.human_queue().unwrap();
        assert_eq!(open.len(), 1);
        assert!(
            open[0].text.starts_with("«Clients Google Workspace»"),
            "{}",
            open[0].text
        );
        // The next tick leaves it alone.
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert_eq!(l.human_queue().unwrap()[0].id, open[0].id);
    }

    /// Found live (acme ups, Claude 2.1.339): the last tab answered, the dialog showed
    /// Submit / Cancel; the bus did not read it as a dialog and revived the answered tab.
    #[test]
    fn the_submit_step_after_the_last_tab_goes_on_the_pass() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        let tab2 = include_str!("../../tests/fixtures/dialog_tabs_v2_2.txt");
        let q = l
            .open_question(new_question("t".into(), a, &crate::dialog::parse(tab2)))
            .unwrap();
        l.mark_answered(q, "option 2").unwrap();
        l.backdate_answer_for_test(q, 60);
        f.screens.borrow_mut().insert(
            "p1".into(),
            include_str!("../../tests/fixtures/dialog_tabs_v2_submit.txt").into(),
        );
        tick(&f, &l, &["p1".to_string()]).unwrap();
        assert!(
            !l.question(q).unwrap().unwrap().status.is_open(),
            "the answered tab is not revived"
        );
        let open = l.human_queue().unwrap();
        assert_eq!(open.len(), 1);
        assert!(
            open[0]
                .text
                .starts_with("Submit answers?\nПункт 5: Оставить"),
            "{}",
            open[0].text
        );
    }

    /// Found live (market MRK-585): Herdr reported the pane blocked before Claude Code drew
    /// its dialog; the screen read then was no dialog, and the pass kept "not a dialog".
    #[test]
    fn a_raw_question_becomes_the_dialog_drawn_after_it() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        f.screens
            .borrow_mut()
            .insert("p1".into(), "● Waiting\n✢ Stewing… (16s)\n".into());
        reconcile(&f, &l).unwrap();
        let q = l.human_queue().unwrap().remove(0);
        assert_eq!(q.kind, QKind::Raw);
        f.screens.borrow_mut().insert(
            "p1".into(),
            include_str!("../../tests/fixtures/dialog_tabs_1.txt").into(),
        );
        reconcile(&f, &l).unwrap();
        let open = l.human_queue().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, q.id, "the same question, read anew");
        assert_eq!(open[0].kind, QKind::Dialog);
        assert!(!open[0].options.is_empty());
        assert_eq!(open[0].raw, None);
        // A raw screen that stays raw is left as it is.
        let before = open[0].text.clone();
        reconcile(&f, &l).unwrap();
        assert_eq!(l.human_queue().unwrap()[0].text, before);
    }

    /// Found live: a long question pushed its `Ask · Title` header out of the 30 lines read, and
    /// the pass said "not a dialog".
    #[test]
    fn a_tall_dialog_is_read_with_its_header() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        f.screens.borrow_mut().insert(
            "p1".into(),
            include_str!("../../tests/fixtures/dialog_ask_v3_tall.txt").into(),
        );
        reconcile(&f, &l).unwrap();
        let q = l.human_queue().unwrap().remove(0);
        assert_eq!(q.kind, QKind::Dialog);
        assert!(q.text.starts_with("Adam"), "{}", q.text);
        assert!(q.text.contains("Do we send this to Adam"), "{}", q.text);
        assert!(q.text.ends_with("3) The certificate."), "{}", q.text);
        assert_eq!(q.options.len(), 3, "{:?}", q.options);
        assert_eq!(q.type_option, Some(4));
    }

    /// Found live (a sous, 14 minutes "not a dialog"): only a resubscription read the screen
    /// again, not the tick.
    #[test]
    fn a_tick_reads_a_raw_question_again() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        let q = raw_q(&l, a);
        f.screens.borrow_mut().insert(
            "p1".into(),
            include_str!("../../tests/fixtures/dialog_tabs_1.txt").into(),
        );
        tick(&f, &l, &["p1".to_string()]).unwrap();
        let open = l.human_queue().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!((open[0].id, open[0].kind), (q, QKind::Dialog));
    }

    /// Found live (a cook's four-tab dialog): the answer to a tab came back undelivered, then
    /// the dialog moved on; the pane stayed blocked and the pass kept the old tab.
    #[test]
    fn a_tick_replaces_a_question_whose_dialog_moved_on() {
        for undelivered in [true, false] {
            let f = FakeHerdr::new();
            f.add_pane("p1", "w1", AgentStatus::Blocked);
            let l = Ledger::open_memory().unwrap();
            let a = add(&l, Role::Cook, "t", "p1");
            let tab1 = include_str!("../../tests/fixtures/dialog_tabs_1.txt");
            let q = l
                .open_question(new_question("t".into(), a, &crate::dialog::parse(tab1)))
                .unwrap();
            if undelivered {
                l.mark_answered(q, "option 1").unwrap();
                l.mark_delivery_failed(q).unwrap();
            }
            // The same dialog, then a screen with none: the question stays.
            for screen in [tab1, "● Waiting\n"] {
                f.screens.borrow_mut().insert("p1".into(), screen.into());
                tick(&f, &l, &["p1".to_string()]).unwrap();
                assert_eq!(l.human_queue().unwrap()[0].id, q);
            }
            f.screens.borrow_mut().insert(
                "p1".into(),
                include_str!("../../tests/fixtures/dialog_tabs_3.txt").into(),
            );
            tick(&f, &l, &["p1".to_string()]).unwrap();
            assert!(!l.question(q).unwrap().unwrap().status.is_open());
            let open = l.human_queue().unwrap();
            assert_eq!(open.len(), 1);
            assert!(
                open[0].text.starts_with("«Clients Google Workspace»"),
                "{}",
                open[0].text
            );
            tick(&f, &l, &["p1".to_string()]).unwrap();
            assert_eq!(l.human_queue().unwrap()[0].id, open[0].id);
        }
    }

    /// The screen read on the event may be drawn too early: it is read again within `settle`.
    #[test]
    fn a_blocked_pane_brings_the_tick_forward() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.event_delay.set(Some(Duration::from_millis(10)));
        let mut evs = vec![Ok(Event::StatusChanged {
            pane_id: "p1".into(),
            status: AgentStatus::Blocked,
        })];
        evs.extend((0..20).map(|_| Ok(Event::Other)));
        f.event_batches.borrow_mut().push_back(evs);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        let dir = tempfile::tempdir().unwrap();
        let opts = BusOpts {
            tick: Duration::from_secs(60),
            settle: Duration::from_millis(20),
            max_cycles: Some(1),
            ..quick()
        };
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        )
        .unwrap();
        assert_eq!(f.count("snapshot"), 2, "{:#?}", f.calls());
    }

    #[test]
    fn blocked_unknown_working_closes_the_dialog() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Blocked);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        raw_q(&l, a);
        let mut prev = HashMap::from([("p1".to_string(), AgentStatus::Blocked)]);
        for s in [AgentStatus::Unknown, AgentStatus::Working] {
            handle_event(
                &f,
                &l,
                &mut prev,
                &Event::StatusChanged {
                    pane_id: "p1".into(),
                    status: s,
                },
            );
        }
        assert!(!l.has_open_question(a).unwrap());
    }

    #[test]
    fn one_incomplete_snapshot_does_not_cancel_a_cook() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        // The first snapshot misses the pane (a hiccup); the next one has it again.
        f.snapshot_script
            .borrow_mut()
            .push_back(crate::herdr::Snapshot::default());
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "x", a).unwrap();
        reconcile(&f, &l).unwrap();
        assert!(l.agent(a).unwrap().unwrap().closed_at.is_none());
        assert_eq!(l.task_of(a).unwrap().unwrap().status, "in progress");
    }

    #[test]
    fn reconcile_keeps_questions_on_unknown() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Unknown);
        let l = Ledger::open_memory().unwrap();
        let a = add(&l, Role::Cook, "t", "p1");
        l.open_question(NewQuestion {
            tenant: "t".into(),
            agent_id: a,
            kind: QKind::Raw,
            text: "x".into(),
            options: vec![],
            type_option: None,
            raw: None,
        })
        .unwrap();
        reconcile(&f, &l).unwrap();
        assert_eq!(l.open_questions().unwrap().len(), 1);
    }

    #[test]
    fn reconcile_missing_cook_pane_cancels_task() {
        let f = FakeHerdr::new();
        let l = Ledger::open_memory().unwrap();
        let open = add(&l, Role::Cook, "t", "gone1");
        let finished = add(&l, Role::Cook, "t", "gone2");
        l.create_task("t", "T-1", "one", open).unwrap();
        l.create_task("t", "T-2", "two", finished).unwrap();
        l.finish_task(finished, "done", None, None, "—").unwrap();
        reconcile(&f, &l).unwrap();
        assert_eq!(l.task_of(open).unwrap().unwrap().status, "canceled");
        assert_eq!(l.task_of(finished).unwrap().unwrap().status, "done");
    }

    fn subscribed(l: &Ledger) -> Vec<String> {
        let mut p: Vec<String> = l
            .pane_agents()
            .unwrap()
            .into_iter()
            .map(|a| a.pane_id)
            .collect();
        p.sort();
        p
    }

    #[test]
    fn queued_handoff_waits_for_done_and_idle() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.add_handoff("t", cook, "T-2", "two", "brief.md", "sous t")
            .unwrap();
        let sent = |f: &FakeHerdr| f.count("agent_prompt p1 Read brief.md and follow it.");
        assert!(!tick(&f, &l, &subscribed(&l)).unwrap());
        assert_eq!(sent(&f), 0, "busy cook");
        l.finish_task(cook, "done", None, None, "—").unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(sent(&f), 0, "still writing its summary");
        f.set_status("p1", AgentStatus::Idle);
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(sent(&f), 1);
        assert_eq!(l.task_of(cook).unwrap().unwrap().task_id, "T-2");
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(sent(&f), 1, "delivered once");
    }

    #[test]
    fn work_after_acceptance_lifts_it() {
        // Found live: acme ACME-3656 said done in 3 min, then worked for hours in chat, ✓.
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.finish_task(cook, "done", None, None, "—").unwrap();
        l.accept_task("t", "T-1").unwrap();
        reconcile(&f, &l).unwrap();
        assert!(
            l.task_of(cook).unwrap().unwrap().accepted_at.is_some(),
            "a resting cook keeps it"
        );
        f.set_status("p1", AgentStatus::Working);
        reconcile(&f, &l).unwrap();
        assert_eq!(l.task_of(cook).unwrap().unwrap().accepted_at, None);
        assert_eq!(l.events_of_kind("acceptance_lifted").unwrap().len(), 1);
    }

    #[test]
    fn finished_cook_is_reported_to_the_sous_once_idle() {
        // Found live: done cooks hung for hours; a sous only acts on a prompt.
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        let told = |f: &FakeHerdr| {
            f.count("agent_prompt ps Cooks finished their tasks in t:\n- cook-p1: T-1 one (done), pane p1")
        };
        l.finish_task(cook, "done", None, None, "—").unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(told(&f), 0, "still writing its summary: {:#?}", f.calls());
        f.set_status("p1", AgentStatus::Idle);
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(told(&f), 1, "{:#?}", f.calls());
        assert!(
            f.calls()
                .iter()
                .any(|c| c.contains("kitchen accept --task <ID>")),
            "the sous accepts: {:#?}",
            f.calls()
        );
        // Found live: a task was accepted while messages it promised sat in tracker comments.
        assert!(
            f.calls()
                .iter()
                .any(|c| c.contains("compare every item of the summary with the original request")),
            "the sous checks the whole request: {:#?}",
            f.calls()
        );
        // Found live: market's sous held MRK-529 for a UI check it asked for in its chat only;
        // nothing reached the pass, and the cook looked stuck.
        assert!(
            f.calls()
                .iter()
                .any(|c| c.contains("ask it with `AskUserQuestion`")),
            "what holds acceptance goes to the pass: {:#?}",
            f.calls()
        );
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(told(&f), 1, "told once");
    }

    /// Found live: two accepted cooks worked again without a second `kitchen done`; the sous
    /// heard of it only from the reminder 4 hours later.
    #[test]
    fn a_cook_at_rest_after_its_acceptance_was_lifted_is_reported_again() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.finish_task(cook, "done", None, None, "—").unwrap();
        let told = |f: &FakeHerdr| f.count("agent_prompt ps Cooks finished their tasks in t:");
        tick(&f, &l, &subscribed(&l)).unwrap();
        l.accept_task("t", "T-1").unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(told(&f), 1, "accepted and at rest: {:#?}", f.calls());
        f.set_status("p1", AgentStatus::Working);
        reconcile(&f, &l).unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(told(&f), 1, "still at work");
        f.set_status("p1", AgentStatus::Idle);
        reconcile(&f, &l).unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(told(&f), 2, "{:#?}", f.calls());
        assert!(
            f.calls()
                .iter()
                .any(|c| c.contains("accepted before has worked again since")),
            "it says why: {:#?}",
            f.calls()
        );
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(told(&f), 2, "told once");
    }

    /// Found live: 5767 refused prompts in a day, one a tick, to souses waiting on a dialog.
    #[test]
    fn a_sous_in_a_dialog_hears_of_finished_cooks_after_it() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Blocked);
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.finish_task(cook, "done", None, None, "—").unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(f.count("agent_prompt ps"), 0, "{:#?}", f.calls());
        f.set_status("ps", AgentStatus::Idle);
        tick(&f, &l, &subscribed(&l)).unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(f.count("agent_prompt ps Cooks finished"), 1, "told once");
    }

    #[test]
    fn a_sous_of_another_kind_is_told_to_ask_its_way() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let sous = add(&l, Role::Sous, "t", "ps");
        l.set_kind(sous, "codex").unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.finish_task(cook, "done", None, None, "—").unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        let told: Vec<_> = f
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt ps Cooks finished"))
            .collect();
        assert_eq!(told.len(), 1, "{:#?}", f.calls());
        assert!(
            told[0].contains("kitchen ask") && !told[0].contains("AskUserQuestion"),
            "{}",
            told[0]
        );
    }

    #[test]
    fn finished_prompt_names_the_task_worktrees() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.add_worktree(&crate::ledger::NewWorktree {
            tenant: "t".into(),
            task_id: "T-1".into(),
            agent_id: cook,
            repo: "c:/code/.git".into(),
            path: "c:/code/.claude/worktrees/t-1".into(),
            branch: "kitchen/t-1".into(),
            created_oid: "abc".into(),
            is_cwd: false,
            base: None,
        })
        .unwrap();
        l.finish_task(cook, "done", None, None, "—").unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        let want = "- cook-p1: T-1 one (done), pane p1; worktrees (kitchen removes them after merge): c:/code/.claude/worktrees/t-1";
        assert_eq!(
            f.calls().iter().filter(|c| c.contains(want)).count(),
            1,
            "{:#?}",
            f.calls()
        );
    }

    #[test]
    fn finished_cooks_of_a_tenant_go_in_one_prompt() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        f.add_pane("p1", "w1", AgentStatus::Idle);
        f.add_pane("p2", "w1", AgentStatus::Done);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        for (pane, task, status) in [("p1", "T-1", "done"), ("p2", "T-2", "failed")] {
            let cook = add(&l, Role::Cook, "t", pane);
            l.create_task("t", task, "x", cook).unwrap();
            l.finish_task(cook, status, None, None, "—").unwrap();
        }
        tick(&f, &l, &subscribed(&l)).unwrap();
        let prompts: Vec<String> = f
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt ps"))
            .collect();
        assert_eq!(prompts.len(), 1, "{prompts:#?}");
        assert!(
            prompts[0].contains("cook-p1: T-1 x (done)")
                && prompts[0].contains("cook-p2: T-2 x (failed)"),
            "{}",
            prompts[0]
        );
        assert!(
            prompts[0].contains("herdr agent read <pane>"),
            "{}",
            prompts[0]
        );
    }

    #[test]
    fn finished_cook_waits_for_a_sous_and_skips_scheduled_ones() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Idle);
        f.add_pane("p2", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.finish_task(cook, "done", None, None, "—").unwrap();
        let sched = add(&l, Role::Cook, "t", "p2");
        l.set_agent_job(sched, "sentry-sweep").unwrap();
        l.create_task("t", "sentry-sweep", "scheduled", sched)
            .unwrap();
        l.finish_task(sched, "done", None, None, "—").unwrap();
        tick(&f, &l, &subscribed(&l)).unwrap();
        assert_eq!(f.count("agent_prompt"), 0, "no sous yet: {:#?}", f.calls());
        f.add_pane("ps", "w1", AgentStatus::Idle);
        add(&l, Role::Sous, "t", "ps");
        tick(&f, &l, &subscribed(&l)).unwrap();
        let prompts: Vec<String> = f
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt ps"))
            .collect();
        assert_eq!(prompts.len(), 1, "{prompts:#?}");
        assert!(
            prompts[0].contains("cook-p1: T-1") && !prompts[0].contains("sweep"),
            "{}",
            prompts[0]
        );
    }

    #[test]
    fn closed_cook_drops_its_handoff() {
        let f = FakeHerdr::new();
        f.add_pane("ps", "w1", AgentStatus::Idle);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Sous, "t", "ps");
        let cook = add(&l, Role::Cook, "t", "gone");
        l.create_task("t", "T-1", "one", cook).unwrap();
        l.add_assignment("t", "T-2", "human").unwrap();
        assert!(l.reserve_assignment("t", "T-2", "human", cook).unwrap());
        l.add_handoff("t", cook, "T-2", "two", "brief.md", "sous t")
            .unwrap();
        reconcile(&f, &l).unwrap();
        assert!(l.queued_handoff(cook).unwrap().is_none());
        assert!(
            l.has_assignment("t", "T-2", "human").unwrap(),
            "assignment back"
        );
        assert_eq!(
            f.count("agent_prompt ps cook-gone closed before taking T-2"),
            1,
            "{:#?}",
            f.calls()
        );
    }

    #[test]
    fn reconcile_and_tick_ignore_commis() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        let cook = add(&l, Role::Cook, "t", "p1");
        l.register_agent(NewAgent {
            tenant: Some("t".into()),
            role: Some(Role::Commis),
            parent_id: Some(cook),
            pane_id: "commis:p1:a1".into(),
            name: "explore".into(),
            ..Default::default()
        })
        .unwrap();
        let prev = reconcile(&f, &l).unwrap();
        assert_eq!(
            l.live_agents().unwrap().len(),
            2,
            "commis survives reconcile"
        );
        let mut panes: Vec<String> = prev.keys().cloned().collect();
        panes.sort();
        assert_eq!(panes, vec!["p1".to_string()]);
        assert!(!tick(&f, &l, &panes).unwrap());
        assert!(!tick(&f, &l, &panes).unwrap());
    }

    #[test]
    fn tick_fires_under_a_steady_event_stream() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.event_delay.set(Some(Duration::from_millis(5)));
        f.event_batches
            .borrow_mut()
            .push_back((0..40).map(|_| Ok(Event::Other)).collect());
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        let dir = tempfile::tempdir().unwrap();
        let opts = BusOpts {
            tick: Duration::from_millis(20),
            max_cycles: Some(1),
            ..quick()
        };
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        )
        .unwrap();
        // One snapshot from the reconcile; the rest from ticks during the ~200 ms stream.
        assert!(f.count("snapshot") >= 4, "{:#?}", f.calls());
    }

    #[test]
    fn a_locked_ledger_does_not_stop_the_bus() {
        // Found live: another process held the ledger past the busy timeout, the tick's
        // `database is locked` ended the bus, and no question reached the pass after it.
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.event_delay.set(Some(Duration::from_millis(5)));
        f.event_batches
            .borrow_mut()
            .push_back((0..60).map(|_| Ok(Event::Other)).collect());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        let l = Ledger::open_with_timeout(&path, Duration::from_millis(20)).unwrap();
        add(&l, Role::Cook, "t", "p1");
        let holder = {
            let path = path.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(60));
                let c = rusqlite::Connection::open(&path).unwrap();
                c.execute_batch("BEGIN IMMEDIATE").unwrap();
                std::thread::sleep(Duration::from_millis(120));
                c.execute_batch("COMMIT").unwrap();
            })
        };
        let opts = BusOpts {
            tick: Duration::from_millis(20),
            max_cycles: Some(1),
            ..quick()
        };
        let r = run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        );
        holder.join().unwrap();
        assert!(r.is_ok(), "{r:?}");
        // Ticks went on after the lock was released (one snapshot is the reconcile's).
        assert!(f.count("snapshot") >= 4, "{:#?}", f.calls());
    }

    #[test]
    fn a_pane_coming_to_rest_brings_the_tick_forward() {
        // A finished cook, a queued message, a handoff wait on the tick: a pane at rest should
        // not wait out the rest of it.
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.event_delay.set(Some(Duration::from_millis(10)));
        let mut evs = vec![Ok(Event::StatusChanged {
            pane_id: "p1".into(),
            status: AgentStatus::Idle,
        })];
        evs.extend((0..20).map(|_| Ok(Event::Other)));
        f.event_batches.borrow_mut().push_back(evs);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        let dir = tempfile::tempdir().unwrap();
        let opts = BusOpts {
            tick: Duration::from_secs(60),
            settle: Duration::from_millis(20),
            max_cycles: Some(1),
            ..quick()
        };
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        )
        .unwrap();
        // One snapshot from the reconcile, one from the early tick (the next is a minute off).
        assert_eq!(f.count("snapshot"), 2, "{:#?}", f.calls());
    }

    #[test]
    fn a_wake_file_brings_the_tick_forward_once() {
        // "Run now" from the board or the CLI: the bus takes it at once, not on its tick.
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        f.event_delay.set(Some(Duration::from_millis(20)));
        f.event_batches
            .borrow_mut()
            .push_back((0..20).map(|_| Ok(Event::Other)).collect());
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("bus.lock");
        wake(dir.path());
        let opts = BusOpts {
            tick: Duration::from_secs(60),
            max_cycles: Some(1),
            ..quick()
        };
        run(&f, &l, &lock, &AtomicBool::new(false), &opts).unwrap();
        assert_eq!(
            f.count("snapshot"),
            2,
            "the reconcile and one early tick: {:#?}",
            f.calls()
        );
        assert!(!wake_path(dir.path()).exists(), "taken");
    }

    #[test]
    fn a_working_pane_does_not_bring_the_tick_forward() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Idle);
        f.event_delay.set(Some(Duration::from_millis(10)));
        let mut evs = vec![Ok(Event::StatusChanged {
            pane_id: "p1".into(),
            status: AgentStatus::Working,
        })];
        evs.extend((0..10).map(|_| Ok(Event::Other)));
        f.event_batches.borrow_mut().push_back(evs);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        let dir = tempfile::tempdir().unwrap();
        let opts = BusOpts {
            tick: Duration::from_secs(60),
            settle: Duration::from_millis(20),
            max_cycles: Some(1),
            ..quick()
        };
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        )
        .unwrap();
        assert_eq!(f.count("snapshot"), 1, "{:#?}", f.calls());
    }

    #[test]
    fn inspector_error_does_not_stop_the_bus() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        add(&l, Role::Cook, "t", "p1");
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("broken-home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("kitchen.toml"), "[[tenant").unwrap();
        let opts = BusOpts {
            tick: Duration::from_millis(5),
            max_cycles: Some(1),
            home: Some(home),
            ..quick()
        };
        f.event_delay.set(Some(Duration::from_millis(5)));
        f.event_batches
            .borrow_mut()
            .push_back((0..10).map(|_| Ok(Event::Other)).collect());
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        )
        .unwrap();
        assert!(
            f.count("snapshot") >= 2,
            "the bus kept ticking: {:#?}",
            f.calls()
        );
    }

    #[test]
    fn subtasks_poller_ticks_with_the_bus() {
        let f = FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Working);
        let l = Ledger::open_memory().unwrap();
        l.register_agent(NewAgent {
            tenant: Some("t".into()),
            role: Some(Role::Cook),
            pane_id: "p1".into(),
            name: "seo".into(),
            task_id: Some("HRB-1".into()),
            ..Default::default()
        })
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let toml = format!(
            "[[tenant]]\nid = \"t\"\nworkspace = \"w1\"\nroot = {:?}\nsubtasks_cmd = [\"kitchen-no-such-program-xyz\"]\n",
            home.display().to_string()
        );
        std::fs::write(home.join("kitchen.toml"), toml).unwrap();
        let opts = BusOpts {
            tick: Duration::from_millis(5),
            max_cycles: Some(2),
            home: Some(home),
            ..quick()
        };
        f.event_delay.set(Some(Duration::from_millis(5)));
        f.event_batches
            .borrow_mut()
            .push_back((0..10).map(|_| Ok(Event::Other)).collect());
        run(
            &f,
            &l,
            &dir.path().join("bus.lock"),
            &AtomicBool::new(false),
            &opts,
        )
        .unwrap();
        let s = l
            .subtask_list("t", "HRB-1")
            .unwrap()
            .expect("the poller ran");
        assert!(s.error.is_some(), "{s:?}");
    }

    #[test]
    fn second_bus_refuses_to_start() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("bus.lock");
        let _held = acquire_lock(&lock).unwrap();
        let err = acquire_lock(&lock).unwrap_err().to_string();
        assert!(err.contains("bus already running"), "{err}");
    }
}
