use std::path::PathBuf;

use clap::{Parser, Subcommand};

use kitchen::commands::{self, Ctx, ExitError};
use kitchen::config;
use kitchen::herdr::client::HerdrClient;
use kitchen::herdr::{HerdrApi, PaneMeta};
use kitchen::ledger::Ledger;

/// Kitchen: multi-tenant agent orchestration for Herdr.
#[derive(Parser)]
#[command(name = "kitchen", version = kitchen::version(), about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the event bus (one per Herdr session).
    Bus,
    /// Register the current pane as a sous or the chef.
    Register {
        #[arg(long)]
        role: String,
        #[arg(long)]
        tenant: Option<String>,
    },
    /// Assign a tracker task to a tenant (human-facing).
    Assign {
        /// Required unless --session is given (then it is the session's tenant).
        #[arg(long)]
        tenant: Option<String>,
        #[arg(long)]
        task: String,
        /// What the task is, for tasks without a tracker id (passed to the sous).
        #[arg(long)]
        note: Option<String>,
        /// Hand over an existing Claude session as the cook (the sous hires it with
        /// `spawn --resume`).
        #[arg(long, requires = "short")]
        session: Option<String>,
        /// The adopted cook's 2-4 words; it is named `<ref or task> <short>`.
        #[arg(long, requires = "session")]
        short: Option<String>,
        /// The adopted cook's tracker number.
        #[arg(long = "ref", requires = "session")]
        r#ref: Option<String>,
    },
    /// Sous: accept a cook's finished task once you checked it and nothing is left open (the
    /// board shows ✓ only then). The human or the chef pass --tenant. Kitchen closes the cook
    /// `close_accepted` (4h) later unless something waits on it.
    Accept {
        #[arg(long)]
        task: String,
        /// Keep the cook open, and why (more work on its topic is coming).
        #[arg(long, value_name = "WHY")]
        keep: Option<String>,
        #[arg(long)]
        tenant: Option<String>,
    },
    /// Sous only: turn down a task you were assigned (not this tenant's work, nothing to do).
    /// The assignment goes; a check's `fix-<job>` reaches the author on the pass, any other
    /// task the chef.
    Decline {
        #[arg(long)]
        task: String,
        /// One line: why.
        #[arg(long)]
        why: String,
    },
    /// A cook renames itself `<ref> <short>` (its tab too); with --cook (its name or ref) the
    /// sous renames one of its cooks, the human or the chef any cook. Without --ref the task
    /// keeps its number, else its id leads.
    Rename {
        #[arg(long = "ref")]
        r#ref: Option<String>,
        /// Two to four words.
        #[arg(long)]
        short: String,
        #[arg(long)]
        cook: Option<String>,
    },
    /// An agent asks the human on the pass, then ends its turn: the answer comes as a message
    /// "Answer to #N". `--withdraw N` takes a question back.
    Ask {
        /// The question (one line; `--why` adds a second).
        #[arg(required_unless_present = "withdraw")]
        text: Option<String>,
        /// An answer to pick (repeat); a free text is always allowed.
        #[arg(long = "option")]
        options: Vec<String>,
        /// Several options may be picked.
        #[arg(long)]
        multi: bool,
        #[arg(long)]
        why: Option<String>,
        #[arg(long, conflicts_with_all = ["text", "options", "multi", "why"])]
        withdraw: Option<i64>,
    },
    /// A sous or a cook puts information in front of the human on the pass; nobody waits. A
    /// message comes back when the human reads it, or picks an option or writes a text.
    #[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
    Notice {
        #[command(subcommand)]
        cmd: Option<NoticeCmd>,
        /// The task it is about: an id or a slug.
        #[arg(long, required = true)]
        task: Option<String>,
        #[arg(long, required = true)]
        title: Option<String>,
        /// A markdown file with the text.
        #[arg(long, required = true)]
        body_file: Option<PathBuf>,
        /// A likely next step to pick (repeat, at most 9); without any the human only confirms.
        #[arg(long = "option")]
        options: Vec<String>,
        /// An http(s) link (repeat).
        #[arg(long = "link")]
        links: Vec<String>,
    },
    /// What the human asked a sous for in chat, on the board's `orders` tab until the human
    /// closes it. The sous writes; close, to-task and reopen are the human's.
    Order {
        #[command(subcommand)]
        cmd: OrderCmd,
    },
    /// Sous only: ask the human on the pass whether to hire a cook for a task (hire, do it
    /// yourself, not needed). "Hire" assigns the task as the human. With `allow = ["hire"]`
    /// it is assigned at once.
    Propose {
        /// Ask on the pass even where hiring is allowed: your own idea, not the human's.
        #[arg(long)]
        ask: bool,
        #[arg(long)]
        task: String,
        #[arg(long, default_value = "")]
        title: String,
        /// One line: why it needs a cook.
        #[arg(long)]
        why: String,
        /// Bring back an existing Claude session of this tenant as the cook ("hire" assigns
        /// it as `assign --session`; the sous then runs `spawn --resume`).
        #[arg(long, requires = "short")]
        session: Option<String>,
        /// The thread cook's 2-4 words; it is named `<ref or task> <short>`.
        #[arg(long, requires = "session")]
        short: Option<String>,
        /// The thread cook's tracker number.
        #[arg(long = "ref", requires = "session")]
        r#ref: Option<String>,
    },
    /// Switch a tenant's autonomy at runtime: command, plan or auto (human-only).
    Autonomy {
        #[arg(long)]
        tenant: String,
        mode: String,
    },
    /// Hire a cook for a task (called by a sous).
    Spawn {
        #[arg(long)]
        tenant: String,
        #[arg(long)]
        task: String,
        #[arg(long)]
        title: String,
        /// The tracker number; the cook is named `<ref or task> <short>`.
        #[arg(long = "ref")]
        r#ref: Option<String>,
        /// 2-4 words of what the cook does. Required unless --resume (the name `assign
        /// --session` gave stays).
        #[arg(long)]
        short: Option<String>,
        /// The step template (`none`: no steps); required when the tenant has templates.
        #[arg(long)]
        steps: Option<String>,
        /// Required unless --resume (then an optional addendum to the preamble).
        #[arg(long)]
        prompt_file: Option<PathBuf>,
        #[arg(long, conflicts_with = "resume")]
        worktree: bool,
        #[arg(long)]
        model: Option<String>,
        /// How the cook starts: `full` (the default) or a profile from `kitchen.toml`
        /// (`kitchen status` lists them).
        #[arg(long)]
        profile: Option<String>,
        #[arg(long)]
        allow_commis: bool,
        /// Skip the "caller must be the sous" gate (human use).
        #[arg(long)]
        force: bool,
        /// Continue the Claude session the human assigned with the task (`assign --session`).
        #[arg(long)]
        resume: bool,
        /// Hand the task to this live cook of the tenant instead of hiring one. A busy cook
        /// gets it right after its current task.
        #[arg(long, conflicts_with_all = ["worktree", "model", "profile", "resume", "allow_commis"])]
        to: Option<String>,
    },
    /// Answer a question on the pass. A multi-select question takes several `--option`s,
    /// and a `--text` with them.
    Answer {
        qid: i64,
        #[arg(long)]
        option: Vec<u8>,
        #[arg(long)]
        text: Option<String>,
    },
    /// Focus the pane that asked a question.
    Open { qid: i64 },
    /// Let the tenant's sous decide a question (dialogs with options only).
    Delegate { qid: i64 },
    /// Hide a question from the pass for a while; it notifies again afterwards.
    Snooze {
        qid: i64,
        #[arg(long, default_value_t = 30)]
        minutes: i64,
    },
    /// Send text to an agent's pane as a prompt.
    Message {
        /// An agent's id, or `sous`: a cook's own sous.
        agent: String,
        #[arg(long)]
        text: String,
    },
    /// Ask a cook to write its retro now.
    NudgeRetro { agent: i64 },
    /// Resume an asleep agent (pane there, Claude gone) with its own session.
    Wake { agent: i64 },
    /// Stop a cook: close its tab and cancel its unfinished task.
    Stop { agent: i64 },
    /// The board: brigade, the pass, history (the `kitchen` tab in `orcha`).
    Tui,
    /// Focus the board tab in `orcha`, opening it if needed.
    OpenBoard,
    /// Claude Code hook entry (installed by `install-hooks`); always exits 0.
    Hook {
        #[command(subcommand)]
        kind: HookKind,
    },
    /// Install kitchen's Claude Code hooks (commis tracking) into a tenant repo.
    InstallHooks {
        #[arg(long)]
        tenant: String,
    },
    /// Staffing plans (`plan` autonomy): the sous submits, the human decides.
    Plan {
        #[command(subcommand)]
        cmd: PlanCmd,
    },
    /// Scheduled jobs (inspector): list, run now, pause, resume, ack a check, validate a file.
    Jobs {
        #[command(subcommand)]
        cmd: JobsCmd,
    },
    /// Worktrees of the tenants' repos: add (a cook), list, gc, rm.
    Wt {
        #[command(subcommand)]
        cmd: WtCmd,
    },
    /// The calling cook's task steps: show, add, start, done, skip, template.
    Steps {
        #[command(subcommand)]
        action: Option<StepsAction>,
    },
    /// Finish the calling cook's task.
    Done {
        #[arg(long, default_value = "done")]
        status: String,
    },
    /// Record a retro for the calling cook, or print the template.
    Retro {
        #[arg(long, required_unless_present = "template")]
        file: Option<PathBuf>,
        #[arg(long)]
        template: bool,
    },
    /// Print the brigade and the pass.
    Status,
    /// How cooks of a profile on trial compare with `full` ones so far (the human, the chef).
    Profiles,
    /// Ensure the orcha workspace and the bus pane exist.
    Ensure {
        /// Pass the maintenance gate and clear the marker (the reload script, after the swap).
        #[arg(long)]
        after_maintenance: bool,
        /// Return only once the bus beats, waiting up to this many seconds.
        #[arg(long, value_name = "SECS")]
        wait: Option<u64>,
    },
    /// Print the state dir (for the reload script); opens no ledger.
    #[command(hide = true)]
    StateDir,
    /// Print `held` or `free` for the bus lock (for the reload script); opens no ledger.
    #[command(hide = true)]
    BusLock,
    /// Close the bus and board panes kitchen recorded (never an agent's); for a rebuild.
    Shutdown {
        /// Leave the maintenance marker: `ensure` and `open-board` wait for
        /// `ensure --after-maintenance`, and the restarted bus treats interrupted runs as
        /// maintenance.
        #[arg(long)]
        maintenance: bool,
    },
    /// Copy the generic kitchen skills into a tenant repo (without --tenant: every tenant).
    InstallSkills {
        #[arg(long)]
        tenant: Option<String>,
    },
    /// Open the chef tab in `orcha` (installs the kitchen skills into the home).
    StartChef,
    /// Start a sous in a tenant workspace (default: the tenant of HERDR_WORKSPACE_ID).
    StartSous {
        #[arg(long)]
        tenant: Option<String>,
    },
}

