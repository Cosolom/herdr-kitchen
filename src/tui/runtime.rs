//! The board's threads. The UI thread draws and reads keys only; a refresh thread loads
//! the model about once a second; a worker thread runs actions. Herdr or SQLite never block
//! the keyboard.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent};

use super::app::{
    Act, App, Hits, PlainScreen, Tab, ThreadRow, ThreadView, Toggles, on_key, on_mouse, on_paste,
    thread_agent,
};
use super::burst::{self, Burst, classify};
use super::model::{Inputs, Model, PassItem, TenantView, build_model};
use super::presence;
use crate::commands::{self, Ctx};
use crate::config::Config;
use crate::herdr::HerdrApi;
use crate::ledger::{Decision, Ledger, QKind, Role, local_day};

/// How often the board reloads.
pub const REFRESH: Duration = Duration::from_secs(1);

/// Run one board action through its CLI verb.
pub fn execute(ctx: &Ctx, act: &Act) -> anyhow::Result<String> {
    use commands::{agent, answer, assign, autonomy, pass, plan, setup};
    match act {
        Act::Focus(id) => {
            let a = agent::load_agent(ctx, *id)?;
            ctx.api.focus_pane(&a.pane_id)?;
            Ok(format!("focused {}", a.name))
        }
        Act::Answer { qid, reply } => answer::answer(ctx, *qid, reply.clone()),
        Act::Open(qid) => answer::open(ctx, *qid),
        Act::Delegate(qid) => pass::delegate(ctx, *qid),
        Act::ResendAsk(qid) => commands::ask::resend(ctx, *qid),
        Act::DropAsk(qid) => commands::ask::drop_answer(ctx, *qid),
        Act::Snooze(qid) => pass::snooze(ctx, *qid, 30),
        Act::OrderClose(id) => commands::order::close(ctx, *id),
        Act::OrderToTask(id) => commands::order::to_task(ctx, *id),
        Act::OrderReopen(id) => commands::order::reopen(ctx, *id),
        Act::NoticeRead(id) => commands::notice::read(ctx, *id),
        Act::NoticeAnswer { id, option, text } => {
            commands::notice::answer(ctx, *id, *option, text.as_deref())
        }
        Act::Message { agent: id, text } => agent::message(ctx, *id, text),
        Act::SaveImage(_) => {
            crate::clipboard::save_image(&crate::clipboard::images_dir(&ctx.state_dir))
                .map(|p| p.display().to_string())
        }
        Act::Chef(text) => setup::chef_say(ctx, text),
        Act::NudgeRetro(id) => agent::nudge_retro(ctx, *id),
        Act::Stop(id) => agent::stop(ctx, *id),
        Act::Compact(id) => agent::compact(ctx, *id),
        Act::Restart(id) => agent::restart(ctx, *id),
        Act::StartSous(t) => setup::start_sous(ctx, t),
        Act::Assign { tenant, task, note } => assign::assign_typed(
            ctx,
            &assign::AssignArgs {
                tenant: Some(tenant),
                task,
                note: note.as_deref(),
                session: None,
                short: None,
                r#ref: None,
            },
        ),
        Act::Autonomy { tenant, mode } => autonomy::set(ctx, tenant, *mode),
        Act::PlanApprove { qid, items } => {
            plan::decide(ctx, *qid, Decision::Approve(items.clone()))
        }
        Act::PlanReturn { qid, comment } => {
            plan::decide(ctx, *qid, Decision::Return(comment.clone()))
        }
        Act::PlanReject { qid } => plan::decide(ctx, *qid, Decision::Reject(None)),
        Act::PlanDeliver(qid) => plan::deliver(ctx, *qid),
        Act::RunJob { tenant, job } => commands::jobs::run(ctx, &format!("{tenant}/{job}")),
        Act::Pause { target, pause } => commands::jobs::pause(ctx, target, *pause),
        Act::AckCheck { tenant, job, check } => {
            commands::jobs::ack(ctx, &format!("{tenant}/{job}/{check}"))
        }
        Act::HandToSous { target } => commands::jobs::hand(ctx, target),
        Act::Triage {
            tenant,
            job,
            check,
            ok,
            why,
        } => commands::jobs::triage(
            ctx,
            &format!("{tenant}/{job}/{check}"),
            if *ok { "ok" } else { "fail" },
            why,
        ),
        Act::OpenRun { tenant, path } => open_run(ctx, tenant, path),
        Act::OpenUrl(url) => open_url(url),
        Act::Copy(text) => crate::clipboard::set_text(text).map(|()| {
            let n = text.lines().count().max(1);
            format!("copied {n} line{}", if n == 1 { "" } else { "s" })
        }),
        Act::Reload => reload(),
        Act::Quit => anyhow::bail!("quit is handled by the UI"),
    }
}

/// `herdr` arguments that start the plugin's rebuild & restart action.
pub fn reload_command() -> [&'static str; 6] {
    let id = if cfg!(windows) {
        "reload-windows"
    } else {
        "reload-unix"
    };
    [
        "plugin",
        "action",
        "invoke",
        id,
        "--plugin",
        "herdr-kitchen",
    ]
}

