//! `kitchen ensure`, `kitchen start-sous`, `kitchen install-skills`.

use std::path::Path;

use super::{Ctx, pane_env};
use crate::ledger::{NewAgent, Role};

/// Workspace label of the chef and the bus.
pub const ORCHA: &str = "orcha";
/// Title the bus gives its own pane.
pub const BUS_TITLE: &str = "kitchen bus";
/// Marker line in skill files kitchen may overwrite.
pub const MANAGED: &str = "<!-- managed by kitchen -->";

pub const SKILLS: [(&str, &str); 4] = [
    (
        "kitchen-sous",
        include_str!("../../skills/kitchen-sous/SKILL.md"),
    ),
    (
        "kitchen-cook",
        include_str!("../../skills/kitchen-cook/SKILL.md"),
    ),
    (
        "kitchen-chef",
        include_str!("../../skills/kitchen-chef/SKILL.md"),
    ),
    (
        "kitchen-retro",
        include_str!("../../skills/kitchen-retro/SKILL.md"),
    ),
];

/// The command line that runs `exe` with `args` in the pane's shell.
pub fn shell_line(exe: &Path, args: &str) -> String {
    let exe = super::shell_quote(&exe.display().to_string());
    if cfg!(windows) {
        format!("& {exe} {args}")
    } else {
        format!("{exe} {args}")
    }
}