#[derive(Subcommand)]
enum StepsAction {
    /// The list (the default).
    Show,
    /// Add your own step (never required), after step N (0: first) or last.
    Add {
        title: String,
        #[arg(long)]
        after: Option<u32>,
    },
    /// Mark step N in progress.
    Start { n: u32 },
    /// Mark step N done.
    Done { n: u32 },
    /// Skip required step N that does not apply.
    Skip {
        n: u32,
        #[arg(long)]
        why: Option<String>,
    },
    /// Switch to another template (`none`: no steps); your own steps stay.
    Template {
        name: String,
        #[arg(long)]
        why: Option<String>,
    },
    /// Split step N (marked `⇣ split`) into your own concrete steps, at least two.
    Split {
        n: u32,
        #[arg(required = true, num_args = 2..)]
        titles: Vec<String>,
    },
}

#[derive(Subcommand)]
enum HookKind {
    /// `SubagentStart` / `SubagentStop`: record a cook's commis.
    Subagent,
    /// `Stop`: an agent that ends its turn with a question in plain text is sent back once to
    /// ask it on the pass.
    Stop,
}

#[derive(Subcommand)]
enum WtCmd {
    /// A worktree of one of the tenant's repos for your task (a cook): prints its path.
    Add {
        /// The repo: a path or its folder name.
        repo: String,
        /// For a second worktree of the same repo.
        #[arg(long)]
        suffix: Option<String>,
        /// Start point (default `origin/<default branch>`, fetched first).
        #[arg(long)]
        base: Option<String>,
        /// Take over the worktree an earlier cook of this task left, with the work in it.
        #[arg(long)]
        reuse: bool,
    },
    /// Every worktree of the tenants' repos with its state (local refs unless --fetch).
    List {
        #[arg(long)]
        tenant: Option<String>,
        #[arg(long)]
        fetch: bool,
    },
    /// Fetch and classify; with --apply remove owned merged worktrees and empty leftovers.
    Gc {
        #[arg(long)]
        tenant: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Remove one worktree on the human's or the chef's word (refused when dirty or in use).
    Rm {
        path: std::path::PathBuf,
        /// Also delete its local branch when its HEAD is on a remote ref.
        #[arg(long)]
        branch: bool,
    },
}

#[derive(Subcommand)]
enum OrderCmd {
    /// Write one down (sous only): one request, one order.
    Add {
        #[arg(long)]
        title: String,
        /// A file with the human's words as written.
        #[arg(long)]
        said_file: PathBuf,
        /// Its tracker task, when there is one.
        #[arg(long)]
        task: Option<String>,
        /// A part of a big order's plan (repeat).
        #[arg(long = "part")]
        parts: Vec<String>,
    },
    /// Say where it stands (sous only).
    Set {
        id: i64,
        /// new, working, waiting (on somebody else) or asks (the human must do something).
        #[arg(long)]
        state: Option<String>,
        /// With waiting: whom or what it waits on. With asks: what the human must do.
        #[arg(long)]
        on: Option<String>,
        /// A line or a few on what is going on.
        #[arg(long)]
        now: Option<String>,
        #[arg(long)]
        task: Option<String>,
    },
    /// The answer (sous only): the order is ready, and the answer goes on the pass.
    Ready {
        id: i64,
        /// A markdown file with the answer.
        #[arg(long)]
        body_file: PathBuf,
    },
    /// Plan a big order in parts (sous only); a plan that exists grows by these.
    Plan {
        id: i64,
        #[arg(required = true)]
        parts: Vec<String>,
    },
    /// Give a part its task (done once that is accepted), mark it done, or rename it (sous only).
    Part {
        id: i64,
        n: i64,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        done: bool,
        #[arg(long)]
        title: Option<String>,
    },
    /// The human asked for a tracker task and here it is: the order leaves the board (sous only).
    Tasked {
        id: i64,
        #[arg(long)]
        task: String,
    },
    /// Open orders in full: an agent sees its tenant's, the chef and the human all.
    List {
        /// Closed ones too.
        #[arg(long)]
        all: bool,
    },
    /// Done with it (human only).
    Close { id: i64 },
    /// Off the board into the tracker (human only); without a task the sous finds or makes one.
    ToTask { id: i64 },
    /// Undo a close or a to-task (human only).
    Reopen { id: i64 },
}

#[derive(Subcommand)]
enum NoticeCmd {
    /// Notices, newest first: an agent sees its tenant's, the chef and the human all.
    List {
        #[arg(long)]
        unread: bool,
    },
    /// Mark one read (human only); its sender hears of it.
    Read { id: i64 },
    /// Pick an option, write a text, or both (human only); its sender hears of it.
    Answer {
        id: i64,
        #[arg(long, required_unless_present = "text")]
        option: Option<u8>,
        #[arg(long)]
        text: Option<String>,
    },
}

#[derive(Subcommand)]
enum JobsCmd {
    /// Every job with its last verdict, next run and failing checks.
    List {
        #[arg(long)]
        tenant: Option<String>,
    },
    /// Run `<tenant>/<job>` on the bus's next tick (human or chef).
    Run { target: String },
    /// Run a job now to check a fix (a verification run): the sous names `<job>` of its own
    /// tenant, the human or the chef `<tenant>/<job>`.
    Verify { target: String },
    /// Pause (human or chef): --all, `<tenant>`, `<tenant>/<job>` (its script does not run)
    /// or `<tenant>/<job>/<check>` (it still runs; its result climbs nothing).
    Pause {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        target: Option<String>,
        /// Every tenant and the chef.
        #[arg(long)]
        all: bool,
    },
    /// Resume what `pause` paused, at the same level.
    Resume {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        target: Option<String>,
        #[arg(long)]
        all: bool,
    },
    /// Stop paging `<tenant>/<job>/<check>` (or `<tenant>/<check>`); it is still watched.
    Ack { target: String },
    /// Hand `<tenant>/<job>`'s failing checks (or `<tenant>/<job>/<check>`) to the tenant's
    /// sous now, as the ladder's `sous` step: the `fix-<job>` assignment and a prompt.
    Hand { target: String },
    /// Sous only: report your finding on `<job>/<check>`, or on `<job>` (all its bad checks,
    /// one question). While the check is bad, the author gets it on the pass with ack /
    /// assign-the-fix options; one note on several checks of a job is one question.
    Report {
        target: String,
        /// One line: what it is.
        #[arg(long)]
        note: String,
        /// What to change, if the check or the system needs a fix.
        #[arg(long)]
        fix: Option<String>,
    },
    /// Triage a WARN: `ok` (this run counts as PASS) or `fail` (it needs a fix; the ladder
    /// starts). The sous names `<job>/<check>` of its tenant, the job's cook a check of its
    /// job, the human or the chef `<tenant>/<job>/<check>`.
    Triage {
        target: String,
        /// ok or fail.
        decision: String,
        /// Why: the board shows it.
        #[arg(long)]
        why: String,
    },
    /// Parse a tenant's job file (`chef`: the jobs in kitchen.toml) and print the next runs.
    Validate {
        #[arg(long)]
        tenant: String,
    },
    /// Deliver a chef job's run to the chef (run by the bus as a child process).
    #[command(hide = true)]
    Deliver {
        #[arg(long)]
        run: i64,
    },
}

#[derive(Subcommand)]
enum PlanCmd {
    /// File a staffing plan (TOML, one `[[item]]` per cook) on the pass. Run by the sous.
    Submit {
        #[arg(long)]
        file: PathBuf,
    },
    /// Approve a plan: all items, or `--items 1,3` (human-only).
    Approve {
        qid: i64,
        #[arg(long, value_delimiter = ',')]
        items: Vec<u32>,
    },
    /// Reject a plan (human-only).
    Reject {
        qid: i64,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Send a plan back to the sous for changes (human-only).
    Return {
        qid: i64,
        #[arg(long)]
        comment: String,
    },
    /// Re-send a decided plan's decision to the sous.
    Deliver { qid: i64 },
}

use kitchen::commands::setup::BUS_TITLE;
use kitchen::ledger::Decision;

struct Env {
    cfg: config::Config,
    state: PathBuf,
    ledger: Ledger,
    api: HerdrClient,
}

fn env() -> anyhow::Result<Env> {
    let home = config::resolve_home()?;
    let cfg = config::load(&home)?;
    let state = config::state_dir(&home);
    let ledger = Ledger::open(&state.join("ledger.sqlite"))?;
    ledger.sync_tenants(&cfg.tenants, &cfg.defaults)?;
    let api = HerdrClient::from_env()?;
    Ok(Env {
        cfg,
        state,
        ledger,
        api,
    })
}

fn ctx(e: &Env) -> anyhow::Result<Ctx<'_>> {
    Ok(Ctx {
        api: &e.api,
        ledger: &e.ledger,
        cfg: &e.cfg,
        pane_id: std::env::var("HERDR_PANE_ID")
            .ok()
            .filter(|s| !s.is_empty()),
        state_dir: e.state.clone(),
        lookup: Default::default(),
        cwd: std::env::current_dir()?,
        exe_dir: std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Into::into)),
    })
}