/// Start the reload through Herdr: the action runs in a process of Herdr's own, so it outlives
/// this board, which the reload closes and reopens. The result arrives as a notification.
fn reload() -> anyhow::Result<String> {
    let herdr = std::env::var_os("HERDR_BIN_PATH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "herdr".into());
    std::process::Command::new(herdr)
        .args(reload_command())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot start herdr: {e}"))?;
    Ok(
        "reload started: the board closes and comes back; the result arrives as a notification"
            .into(),
    )
}

/// A subtask's page in the system browser: http(s) only, no shell in between.
fn open_url(url: &str) -> anyhow::Result<String> {
    if !crate::subtasks::is_web_url(url) {
        anyhow::bail!("not a web link: {url}");
    }
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    Ok(format!("opened {url}"))
}

/// The label of the tab `open_run` opens.
const RUN_TAB: &str = "run";

/// A new tab at a run directory, in the tenant's workspace (the chef's: `orcha`).
fn open_run(ctx: &Ctx, tenant: &str, path: &str) -> anyhow::Result<String> {
    use crate::inspector::sched::CHEF;
    let ws = if tenant == CHEF {
        ctx.api
            .snapshot()?
            .workspace_by_label(commands::setup::ORCHA)
            .map(|w| w.workspace_id.clone())
            .ok_or_else(|| anyhow::anyhow!("no {} workspace", commands::setup::ORCHA))?
    } else {
        commands::setup::ensure_workspace(ctx, ctx.cfg.tenant(tenant)?)?
    };
    // One run tab per workspace: the previous one (a plain shell, no agent) goes, or every
    // ⏎ would leave another tab behind.
    let snap = ctx.api.snapshot()?;
    for t in snap
        .tabs
        .iter()
        .filter(|t| t.workspace_id == ws && t.label == RUN_TAB)
    {
        let mut panes = snap.panes.iter().filter(|p| p.tab_id == t.tab_id);
        if panes.all(|p| p.agent.is_none()) {
            ctx.api.close_tab(&t.tab_id)?;
        }
    }
    let env = commands::pane_env(ctx, (tenant != CHEF).then_some(tenant));
    let pane = ctx.api.tab_create(&ws, RUN_TAB, Path::new(path), &env)?;
    ctx.api.focus_pane(&pane)?;
    Ok(format!("opened {path}"))
}

/// Scheduled jobs for the inspector tab: ledger rows plus each tenant's parsed job file.
fn load_insp(ledger: &Ledger, cfg: &Config) -> anyhow::Result<super::model::InspData> {
    use crate::inspector::{config, sched::CHEF};
    let mut d = super::model::InspData {
        jobs: ledger.jobs(None)?,
        files: ledger.job_files()?,
        states: ledger.check_states(None)?,
        holds: ledger.holds()?,
        ..Default::default()
    };
    for t in &cfg.tenants {
        if let Ok(jobs) = std::fs::read_to_string(config::jobs_path(t))
            .map_err(anyhow::Error::from)
            .and_then(|s| config::parse_jobs(&s))
        {
            d.defs.insert(t.id.clone(), jobs);
        }
    }
    if let Ok(jobs) = std::fs::read_to_string(cfg.home.join("kitchen.toml"))
        .map_err(anyhow::Error::from)
        .and_then(|s| config::parse_home_jobs(&s))
        && !jobs.is_empty()
    {
        d.defs.insert(CHEF.into(), jobs);
    }
    for j in &d.jobs {
        let runs = ledger.runs(&j.tenant, &j.id, 24)?;
        if let Some(newest) = runs.first() {
            d.results.insert(newest.id, ledger.results(newest.id)?);
        }
        // The runs the log shows (`log_lines` takes 8).
        for r in runs.iter().take(8) {
            let k = ledger.new_keys(r.id)?;
            if !k.is_empty() {
                d.new_keys.insert(r.id, k);
            }
        }
        d.runs.insert((j.tenant.clone(), j.id.clone()), runs);
    }
    for id in d
        .states
        .iter()
        .flat_map(|s| [s.question_id, s.report_qid])
        .flatten()
    {
        if let Some(q) = ledger.question(id)? {
            d.questions.insert(id, q);
        }
    }
    Ok(d)
}

/// The asker's visible screen, for the pass detail.
pub fn read_screen(ctx: &Ctx, qid: i64) -> anyhow::Result<String> {
    let q = commands::answer::load_question(ctx, qid)?;
    let a = ctx
        .ledger
        .agent(q.agent_id)?
        .ok_or_else(|| anyhow::anyhow!("asker is gone"))?;
    if a.role == Role::Commis || matches!(q.kind, QKind::Plan | QKind::Proposal) {
        return Ok(String::new());
    }
    ctx.api.read_visible(&a.pane_id, crate::bus::CAPTURE_LINES)
}

/// The agent's thread for the board: its transcript (found by the session id the bus
/// recorded) read incrementally through `cache`, turns labeled by the logged prompts. An agent
/// whose kind has no thread shows its pane's screen.
pub fn read_thread(
    ledger: &Ledger,
    lookup: &crate::agent::Lookup,
    cache: &mut HashMap<i64, (String, crate::thread::Thread)>,
    agent: i64,
    api: Option<&dyn HerdrApi>,
) -> anyhow::Result<ThreadView> {
    let none = ThreadView {
        agent,
        found: false,
        rows: vec![],
        plain: None,
    };
    let Some(a) = ledger.agent(agent)? else {
        return Ok(none);
    };
    let kind = crate::agent::of(&a);
    if kind.thread(Default::default()).is_none() {
        let screen = api
            .and_then(|api| api.read_visible(&a.pane_id, PLAIN_LINES).ok())
            .unwrap_or_default();
        let plain = Some(PlainScreen {
            kind: a.kind.clone(),
            screen,
        });
        return Ok(ThreadView {
            agent,
            found: true,
            rows: vec![],
            plain,
        });
    }
    let Some(session) = a.session_id.clone() else {
        return Ok(none);
    };
    if cache.get(&agent).is_none_or(|(s, _)| *s != session) {
        let Some(thread) = kind
            .session(lookup, &session)
            .and_then(|s| kind.thread(s.path))
        else {
            return Ok(none);
        };
        cache.insert(agent, (session, thread));
    }
    let Some((_, thread)) = cache.get_mut(&agent) else {
        return Ok(none);
    };
    let lines = thread.advance()?.to_vec();
    let who = crate::thread::senders(&lines, &ledger.prompts_to(agent)?);
    let rows = lines
        .into_iter()
        .zip(who)
        .map(|(l, who)| ThreadRow {
            who,
            turn: l.turn,
            text: l.text,
            at: l.at,
            detail: l.detail,
        })
        .collect();
    Ok(ThreadView {
        agent,
        found: true,
        rows,
        plain: None,
    })
}

/// How much of a plain agent's screen the thread shows.
const PLAIN_LINES: u32 = 60;

/// When today began by the human's clock, as the ledger writes times (UTC).
fn today_utc() -> String {
    let now = chrono::Local::now();
    now.date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(chrono::Local).earliest())
        .unwrap_or(now)
        .with_timezone(&chrono::Utc)
        .to_rfc3339()
}

/// Everything one refresh needs. `api = None` (or a failed snapshot) keeps the ledger
/// data and reports Herdr as not answering.
pub fn load_inputs(ledger: &Ledger, cfg: &Config, api: Option<&dyn HerdrApi>) -> (Inputs, bool) {
    let (i, ok, _) = load_inputs_seen(ledger, cfg, api, &mut super::seen::Seen::default());
    (i, ok)
}

/// `load_inputs` that also takes the snapshot's finished turns into `seen` and fills
/// `Inputs::unread` from it; returns the pane focused in Herdr too.
pub fn load_inputs_seen(
    ledger: &Ledger,
    cfg: &Config,
    api: Option<&dyn HerdrApi>,
    seen: &mut super::seen::Seen,
) -> (Inputs, bool, Option<String>) {
    let home = cfg
        .home
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    let mut i = Inputs {
        now: chrono::Utc::now(),
        home,
        ..Default::default()
    };
    let day = local_day();
    let res = (|| -> anyhow::Result<()> {
        i.agents = ledger.pane_agents()?;
        i.commis = ledger.commis_of_live_cooks()?;
        for a in i.agents.iter().filter(|a| a.role == Role::Cook) {
            i.tasks.extend(ledger.task_of(a.id)?);
        }
        // Subtask lists, only for tenants that still run a subtasks script.
        for a in i
            .agents
            .iter()
            .filter(|a| a.role == Role::Cook && a.job.is_none())
        {
            let (Some(tenant), Some(task)) =
                (a.tenant.as_deref(), a.task_id.as_deref().map(str::trim))
            else {
                continue;
            };
            if task.is_empty() || !cfg.tenant(tenant).is_ok_and(|t| t.subtasks_cmd.is_some()) {
                continue;
            }
            if let Some(list) = ledger.subtask_list(tenant, task)? {
                i.subtasks
                    .insert((tenant.to_string(), task.to_string()), list);
            }
        }
        // Step lists of the cooks' open tasks (scheduled cooks keep none).
        let cooks: Vec<i64> = i
            .agents
            .iter()
            .filter(|a| a.role == Role::Cook && a.job.is_none())
            .map(|a| a.id)
            .collect();
        i.steps = ledger.steps_of_agents(&cooks)?;
        i.human = ledger.human_queue()?;
        i.sous_q = ledger.sous_queue()?;
        i.undelivered = ledger.undelivered_plans()?;
        i.snoozed = ledger.snoozed_count()?;
        for q in i
            .human
            .iter()
            .chain(&i.undelivered)
            .filter(|q| q.kind == QKind::Plan)
        {
            i.plan_items.insert(q.id, ledger.plan_items(q.id)?);
        }
        for notice in ledger.notices(None, true)? {
            i.notices.push(super::model::NoticeIn {
                who: ledger
                    .agent(notice.agent_id)?
                    .map_or_else(|| "?".into(), |a| a.name),
                lang: cfg.lang(&notice.tenant),
                notice,
            });
        }
        i.orders = ledger.open_orders(None)?;
        i.orders_closed = ledger.orders_closed_since(&today_utc())?;
        i.order_remind = cfg
            .tenants
            .iter()
            .map(|t| (t.id.clone(), cfg.order_remind(&t.id)))
            .collect();
        for q in ledger.queued_prompts(None)? {
            *i.queued.entry(q.agent_id).or_default() += 1;
        }
        i.asking = ledger.open_asks_of(None)?.into_iter().collect();
        i.history = ledger.tasks_recent(200)?;
        i.insp = load_insp(ledger, cfg)?;
        for t in &cfg.tenants {
            i.tenants.push(TenantView {
                id: t.id.clone(),
                priority: t.priority,
                autonomy: crate::gates::effective_autonomy(cfg, ledger, t),
                max_cooks: t.max_cooks,
                active_cooks: ledger.active_cooks(&t.id)?,
                budget_usd: t.daily_budget_usd,
                spent_today: ledger.spend_today(&t.id, &day)?,
                tokens_today: ledger.tokens_today(&t.id, &day)?,
                retro_k: t.retro_threshold_k(&cfg.defaults),
                badge: t.badge.clone(),
                color: t.color.clone(),
                about: t.about.clone(),
                title: t.title.clone(),
                group: t
                    .group
                    .as_deref()
                    .map(str::trim)
                    .filter(|g| !g.is_empty())
                    .map(String::from),
            });
        }
        Ok(())
    })();
    if let Err(e) = res {
        crate::logline::emit(
            crate::logline::Out::Stderr,
            &format!("board: ledger read failed: {e:#}"),
        );
    }
    let snap = api.and_then(|a| a.snapshot().ok());
    let ok = snap.is_some();
    let mut focused = None;
    if let Some(s) = snap {
        let agents = super::seen::agents_of(&s);
        seen.observe(&agents, s.focused_pane_id.as_deref());
        i.unread = seen.unread(&agents);
        focused = s.focused_pane_id;
        i.asleep = s
            .panes
            .iter()
            .filter(|p| p.agent.is_none())
            .map(|p| p.pane_id.clone())
            .collect();
        i.statuses = s
            .panes
            .into_iter()
            .map(|p| (p.pane_id, p.agent_status))
            .collect::<HashMap<_, _>>();
    }
    (i, ok, focused)
}