/// How long `ensure`, `open-board` and `start-sous` wait for each other.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Hold `<state>/ensure.lock`: `ensure` runs from the startup hook and from actions, and
/// `start-sous` from the board and the CLI; two at once would open two buses, two boards
/// or two sous.
fn ensure_lock(state_dir: &Path, wait: std::time::Duration) -> anyhow::Result<std::fs::File> {
    use fs4::fs_std::FileExt;
    std::fs::create_dir_all(state_dir)?;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state_dir.join("ensure.lock"))?;
    let deadline = std::time::Instant::now() + wait;
    while f.try_lock_exclusive().is_err() {
        if std::time::Instant::now() > deadline {
            anyhow::bail!("another `kitchen ensure` or `start-sous` is still running");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(f)
}

/// The board's pane, as recorded by the `ensure` that opened it.
pub fn board_pane(state_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(state_dir.join("board.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("pane_id")?.as_str().map(String::from)
}

fn orcha(
    ctx: &Ctx,
    snap: &crate::herdr::Snapshot,
    out: &mut Vec<String>,
) -> anyhow::Result<String> {
    Ok(match snap.workspace_by_label(ORCHA) {
        Some(w) => w.workspace_id.clone(),
        None => {
            out.push("created workspace orcha".to_string());
            ctx.api.workspace_create(ORCHA, &ctx.cfg.home)?
        }
    })
}

/// When the recorded board was opened (absent in records older than the board lock).
fn board_opened_at(state_dir: &Path) -> Option<chrono::DateTime<chrono::Utc>> {
    let text = std::fs::read_to_string(state_dir.join("board.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let at = v.get("opened_at")?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// Record the board `ensure` / `open-board` just opened.
pub fn record_board(
    state_dir: &Path,
    pane: &str,
    at: chrono::DateTime<chrono::Utc>,
) -> anyhow::Result<()> {
    let rec = serde_json::json!({"pane_id": pane, "opened_at": at.to_rfc3339()});
    std::fs::write(state_dir.join("board.json"), rec.to_string())?;
    Ok(())
}

fn board_lock_path(state_dir: &Path) -> std::path::PathBuf {
    state_dir.join("board.lock")
}

/// Taken by a running board for its whole life: how `ensure` tells a live board from the
/// bare shell Herdr restores in the board's tab after a restart (same pane id, no board).
/// `None` when another board holds it (a second board started by hand runs without it).
pub fn hold_board_lock(state_dir: &Path) -> Option<std::fs::File> {
    use fs4::fs_std::FileExt;
    std::fs::create_dir_all(state_dir).ok()?;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(board_lock_path(state_dir))
        .ok()?;
    f.try_lock_exclusive().ok().map(|()| f)
}

/// How long a just-opened board may take to start and take its lock.
const BOARD_GRACE: chrono::TimeDelta = chrono::TimeDelta::seconds(60);

/// Open the board tab (`kitchen tui`) in `orcha` unless the recorded board pane is alive: it
/// exists and a board holds the board lock (or it was opened moments ago). A recorded pane
/// with no board in it is closed first, if it is kitchen's (see `close_kitchen_panes`).
/// Returns the board pane and whether it was opened now.
fn board(
    ctx: &Ctx,
    exe: &Path,
    snap: &crate::herdr::Snapshot,
    ws: &str,
) -> anyhow::Result<(String, bool)> {
    if let Some(p) = board_pane(&ctx.state_dir)
        && let Some(pane) = snap.pane(&p)
    {
        let starting =
            board_opened_at(&ctx.state_dir).is_some_and(|at| chrono::Utc::now() - at < BOARD_GRACE);
        if starting || crate::bus::lock_held(&board_lock_path(&ctx.state_dir))? {
            return Ok((p, false));
        }
        if pane.agent_session.is_none() && ctx.ledger.agent_by_pane(&p)?.is_none() {
            ctx.api.close_pane(&p)?;
        }
    }
    let pane = ctx
        .api
        .tab_create(ws, "kitchen", &ctx.cfg.home, &pane_env(ctx, None))?;
    // The tab closes when the board quits, so a dead board is never "open" (and does not
    // keep kitchen.exe busy for a rebuild).
    ctx.api
        .send_text(&pane, &format!("{}; exit", shell_line(exe, "tui")))?;
    ctx.api.send_keys(&pane, &["enter"])?;
    record_board(&ctx.state_dir, &pane, chrono::Utc::now())?;
    Ok((pane, true))
}

/// Create the `orcha` workspace, a `bus` tab running `kitchen bus` and a `kitchen` tab
/// running the board, unless present.
pub fn ensure(ctx: &Ctx, exe: &Path) -> anyhow::Result<String> {
    ensure_with(ctx, exe, &EnsureOpts::default())
}

/// Options of `kitchen ensure`.
#[derive(Debug, Default, Clone)]
pub struct EnsureOpts {
    /// Pass the maintenance gate (the reload script, after the swap).
    pub after_maintenance: bool,
    /// Return only once the bus beats; then clear the maintenance marker.
    pub wait: Option<std::time::Duration>,
}

/// Refuse while a reload is swapping the exe.
fn maintenance_gate(ctx: &Ctx) -> anyhow::Result<()> {
    if let Some(at) = crate::maintenance::since(&ctx.state_dir) {
        anyhow::bail!(
            "kitchen is being reloaded (maintenance since {}); try again shortly",
            at.to_rfc3339()
        );
    }
    Ok(())
}

fn read_beat(state_dir: &Path) -> Option<chrono::DateTime<chrono::Utc>> {
    let text = std::fs::read_to_string(state_dir.join("bus.heartbeat")).ok()?;
    chrono::DateTime::parse_from_rfc3339(text.trim())
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// Wait until the bus beats after `t0` (it beats on every subscribe and every tick) and holds
/// its lock: a beat alone may come from a bus that exited since.
fn wait_for_beat(
    state_dir: &Path,
    t0: chrono::DateTime<chrono::Utc>,
    wait: std::time::Duration,
) -> anyhow::Result<()> {
    let deadline = std::time::Instant::now() + wait;
    let lock = state_dir.join("bus.lock");
    loop {
        if read_beat(state_dir).is_some_and(|b| b > t0) && crate::bus::lock_held(&lock)? {
            return Ok(());
        }
        if std::time::Instant::now() > deadline {
            anyhow::bail!(
                "bus did not come up in {} s; see its tab",
                wait.as_secs_f32().ceil()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(100).min(wait));
    }
}

pub fn ensure_with(ctx: &Ctx, exe: &Path, o: &EnsureOpts) -> anyhow::Result<String> {
    let _guard = ensure_lock(&ctx.state_dir, LOCK_WAIT)?;
    // Under the lock: a `shutdown` that set the marker while we waited wins.
    if !o.after_maintenance {
        maintenance_gate(ctx)?;
    }
    let snap = ctx.api.snapshot()?;
    let mut out = vec![];
    let ws = orcha(ctx, &snap, &mut out)?;
    // A live bus holds its lock; a pane title or tab label can outlive a crashed bus.
    let t0 = chrono::Utc::now();
    let bus_running = crate::bus::lock_held(&ctx.state_dir.join("bus.lock"))?;
    if bus_running {
        out.push("bus already running".into());
    } else {
        // The pane a bus once ran in and left (Herdr restores the tab as a bare shell after a
        // restart): close it, if it is kitchen's. One `ensure` launched whose bus has not
        // started yet stays.
        if let Some(r) = crate::bus::recorded(&ctx.state_dir)
            && r.started
            && snap
                .pane(&r.pane_id)
                .is_some_and(|p| p.agent_session.is_none())
            && ctx.ledger.agent_by_pane(&r.pane_id)?.is_none()
        {
            ctx.api.close_pane(&r.pane_id)?;
            out.push(format!("closed dead bus tab {}", r.pane_id));
        }
        let pane = ctx
            .api
            .tab_create(&ws, "bus", &ctx.cfg.home, &pane_env(ctx, None))?;
        // Recorded before launch: a `shutdown` before the bus takes its lock still finds it.
        crate::bus::record_launch(&ctx.state_dir, &pane)?;
        ctx.api.send_text(&pane, &shell_line(exe, "bus"))?;
        ctx.api.send_keys(&pane, &["enter"])?;
        out.push(format!("started bus in {pane}"));
    }
    let (pane, opened) = board(ctx, exe, &snap, &ws)?;
    out.push(if opened {
        format!("opened board in {pane}")
    } else {
        "board already open".into()
    });
    out.extend(rename_agent_tabs(ctx, &snap)?);
    drop(_guard);
    if let Some(wait) = o.wait {
        wait_for_beat(&ctx.state_dir, t0, wait)?;
        out.push("bus is up".into());
    }
    if o.after_maintenance {
        crate::maintenance::clear(&ctx.state_dir)?;
    }
    Ok(out.join("; "))
}

/// Bring the tabs of live sous and cooks to `<name>@<tenant>` (spec 2026-11-30 agent names):
/// tabs opened before the rule, or renamed by hand. A refused rename is reported, never fatal.
fn rename_agent_tabs(ctx: &Ctx, snap: &crate::herdr::Snapshot) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for a in ctx.ledger.pane_agents()? {
        let (Some(tenant), true) = (&a.tenant, matches!(a.role, Role::Sous | Role::Cook)) else {
            continue;
        };
        let Some(p) = snap.panes.iter().find(|p| p.pane_id == a.pane_id) else {
            continue;
        };
        // A sous is `sous-<tenant>` in the ledger; its tab is `sous@<tenant>` as `start_sous` opens it.
        let name = if a.role == Role::Sous {
            "sous"
        } else {
            a.name.as_str()
        };
        let want = super::agent_tab(name, tenant);
        let old = snap
            .tabs
            .iter()
            .find(|t| t.tab_id == p.tab_id)
            .map(|t| t.label.clone())
            .unwrap_or_default();
        if old == want {
            continue;
        }
        match ctx.api.tab_rename(&p.tab_id, &want) {
            Ok(()) => out.push(format!("renamed {old} → {want}")),
            Err(e) => out.push(format!("could not rename {}: {e:#}", p.tab_id)),
        }
    }
    Ok(out)
}

/// How long `shutdown` waits for the bus process to release its lock.
pub const SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// `kitchen shutdown [--maintenance]`: close the recorded board and bus panes (only those, and
/// never an agent's pane), then wait for the bus to exit. With `maintenance`, first leave the
/// marker that keeps `ensure` and `open-board` from restarting the old exe; a refusal before
/// anything was closed lifts it again.
pub fn shutdown(ctx: &Ctx, maintenance: bool) -> anyhow::Result<String> {
    shutdown_within(ctx, maintenance, SHUTDOWN_WAIT)
}

pub fn shutdown_within(
    ctx: &Ctx,
    maintenance: bool,
    wait: std::time::Duration,
) -> anyhow::Result<String> {
    ctx.require_human_or_chef()?;
    if maintenance {
        crate::maintenance::set(&ctx.state_dir)?;
    }
    let mut closed = vec![];
    let res = close_kitchen_panes(ctx, wait, &mut closed);
    if res.is_err() && maintenance && closed.is_empty() {
        let _ = crate::maintenance::clear(&ctx.state_dir);
    }
    res?;
    Ok(if closed.is_empty() {
        "nothing running".into()
    } else {
        closed.join("; ")
    })
}

fn close_kitchen_panes(
    ctx: &Ctx,
    wait: std::time::Duration,
    closed: &mut Vec<String>,
) -> anyhow::Result<()> {
    // An `ensure` already under way finishes first; later ones see the marker.
    let _guard = ensure_lock(&ctx.state_dir, LOCK_WAIT)?;
    let snap = ctx.api.snapshot()?;
    // A recorded pane is kitchen's only if it still exists, no kitchen agent owns it, and no
    // agent session runs in it (a stale id may now belong to someone's Claude).
    let ours = |p: &str| -> anyhow::Result<bool> {
        Ok(snap.pane(p).is_some_and(|x| x.agent_session.is_none())
            && ctx.ledger.agent_by_pane(p)?.is_none())
    };
    let lock = ctx.state_dir.join("bus.lock");
    let bus_running = crate::bus::lock_held(&lock)?;
    let bus = match crate::bus::recorded(&ctx.state_dir) {
        Some(r) if ours(&r.pane_id)? => Some(r),
        _ => None,
    };
    if bus_running && bus.is_none() {
        anyhow::bail!("bus pane unknown; close the bus tab by hand");
    }
    if let Some(p) = board_pane(&ctx.state_dir)
        && ours(&p)?
    {
        ctx.api.close_pane(&p)?;
        closed.push(format!("closed board {p}"));
    }
    // A running bus, or one `ensure` launched that has not taken its lock yet.
    if let Some(b) = bus
        && (bus_running || !b.started)
    {
        ctx.api.close_pane(&b.pane_id)?;
        closed.push(format!("closed bus {}", b.pane_id));
        let deadline = std::time::Instant::now() + wait;
        while crate::bus::lock_held(&lock)? {
            if std::time::Instant::now() > deadline {
                anyhow::bail!("bus still holds {} after {wait:?}", lock.display());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    Ok(())
}

/// `kitchen open-board`: focus the board, opening it first if needed.
pub fn open_board(ctx: &Ctx, exe: &Path) -> anyhow::Result<String> {
    let _guard = ensure_lock(&ctx.state_dir, LOCK_WAIT)?;
    maintenance_gate(ctx)?;
    let snap = ctx.api.snapshot()?;
    let mut out = vec![];
    let ws = orcha(ctx, &snap, &mut out)?;
    let (pane, opened) = board(ctx, exe, &snap, &ws)?;
    ctx.api.focus_pane(&pane)?;
    Ok(if opened {
        format!("opened the board in {pane}")
    } else {
        format!("focused the board ({pane})")
    })
}

/// Tenant whose workspace label matches Herdr workspace `workspace_id`
/// (plugin actions receive `HERDR_WORKSPACE_ID`).
pub fn tenant_for_workspace(ctx: &Ctx, workspace_id: &str) -> anyhow::Result<String> {
    let snap = ctx.api.snapshot()?;
    let label = snap
        .workspaces
        .iter()
        .find(|w| w.workspace_id == workspace_id)
        .map(|w| w.label.clone())
        .ok_or_else(|| anyhow::anyhow!("workspace {workspace_id} not found"))?;
    ctx.cfg
        .tenants
        .iter()
        .find(|t| t.workspace == label)
        .map(|t| t.id.clone())
        .ok_or_else(|| anyhow::anyhow!("workspace '{label}' is not a kitchen tenant"))
}

/// The tenant's Herdr workspace id, created (in the tenant root) when missing.
pub fn ensure_workspace(ctx: &Ctx, t: &crate::config::Tenant) -> anyhow::Result<String> {
    let snap = ctx.api.snapshot()?;
    Ok(match snap.workspace_by_label(&t.workspace) {
        Some(w) => w.workspace_id.clone(),
        None => ctx.api.workspace_create(&t.workspace, &t.root)?,
    })
}

/// Open the tenant workspace (creating it if needed), launch the agent with
/// `/kitchen-sous` and register the pane as the tenant's sous.
pub fn start_sous(ctx: &Ctx, tenant: &str) -> anyhow::Result<String> {
    start_sous_within(ctx, tenant, LOCK_WAIT)
}

fn start_sous_within(ctx: &Ctx, tenant: &str, wait: std::time::Duration) -> anyhow::Result<String> {
    let _guard = ensure_lock(&ctx.state_dir, wait)?;
    let t = ctx.cfg.tenant(tenant)?;
    if let Some(s) = ctx.ledger.sous_of(&t.id)? {
        return Ok(format!("sous #{} already running in {}", s.id, s.pane_id));
    }
    let r = ctx.cfg.resolve(Role::Sous, Some(t))?;
    let adapter = crate::agent::kind(&r.kind);
    let tab = super::agent_tab("sous", &t.id);
    let opening = crate::agent::role_opening(adapter, &ctx.state_dir, Role::Sous, Some(&t.id))?;
    let cmd = adapter.line(
        ctx,
        &crate::agent::Launch {
            role: Role::Sous,
            tenant: Some(t),
            cmd: &r.cmd,
            name: &tab,
            dir: &t.root,
            model: r.model.as_deref(),
            effort: r.effort.as_deref(),
            resume: None,
            first: Some(&opening),
        },
    )?;
    let ws = ensure_workspace(ctx, t)?;
    let pane = ctx
        .api
        .tab_create(&ws, &tab, &t.root, &pane_env(ctx, Some(&t.id)))?;
    ctx.api.send_text(&pane, &cmd)?;
    ctx.api.send_keys(&pane, &["enter"])?;
    let id = ctx.ledger.register_agent(NewAgent {
        tenant: Some(t.id.clone()),
        role: Some(Role::Sous),
        pane_id: pane.clone(),
        name: format!("sous-{}", t.id),
        kind: Some(r.kind.clone()),
        ..Default::default()
    })?;
    Ok(format!("sous #{id} started for {} in {pane}", t.id))
}

/// Open a `chef` tab in `orcha` (in the kitchen home), launch the agent with `/kitchen-chef`
/// and register the pane as the chef. Installs the kitchen skills into the home first.
pub fn start_chef(ctx: &Ctx) -> anyhow::Result<String> {
    start_chef_with(ctx, None, "you")
}

/// Write to the chef: a running chef just gets the message; otherwise it is started (or
/// resumed) first, the message going in as its first turn.
pub fn chef_say(ctx: &Ctx, text: &str) -> anyhow::Result<String> {
    chef_say_as(ctx, text, &ctx.sender()?)
}

/// `chef_say` signed by `sender` on every path (running, resumed, freshly started): the
/// bus delivers chef jobs as `kitchen`.
pub fn chef_say_as(ctx: &Ctx, text: &str, sender: &str) -> anyhow::Result<String> {
    if text.trim().is_empty() {
        anyhow::bail!("empty message");
    }
    if let Some(c) = ctx.ledger.chef()?
        && super::agent::asleep(ctx, &c)? == Some(false)
    {
        ctx.prompt(&c, sender, text)?;
        return Ok(format!("sent to {}", c.name));
    }
    start_chef_with(ctx, Some(text), sender)
}

/// The chef behaves like a Herdr agent across restarts:
/// - running → left alone;
/// - its pane is there but Claude is not → its own session is resumed in that pane;
/// - its pane is gone → a new tab continues the last chef session;
/// - there never was one → a fresh chef with the `/kitchen-chef` skill.
///
/// Only the fresh start sends anything to the model on its own; `first`, if given, becomes the
/// first turn (with the skill for a fresh chef, as a prompt for a resumed one), logged as
/// written by `sender`.
fn start_chef_with(ctx: &Ctx, first: Option<&str>, sender: &str) -> anyhow::Result<String> {
    let snap = ctx.api.snapshot()?;
    let mut session = None;
    if let Some(c) = ctx.ledger.chef()? {
        // A session the chef's agent cannot continue counts as none: it starts anew with its role.
        let resumable = c
            .session_id
            .clone()
            .filter(|_| crate::agent::of(&c).resumes());
        match (snap.pane(&c.pane_id).map(|p| p.agent.is_some()), resumable) {
            (Some(true), _) => {
                if let Some(t) = first {
                    ctx.prompt(&c, sender, t)?;
                }
                return Ok(format!("chef #{} already running in {}", c.id, c.pane_id));
            }
            (Some(false), Some(s)) => {
                super::agent::run_in(
                    ctx,
                    &c.pane_id,
                    &super::agent::launch_line(ctx, &c, Some(&s), None)?,
                )?;
                ctx.ledger.set_state(c.id, "unknown")?;
                say_after_resume(ctx, &c, first, sender)?;
                return Ok(format!(
                    "chef #{} resumed in {} (session {s})",
                    c.id, c.pane_id
                ));
            }
            (Some(false), None) => {
                let opening = chef_opening(ctx, crate::agent::of(&c), first)?;
                super::agent::run_in(
                    ctx,
                    &c.pane_id,
                    &super::agent::launch_line(ctx, &c, None, opening.as_deref())?,
                )?;
                if let Some(t) = first {
                    super::log_prompt(ctx.ledger, c.id, sender, t)?;
                }
                return Ok(format!("chef #{} started in {}", c.id, c.pane_id));
            }
            (None, s) => {
                ctx.ledger.close_agent(c.id, "pane_closed")?;
                session = s;
            }
        }
    }
    let session = match session {
        Some(s) => Some(s),
        None => ctx.ledger.last_session(Role::Chef)?,
    };
    std::fs::create_dir_all(&ctx.cfg.home)?;
    // Before the tab: a failure here leaves no tab behind.
    let r = ctx.cfg.resolve(Role::Chef, None)?;
    if r.kind == "claude" {
        install_home(ctx)?;
    }
    let adapter = crate::agent::kind(&r.kind);
    let session = session.filter(|_| adapter.resumes());
    let opening = if session.is_none() {
        chef_opening(ctx, adapter, first)?
    } else {
        None
    };
    let line = adapter.line(
        ctx,
        &crate::agent::Launch {
            role: Role::Chef,
            tenant: None,
            cmd: &r.cmd,
            name: "chef",
            dir: &ctx.cfg.home,
            model: r.model.as_deref(),
            effort: r.effort.as_deref(),
            resume: session.as_deref(),
            first: opening.as_deref(),
        },
    )?;
    let ws = match snap.workspace_by_label(ORCHA) {
        Some(w) => w.workspace_id.clone(),
        None => ctx.api.workspace_create(ORCHA, &ctx.cfg.home)?,
    };
    let pane = ctx
        .api
        .tab_create(&ws, "chef", &ctx.cfg.home, &pane_env(ctx, None))?;
    super::agent::run_in(ctx, &pane, &line)?;
    let id = ctx.ledger.register_agent(NewAgent {
        role: Some(Role::Chef),
        pane_id: pane.clone(),
        session_id: session.clone(),
        name: "chef".into(),
        kind: Some(r.kind.clone()),
        ..Default::default()
    })?;
    match session {
        Some(s) => {
            if let Some(c) = ctx.ledger.agent(id)? {
                say_after_resume(ctx, &c, first, sender)?;
            }
            Ok(format!("chef #{id} resumed in {pane} (session {s})"))
        }
        None => {
            if let Some(t) = first {
                super::log_prompt(ctx.ledger, id, sender, t)?;
            }
            Ok(format!("chef #{id} started in {pane}"))
        }
    }
}

/// A fresh chef's first prompt: its role prompt, with the human's first request if there is
/// one (then the skill acts on it instead of greeting).
fn chef_opening(
    ctx: &Ctx,
    adapter: &dyn crate::agent::AgentKind,
    first: Option<&str>,
) -> anyhow::Result<Option<String>> {
    Ok(Some(match (adapter.role_prompt(Role::Chef), first) {
        (Some(skill), Some(t)) => format!("{skill} {t}"),
        (Some(skill), None) => skill.to_string(),
        // No skill: the role file, then the human's request.
        (None, t) => {
            let read = crate::agent::role_opening(adapter, &ctx.state_dir, Role::Chef, None)?;
            t.map_or(read.clone(), |t| format!("{read}\n\n{t}"))
        }
    }))
}

/// Once a resumed chef is up, give it the first message.
fn say_after_resume(
    ctx: &Ctx,
    chef: &crate::ledger::Agent,
    first: Option<&str>,
    sender: &str,
) -> anyhow::Result<()> {
    if let Some(t) = first {
        crate::herdr::wait_agent_ready(
            ctx.api,
            &chef.pane_id,
            super::agent::WAKE_WAIT,
            std::time::Duration::from_millis(500),
        )?;
        ctx.api.agent_prompt(&chef.pane_id, t)?;
        super::log_prompt(ctx.ledger, chef.id, sender, t)?;
    }
    Ok(())
}

/// Copy the generic skills into `<root>/.claude/skills/`, never over unmanaged files.
/// For a tenant this also installs kitchen's Claude Code hooks (commis rows).
pub fn install_skills(ctx: &Ctx, tenant: &str) -> anyhow::Result<String> {
    let t = ctx.cfg.tenant(tenant)?;
    // Skills and hooks are Claude Code's: only where a role of the tenant runs Claude (by the
    // config, or a live agent started before a change of it).
    let by_config = [Role::Sous, Role::Cook].into_iter().any(|r| {
        ctx.cfg
            .resolve(r, Some(t))
            .is_ok_and(|r| r.kind == "claude")
    });
    let live = ctx
        .ledger
        .live_agents()?
        .into_iter()
        .any(|a| a.tenant.as_deref() == Some(&t.id) && a.kind == "claude");
    if !by_config && !live {
        return Ok("skipped: no Claude role".into());
    }
    let (mut out, changed) = install_skills_into(&t.root)?;
    if changed.contains(&"kitchen-sous") {
        reread(ctx, ctx.ledger.sous_of(&t.id)?, "kitchen-sous", &t.root)?;
    }
    if let Some(exe) = kitchen_exe(ctx) {
        out.push_str("; ");
        out.push_str(&super::hooks::install(&t.root, &exe)?);
    }
    Ok(out)
}

/// The chef's skills and hooks, in the kitchen home. The hooks act only on the session
/// registered as the chef, whatever else runs there.
fn install_home(ctx: &Ctx) -> anyhow::Result<String> {
    let (mut out, changed) = install_skills_into(&ctx.cfg.home)?;
    if changed.contains(&"kitchen-chef") {
        reread(ctx, ctx.ledger.chef()?, "kitchen-chef", &ctx.cfg.home)?;
    }
    if let Some(exe) = kitchen_exe(ctx) {
        out.push_str("; ");
        out.push_str(&super::hooks::install(&ctx.cfg.home, &exe)?);
    }
    Ok(out)
}

/// `kitchen install-skills` without `--tenant`: the chef's home when it runs Claude, and every
/// tenant in `kitchen.toml`, one line each (`T: …`). A tenant that fails does not stop the rest; the command fails at the end.
pub fn install_skills_all(ctx: &Ctx) -> anyhow::Result<String> {
    let mut lines = vec![];
    let mut failed = vec![];
    for t in &ctx.cfg.tenants {
        match install_skills(ctx, &t.id) {
            Ok(out) => lines.push(format!("{}: {out}", t.id)),
            Err(e) => {
                lines.push(format!("{}: error: {e:#}", t.id));
                failed.push(t.id.as_str());
            }
        }
    }
    if lines.is_empty() {
        anyhow::bail!("no tenants in kitchen.toml");
    }
    let live = ctx.ledger.chef()?.is_some_and(|c| c.kind == "claude");
    let by_config = ctx
        .cfg
        .resolve(Role::Chef, None)
        .is_ok_and(|r| r.kind == "claude");
    if live || by_config {
        match install_home(ctx) {
            Ok(out) => lines.insert(0, format!("chef: {out}")),
            Err(e) => {
                lines.insert(0, format!("chef: error: {e:#}"));
                failed.push("chef");
            }
        }
    }
    if !failed.is_empty() {
        anyhow::bail!("{}\nfailed: {}", lines.join("\n"), failed.join(", "));
    }
    Ok(lines.join("\n"))
}

/// `kitchen install-hooks --tenant <id>`.
pub fn install_hooks(ctx: &Ctx, tenant: &str) -> anyhow::Result<String> {
    let t = ctx.cfg.tenant(tenant)?;
    let exe =
        kitchen_exe(ctx).ok_or_else(|| anyhow::anyhow!("cannot locate the kitchen binary"))?;
    super::hooks::install(&t.root, &exe)
}

fn kitchen_exe(ctx: &Ctx) -> Option<std::path::PathBuf> {
    let dir = ctx.exe_dir.as_ref()?;
    Some(dir.join(if cfg!(windows) {
        "kitchen.exe"
    } else {
        "kitchen"
    }))
}

/// A running agent keeps the copy of its skill it read at its start: tell it to read the new one.
fn reread(
    ctx: &Ctx,
    agent: Option<crate::ledger::Agent>,
    skill: &str,
    root: &Path,
) -> anyhow::Result<()> {
    let Some(a) = agent.filter(|a| a.kind == "claude") else {
        return Ok(());
    };
    let path = root.join(".claude/skills").join(skill).join("SKILL.md");
    let text = format!(
        "Kitchen was updated and your `{skill}` skill changed; you still follow the copy you read at \
         your start. Read `{}` in full now and follow it from here on, instead of the old one. \
         Do not repeat its start steps, and write nothing to the human about this.",
        path.display().to_string().replace('\\', "/")
    );
    // Queued: the bus sends it once the pane is in no dialog.
    ctx.ledger.queue_prompt(a.id, "kitchen", &text)?;
    Ok(())
}

/// What was done, in words, and the skills whose earlier copy differed.
fn install_skills_into(root: &Path) -> anyhow::Result<(String, Vec<&'static str>)> {
    let mut out = vec![];
    let mut changed = vec![];
    for (name, body) in SKILLS {
        let path = root
            .join(".claude")
            .join("skills")
            .join(name)
            .join("SKILL.md");
        let text = crate::agent::render_for(body, "claude");
        if let Ok(existing) = std::fs::read_to_string(&path) {
            if !existing.contains(MANAGED) {
                out.push(format!("skipped {name} (not managed by kitchen)"));
                continue;
            }
            // The tenant's git may have changed the line ends.
            if existing.replace('\r', "") != text.replace('\r', "") {
                changed.push(name);
            }
        }
        std::fs::create_dir_all(path.parent().expect("skill dir"))?;
        std::fs::write(&path, text)?;
        out.push(format!("installed {name}"));
    }
    Ok((out.join("; "), changed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::herdr::HerdrApi;

    #[test]
    fn ensure_is_idempotent() {
        let k = Kit::new();
        let exe = Path::new("C:/bin/kitchen.exe");
        ensure(&k.ctx(None), exe).unwrap();
        // The bus started by the first run now holds its lock.
        let _lock = crate::bus::acquire_lock(&k.ctx(None).state_dir.join("bus.lock")).unwrap();
        ensure(&k.ctx(None), exe).unwrap();
        assert_eq!(
            k.api.count("workspace_create orcha"),
            1,
            "{:#?}",
            k.api.calls()
        );
        assert_eq!(bus_tabs(&k), 1);
        assert_eq!(board_tabs(&k), 1);
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(launch.contains("kitchen.exe' bus"), "{launch}");
    }

    fn tabs(k: &Kit, label: &str) -> usize {
        k.api
            .calls()
            .iter()
            .filter(|c| c.starts_with("tab_create") && c.split(' ').nth(2) == Some(label))
            .count()
    }

    fn bus_tabs(k: &Kit) -> usize {
        tabs(k, "bus")
    }

    fn board_tabs(k: &Kit) -> usize {
        tabs(k, "kitchen")
    }

    #[test]
    fn shell_line_quotes_a_dollar() {
        let line = shell_line(Path::new("C:/a$b/kitchen.exe"), "bus");
        assert!(line.contains("'C:/a$b/kitchen.exe' bus"), "{line}");
    }

    /// `ensure` with no bus running: returns the bus pane and the board pane.
    fn kitchen_up(k: &Kit) -> (String, String) {
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        let snap = k.api.snapshot.borrow().clone();
        let bus_tab = snap
            .tabs
            .iter()
            .find(|t| t.label == "bus")
            .unwrap()
            .tab_id
            .clone();
        let bus = snap
            .panes
            .iter()
            .find(|p| p.tab_id == bus_tab)
            .unwrap()
            .pane_id
            .clone();
        (bus, board_pane(&k.ctx(None).state_dir).unwrap())
    }

    fn lock_for(k: &Kit, ms: u64) {
        let lock = crate::bus::acquire_lock(&k.ctx(None).state_dir.join("bus.lock")).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            drop(lock);
        });
    }

    const QUICK: std::time::Duration = std::time::Duration::from_secs(3);

    #[test]
    fn shutdown_closes_only_the_recorded_panes() {
        let k = Kit::new();
        let (bus, board) = kitchen_up(&k);
        let state = k.ctx(None).state_dir;
        crate::bus::record_pane(&state, Some(&bus)).unwrap();
        // The author split the bus tab with a shell of their own.
        k.api
            .add_pane("neighbour", "w1", crate::herdr::AgentStatus::Unknown);
        let tab = k.api.snapshot().unwrap().pane(&bus).unwrap().tab_id.clone();
        k.api.snapshot.borrow_mut().panes.last_mut().unwrap().tab_id = tab;
        lock_for(&k, 100);
        let out = shutdown_within(&k.ctx(None), false, QUICK).unwrap();
        assert!(
            out.contains(&format!("closed board {board}"))
                && out.contains(&format!("closed bus {bus}")),
            "{out}"
        );
        let snap = k.api.snapshot().unwrap();
        assert!(snap.pane(&bus).is_none() && snap.pane(&board).is_none());
        assert!(
            snap.pane("neighbour").is_some(),
            "the split neighbour survives"
        );
        assert_eq!(k.api.count("close_tab"), 0);
        assert!(
            !crate::bus::lock_held(&state.join("bus.lock")).unwrap(),
            "waited for the bus to exit"
        );
    }

    #[test]
    fn shutdown_never_closes_an_agent_pane() {
        let k = Kit::new();
        k.agent(Role::Cook, "cook1");
        let state = k.ctx(None).state_dir;
        // A stale record: the pane id now belongs to a cook.
        crate::bus::record_pane(&state, Some("cook1")).unwrap();
        let _lock = crate::bus::acquire_lock(&state.join("bus.lock")).unwrap();
        let err = shutdown_within(&k.ctx(None), false, QUICK).unwrap_err();
        assert!(err.to_string().contains("bus pane unknown"), "{err}");
        assert_eq!(k.api.count("close_pane"), 0);
        assert!(k.api.snapshot().unwrap().pane("cook1").is_some());
    }

    #[test]
    fn shutdown_never_closes_a_pane_with_an_agent_session() {
        let k = Kit::new();
        let (bus, board) = kitchen_up(&k);
        let state = k.ctx(None).state_dir;
        crate::bus::record_pane(&state, Some(&bus)).unwrap();
        // A stale board record whose pane id now runs someone's Claude (not a kitchen agent).
        k.api.set_session(&board, "id", "s-1");
        lock_for(&k, 100);
        let out = shutdown_within(&k.ctx(None), false, QUICK).unwrap();
        assert!(!out.contains("closed board"), "{out}");
        assert!(k.api.snapshot().unwrap().pane(&board).is_some());
    }

    #[test]
    fn shutdown_closes_a_bus_that_is_still_starting() {
        let k = Kit::new();
        // `ensure` sent the command, but the bus has not taken its lock yet.
        let (bus, _) = kitchen_up(&k);
        let out = shutdown_within(&k.ctx(None), false, QUICK).unwrap();
        assert!(out.contains(&format!("closed bus {bus}")), "{out}");
    }

    #[test]
    fn shutdown_leaves_a_dead_bus_record_alone() {
        let k = Kit::new();
        let (bus, _) = kitchen_up(&k);
        // The bus started (recorded its pid) and later exited: its pane is a plain shell now.
        crate::bus::record_pane(&k.ctx(None).state_dir, Some(&bus)).unwrap();
        let out = shutdown_within(&k.ctx(None), false, QUICK).unwrap();
        assert!(!out.contains("closed bus"), "{out}");
    }

    #[test]
    fn shutdown_lifts_its_marker_when_it_refuses() {
        let k = Kit::new();
        let state = k.ctx(None).state_dir;
        let _lock = crate::bus::acquire_lock(&state.join("bus.lock")).unwrap();
        assert!(shutdown_within(&k.ctx(None), true, QUICK).is_err());
        assert!(
            !crate::maintenance::active(&state),
            "nothing was closed: no maintenance"
        );
    }

    #[test]
    fn ensure_checks_the_gate_under_the_lock() {
        let k = Kit::new();
        let state = k.ctx(None).state_dir;
        let held = ensure_lock(&state, std::time::Duration::from_secs(1)).unwrap();
        let s = state.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            crate::maintenance::set(&s).unwrap();
            drop(held);
        });
        // Passes the gate before the marker exists, then waits for the lock.
        let err = ensure(&k.ctx(None), Path::new("kitchen")).unwrap_err();
        t.join().unwrap();
        assert!(err.to_string().contains("being reloaded"), "{err}");
        assert_eq!(k.api.count("tab_create"), 0);
    }

    #[test]
    fn ensure_wait_needs_a_new_beat_from_a_running_bus() {
        let k = Kit::new();
        let state = k.ctx(None).state_dir;
        let _lock = crate::bus::acquire_lock(&state.join("bus.lock")).unwrap();
        crate::bus::beat(&state.join("bus.lock"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        let o = EnsureOpts {
            after_maintenance: true,
            wait: Some(std::time::Duration::from_millis(300)),
        };
        let err = ensure_with(&k.ctx(None), Path::new("kitchen"), &o).unwrap_err();
        assert!(err.to_string().contains("did not come up"), "{err}");
    }

    #[test]
    fn ensure_wait_needs_the_bus_to_hold_its_lock() {
        let k = Kit::new();
        let state = k.ctx(None).state_dir;
        let lock = state.join("bus.lock");
        // A beat arrives, but no bus holds the lock (it beat and died).
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            crate::bus::beat(&lock);
        });
        let o = EnsureOpts {
            after_maintenance: true,
            wait: Some(std::time::Duration::from_millis(400)),
        };
        let err = ensure_with(&k.ctx(None), Path::new("kitchen"), &o).unwrap_err();
        assert!(err.to_string().contains("did not come up"), "{err}");
    }

    #[test]
    fn shutdown_with_maintenance_sets_the_marker() {
        let k = Kit::new();
        let state = k.ctx(None).state_dir;
        let out = shutdown_within(&k.ctx(None), true, QUICK).unwrap();
        assert_eq!(out, "nothing running");
        assert!(crate::maintenance::active(&state));
    }

    #[test]
    fn shutdown_refuses_an_unrecorded_running_bus() {
        let k = Kit::new();
        let (_bus, board) = kitchen_up(&k);
        // A bus started by an exe that wrote no `bus.json`.
        std::fs::remove_file(k.ctx(None).state_dir.join("bus.json")).unwrap();
        let _lock = crate::bus::acquire_lock(&k.ctx(None).state_dir.join("bus.lock")).unwrap();
        let err = shutdown_within(&k.ctx(None), false, QUICK).unwrap_err();
        assert!(
            err.to_string().contains("close the bus tab by hand"),
            "{err}"
        );
        assert_eq!(
            k.api.count("close_pane"),
            0,
            "nothing closed, not even the board"
        );
        assert!(k.api.snapshot().unwrap().pane(&board).is_some());
    }

    #[test]
    fn shutdown_from_a_cook_is_refused() {
        let k = Kit::new();
        k.agent(Role::Cook, "cook1");
        let err = shutdown_within(&k.ctx(Some("cook1")), true, QUICK).unwrap_err();
        assert!(err.to_string().contains("only the human"), "{err}");
        assert!(!crate::maintenance::active(&k.ctx(None).state_dir));
    }

    #[test]
    fn shutdown_fails_when_the_bus_does_not_exit() {
        let k = Kit::new();
        let (bus, _) = kitchen_up(&k);
        let state = k.ctx(None).state_dir;
        crate::bus::record_pane(&state, Some(&bus)).unwrap();
        let _lock = crate::bus::acquire_lock(&state.join("bus.lock")).unwrap();
        let err = shutdown_within(&k.ctx(None), false, std::time::Duration::from_millis(200))
            .unwrap_err();
        assert!(err.to_string().contains("still holds"), "{err}");
    }

    #[test]
    fn ensure_refuses_during_maintenance() {
        let k = Kit::new();
        crate::maintenance::set(&k.ctx(None).state_dir).unwrap();
        let err = ensure(&k.ctx(None), Path::new("kitchen")).unwrap_err();
        assert!(err.to_string().contains("being reloaded"), "{err}");
        assert_eq!(k.api.count("tab_create"), 0);
    }

    #[test]
    fn open_board_refuses_during_maintenance() {
        let k = Kit::new();
        crate::maintenance::set(&k.ctx(None).state_dir).unwrap();
        let err = open_board(&k.ctx(None), Path::new("kitchen")).unwrap_err();
        assert!(err.to_string().contains("being reloaded"), "{err}");
        assert_eq!(k.api.count("tab_create"), 0);
    }

    #[test]
    fn ensure_after_maintenance_starts_and_clears_the_marker() {
        let k = Kit::new();
        let state = k.ctx(None).state_dir;
        crate::maintenance::set(&state).unwrap();
        let lock = state.join("bus.lock");
        // The new bus: takes its lock, then beats.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let _held = crate::bus::acquire_lock(&lock).unwrap();
            crate::bus::beat(&lock);
            std::thread::sleep(std::time::Duration::from_secs(3));
        });
        let o = EnsureOpts {
            after_maintenance: true,
            wait: Some(std::time::Duration::from_secs(2)),
        };
        let out = ensure_with(&k.ctx(None), Path::new("kitchen"), &o).unwrap();
        assert!(out.contains("started bus"), "{out}");
        assert!(!crate::maintenance::active(&state));
    }

    #[test]
    fn ensure_wait_ignores_an_old_heartbeat() {
        let k = Kit::new();
        let state = k.ctx(None).state_dir;
        crate::maintenance::set(&state).unwrap();
        crate::bus::beat(&state.join("bus.lock"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        let o = EnsureOpts {
            after_maintenance: true,
            wait: Some(std::time::Duration::from_millis(300)),
        };
        let err = ensure_with(&k.ctx(None), Path::new("kitchen"), &o).unwrap_err();
        assert!(err.to_string().contains("did not come up"), "{err}");
        assert!(crate::maintenance::active(&state), "the marker stays");
    }

    #[test]
    fn start_sous_waits_for_a_concurrent_start() {
        let k = Kit::new();
        let state = k.ctx(None).state_dir;
        let _held = ensure_lock(&state, std::time::Duration::from_secs(1)).unwrap();
        let err = start_sous_within(&k.ctx(None), "t", std::time::Duration::from_millis(100))
            .unwrap_err();
        assert!(err.to_string().contains("still running"), "{err}");
        assert_eq!(k.api.count("tab_create"), 0);
    }

    /// A live sous (`ps`) and cook `security` (`p1`) of tenant `t`, their tabs labelled `labels`.
    fn agents_with_tabs(k: &Kit, labels: [&str; 2]) {
        k.agent(Role::Sous, "ps");
        k.api.add_pane("p1", "w1", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Cook),
                pane_id: "p1".into(),
                name: "security".into(),
                task_id: Some("T-1".into()),
                ..Default::default()
            })
            .unwrap();
        for (pane, label) in [("ps", labels[0]), ("p1", labels[1])] {
            k.api
                .snapshot
                .borrow_mut()
                .tabs
                .push(crate::herdr::TabInfo {
                    tab_id: format!("tab-{pane}"),
                    workspace_id: "w1".into(),
                    label: label.into(),
                });
        }
    }

    fn renames(k: &Kit) -> Vec<String> {
        k.api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("tab_rename"))
            .collect()
    }

    #[test]
    fn ensure_renames_live_sous_and_cook_tabs() {
        let k = Kit::new();
        agents_with_tabs(&k, ["sous", "security"]);
        let out = ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert_eq!(
            renames(&k),
            ["tab_rename tab-ps sous@t", "tab_rename tab-p1 security@t"]
        );
        assert!(out.contains("renamed sous → sous@t"), "{out}");
    }

    #[test]
    fn ensure_leaves_right_tabs_alone() {
        let k = Kit::new();
        agents_with_tabs(&k, ["sous@t", "security@t"]);
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert!(renames(&k).is_empty(), "{:?}", renames(&k));
    }

    #[test]
    fn ensure_skips_gone_panes_and_the_chef() {
        let k = Kit::new();
        agents_with_tabs(&k, ["sous@t", "security"]);
        k.api.remove_pane("p1");
        k.agent(Role::Chef, "pc");
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert!(renames(&k).is_empty(), "{:?}", renames(&k));
    }

    #[test]
    fn ensure_survives_a_refused_rename() {
        let k = Kit::new();
        agents_with_tabs(&k, ["sous", "security"]);
        k.api.fail.borrow_mut().insert("tab_rename");
        let out = ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert!(
            out.contains("could not rename") && out.contains("started bus"),
            "{out}"
        );
    }

    #[test]
    fn ensure_opens_board_once_and_records_it() {
        let k = Kit::new();
        let exe = Path::new("C:/bin/kitchen.exe");
        ensure(&k.ctx(None), exe).unwrap();
        ensure(&k.ctx(None), exe).unwrap();
        assert_eq!(board_tabs(&k), 1, "{:#?}", k.api.calls());
        // `; exit`: quitting the board closes its tab, so open-board never focuses a bare shell.
        let launch = k
            .api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("send_text"))
            .find(|c| c.ends_with(" tui; exit"));
        assert!(launch.is_some(), "{:#?}", k.api.calls());
        let rec = std::fs::read_to_string(k.ctx(None).state_dir.join("board.json")).unwrap();
        assert!(rec.contains("\"pane_id\""), "{rec}");
    }

    #[test]
    fn ensure_reopens_board_if_pane_gone() {
        let k = Kit::new();
        let exe = Path::new("kitchen");
        ensure(&k.ctx(None), exe).unwrap();
        let board = board_pane(&k.ctx(None).state_dir).unwrap();
        k.api.remove_pane(&board);
        ensure(&k.ctx(None), exe).unwrap();
        assert_eq!(board_tabs(&k), 2);
        assert_ne!(board_pane(&k.ctx(None).state_dir).unwrap(), board);
    }

    /// Pretend the recorded board was opened long ago (past the start-up grace).
    fn age_board(k: &Kit) -> String {
        let state = k.ctx(None).state_dir;
        let pane = board_pane(&state).unwrap();
        record_board(
            &state,
            &pane,
            chrono::Utc::now() - chrono::Duration::minutes(10),
        )
        .unwrap();
        pane
    }

    #[test]
    fn ensure_replaces_a_restored_board_shell() {
        // Herdr restored the board's tab after a restart: the pane id is back, but it runs a
        // bare shell, so no board holds the board lock.
        let k = Kit::new();
        let exe = Path::new("kitchen");
        ensure(&k.ctx(None), exe).unwrap();
        let old = age_board(&k);
        let out = ensure(&k.ctx(None), exe).unwrap();
        assert!(out.contains("opened board"), "{out}");
        assert_eq!(board_tabs(&k), 2);
        assert!(
            k.api.calls().contains(&format!("close_pane {old}")),
            "{:#?}",
            k.api.calls()
        );
        assert_ne!(board_pane(&k.ctx(None).state_dir).unwrap(), old);
    }

    #[test]
    fn open_board_replaces_a_restored_board_shell() {
        let k = Kit::new();
        let exe = Path::new("kitchen");
        open_board(&k.ctx(None), exe).unwrap();
        age_board(&k);
        let out = open_board(&k.ctx(None), exe).unwrap();
        assert!(out.contains("opened"), "{out}");
        assert_eq!(board_tabs(&k), 2);
    }

    #[test]
    fn a_board_holding_its_lock_stays() {
        let k = Kit::new();
        let exe = Path::new("kitchen");
        ensure(&k.ctx(None), exe).unwrap();
        let pane = age_board(&k);
        let _lock = hold_board_lock(&k.ctx(None).state_dir).expect("lock free");
        let out = ensure(&k.ctx(None), exe).unwrap();
        assert!(out.contains("board already open"), "{out}");
        assert_eq!(board_tabs(&k), 1);
        assert!(!k.api.calls().contains(&format!("close_pane {pane}")));
    }

    #[test]
    fn a_stale_board_record_never_closes_an_agent() {
        // The recorded id now belongs to a kitchen agent: open a new board, close nothing.
        let k = Kit::new();
        let exe = Path::new("kitchen");
        ensure(&k.ctx(None), exe).unwrap();
        let pane = age_board(&k);
        k.agent(Role::Cook, &pane);
        ensure(&k.ctx(None), exe).unwrap();
        assert_eq!(board_tabs(&k), 2);
        assert!(
            !k.api.calls().contains(&format!("close_pane {pane}")),
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn manual_tui_does_not_block_board() {
        let k = Kit::new();
        // A TUI someone started by hand in another pane leaves no board record.
        k.api
            .add_pane("manual", "w1", crate::herdr::AgentStatus::Unknown);
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert_eq!(board_tabs(&k), 1);
    }

    #[test]
    fn open_board_focuses_existing() {
        let k = Kit::new();
        let exe = Path::new("kitchen");
        let out = open_board(&k.ctx(None), exe).unwrap();
        assert!(out.contains("opened"), "{out}");
        let board = board_pane(&k.ctx(None).state_dir).unwrap();
        let out = open_board(&k.ctx(None), exe).unwrap();
        assert!(out.contains("focused"), "{out}");
        assert_eq!(board_tabs(&k), 1);
        assert!(k.api.calls().contains(&format!("focus_pane {board}")));
    }

    #[test]
    fn ensure_trusts_the_bus_lock_not_a_pane_title() {
        let k = Kit::new();
        k.api.add_workspace("wo", ORCHA);
        k.api
            .add_pane("pb", "wo", crate::herdr::AgentStatus::Unknown);
        k.api.snapshot.borrow_mut().panes.last_mut().unwrap().title = Some(BUS_TITLE.into());
        // A pane titled "kitchen bus" but no lock held: the bus is dead → restart it.
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert_eq!(bus_tabs(&k), 1);
        // With the lock held by a live bus nothing new is started.
        let _lock = crate::bus::acquire_lock(&k.ctx(None).state_dir.join("bus.lock")).unwrap();
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert_eq!(bus_tabs(&k), 1);
        assert_eq!(k.api.count("workspace_create"), 0);
    }

    #[test]
    fn ensure_closes_the_dead_bus_tab() {
        // Herdr restored the old bus's tab as a bare shell: the bus once ran there (pid in
        // bus.json), no bus holds the lock.
        let k = Kit::new();
        k.api.add_workspace("wo", ORCHA);
        k.api
            .add_pane("pb", "wo", crate::herdr::AgentStatus::Unknown);
        crate::bus::record_pane(&k.ctx(None).state_dir, Some("pb")).unwrap();
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert!(
            k.api.calls().contains(&"close_pane pb".to_string()),
            "{:#?}",
            k.api.calls()
        );
        assert_eq!(bus_tabs(&k), 1);
    }

    #[test]
    fn ensure_leaves_a_bus_that_is_still_starting() {
        // Launched by an earlier ensure, its bus has not taken the lock yet.
        let k = Kit::new();
        k.api.add_workspace("wo", ORCHA);
        k.api
            .add_pane("pb", "wo", crate::herdr::AgentStatus::Unknown);
        crate::bus::record_launch(&k.ctx(None).state_dir, "pb").unwrap();
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert!(
            !k.api.calls().contains(&"close_pane pb".to_string()),
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn a_dead_bus_record_never_closes_an_agent() {
        let k = Kit::new();
        k.agent(Role::Cook, "pa");
        crate::bus::record_pane(&k.ctx(None).state_dir, Some("pa")).unwrap();
        ensure(&k.ctx(None), Path::new("kitchen")).unwrap();
        assert!(
            !k.api.calls().contains(&"close_pane pa".to_string()),
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn start_sous_opens_tab_launches_skill_and_registers() {
        let k = Kit::new();
        let out = start_sous(&k.ctx(None), "t").unwrap();
        assert!(out.contains("sous"), "{out}");
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("tab_create w1 sous@t ")),
            "{:#?}",
            k.api.calls()
        );
        assert_eq!(crate::commands::agent_tab("sous", "acme"), "sous@acme");
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains("claude --settings '")
                && launch.ends_with(".json' --name 'sous@t' \"/kitchen-sous\""),
            "{launch}"
        );
        let sous = k.ledger.sous_of("t").unwrap().unwrap();
        // A second start is refused while the sous lives.
        let again = start_sous(&k.ctx(None), "t").unwrap();
        assert!(again.contains("already running"), "{again}");
        assert_eq!(k.api.count("tab_create"), 1);
        assert_eq!(k.ledger.sous_of("t").unwrap().unwrap().id, sous.id);
    }

    #[test]
    fn the_chefs_home_gets_the_stop_hook() {
        let k = Kit::new();
        let mut c = k.ctx(None);
        c.exe_dir = Some(k.dir.path().join("kitchen-bin"));
        let file = k.cfg.home.join(".claude/settings.local.json");
        for install in [install_skills_all, start_chef] {
            install(&c).unwrap();
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(text.contains(" hook stop"), "{text}");
            std::fs::remove_file(&file).unwrap();
        }
    }

    #[test]
    fn start_chef_opens_orcha_tab_installs_skills_and_registers() {
        let k = Kit::new();
        let out = start_chef(&k.ctx(None)).unwrap();
        assert!(out.contains("chef"), "{out}");
        assert_eq!(
            k.api.count("workspace_create orcha"),
            1,
            "{:#?}",
            k.api.calls()
        );
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("tab_create") && c.contains(" chef "))
        );
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains("claude --settings '")
                && launch.ends_with(".json' --name 'chef' \"/kitchen-chef\""),
            "{launch}"
        );
        assert!(
            k.cfg
                .home
                .join(".claude/skills/kitchen-chef/SKILL.md")
                .exists()
        );
        let chef = k.ledger.chef().unwrap().unwrap();
        let again = start_chef(&k.ctx(None)).unwrap();
        assert!(again.contains("already running"), "{again}");
        assert_eq!(k.api.count("tab_create"), 1);
        assert_eq!(k.ledger.chef().unwrap().unwrap().id, chef.id);
    }

    #[test]
    fn start_chef_resumes_an_asleep_chef_in_its_own_pane() {
        let k = Kit::new();
        start_chef(&k.ctx(None)).unwrap();
        let chef = k.ledger.chef().unwrap().unwrap();
        k.ledger.set_session(chef.id, "s-chef").unwrap();
        k.api.set_agent(&chef.pane_id, None);
        let out = start_chef(&k.ctx(None)).unwrap();
        assert!(out.contains("resumed"), "{out}");
        assert_eq!(k.api.count("tab_create"), 1, "same pane, no new tab");
        let last = k
            .api
            .calls()
            .into_iter()
            .rfind(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            last.contains("--resume 's-chef'") && !last.contains("/kitchen-chef"),
            "{last}"
        );
        assert!(last.contains("claude --settings '"), "{last}");
    }

    #[test]
    fn a_plain_chef_with_a_session_starts_anew_with_its_role() {
        // Herdr may report a session for any agent; kitchen cannot resume one without an
        // adapter, so the chef starts again with its role, in its pane or in a new tab.
        let mut k = Kit::new();
        k.cfg.defaults.agent = Some("opencode".into());
        k.cfg.defaults.agent_cmd = Some(vec!["opencode".into()]);
        start_chef(&k.ctx(None)).unwrap();
        let chef = k.ledger.chef().unwrap().unwrap();
        k.ledger.set_session(chef.id, "s-chef").unwrap();
        k.api.set_agent(&chef.pane_id, None);
        start_chef(&k.ctx(None)).unwrap();
        let last = k
            .api
            .calls()
            .into_iter()
            .rfind(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            last.contains("opencode") && last.contains("Read ") && last.contains("chef.md"),
            "{last}"
        );

        k.api.remove_pane(&chef.pane_id);
        start_chef(&k.ctx(None)).unwrap();
        let last = k
            .api
            .calls()
            .into_iter()
            .rfind(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            last.contains("Read ") && last.contains("chef.md"),
            "a new tab too: {last}"
        );
    }

    #[test]
    fn start_chef_after_its_pane_closed_continues_the_last_session_in_a_new_tab() {
        let k = Kit::new();
        start_chef(&k.ctx(None)).unwrap();
        let old = k.ledger.chef().unwrap().unwrap();
        k.ledger.set_session(old.id, "s-chef").unwrap();
        k.api.remove_pane(&old.pane_id);
        start_chef(&k.ctx(None)).unwrap();
        let new = k.ledger.chef().unwrap().unwrap();
        assert_ne!(new.id, old.id);
        assert_eq!(
            new.session_id.as_deref(),
            Some("s-chef"),
            "the same conversation goes on"
        );
        assert!(k.ledger.agent(old.id).unwrap().unwrap().closed_at.is_some());
        let last = k
            .api
            .calls()
            .into_iter()
            .rfind(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            last.contains("--resume 's-chef'") && last.contains("claude --settings '"),
            "{last}"
        );
    }

    #[test]
    fn a_sous_settings_failure_opens_no_tab() {
        let k = Kit::new();
        let state = k.dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("agent-settings"), "not a dir").unwrap();
        assert!(start_sous(&k.ctx(None), "t").is_err());
        assert_eq!(k.api.count("tab_create"), 0, "{:#?}", k.api.calls());
        assert!(k.ledger.sous_of("t").unwrap().is_none());
    }

    #[test]
    fn writing_to_the_chef_starts_it_with_the_message_when_there_is_none() {
        let k = Kit::new();
        chef_say(&k.ctx(None), "raise the sous for t").unwrap();
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains("claude --settings '")
                && launch.ends_with(".json' --name 'chef' '/kitchen-chef raise the sous for t'"),
            "{launch}"
        );
        // A running chef just gets the message.
        let chef = k.ledger.chef().unwrap().unwrap();
        chef_say(&k.ctx(None), "status?").unwrap();
        assert!(
            k.api
                .calls()
                .contains(&format!("agent_prompt {} status?", chef.pane_id))
        );
        assert_eq!(k.api.count("tab_create"), 1);
    }

    #[test]
    fn tenant_resolves_from_current_workspace() {
        let k = Kit::new();
        assert_eq!(tenant_for_workspace(&k.ctx(None), "w1").unwrap(), "t");
        assert!(tenant_for_workspace(&k.ctx(None), "w-other").is_err());
    }

    #[test]
    fn start_sous_creates_missing_workspace() {
        let k = Kit::new();
        k.api.snapshot.borrow_mut().workspaces.clear();
        start_sous(&k.ctx(None), "t").unwrap();
        assert_eq!(k.api.count("workspace_create ws-t"), 1);
    }

    #[test]
    fn a_plain_sous_starts_with_its_role_file() {
        let mut k = Kit::new();
        k.cfg.tenants[0].agent = Some("codex".into());
        start_sous(&k.ctx(None), "t").unwrap();
        let file = k
            .ctx(None)
            .state_dir
            .join("roles")
            .join("t")
            .join("sous.md");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("kitchen ask")
                && !text.contains("AskUserQuestion")
                && !text.starts_with("---"),
            "{text}"
        );
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains(" codex ") && launch.contains("Read ") && launch.contains("sous.md"),
            "{launch}"
        );
        assert!(!launch.contains("/kitchen-sous"), "{launch}");
    }

    #[test]
    fn install_skills_skips_a_tenant_without_a_claude_role() {
        let mut k = Kit::new();
        k.cfg.tenants[0].agent = Some("codex".into());
        let out = install_skills(&k.ctx(None), "t").unwrap();
        assert_eq!(out, "skipped: no Claude role");
        assert!(!k.cfg.tenants[0].root.join(".claude").exists());
        // A Claude cook under a Codex sous needs them.
        k.cfg.tenants[0].cook = Some(crate::config::RoleCfg {
            agent: Some("claude".into()),
            ..Default::default()
        });
        let out = install_skills(&k.ctx(None), "t").unwrap();
        assert!(out.contains("installed kitchen-cook"), "{out}");
    }

    #[test]
    fn install_skills_preserves_unmanaged() {
        let k = Kit::new();
        let root = &k.cfg.tenants[0].root;
        let custom = root.join(".claude/skills/kitchen-cook/SKILL.md");
        std::fs::create_dir_all(custom.parent().unwrap()).unwrap();
        std::fs::write(&custom, "my own cook skill").unwrap();
        let out = install_skills(&k.ctx(None), "t").unwrap();
        assert_eq!(
            std::fs::read_to_string(&custom).unwrap(),
            "my own cook skill"
        );
        assert!(out.contains("skipped kitchen-cook"), "{out}");
        let sous =
            std::fs::read_to_string(root.join(".claude/skills/kitchen-sous/SKILL.md")).unwrap();
        assert!(sous.contains(MANAGED));
        // Managed files are refreshed on the next run.
        std::fs::write(
            root.join(".claude/skills/kitchen-sous/SKILL.md"),
            format!("{MANAGED}\nold"),
        )
        .unwrap();
        install_skills(&k.ctx(None), "t").unwrap();
        let sous =
            std::fs::read_to_string(root.join(".claude/skills/kitchen-sous/SKILL.md")).unwrap();
        assert!(sous.contains("# Kitchen sous"));
    }

    #[test]
    fn a_running_sous_is_told_of_a_changed_skill() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let path = k.cfg.tenants[0]
            .root
            .join(".claude/skills/kitchen-sous/SKILL.md");
        let queued = || k.ledger.queued_prompts(Some(sous)).unwrap();
        install_skills(&k.ctx(None), "t").unwrap();
        assert!(queued().is_empty(), "the first install changes nothing");
        let crlf = std::fs::read_to_string(&path)
            .unwrap()
            .replace('\r', "")
            .replace('\n', "\r\n");
        std::fs::write(&path, crlf).unwrap();
        install_skills(&k.ctx(None), "t").unwrap();
        assert!(queued().is_empty(), "the same text");
        std::fs::write(&path, format!("{MANAGED}\nold")).unwrap();
        install_skills(&k.ctx(None), "t").unwrap();
        install_skills(&k.ctx(None), "t").unwrap();
        let q = queued();
        assert_eq!(q.len(), 1);
        assert!(q[0].text.contains("kitchen-sous/SKILL.md"), "{}", q[0].text);
    }

    #[test]
    fn install_skills_without_a_tenant_installs_into_every_tenant() {
        let mut k = Kit::new();
        let mut second = k.cfg.tenants[0].clone();
        second.id = "u".into();
        second.root = k.cfg.tenants[0].root.parent().unwrap().join("u-root");
        std::fs::create_dir_all(&second.root).unwrap();
        k.cfg.tenants.push(second);
        let out = install_skills_all(&k.ctx(None)).unwrap();
        for t in &k.cfg.tenants {
            assert!(
                t.root.join(".claude/skills/kitchen-sous/SKILL.md").exists(),
                "{}",
                t.id
            );
            assert!(
                out.lines()
                    .any(|l| l.starts_with(&format!("{}: installed kitchen-sous", t.id))),
                "{out}"
            );
        }
    }

    #[test]
    fn tenants_get_the_generic_retro_skill() {
        let k = Kit::new();
        let root = &k.cfg.tenants[0].root;
        install_skills(&k.ctx(None), "t").unwrap();
        let retro =
            std::fs::read_to_string(root.join(".claude/skills/kitchen-retro/SKILL.md")).unwrap();
        assert!(
            retro.contains(MANAGED) && retro.contains("Only this tenant's docs"),
            "{retro}"
        );
    }
}