fn bus() -> anyhow::Result<String> {
    let e = env()?;
    if let Ok(pane) = std::env::var("HERDR_PANE_ID") {
        let _ = e.api.report_metadata(&PaneMeta {
            pane_id: pane,
            title: Some(BUS_TITLE.into()),
            display_agent: Some("bus".into()),
            ..Default::default()
        });
    }
    let stop = std::sync::atomic::AtomicBool::new(false);
    let opts = kitchen::bus::BusOpts {
        home: Some(e.cfg.home.clone()),
        ..Default::default()
    };
    kitchen::phone::spawn(&e.cfg, &e.state);
    let stats = kitchen::bus::run(&e.api, &e.ledger, &e.state.join("bus.lock"), &stop, &opts)?;
    Ok(format!(
        "bus stopped ({} reconnect waits)",
        stats.backoff_sleeps
    ))
}

/// Claude Code hook entry. It must never slow down or fail the cook: no config sync, no
/// Herdr client, a short ledger lock wait, errors only to `<state>/hooks.log`.
fn hook(kind: HookKind) {
    use std::io::{Read, Write};
    let Ok(home) = config::resolve_home() else {
        return;
    };
    let state = config::state_dir(&home);
    let res = (|| -> anyhow::Result<()> {
        let mut input = String::new();
        std::io::stdin().read_to_string(&mut input)?;
        let payload: serde_json::Value = serde_json::from_str(&input)?;
        let ledger = Ledger::open_with_timeout(
            &state.join("ledger.sqlite"),
            std::time::Duration::from_millis(500),
        )?;
        let pane = std::env::var("HERDR_PANE_ID")
            .ok()
            .filter(|s| !s.is_empty());
        match kind {
            HookKind::Subagent => commands::hooks::subagent(&ledger, pane.as_deref(), &payload),
            HookKind::Stop => {
                if let Some(out) =
                    commands::plain_question::stop(&ledger, pane.as_deref(), &payload)?
                {
                    println!("{out}");
                }
                Ok(())
            }
        }
    })();
    let _ = std::fs::create_dir_all(&state);
    if let Err(e) = res
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(state.join("hooks.log"))
    {
        let _ = writeln!(f, "{} hook: {e:#}", chrono::Local::now().format("%F %T"));
    }
}