/// The board shows every tenant's questions, plans and screens, so it runs only for the
/// human (a shell or the board pane) or the chef, never inside a tenant agent's pane.
pub fn board_allowed(ledger: &Ledger, pane_id: Option<&str>) -> anyhow::Result<()> {
    if let Some(p) = pane_id
        && let Some(a) = ledger.agent_by_pane(p)?
        && a.role != Role::Chef
    {
        anyhow::bail!(
            "the board is for the human; {} {} sees its tenant with `kitchen status`",
            a.role.as_str(),
            a.name
        );
    }
    Ok(())
}

pub fn bus_up(state_dir: &Path) -> bool {
    std::fs::read_to_string(state_dir.join("bus.heartbeat"))
        .ok()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s.trim()).ok())
        .is_some_and(|t| {
            (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds()
                < crate::bus::HEARTBEAT_MAX_AGE_S
        })
}

pub fn load_toggles(state_dir: &Path, default_style: char) -> Toggles {
    std::fs::read_to_string(state_dir.join("tui.toml"))
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or(Toggles {
            style: super::app::Style::from_char(default_style),
            ..Default::default()
        })
}

pub fn save_toggles(state_dir: &Path, t: &Toggles) {
    if let Ok(s) = toml::to_string(t) {
        let _ = std::fs::write(state_dir.join("tui.toml"), s);
    }
}

/// Writes the toggles when they differ from the last written ones. The board saves as the
/// author picks, not on quit only: a reload closes its pane and nothing after the loop runs.
pub fn save_changed(state_dir: &Path, saved: &mut Toggles, t: &Toggles) -> bool {
    if saved == t {
        return false;
    }
    save_toggles(state_dir, t);
    saved.clone_from(t);
    true
}

/// What the worker is asked to do.
pub enum Req {
    Act(Act),
    ReadScreen(i64),
    /// Read (the new part of) this agent's thread.
    Thread(i64),
}

/// What the worker reports back.
pub enum Done {
    Ok(String),
    Err(String),
    /// An act that failed: a sent text goes back to its draft.
    Failed(Act, String),
    /// The act that decided this item of the pass is over, well or not (`App::settle_sent`).
    Settled(PassItem, chrono::DateTime<chrono::Utc>),
    Screen(i64, String),
    Thread(ThreadView),
    /// The clipboard's image saved for a box (`Act::SaveImage`).
    ImageSaved {
        key: super::app::DraftKey,
        path: String,
    },
}

/// The board's environment: config, state dir, and how to open a ledger and a Herdr client
/// on any thread.
pub struct Env {
    pub home: PathBuf,
    pub cfg: Config,
    pub state: PathBuf,
}

impl Env {
    fn ledger(&self) -> anyhow::Result<Ledger> {
        Ledger::open(&self.state.join("ledger.sqlite"))
    }

    fn api() -> Option<crate::herdr::client::HerdrClient> {
        crate::herdr::client::HerdrClient::from_env().ok()
    }

    fn ctx<'a>(&'a self, api: &'a dyn HerdrApi, ledger: &'a Ledger) -> Ctx<'a> {
        Ctx {
            api,
            ledger,
            cfg: &self.cfg,
            pane_id: std::env::var("HERDR_PANE_ID")
                .ok()
                .filter(|s| !s.is_empty()),
            state_dir: self.state.clone(),
            lookup: Default::default(),
            cwd: self.home.clone(),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Into::into)),
        }
    }
}

/// What wakes the refresh thread before its second is up.
pub enum Poke {
    /// Something changed: reload now.
    Refresh,
    /// The board shows this agent's thread, whose newest finish is `seq` (`tui::seen`).
    Seen { agent: i64, seq: u64 },
}

fn spawn_refresh(env: std::sync::Arc<Env>, tx: Sender<Model>, poke: Receiver<Poke>) {
    std::thread::spawn(move || {
        let Ok(ledger) = env.ledger() else { return };
        let mut api = Env::api();
        let mut last_ok = Instant::now();
        let mut seen = super::seen::Seen::load(&env.state);
        let mut saved = seen.clone();
        // The board as a Herdr agent on its own pane (spec 2026-12-10-kitchen-board-agent).
        let presence = std::env::var("HERDR_PANE_ID")
            .ok()
            .filter(|s| !s.is_empty())
            .map(|pane| presence::Presence {
                pane,
                resume: std::env::current_exe().ok().and_then(|exe| {
                    presence::resume_argv(&exe, &std::env::var_os("PATH").unwrap_or_default())
                }),
            });
        let mut reported = None;
        loop {
            if api.is_none() {
                api = Env::api();
            }
            let (inputs, ok, focused) = load_inputs_seen(
                &ledger,
                &env.cfg,
                api.as_ref().map(|a| a as &dyn HerdrApi),
                &mut seen,
            );
            if ok {
                last_ok = Instant::now();
            }
            let stale = (!ok).then(|| last_ok.elapsed());
            let model = build_model(&inputs, bus_up(&env.state), stale);
            let r = model.rollup;
            // A stale snapshot has no pane states: keep the last report rather than go idle.
            if let (Some(p), Some(a), true) = (&presence, &api, ok)
                && presence::due(reported, &r, Instant::now())
                && presence::report(a, p, &r).is_ok()
            {
                reported = Some((r, Instant::now()));
            }
            if tx.send(model).is_err() {
                return;
            }
            if let Ok(Poke::Seen { agent, seq }) = poke.recv_timeout(REFRESH)
                && let Some(a) = &api
                && let Some(pane) = inputs
                    .agents
                    .iter()
                    .find(|x| x.id == agent)
                    .map(|x| &x.pane_id)
            {
                let board = presence.as_ref().map(|p| p.pane.as_str());
                super::seen::see_on_board(
                    a,
                    &mut seen,
                    pane,
                    seq,
                    board,
                    focused.as_deref(),
                    super::seen::FLICK,
                );
            }
            if seen != saved {
                seen.save(&env.state);
                saved.clone_from(&seen);
            }
        }
    });
}

fn spawn_worker(env: std::sync::Arc<Env>, rx: Receiver<Req>, tx: Sender<Done>, poke: Sender<Poke>) {
    std::thread::spawn(move || {
        let ledger = match env.ledger() {
            Ok(l) => l,
            Err(e) => {
                let _ = tx.send(Done::Err(format!("{e:#}")));
                return;
            }
        };
        let lookup = crate::agent::Lookup::default();
        let mut threads = HashMap::new();
        for req in rx {
            // Threads come from files and the ledger; a plain agent's from its pane's screen.
            if let Req::Thread(agent) = req {
                let api = ledger
                    .agent(agent)
                    .ok()
                    .flatten()
                    .filter(|a| crate::agent::of(a).thread(Default::default()).is_none())
                    .and_then(|_| Env::api());
                if let Ok(t) = read_thread(
                    &ledger,
                    &lookup,
                    &mut threads,
                    agent,
                    api.as_ref().map(|a| a as &dyn HerdrApi),
                ) && tx.send(Done::Thread(t)).is_err()
                {
                    return;
                }
                continue;
            }
            let decided = match &req {
                Req::Act(a) => a.settles(),
                _ => None,
            };
            let settle = || {
                if let Some(item) = decided {
                    let _ = tx.send(Done::Settled(item, chrono::Utc::now()));
                }
            };
            let Some(api) = Env::api() else {
                let gone = "herdr is not reachable".to_string();
                let _ = tx.send(match req {
                    Req::Act(a) => Done::Failed(a, gone),
                    _ => Done::Err(gone),
                });
                settle();
                continue;
            };
            let ctx = env.ctx(&api, &ledger);
            let msg = match req {
                Req::Act(a) => run_act(&ctx, a),
                Req::ReadScreen(q) => match read_screen(&ctx, q) {
                    Ok(s) => Done::Screen(q, s),
                    Err(_) => continue,
                },
                Req::Thread(_) => continue,
            };
            // Before the refresh it asks for, whose model then knows the outcome.
            settle();
            let _ = poke.send(Poke::Refresh);
            if tx.send(msg).is_err() {
                return;
            }
        }
    });
}

/// The worker's answer to an act: a saved image reports its path back.
pub fn run_act(ctx: &Ctx, a: Act) -> Done {
    if let Act::SaveImage(key) = a {
        return match crate::clipboard::save_image(&crate::clipboard::images_dir(&ctx.state_dir)) {
            Ok(p) => Done::ImageSaved {
                key,
                path: p.display().to_string(),
            },
            Err(e) => Done::Err(format!("{e:#}")),
        };
    }
    match execute(ctx, &a) {
        Ok(s) => Done::Ok(s),
        Err(e) => Done::Failed(a, format!("{e:#}")),
    }
}

/// The terminal's events (see `burst`).
struct Console;

impl burst::Source for Console {
    fn read(&mut self) -> anyhow::Result<Event> {
        Ok(event::read()?)
    }