fn run(cmd: Cmd) -> anyhow::Result<String> {
    use commands::answer::Reply;
    if let Cmd::Retro { template: true, .. } = cmd {
        return Ok(commands::RETRO_TEMPLATE.to_string());
    }
    if let Cmd::Bus = cmd {
        return bus();
    }
    if let Cmd::StateDir = cmd {
        return Ok(config::state_dir(&config::resolve_home()?)
            .display()
            .to_string());
    }
    if let Cmd::BusLock = cmd {
        let lock = config::state_dir(&config::resolve_home()?).join("bus.lock");
        return Ok(if kitchen::bus::lock_held(&lock)? {
            "held"
        } else {
            "free"
        }
        .into());
    }
    if let Cmd::Hook { kind } = cmd {
        hook(kind);
        return Ok(String::new());
    }
    if let Cmd::Tui = cmd {
        kitchen::tui::runtime::run_tui(&config::resolve_home()?)?;
        return Ok(String::new());
    }
    let e = env()?;
    let c = ctx(&e)?;
    match cmd {
        Cmd::Bus => unreachable!(),
        Cmd::Register { role, tenant } => {
            commands::register::register(&c, &role, tenant.as_deref())
        }
        Cmd::Assign {
            tenant,
            task,
            note,
            session,
            short,
            r#ref,
        } => commands::assign::assign_typed(
            &c,
            &commands::assign::AssignArgs {
                tenant: tenant.as_deref(),
                task: &task,
                note: note.as_deref(),
                session: session.as_deref(),
                short: short.as_deref(),
                r#ref: r#ref.as_deref(),
            },
        ),
        Cmd::Accept { task, keep, tenant } => {
            commands::accept::accept(&c, &task, tenant.as_deref(), keep.as_deref())
        }
        Cmd::Decline { task, why } => commands::decline::decline(&c, &task, &why),
        Cmd::Rename { r#ref, short, cook } => {
            commands::rename::rename(&c, r#ref.as_deref(), &short, cook.as_deref())
        }
        Cmd::Ask {
            text,
            options,
            multi,
            why,
            withdraw,
        } => match withdraw {
            Some(id) => commands::ask::withdraw(&c, id),
            None => commands::ask::ask(
                &c,
                text.as_deref().unwrap_or_default(),
                &options,
                multi,
                why.as_deref(),
            ),
        },
        Cmd::Notice {
            cmd,
            task,
            title,
            body_file,
            options,
            links,
        } => match cmd {
            Some(NoticeCmd::List { unread }) => commands::notice::list(&c, unread),
            Some(NoticeCmd::Read { id }) => commands::notice::read(&c, id),
            Some(NoticeCmd::Answer { id, option, text }) => {
                commands::notice::answer(&c, id, option, text.as_deref())
            }
            None => commands::notice::send(
                &c,
                &commands::notice::Send {
                    task: task.as_deref().unwrap_or_default(),
                    title: title.as_deref().unwrap_or_default(),
                    body_file: &body_file.unwrap_or_default(),
                    options: &options,
                    links: &links,
                },
            ),
        },
        Cmd::Order { cmd } => {
            use commands::order;
            match cmd {
                OrderCmd::Add {
                    title,
                    said_file,
                    task,
                    parts,
                } => order::add(&c, &title, &said_file, task.as_deref(), &parts),
                OrderCmd::Set {
                    id,
                    state,
                    on,
                    now,
                    task,
                } => order::set(
                    &c,
                    id,
                    &order::Set {
                        state: state.as_deref(),
                        on: on.as_deref(),
                        now: now.as_deref(),
                        task: task.as_deref(),
                    },
                ),
                OrderCmd::Ready { id, body_file } => order::ready(&c, id, &body_file),
                OrderCmd::Plan { id, parts } => order::plan(&c, id, &parts),
                OrderCmd::Part {
                    id,
                    n,
                    task,
                    done,
                    title,
                } => order::part(&c, id, n, title.as_deref(), task.as_deref(), done),
                OrderCmd::Tasked { id, task } => order::tasked(&c, id, &task),
                OrderCmd::List { all } => order::list(&c, all),
                OrderCmd::Close { id } => order::close(&c, id),
                OrderCmd::ToTask { id } => order::to_task(&c, id),
                OrderCmd::Reopen { id } => order::reopen(&c, id),
            }
        }
        Cmd::Propose {
            ask,
            task,
            title,
            why,
            session,
            short,
            r#ref,
        } => commands::propose::propose_or_ask(
            &c,
            &commands::propose::Proposal {
                task,
                title,
                why,
                session,
                short,
                r#ref,
            },
            ask,
        ),
        Cmd::Autonomy { tenant, mode } => commands::autonomy::set(&c, &tenant, mode.parse()?),
        Cmd::StartChef => commands::setup::start_chef(&c),
        Cmd::Spawn {
            tenant,
            task,
            title,
            r#ref,
            short,
            steps,
            prompt_file,
            worktree,
            model,
            profile,
            allow_commis,
            force,
            resume,
            to,
        } => commands::spawn::spawn(
            &c,
            &commands::spawn::SpawnArgs {
                tenant,
                task,
                title,
                r#ref,
                short: short.unwrap_or_default(),
                steps,
                prompt_file,
                worktree,
                model,
                profile,
                allow_commis,
                force,
                resume,
                to,
            },
        ),
        Cmd::Answer { qid, option, text } => {
            let reply = match (option.as_slice(), text) {
                ([n], None) => Reply::Option(*n),
                ([], Some(t)) => Reply::Text(t),
                ([], None) => anyhow::bail!("pass --option N or --text \"...\""),
                (_, text) => Reply::Many {
                    options: option,
                    text,
                },
            };
            commands::answer::answer(&c, qid, reply)
        }
        Cmd::Open { qid } => commands::answer::open(&c, qid),
        Cmd::Delegate { qid } => commands::pass::delegate(&c, qid),
        Cmd::Snooze { qid, minutes } => commands::pass::snooze(&c, qid, minutes),
        Cmd::Message { agent, text } => {
            let id = commands::agent::recipient(&c, &agent)?;
            commands::agent::message(&c, id, &text)
        }
        Cmd::NudgeRetro { agent } => commands::agent::nudge_retro(&c, agent),
        Cmd::Wake { agent } => commands::agent::wake(&c, agent),
        Cmd::Stop { agent } => commands::agent::stop(&c, agent),
        Cmd::Hook { .. } | Cmd::Tui | Cmd::StateDir | Cmd::BusLock => unreachable!(),
        Cmd::InstallHooks { tenant } => commands::setup::install_hooks(&c, &tenant),
        Cmd::Plan { cmd } => match cmd {
            PlanCmd::Submit { file } => commands::plan::submit(&c, &file),
            PlanCmd::Approve { qid, items } => {
                commands::plan::decide(&c, qid, Decision::Approve(items))
            }
            PlanCmd::Reject { qid, comment } => {
                commands::plan::decide(&c, qid, Decision::Reject(comment))
            }
            PlanCmd::Return { qid, comment } => {
                commands::plan::decide(&c, qid, Decision::Return(comment))
            }
            PlanCmd::Deliver { qid } => commands::plan::deliver(&c, qid),
        },
        Cmd::Wt { cmd } => match cmd {
            WtCmd::Add {
                repo,
                suffix,
                base,
                reuse,
            } => commands::wt::add(&c, &repo, suffix.as_deref(), base.as_deref(), reuse),
            WtCmd::List { tenant, fetch } => commands::wt::list(
                &c,
                tenant.as_deref(),
                fetch,
                &kitchen::worktrees::scan::RealGh,
            ),
            WtCmd::Gc { tenant, apply } => commands::wt::gc(
                &c,
                tenant.as_deref(),
                apply,
                &kitchen::worktrees::scan::RealGh,
            ),
            WtCmd::Rm { path, branch } => {
                commands::wt::rm(&c, &path, branch, &kitchen::worktrees::scan::RealGh)
            }
        },
        Cmd::Jobs { cmd } => match cmd {
            JobsCmd::List { tenant } => commands::jobs::list(&c, tenant.as_deref()),
            JobsCmd::Run { target } => commands::jobs::run(&c, &target),
            JobsCmd::Verify { target } => commands::jobs::verify(&c, &target),
            JobsCmd::Pause { target, all } => commands::jobs::pause(
                &c,
                if all {
                    "*"
                } else {
                    target.as_deref().unwrap_or_default()
                },
                true,
            ),
            JobsCmd::Resume { target, all } => commands::jobs::pause(
                &c,
                if all {
                    "*"
                } else {
                    target.as_deref().unwrap_or_default()
                },
                false,
            ),
            JobsCmd::Ack { target } => commands::jobs::ack(&c, &target),
            JobsCmd::Hand { target } => commands::jobs::hand(&c, &target),
            JobsCmd::Triage {
                target,
                decision,
                why,
            } => commands::jobs::triage(&c, &target, &decision, &why),
            JobsCmd::Report { target, note, fix } => {
                commands::jobs::report(&c, &target, &note, fix.as_deref())
            }
            JobsCmd::Validate { tenant } => commands::jobs::validate(&c, &tenant),
            JobsCmd::Deliver { run } => commands::jobs::deliver(&c, run),
        },
        Cmd::Steps { action } => {
            use commands::steps::StepsCmd as S;
            let cmd = match action.unwrap_or(StepsAction::Show) {
                StepsAction::Show => S::Show,
                StepsAction::Add { title, after } => S::Add { title, after },
                StepsAction::Start { n } => S::Start(n),
                StepsAction::Done { n } => S::Done(n),
                StepsAction::Skip { n, why } => S::Skip { idx: n, why },
                StepsAction::Template { name, why } => S::Template { name, why },
                StepsAction::Split { n, titles } => S::Split { idx: n, titles },
            };
            commands::steps::steps(&c, cmd)
        }
        Cmd::Done { status } => commands::done::done(&c, &status),
        Cmd::Retro { file, .. } => commands::done::retro(&c, &file.expect("clap requires --file")),
        Cmd::Status => commands::status::status(&c),
        Cmd::Profiles => commands::status::profiles(&c),
        Cmd::Ensure {
            after_maintenance,
            wait,
        } => commands::setup::ensure_with(
            &c,
            &std::env::current_exe()?,
            &commands::setup::EnsureOpts {
                after_maintenance,
                wait: wait.map(std::time::Duration::from_secs),
            },
        ),
        Cmd::OpenBoard => commands::setup::open_board(&c, &std::env::current_exe()?),
        Cmd::Shutdown { maintenance } => commands::setup::shutdown(&c, maintenance),
        Cmd::InstallSkills {
            tenant: Some(tenant),
        } => commands::setup::install_skills(&c, &tenant),
        Cmd::InstallSkills { tenant: None } => commands::setup::install_skills_all(&c),
        Cmd::StartSous { tenant } => {
            let tenant = match tenant {
                Some(t) => t,
                None => {
                    let ws = std::env::var("HERDR_WORKSPACE_ID").map_err(|_| {
                        anyhow::anyhow!("pass --tenant (HERDR_WORKSPACE_ID is not set)")
                    })?;
                    commands::setup::tenant_for_workspace(&c, &ws)?
                }
            };
            commands::setup::start_sous(&c, &tenant)
        }
    }
}

/// The main thread's stack is 1 MB on Windows, too little for the parser of this many commands
/// in a debug build: everything runs on a thread with room.
const STACK: usize = 8 * 1024 * 1024;

fn main() {
    let work = std::thread::Builder::new()
        .name("main".into())
        .stack_size(STACK)
        .spawn(work)
        .expect("a thread to run on");
    // A panic has said its message there.
    if work.join().is_err() {
        std::process::exit(101);
    }
}

fn work() {
    let cli = Cli::parse();
    match run(cli.cmd) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{}", out.trim_end());
            }
        }
        Err(e) => {
            let code = e.downcast_ref::<ExitError>().map_or(1, |x| x.code);
            eprintln!("kitchen: {e:#}");
            std::process::exit(code);
        }
    }
}