    /// Looks each millisecond rather than polling for the whole gap: on Windows a wait with a
    /// timeout ends on the system's 15.6 ms tick, `thread::sleep` keeps time.
    fn waiting(&mut self, gap: Duration) -> anyhow::Result<bool> {
        let end = Instant::now() + gap;
        loop {
            if event::poll(Duration::ZERO)? {
                return Ok(true);
            }
            if Instant::now() >= end {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Handles a burst (see `burst`). The letter echoed before the burst ended is in the box
/// already: it is not typed again, and a paste takes it back, as it holds it too.
fn on_burst(app: &mut App, m: &Model, keys: Vec<KeyEvent>, echoed: bool) -> Vec<Act> {
    if let Some(line) = burst::odd_keys(&keys) {
        crate::logline::emit(crate::logline::Out::Stderr, &line);
    }
    match classify(keys) {
        Burst::Keys(keys) => keys
            .into_iter()
            .skip(usize::from(echoed))
            .filter_map(|k| on_key(app, m, k))
            .collect(),
        Burst::Paste(s) => {
            if echoed {
                on_key(app, m, KeyCode::Backspace.into());
            }
            on_paste(app, &s).into_iter().collect()
        }
    }
}

/// `kitchen tui`.
pub fn run_tui(home: &Path) -> anyhow::Result<()> {
    let cfg = crate::config::load(home)?;
    let state = crate::config::state_dir(home);
    // Open once here so a ledger problem is reported before the screen switches.
    let ledger = Ledger::open(&state.join("ledger.sqlite"))?;
    ledger.sync_tenants(&cfg.tenants, &cfg.defaults)?;
    board_allowed(
        &ledger,
        std::env::var("HERDR_PANE_ID")
            .ok()
            .filter(|s| !s.is_empty())
            .as_deref(),
    )?;
    drop(ledger);
    // Held until the board exits: `ensure` reads a recorded board pane without it as a
    // restored bare shell and opens a new board.
    let _board_lock = crate::commands::setup::hold_board_lock(&state);
    // The terminal is the TUI's from here: bus code the board runs (answering a question)
    // must not print over it.
    crate::logline::to_file(state.join("board.log"));
    let toggles = load_toggles(&state, cfg.defaults.card_style);
    let env = std::sync::Arc::new(Env {
        home: home.to_path_buf(),
        cfg,
        state: state.clone(),
    });
    let (model_tx, model_rx) = channel();
    let (poke_tx, poke_rx) = channel();
    let (req_tx, req_rx) = channel();
    let (done_tx, done_rx) = channel();
    spawn_refresh(env.clone(), model_tx, poke_rx);
    spawn_worker(env, req_rx, done_tx, poke_tx.clone());

    // Sets the terminal up (and back after a panic); the board draws through `Screen`, so a
    // frame reaches the terminal whole.
    drop(ratatui::init());
    let screen = super::screen::Screen::default();
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(screen.clone()))?;
    // Mouse reporting is best-effort: a terminal without it still works from the keyboard.
    let _ = ratatui::crossterm::execute!(
        std::io::stdout(),
        ratatui::crossterm::event::EnableMouseCapture
    );
    // A paste arrives as one event, so its newlines never send a box (best-effort too).
    let _ = ratatui::crossterm::execute!(
        std::io::stdout(),
        ratatui::crossterm::event::EnableBracketedPaste
    );
    let mut app = App::new(toggles.clone());
    let mut saved = toggles;
    let mut saved_drafts = super::drafts::Drafts::load(&state);
    app.restore_drafts(saved_drafts.clone());
    let mut model = Model::empty();
    let mut screen_for = None;
    let mut thread_for = None;
    let mut thread_at = Instant::now();
    let mut seen_sent: Option<(i64, u64)> = None;
    let mut seen_at = Instant::now();
    let mut title_for: Option<String> = None;
    let mut hits = Hits::default();
    let mut captured = true;
    // Draw only after something changed (a key, the mouse, a resize, a new model, a worker's
    // answer): the screen depends on nothing else, and drawing ten times a second for nothing
    // kept a core busy.
    let mut dirty = true;
    let result = (|| -> anyhow::Result<()> {
        loop {
            // A text box hands the mouse to the terminal for selecting text; see `wants_mouse`.
            if app.wants_mouse() != captured {
                captured = !captured;
                let _ = if captured {
                    ratatui::crossterm::execute!(
                        std::io::stdout(),
                        ratatui::crossterm::event::EnableMouseCapture
                    )
                } else {
                    ratatui::crossterm::execute!(
                        std::io::stdout(),
                        ratatui::crossterm::event::DisableMouseCapture
                    )
                };
                dirty = true;
            }
            if std::mem::take(&mut dirty) {
                terminal.draw(|f| hits = super::view::draw(f, &app, &model))?;
                screen.commit(&mut std::io::stdout())?;
            }
            // Keys come in bursts: on Windows a paste arrives as keys (see `burst`).
            let mut acts = Vec::new();
            if event::poll(Duration::from_millis(100))? {
                // A letter typed into a box shows before the wait for the rest of a paste.
                let read = burst::read(&mut Console, |k| {
                    if !app.takes_text() {
                        return Ok(false);
                    }
                    acts.extend(on_key(&mut app, &model, k));
                    terminal.draw(|f| hits = super::view::draw(f, &app, &model))?;
                    screen.commit(&mut std::io::stdout())?;
                    Ok(true)
                })?;
                // The echoed letter is drawn already, and a key release changes nothing.
                dirty |= read.rest.is_some() || read.keys.len() > usize::from(read.echoed);
                acts.extend(on_burst(&mut app, &model, read.keys, read.echoed));
                acts.extend(read.rest.and_then(|ev| match ev {
                    Event::Mouse(ev) => {
                        on_mouse(&mut app, &model, &hits, ev, std::time::Instant::now())
                    }
                    Event::Paste(s) => on_paste(&mut app, &s),
                    _ => None,
                }));
            }
            for a in acts {
                if a == Act::Quit {
                    return Ok(());
                }
                if !app.mark_sent(&a, &model) {
                    let kept = if app.keep_unsent(&a) {
                        " (the text is kept as a draft)"
                    } else {
                        ""
                    };
                    app.status = format!("an answer to this question is on its way{kept}");
                    continue;
                }
                app.status = "sending…".into();
                let _ = req_tx.send(Req::Act(a));
            }
            save_changed(&state, &mut saved, &app.toggles);
            app.drafts_snapshot()
                .save_changed(&state, &mut saved_drafts);
            // The worker's answers first: a decision settled is known to the model loaded after it.
            while let Ok(d) = done_rx.try_recv() {
                dirty = true;
                match d {
                    Done::Ok(s) => app.status = s,
                    Done::Err(e) => app.status = format!("error: {e}"),
                    Done::Failed(a, e) => {
                        let kept = if app.keep_unsent(&a) {
                            " (the text is kept: a draft, or the stash if the box is open)"
                        } else {
                            ""
                        };
                        app.status = format!("error: {e}{kept}");
                    }
                    Done::Settled(PassItem::Question(qid), at) => app.settle_sent(qid, at),
                    Done::Settled(PassItem::Notice(id), at) => app.settle_notice(id, at),
                    Done::Screen(q, s) => app.screen = Some((q, s)),
                    Done::Thread(t) => app.thread = Some(t),
                    Done::ImageSaved { key, path } => {
                        app.put_image(&key, &path);
                        app.status = format!("image saved: {path}");
                    }
                }
            }
            while let Ok(m) = model_rx.try_recv() {
                model = m;
                app.hold_sent(&mut model);
                app.sync(&model);
                dirty = true;
            }
            // Herdr's sidebar shows the terminal title after the agent name `kitchen`.
            let title = model.rollup.text();
            if title_for.as_ref() != Some(&title) {
                let _ = ratatui::crossterm::execute!(
                    std::io::stdout(),
                    ratatui::crossterm::terminal::SetTitle(&title)
                );
                title_for = Some(title);
            }
            // The thread: read the selected agent's on a change, then once per refresh.
            let agent = thread_agent(&app, &model);
            if agent != thread_for || (agent.is_some() && thread_at.elapsed() >= REFRESH) {
                thread_for = agent;
                thread_at = Instant::now();
                if let Some(a) = agent {
                    let _ = req_tx.send(Req::Thread(a));
                }
            }
            // The thread shown is the agent's finish seen (`tui::seen`); asked again each
            // second while it stays unread (the author was away from the board).
            let shown = agent.and_then(|a| Some((a, *model.unread.get(&a)?)));
            if shown.is_some() && (shown != seen_sent || seen_at.elapsed() >= REFRESH) {
                seen_sent = shown;
                seen_at = Instant::now();
                if let Some((agent, seq)) = shown {
                    let _ = poke_tx.send(Poke::Seen { agent, seq });
                }
            }
            // A screen to show: the pass item's, or the question of the agent in the thread.
            let wanted = match app.toggles.tab {
                Tab::Pass => app.sel_pass,
                Tab::Brigade => agent
                    .and_then(|a| model.pass.iter().find(|r| r.agent_id == a))
                    .map(|r| r.qid),
                _ => None,
            };
            if wanted != screen_for {
                screen_for = wanted;
                if let Some(q) = screen_for {
                    let _ = req_tx.send(Req::ReadScreen(q));
                }
            }
        }
    })();
    let _ = ratatui::crossterm::execute!(
        std::io::stdout(),
        ratatui::crossterm::event::DisableBracketedPaste
    );
    let _ = ratatui::crossterm::execute!(
        std::io::stdout(),
        ratatui::crossterm::event::DisableMouseCapture
    );
    // Dropped, it shows the cursor again.
    drop(terminal);
    let _ = screen.commit(&mut std::io::stdout());
    ratatui::restore();
    save_toggles(&state, &app.toggles);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::answer::Reply;
    use crate::commands::testkit::Kit;
    use crate::config::Autonomy;
    use crate::herdr::AgentStatus;
    use crate::ledger::{NewQuestion, QKind, Role};

    #[test]
    fn an_echoed_letter_is_typed_once_and_a_paste_takes_it_back() {
        let m = Model::empty();
        let keys = |s: &str| -> Vec<KeyEvent> {
            s.chars()
                .map(|c| match c {
                    '\r' => KeyCode::Enter.into(),
                    c => KeyCode::Char(c).into(),
                })
                .collect()
        };
        // (the burst, what the box then holds after "x")
        for (burst, want) in [("a", "xa"), ("ab", "xab"), ("a\rb", "xa\nb")] {
            let mut app = App::new(Default::default());
            app.open(super::super::app::Input::Message {
                agent: 8,
                text: super::super::editor::Editor::with_text(true, "x"),
            });
            assert!(app.takes_text());
            let keys = keys(burst);
            assert_eq!(on_key(&mut app, &m, keys[0]), None, "the echo");
            assert_eq!(on_burst(&mut app, &m, keys, true), []);
            assert_eq!(app.input.editor().unwrap().text(), want, "{burst:?}");
        }
        assert!(!App::new(Default::default()).takes_text(), "hotkeys");
    }

    #[test]
    fn a_paste_with_no_box_open_does_nothing_but_say_so() {
        let m = Model::empty();
        let mut app = App::new(Default::default());
        let before = app.toggles.clone();
        let mut keys: Vec<KeyEvent> = "q"
            .repeat(100)
            .chars()
            .map(|c| KeyCode::Char(c).into())
            .collect();
        keys.insert(50, KeyCode::Enter.into());
        keys.insert(70, KeyCode::Backspace.into());
        assert_eq!(on_burst(&mut app, &m, keys, false), []);
        assert_eq!(app.toggles, before);
        assert!(app.status.contains("no box open"), "{}", app.status);
    }

    #[test]
    fn reload_goes_through_the_plugin_action() {
        // Herdr runs the action in a process of its own, so closing the board does not stop it.
        let id = if cfg!(windows) {
            "reload-windows"
        } else {
            "reload-unix"
        };
        assert_eq!(
            reload_command(),
            [
                "plugin",
                "action",
                "invoke",
                id,
                "--plugin",
                "herdr-kitchen"
            ]
        );
    }

    fn ask(k: &Kit, agent: i64) -> i64 {
        k.ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id: agent,
                kind: QKind::Dialog,
                text: "Pick".into(),
                options: vec!["a".into(), "b".into()],
                type_option: None,
                raw: None,
            })
            .unwrap()
    }

    #[test]
    fn open_run_keeps_one_run_tab_per_workspace() {
        let k = Kit::new();
        k.api.add_workspace("w1", "ws-t");
        let open = |path: &str| {
            execute(
                &k.ctx(None),
                &Act::OpenRun {
                    tenant: "t".into(),
                    path: path.into(),
                },
            )
            .unwrap();
            // A run tab is a plain shell: Herdr sees no agent in it.
            let p = k
                .api
                .snapshot()
                .unwrap()
                .panes
                .last()
                .unwrap()
                .pane_id
                .clone();
            k.api.set_agent(&p, None);
        };
        open("/r/runs/1");
        open("/r/runs/2");
        // An agent in a tab the human named "run" is left alone.
        let mine = k
            .api
            .tab_create("w1", "run", Path::new("/r"), &Default::default())
            .unwrap();
        open("/r/runs/3");
        let snap = k.api.snapshot().unwrap();
        let runs: Vec<_> = snap.tabs.iter().filter(|t| t.label == "run").collect();
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert!(snap.pane(&mine).is_some());
        assert_eq!(
            k.api
                .calls()
                .iter()
                .filter(|c| c.starts_with("close_tab"))
                .count(),
            2
        );
    }

    #[test]
    fn worker_executes_answer_by_qid() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let qid = ask(&k, cook);
        let out = execute(
            &k.ctx(None),
            &Act::Answer {
                qid,
                reply: Reply::Option(2),
            },
        )
        .unwrap();
        assert!(out.contains("answered"), "{out}");
        assert!(k.api.calls().contains(&"send_keys p1 2".to_string()));
    }

    #[test]
    fn a_notice_reaches_the_board_and_its_answer_the_sender() {
        let mut k = Kit::new();
        k.cfg.tenants[0].language = Some(crate::lang::Lang::Ru);
        let sous = k.agent(Role::Sous, "ps");
        let post = |title: &str| {
            k.ledger
                .add_notice(&crate::ledger::NewNotice {
                    tenant: "t".into(),
                    agent_id: sous,
                    task_id: "T-1".into(),
                    title: title.into(),
                    body: "b".into(),
                    options: vec!["Wait".into()],
                    links: vec![],
                    remind_after: Duration::from_secs(60),
                })
                .unwrap()
        };
        let (a, b) = (post("one"), post("two"));
        let shown = || {
            let (i, _) = load_inputs(&k.ledger, &k.cfg, None);
            assert!(i.human.is_empty(), "no question");
            i.notices
        };
        let n = shown();
        assert_eq!((n[0].notice.id, n[1].notice.id), (b, a), "newest first");
        assert_eq!(n[0].lang, crate::lang::Lang::Ru);
        assert_eq!(n[0].who, k.ledger.agent(sous).unwrap().unwrap().name);
        let c = k.ctx(None);
        execute(&c, &Act::NoticeRead(a)).unwrap();
        execute(
            &c,
            &Act::NoticeAnswer {
                id: b,
                option: Some(1),
                text: None,
            },
        )
        .unwrap();
        assert!(shown().is_empty());
        let told = k.ledger.queued_prompts(None).unwrap();
        assert_eq!(told.len(), 2);
        assert!(told.iter().all(|t| t.agent_id == sous));
        assert!(told[1].text.contains("chose 'Wait'"), "{}", told[1].text);
    }

    #[test]
    fn execute_maps_every_act() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let qid = ask(&k, cook);
        let c = k.ctx(None);
        execute(&c, &Act::Focus(cook)).unwrap();
        assert!(k.api.calls().contains(&"focus_pane p1".to_string()));
        execute(&c, &Act::Open(qid)).unwrap();
        execute(
            &c,
            &Act::Message {
                agent: cook,
                text: "hi".into(),
            },
        )
        .unwrap();
        assert!(k.api.calls().contains(&"agent_prompt p1 hi".to_string()));
        execute(&c, &Act::NudgeRetro(cook)).unwrap();
        execute(&c, &Act::Snooze(qid)).unwrap();
        assert!(
            k.ledger
                .question(qid)
                .unwrap()
                .unwrap()
                .snooze_until
                .is_some()
        );
        execute(&c, &Act::Delegate(qid)).unwrap();
        assert_eq!(k.ledger.question(qid).unwrap().unwrap().owner, "sous");
        execute(
            &c,
            &Act::Assign {
                tenant: "t".into(),
                task: "T-9".into(),
                note: Some("n".into()),
            },
        )
        .unwrap();
        assert!(k.ledger.has_assignment("t", "T-9", "human").unwrap());
        execute(
            &c,
            &Act::Autonomy {
                tenant: "t".into(),
                mode: Autonomy::Auto,
            },
        )
        .unwrap();
        assert_eq!(
            k.ledger.autonomy_override("t").unwrap(),
            Some(Autonomy::Auto)
        );
        execute(&c, &Act::Stop(cook)).unwrap();
        assert!(k.ledger.agent(cook).unwrap().unwrap().closed_at.is_some());
        assert!(
            execute(&c, &Act::StartSous("t".into()))
                .unwrap()
                .contains("already running")
        );
        assert!(
            execute(&c, &Act::Quit).is_err(),
            "quit is the UI's business"
        );
    }

    #[test]
    fn read_thread_labels_turns_and_reads_only_what_was_appended() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let projects = k.dir.path().join("projects");
        let lookup = crate::agent::Lookup::under(&projects);
        let mut cache = HashMap::new();
        let none = read_thread(&k.ledger, &lookup, &mut cache, cook, None).unwrap();
        assert!(!none.found && none.rows.is_empty(), "no session yet");

        k.ledger.set_session(cook, "sess-1").unwrap();
        std::fs::create_dir_all(projects.join("W--app")).unwrap();
        let file = projects.join("W--app").join("sess-1.jsonl");
        let user = |t: &str| {
            serde_json::json!({"type": "user", "message": {"content": t}}).to_string() + "\n"
        };
        std::fs::write(
            &file,
            user("Read brief.md and follow it.") + &user("typed by hand"),
        )
        .unwrap();
        execute(
            &k.ctx(Some("ps")),
            &Act::Message {
                agent: cook,
                text: "and the error log".into(),
            },
        )
        .unwrap();
        crate::commands::log_prompt(&k.ledger, cook, "sous t", "Read brief.md and follow it.")
            .unwrap();
        let t = read_thread(&k.ledger, &lookup, &mut cache, cook, None).unwrap();
        assert!(t.found);
        let who: Vec<_> = t.rows.iter().map(|r| r.who.clone().unwrap()).collect();
        assert_eq!(
            who,
            vec!["sous t", "you"],
            "the brief matched a logged prompt; the rest was typed"
        );

        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        std::io::Write::write_all(&mut f, user("and the error log").as_bytes()).unwrap();
        let t = read_thread(&k.ledger, &lookup, &mut cache, cook, None).unwrap();
        assert_eq!(t.rows.len(), 3);
        assert_eq!(
            t.rows[2].who.as_deref(),
            Some("sous t"),
            "sent with kitchen message from the sous"
        );
    }

    #[test]
    fn plain_thread_is_the_pane_screen() {
        // Canvas `Thread` prop `plain`: no transcript kitchen can read, so the pane's screen.
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.set_kind(cook, "opencode").unwrap();
        k.ledger.set_session(cook, "ses-9").unwrap();
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), "  $ npm test\n    ✓ 41 passed".into());
        let lookup = crate::agent::Lookup::under(&k.dir.path().join("projects"));
        let mut cache = HashMap::new();
        let t = read_thread(&k.ledger, &lookup, &mut cache, cook, Some(&k.api)).unwrap();
        assert!(t.found && t.rows.is_empty());
        let p = t.plain.expect("plain");
        assert_eq!(p.kind, "opencode");
        assert_eq!(p.screen, "  $ npm test\n    ✓ 41 passed");
        // Without Herdr the screen is unknown, still plain.
        let t = read_thread(&k.ledger, &lookup, &mut cache, cook, None).unwrap();
        assert_eq!(t.plain.map(|p| p.screen), Some(String::new()));
        // A Claude agent keeps its transcript thread.
        let sous = k.agent(Role::Sous, "ps");
        assert!(
            read_thread(&k.ledger, &lookup, &mut cache, sous, Some(&k.api))
                .unwrap()
                .plain
                .is_none()
        );
    }

    #[test]
    fn a_codex_thread_is_its_conversation() {
        use crate::agent::codex_thread::tests as rollout;
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let id = "01a2aaaa-0000-7000-8000-000000000009";
        k.ledger.set_kind(cook, "codex").unwrap();
        k.ledger.set_session(cook, id).unwrap();
        let lookup = crate::agent::Lookup::under(k.dir.path());
        let mut cache = HashMap::new();
        // Its rollout is not there yet: the placeholder, not the pane's screen.
        let t = read_thread(&k.ledger, &lookup, &mut cache, cook, Some(&k.api)).unwrap();
        assert!(!t.found && t.plain.is_none());

        let dir = lookup.codex_home.join("sessions/2026/12/23");
        std::fs::create_dir_all(&dir).unwrap();
        // A brief of several lines, as the sous sends it.
        let brief = "Fix the login.\n\nThen report.";
        crate::commands::log_prompt(&k.ledger, cook, "sous t", brief).unwrap();
        let meta = serde_json::json!({"timestamp": "2026-12-23T10:00:00Z", "type": "session_meta",
            "payload": {"id": id, "cwd": "/app"}});
        let lines = [
            meta.to_string(),
            rollout::user(brief),
            rollout::command("npm test", 1, "1 failed\n"),
            rollout::user("typed by hand"),
        ];
        std::fs::write(
            dir.join(format!("rollout-2026-12-23T10-00-00-{id}.jsonl")),
            lines.join("\n") + "\n",
        )
        .unwrap();
        let t = read_thread(&k.ledger, &lookup, &mut cache, cook, None).unwrap();
        assert!(t.found && t.plain.is_none());
        let got: Vec<_> = t
            .rows
            .iter()
            .map(|r| (r.who.as_deref(), r.text.as_str(), r.detail.as_deref()))
            .collect();
        assert_eq!(
            got,
            vec![
                (Some("sous t"), brief, None),
                (None, "Shell · npm test", Some("exit 1\n1 failed")),
                (Some("you"), "typed by hand", None),
            ]
        );
    }

    #[test]
    fn read_screen_reads_the_askers_pane() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), "› tail of the log".into());
        let qid = ask(&k, cook);
        assert_eq!(read_screen(&k.ctx(None), qid).unwrap(), "› tail of the log");
    }

    /// The pass cuts the dialog off the screen by its header, so the screen must hold it.
    #[test]
    fn read_screen_holds_a_tall_dialog() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.api.screens.borrow_mut().insert(
            "p1".into(),
            include_str!("../../tests/fixtures/dialog_ask_v3_tall.txt").into(),
        );
        let qid = ask(&k, cook);
        let screen = read_screen(&k.ctx(None), qid).unwrap();
        assert_eq!(
            crate::agent::above_dialog(&screen),
            ["● Bash(cat summary.md)", "  ⎿  87 lines"]
        );
    }

    #[test]
    fn a_finish_after_the_board_saw_the_pane_is_unread_until_focused_in_herdr() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.api.set_completion("p1", 10);
        let mut seen = crate::tui::seen::Seen::default();
        let (i, _, _) = load_inputs_seen(&k.ledger, &k.cfg, Some(&k.api), &mut seen);
        assert!(i.unread.is_empty(), "met first: seen");
        k.api.set_completion("p1", 11);
        let (i, _, _) = load_inputs_seen(&k.ledger, &k.cfg, Some(&k.api), &mut seen);
        assert_eq!(i.unread.get("p1"), Some(&11));
        assert_eq!(build_model(&i, true, None).unread.get(&cook), Some(&11));
        k.api.snapshot.borrow_mut().focused_pane_id = Some("p1".into());
        let (i, _, focused) = load_inputs_seen(&k.ledger, &k.cfg, Some(&k.api), &mut seen);
        assert!(i.unread.is_empty(), "opened in Herdr");
        assert_eq!(focused.as_deref(), Some("p1"));
    }

    /// The board reloads every second: its reads must not grow with the ledger's history.
    #[test]
    fn a_refresh_reads_no_history_table_whole() {
        let mut k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", cook).unwrap();
        ask(&k, cook);
        let scans = k.ledger.full_scans(|l| {
            load_inputs(l, &k.cfg, Some(&k.api));
            l.prompts_to(cook).unwrap();
        });
        assert!(scans.is_empty(), "{scans:#?}");
    }

    /// The board's reload on a copy of a real ledger, with and without v23's indexes (the
    /// copy is migrated and loses them):
    /// `KITCHEN_BENCH_LEDGER=<copy> cargo test --release bench_refresh -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_refresh() {
        let path = std::path::PathBuf::from(std::env::var("KITCHEN_BENCH_LEDGER").unwrap());
        let mut k = Kit::new();
        k.ledger = Ledger::open(&path).unwrap();
        let agents = k.ledger.pane_agents().unwrap();
        let ids: std::collections::BTreeSet<String> =
            agents.iter().filter_map(|a| a.tenant.clone()).collect();
        let one = k.cfg.tenants[0].clone();
        k.cfg.tenants = ids
            .into_iter()
            .map(|id| crate::config::Tenant { id, ..one.clone() })
            .collect();
        let time = |what: &str| {
            let t = Instant::now();
            for _ in 0..50 {
                load_inputs(&k.ledger, &k.cfg, None);
            }
            let load = t.elapsed() / 50;
            let t = Instant::now();
            for _ in 0..50 {
                k.ledger.prompts_to(agents[0].id).unwrap();
            }
            eprintln!("{what}: reload {load:?}, prompts {:?}", t.elapsed() / 50);
        };
        time("with the indexes");
        let c = rusqlite::Connection::open(&path).unwrap();
        for i in [
            "questions_status",
            "questions_kind",
            "questions_agent",
            "tasks_agent",
            "tasks_reported",
            "tasks_task",
            "events_prompts",
        ] {
            c.execute_batch(&format!("DROP INDEX {i}")).unwrap();
        }
        time("without them");
    }

    #[test]
    fn load_inputs_reads_ledger_and_statuses() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", cook).unwrap();
        k.api.set_status("p1", AgentStatus::Working);
        ask(&k, cook);
        let (i, herdr_ok) = load_inputs(&k.ledger, &k.cfg, Some(&k.api));
        assert!(herdr_ok);
        assert_eq!(i.agents.len(), 2);
        assert_eq!(i.human.len(), 1);
        assert_eq!(i.tasks.len(), 1);
        assert_eq!(i.history.len(), 1);
        assert_eq!(i.tenants[0].active_cooks, 1);
        assert_eq!(i.statuses.get("p1"), Some(&AgentStatus::Working));
        let (i, herdr_ok) = load_inputs(&k.ledger, &k.cfg, None);
        assert!(
            !herdr_ok && i.statuses.is_empty() && i.human.len() == 1,
            "ledger data survives a Herdr outage"
        );
    }

    #[test]
    fn list_hidden_when_tenant_drops_cmd() {
        let mut k = Kit::new();
        k.agent(Role::Cook, "p1");
        let at = chrono::Utc::now();
        k.ledger.subtasks_failed("t", "T-1", "exit 1", at).unwrap();
        k.cfg.tenants[0].subtasks_cmd = Some(vec!["s".into()]);
        let (i, _) = load_inputs(&k.ledger, &k.cfg, None);
        assert!(
            i.subtasks
                .contains_key(&("t".to_string(), "T-1".to_string()))
        );
        k.cfg.tenants[0].subtasks_cmd = None;
        let (i, _) = load_inputs(&k.ledger, &k.cfg, None);
        assert!(
            i.subtasks.is_empty(),
            "no subtasks_cmd: the stored list is not shown"
        );
    }

    #[test]
    fn load_inputs_reads_the_new_keys_of_listed_runs() {
        use crate::inspector::envelope::{CheckResult, Verdict};
        use crate::ledger::{Phase, Purpose};
        let k = Kit::new();
        k.ledger
            .sync_jobs("t", &[("server", "check", "every 15m")])
            .unwrap();
        let r = CheckResult {
            check: "disk".into(),
            verdict: Verdict::Fail,
            message: "x".into(),
            accepted: false,
            keys: None,
        };
        let old = k
            .ledger
            .begin_run("t", "server", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        k.ledger
            .record_result(
                old,
                "t",
                "server",
                &r,
                1,
                Some("escalate"),
                Some(&["B".to_string()]),
            )
            .unwrap();
        let new = k
            .ledger
            .begin_run("t", "server", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        k.ledger
            .record_result(new, "t", "server", &r, 2, None, None)
            .unwrap();
        let (i, _) = load_inputs(&k.ledger, &k.cfg, None);
        assert_eq!(
            i.insp.new_keys.get(&old),
            Some(&vec![("disk".to_string(), vec!["B".to_string()])])
        );
        assert!(!i.insp.new_keys.contains_key(&new));
    }

    #[test]
    fn load_inputs_to_screen_two_tenants() {
        use crate::inspector::envelope::{CheckResult, Verdict};
        use crate::ledger::{CheckState, Phase, Purpose};
        let mut k = Kit::new();
        let mut u = k.cfg.tenants[0].clone();
        u.id = "u".into();
        u.workspace = "ws-u".into();
        u.root = k.dir.path().join("repo-u");
        k.cfg.tenants.push(u);
        for (t, msg) in [
            ("t", "tenant-t-secret disk 91%"),
            ("u", "tenant-u-secret queue stuck"),
        ] {
            let root = k.cfg.tenant(t).unwrap().root.join(".kitchen");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                root.join("checks.toml"),
                "[[job]]\nid = \"server\"\ncommand = [\"s\"]\nschedule = \"every 15m\"\n",
            )
            .unwrap();
            k.ledger
                .sync_jobs(t, &[("server", "check", "every 15m")])
                .unwrap();
            let run = k
                .ledger
                .begin_run(t, "server", Purpose::Script, Phase::Script, None, false)
                .unwrap();
            let r = CheckResult {
                check: "disk".into(),
                verdict: Verdict::Fail,
                message: msg.into(),
                accepted: false,
                keys: None,
            };
            k.ledger
                .record_result(run, t, "server", &r, 1, Some("notify"), None)
                .unwrap();
            k.ledger.finish_run(run, Verdict::Fail, None).unwrap();
            k.ledger
                .put_check_state(&CheckState {
                    verdict: Verdict::Fail,
                    streak: 1,
                    ..CheckState::new(t, "server", "disk")
                })
                .unwrap();
        }
        let (i, _) = load_inputs(&k.ledger, &k.cfg, None);
        assert_eq!(
            i.insp.defs.get("t").map(Vec::len),
            Some(1),
            "job file parsed"
        );
        let m = build_model(&i, true, None);
        let mut app = App::new(Toggles {
            tab: Tab::Inspector,
            ..Default::default()
        });
        app.sync(&m);
        app.sel_insp_tenant = Some("t".into());
        app.sync(&m);
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
        term.draw(|f| {
            super::super::view::draw(f, &app, &m);
        })
        .unwrap();
        let b = term.backend().buffer().clone();
        let text: String = (0..b.area.height)
            .map(|y| {
                (0..b.area.width)
                    .map(|x| b[(x, y)].symbol().to_string())
                    .collect::<String>()
                    + "\n"
            })
            .collect();
        assert!(text.contains("tenant-t-secret"), "{text}");
        assert!(
            !text.contains("tenant-u-secret"),
            "tenant u's message stays off t's detail: {text}"
        );
    }

    #[test]
    fn board_refuses_a_tenant_agents_pane() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.agent(Role::Chef, "pc");
        let err = board_allowed(&k.ledger, Some("ps"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("the board is for the human"), "{err}");
        board_allowed(&k.ledger, Some("pc")).unwrap();
        board_allowed(&k.ledger, Some("board-pane")).unwrap();
        board_allowed(&k.ledger, None).unwrap();
    }

    #[test]
    fn bus_heartbeat_decides_bus_up() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!bus_up(dir.path()), "no heartbeat file");
        crate::bus::beat(&dir.path().join("bus.lock"));
        assert!(bus_up(dir.path()));
    }

    #[test]
    fn toggles_roundtrip_and_default_style() {
        let dir = tempfile::tempdir().unwrap();
        let t = load_toggles(dir.path(), 'b');
        assert_eq!(t.style, super::super::app::Style::B);
        let mut t2 = t;
        t2.tab = super::super::app::Tab::History;
        save_toggles(dir.path(), &t2);
        assert_eq!(load_toggles(dir.path(), 'c'), t2);
    }

    #[test]
    fn inspector_mode_and_view_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = load_toggles(dir.path(), 'b');
        t.insp_tree = true;
        t.insp_problems = true;
        save_toggles(dir.path(), &t);
        let back = load_toggles(dir.path(), 'b');
        assert!(back.insp_tree && back.insp_problems);
    }

    #[test]
    fn brigade_columns_survive_a_restart_and_an_older_file_shows_them_all() {
        use super::super::app::Col;
        let dir = tempfile::tempdir().unwrap();
        // A tui.toml written before the columns existed: every column shows.
        std::fs::write(
            dir.path().join("tui.toml"),
            "levels = \"All\"\nview = \"Table\"\n",
        )
        .unwrap();
        let t = load_toggles(dir.path(), 'c');
        assert!(
            [Col::Progress, Col::Ctx, Col::Model, Col::Cost, Col::Tok]
                .iter()
                .all(|&c| t.cols.shows(c))
        );
        let mut t2 = t;
        t2.cols.flip(Col::Tok);
        save_toggles(dir.path(), &t2);
        let back = load_toggles(dir.path(), 'c');
        assert!(!back.cols.shows(Col::Tok) && back.cols.shows(Col::Cost));
    }

    #[test]
    fn toggles_are_saved_as_they_change_not_only_on_quit() {
        // A reload closes the board's pane: nothing runs after the loop.
        let dir = tempfile::tempdir().unwrap();
        let mut saved = load_toggles(dir.path(), 'b');
        let mut t = saved.clone();
        assert!(
            !save_changed(dir.path(), &mut saved, &t),
            "nothing changed, nothing written"
        );
        assert!(!dir.path().join("tui.toml").exists());
        t.insp_tree = true;
        assert!(save_changed(dir.path(), &mut saved, &t));
        assert!(load_toggles(dir.path(), 'b').insp_tree);
        assert_eq!(saved, t);
    }

    #[test]
    fn hidden_groups_survive_save_and_reload() {
        let old: Toggles = toml::from_str("levels = \"All\"\n").unwrap();
        assert!(
            old.hidden_groups.is_empty(),
            "a tui.toml from before groups shows them all"
        );
        let dir = tempfile::tempdir().unwrap();
        let mut saved = load_toggles(dir.path(), 'b');
        let mut t = saved.clone();
        t.hidden_groups = vec!["x".into()];
        assert!(save_changed(dir.path(), &mut saved, &t));
        assert_eq!(
            load_toggles(dir.path(), 'b').hidden_groups,
            vec!["x".to_string()],
            "kept by name"
        );
    }
}
