//! Acting on one agent from the board or the CLI: `kitchen message`, `kitchen nudge-retro`.

use super::Ctx;
use crate::agent::PaneCommand;
use crate::ledger::{Agent, Role};

/// A live agent, with the tenant guard: a tenant's agent may act only within its tenant.
pub(crate) fn load_agent(ctx: &Ctx, id: i64) -> anyhow::Result<Agent> {
    let a = ctx
        .ledger
        .agent(id)?
        .filter(|a| a.closed_at.is_none())
        .ok_or_else(|| anyhow::anyhow!("no live agent #{id}"))?;
    if let Some(caller) = ctx.caller()?
        && caller.role != Role::Chef
        && caller.tenant != a.tenant
    {
        anyhow::bail!(
            "agent #{id} belongs to tenant {}; not yours",
            a.tenant.as_deref().unwrap_or("-")
        );
    }
    Ok(a)
}

/// How long a woken agent gets to start before a message is sent to it.
pub const WAKE_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// The line that starts `a` again in its pane, through its own kind (the ledger's: the session
/// is that agent's whatever the config says now): the config's command, model and effort when
/// the config still runs that kind for its role, else the kind's default command; the agent
/// settings for the directory its pane is in.
pub(crate) fn launch_line(
    ctx: &Ctx,
    a: &Agent,
    resume: Option<&str>,
    first: Option<&str>,
) -> anyhow::Result<String> {
    let tenant = a.tenant.as_deref().and_then(|t| ctx.cfg.tenant(t).ok());
    let pane_cwd = ctx
        .api
        .snapshot()?
        .pane(&a.pane_id)
        .and_then(|p| p.cwd.clone())
        .map(std::path::PathBuf::from);
    let dir =
        pane_cwd.unwrap_or_else(|| tenant.map_or_else(|| ctx.cfg.home.clone(), |t| t.root.clone()));
    let tenant = if a.role == Role::Chef { None } else { tenant };
    let r = ctx
        .cfg
        .resolve(a.role, tenant)
        .ok()
        .filter(|r| r.kind == a.kind);
    let cmd = match &r {
        Some(r) => [r.cmd.clone(), profile(ctx, a)?.0].concat(),
        None => crate::agent::default_cmd(&a.kind).ok_or_else(|| {
            anyhow::anyhow!(
                "{} runs {}, which the config no longer names a command for",
                a.name,
                a.kind
            )
        })?,
    };
    let Some(name) = super::session_name(a) else {
        anyhow::bail!("{} has no session of its own", a.name);
    };
    crate::agent::of(a).line(
        ctx,
        &crate::agent::Launch {
            role: a.role,
            tenant,
            cmd: &cmd,
            name: &name,
            dir: &dir,
            model: r.as_ref().and_then(|r| r.model.as_deref()),
            effort: r.as_ref().and_then(|r| r.effort.as_deref()),
            resume,
            first,
        },
    )
}

/// The arguments of the profile `a` was hired with, and what to say when the config no longer has
/// that profile (the cook then starts as `full`).
fn profile(ctx: &Ctx, a: &Agent) -> anyhow::Result<(Vec<String>, String)> {
    let Some(name) = ctx.ledger.profile_of(a.id)? else {
        return Ok(Default::default());
    };
    let found = a
        .tenant
        .as_deref()
        .and_then(|t| ctx.cfg.tenant(t).ok())
        .and_then(|t| ctx.cfg.profiles(t).remove(&name))
        .filter(|p| p.agent == a.kind);
    Ok(match found {
        Some(p) => (p.args, String::new()),
        None => (
            vec![],
            format!("; as full: the config has no profile {name} for it now"),
        ),
    })
}

/// `Some(true)` when the agent's pane is there but the agent is not running in it (it exited,
/// or Herdr restored the pane without resuming it); `None` when the pane is gone.
pub(crate) fn asleep(ctx: &Ctx, a: &Agent) -> anyhow::Result<Option<bool>> {
    Ok(ctx
        .api
        .snapshot()?
        .pane(&a.pane_id)
        .map(|p| p.agent.is_none()))
}

/// Type a launch line into `pane` and run it.
pub(crate) fn run_in(ctx: &Ctx, pane: &str, line: &str) -> anyhow::Result<()> {
    ctx.api.send_text(pane, line)?;
    ctx.api.send_keys(pane, &["enter"])
}

/// `kitchen wake`: an asleep agent continues its own session in its own pane, as Herdr
/// resumes agents on restore. Nothing is sent to the model until someone writes to it.
pub fn wake(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    let a = load_agent(ctx, id)?;
    // An agent kitchen cannot resume starts anew with its role.
    if !crate::agent::of(&a).resumes() {
        return match asleep(ctx, &a)? {
            None => anyhow::bail!("{}'s pane is gone", a.name),
            Some(false) => Ok(format!("{} is already awake", a.name)),
            Some(true) => {
                let first = fresh_opening(ctx, &a)?;
                run_in(ctx, &a.pane_id, &launch_line(ctx, &a, None, Some(&first))?)?;
                ctx.ledger.set_state(id, "unknown")?;
                ctx.ledger
                    .log_event("woke", &serde_json::json!({"agent": id, "fresh": true}))?;
                Ok(format!("started {} anew (no session to resume)", a.name))
            }
        };
    }
    let Some(session) = a.session_id.clone() else {
        anyhow::bail!("{} has no session to resume yet", a.name);
    };
    match asleep(ctx, &a)? {
        None => anyhow::bail!("{}'s pane is gone", a.name),
        Some(false) => Ok(format!("{} is already awake", a.name)),
        Some(true) => {
            run_in(
                ctx,
                &a.pane_id,
                &launch_line(ctx, &a, Some(&session), None)?,
            )?;
            ctx.ledger.set_state(id, "unknown")?;
            ctx.ledger.log_event(
                "woke",
                &serde_json::json!({"agent": id, "session": session}),
            )?;
            let note = profile(ctx, &a)?.1;
            Ok(format!("woke {} (session {session}){note}", a.name))
        }
    }
}

/// The first prompt of an agent started anew: a cook's newest brief (it carries the cook's
/// role), the chef's or a sous's role file.
fn fresh_opening(ctx: &Ctx, a: &Agent) -> anyhow::Result<String> {
    if a.role == Role::Cook {
        // The brief this cook was last given (hire or handoff), from its own prompt log: a
        // file named after the id may be another agent's (ids are reused after a failed
        // launch) or another tenant's.
        let briefs = ctx.state_dir.join("briefs");
        let brief = ctx
            .ledger
            .prompts_to(a.id)?
            .into_iter()
            .rev()
            .filter_map(|(_, t)| {
                t.strip_prefix("Read ")?
                    .strip_suffix(" and follow it.")
                    .map(std::path::PathBuf::from)
            })
            .find(|p| p.starts_with(&briefs) && p.is_file())
            .ok_or_else(|| anyhow::anyhow!("{} has no brief to start from", a.name))?;
        return Ok(format!("Read {} and follow it.", brief.display()));
    }
    let tenant = if a.role == Role::Chef {
        None
    } else {
        a.tenant.as_deref()
    };
    crate::agent::role_opening(crate::agent::of(a), &ctx.state_dir, a.role, tenant)
}

/// Whom `kitchen message <to>` names: an agent's id, or `sous`, the live sous of the calling
/// agent's tenant (a cook does not know its id).
pub fn recipient(ctx: &Ctx, to: &str) -> anyhow::Result<i64> {
    if to != "sous" {
        return to
            .parse()
            .map_err(|_| anyhow::anyhow!("{to}: give an agent's id, or `sous`"));
    }
    let tenant = ctx
        .caller()?
        .filter(|a| a.role == Role::Cook)
        .and_then(|a| a.tenant)
        .ok_or_else(|| anyhow::anyhow!("`message sous` is for a cook, run in its pane"))?;
    let sous = ctx.ledger.sous_of(&tenant)?;
    Ok(sous
        .ok_or_else(|| anyhow::anyhow!("tenant {tenant} has no live sous; ask the human instead"))?
        .id)
}

pub fn message(ctx: &Ctx, id: i64, text: &str) -> anyhow::Result<String> {
    let a = load_agent(ctx, id)?;
    if a.role == Role::Commis {
        anyhow::bail!("a commis has no pane; message its cook");
    }
    if text.trim().is_empty() {
        anyhow::bail!("empty message");
    }
    Ok(match ctx.prompt_or_queue(&a, &ctx.sender()?, text)? {
        super::Delivery::Sent => format!("sent to {}", a.name),
        super::Delivery::Queued => {
            format!(
                "queued for {}: it waits on a dialog; kitchen sends it once that is answered",
                a.name
            )
        }
    })
}

/// Stop a cook: close its tab, cancel an unfinished task, close its questions and commis.
/// Refuses a tab shared with other panes (Herdr closes whole tabs).
pub fn stop(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    let a = load_agent(ctx, id)?;
    if a.role != Role::Cook {
        anyhow::bail!(
            "only cooks are stopped from kitchen; {} is a {}, close it in Herdr",
            a.name,
            a.role.as_str()
        );
    }
    let snap = ctx.api.snapshot()?;
    let tab = snap.pane(&a.pane_id).map(|p| p.tab_id.clone());
    if let Some(tab) = &tab {
        let n = snap.panes.iter().filter(|p| &p.tab_id == tab).count();
        if n > 1 {
            anyhow::bail!(
                "{}'s tab has {n} panes; close the cook's pane in Herdr",
                a.name
            );
        }
    }
    // Intent first: if this process dies after closing the tab, the bus's pane-closed
    // handling finishes the same end state.
    ctx.ledger
        .log_event("stop_requested", &serde_json::json!({"agent": id}))?;
    ctx.ledger.set_state(id, "stopping")?;
    if let Some(tab) = &tab {
        ctx.api.close_tab(tab)?;
    }
    ctx.ledger.immediate(|l| {
        l.cancel_open_task(id)?;
        l.close_open_questions(id, "stopped")?;
        l.close_children(id, "stopped")?;
        l.close_agent(id, "stopped")
    })?;
    // The bus never sees this close (the row is closed before the pane event arrives).
    crate::bus::slot_freed(ctx.api, ctx.ledger, a.tenant.as_deref().unwrap_or_default());
    Ok(format!("stopped {}", a.name))
}

/// Close a done cook's tab and row without a word to anyone: its task already ended, so no
/// task, question or slot changes. `Ok(false)`: its tab holds other panes, so it stays.
pub(crate) fn retire(
    api: &dyn crate::herdr::HerdrApi,
    ledger: &crate::ledger::Ledger,
    a: &Agent,
    reason: &str,
) -> anyhow::Result<bool> {
    let snap = api.snapshot()?;
    let tab = snap.pane(&a.pane_id).map(|p| p.tab_id.clone());
    if let Some(tab) = &tab {
        if snap.panes.iter().filter(|p| &p.tab_id == tab).count() > 1 {
            return Ok(false);
        }
        api.close_tab(tab)?;
    }
    ledger.immediate(|l| {
        l.close_children(a.id, reason)?;
        l.close_agent(a.id, reason)
    })?;
    Ok(true)
}

/// A live agent with a pane whose Claude rests (idle or done): a slash command typed into a
/// working pane would cut its turn short, a dialog takes no prompt, a bare shell would run it.
fn resting(ctx: &Ctx, id: i64) -> anyhow::Result<Agent> {
    use crate::herdr::AgentStatus;
    let a = load_agent(ctx, id)?;
    if a.role == Role::Commis {
        anyhow::bail!("a commis has no pane of its own; act on its cook");
    }
    let snap = ctx.api.snapshot()?;
    let Some(p) = snap.pane(&a.pane_id) else {
        anyhow::bail!("{}'s pane is gone", a.name);
    };
    if p.agent.is_none() {
        anyhow::bail!(
            "{} is not running in {}'s pane; write to it to wake it first",
            a.kind,
            a.name
        );
    }
    match p.agent_status {
        AgentStatus::Idle | AgentStatus::Done => Ok(a),
        AgentStatus::Blocked => anyhow::bail!("{} is waiting on a dialog: answer it first", a.name),
        _ => anyhow::bail!("{} is at work: try once it rests", a.name),
    }
}

/// `C` on the board: `/compact` for a resting agent (chef, sous or cook).
pub fn compact(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    let a = resting(ctx, id)?;
    let Some(cmd) = crate::agent::of(&a).command(&PaneCommand::Compact) else {
        anyhow::bail!("compact is not supported by {}", a.kind);
    };
    ctx.prompt(&a, &ctx.sender()?, &cmd)?;
    ctx.ledger
        .log_event("compact_requested", &serde_json::json!({"agent": id}))?;
    Ok(format!(
        "{cmd} sent to {}: the agent summarises its context",
        a.name
    ))
}

/// How long `/clear` gets before the role prompt is typed.
pub const CLEAR_SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);

/// `R` on the board: a fresh context for the chef or a sous: its clear command (`/clear`,
/// Codex's `/new`), then its role (the kitchen skill or the role file).
/// The bus picks up the new session from Herdr (and renames it as its tab).
pub fn restart(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    restart_with(ctx, id, CLEAR_SETTLE)
}

pub(crate) fn restart_with(
    ctx: &Ctx,
    id: i64,
    settle: std::time::Duration,
) -> anyhow::Result<String> {
    let row = load_agent(ctx, id)?;
    if !matches!(row.role, Role::Chef | Role::Sous) {
        anyhow::bail!("only the chef and a sous are restarted; compact a cook instead");
    }
    let kind = crate::agent::of(&row);
    let Some(clear) = kind.command(&PaneCommand::Clear) else {
        anyhow::bail!("restart is not supported by {}", row.kind);
    };
    let a = resting(ctx, id)?;
    let tenant = a.tenant.as_deref().filter(|_| a.role != Role::Chef);
    let opening = crate::agent::role_opening(kind, &ctx.state_dir, a.role, tenant)?;
    let from = ctx.sender()?;
    ctx.prompt(&a, &from, &clear)?;
    let settled = || {
        std::thread::sleep(settle);
        crate::herdr::wait_agent_ready(
            ctx.api,
            &a.pane_id,
            std::time::Duration::from_secs(30),
            std::time::Duration::from_millis(250),
        )
    };
    settled()?;
    // The key goes only to the menu itself: without one it would land in the prompt.
    let screen = ctx
        .api
        .read_visible(&a.pane_id, crate::bus::CAPTURE_LINES)?;
    if let Some(key) = kind.clear_menu(&screen) {
        ctx.api.send_keys(&a.pane_id, &[key])?;
        settled()?;
    }
    ctx.prompt(&a, &from, &opening)?;
    ctx.ledger.log_event(
        "restart_requested",
        &serde_json::json!({"agent": id, "skill": opening}),
    )?;
    Ok(format!("restarted {}: {clear}, then {opening}", a.name))
}

pub const RETRO_NUDGE: &str = "Write your retro now: follow the project's own retro skill if it has one, \
     else the `kitchen-retro` skill; fill the template from `kitchen retro --template` and record it \
     with `kitchen retro --file <path>`.";

pub fn nudge_retro(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    let a = load_agent(ctx, id)?;
    if a.role != Role::Cook {
        anyhow::bail!("only cooks write retros");
    }
    ctx.prompt(&a, "kitchen", RETRO_NUDGE)?;
    Ok(format!("asked {} for a retro", a.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::{NewAgent, Role};

    fn commis(k: &Kit, cook: i64) -> i64 {
        k.ledger
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Commis),
                parent_id: Some(cook),
                pane_id: "commis:p1:a1".into(),
                name: "explore".into(),
                ..Default::default()
            })
            .unwrap()
    }

    #[test]
    fn an_empty_message_is_refused() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        assert!(
            format!("{}", message(&k.ctx(None), cook, " ").unwrap_err()).contains("empty message")
        );
        assert_eq!(k.api.count("agent_prompt"), 0);
    }

    #[test]
    fn message_prompts_the_agent_pane() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        message(&k.ctx(None), cook, "check the staging logs too").unwrap();
        assert!(
            k.api
                .calls()
                .contains(&"agent_prompt p1 check the staging logs too".to_string())
        );
    }

    #[test]
    fn a_message_to_an_agent_in_a_dialog_is_queued_not_lost() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.api.set_status("p1", crate::herdr::AgentStatus::Blocked);
        let out = message(&k.ctx(None), cook, "after the dialog").unwrap();
        assert!(out.contains("queued"), "{out}");
        assert_eq!(k.api.count("agent_prompt"), 0, "no prompt into a dialog");
        // A second one waits behind it, even once the dialog is gone.
        k.api.set_status("p1", crate::herdr::AgentStatus::Idle);
        message(&k.ctx(None), cook, "and this").unwrap();
        let q: Vec<_> = k
            .ledger
            .queued_prompts(Some(cook))
            .unwrap()
            .into_iter()
            .map(|q| q.text)
            .collect();
        assert_eq!(q, ["after the dialog", "and this"]);
        assert_eq!(k.api.count("agent_prompt"), 0);
    }

    #[test]
    fn a_message_refused_as_blocked_is_queued() {
        // The pane went into a dialog between the snapshot and the prompt.
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let mut late = k.api.snapshot.borrow().clone();
        k.api.set_status("p1", crate::herdr::AgentStatus::Blocked);
        late.panes
            .iter_mut()
            .for_each(|p| p.agent_status = crate::herdr::AgentStatus::Idle);
        k.api.snapshot_script.borrow_mut().push_back(late);
        let out = message(&k.ctx(None), cook, "hi").unwrap();
        assert!(out.contains("queued"), "{out}");
        assert_eq!(k.ledger.queued_prompts(Some(cook)).unwrap().len(), 1);
    }

    #[test]
    fn prompts_are_logged_with_their_sender() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        message(&k.ctx(None), cook, "from the board").unwrap();
        message(&k.ctx(Some("ps")), cook, "from the sous").unwrap();
        nudge_retro(&k.ctx(None), cook).unwrap();
        let got = k.ledger.prompts_to(cook).unwrap();
        assert_eq!(got[0], ("you".to_string(), "from the board".to_string()));
        assert_eq!(got[1], ("sous t".to_string(), "from the sous".to_string()));
        assert_eq!(got[2].0, "kitchen", "kitchen's own prompts");
        assert_eq!(got.len(), 3);
        assert!(k.ledger.prompts_to(sous).unwrap().is_empty());
    }

    #[test]
    fn wake_resumes_an_asleep_agent_in_its_pane_with_its_session() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        assert!(
            wake(&k.ctx(None), cook)
                .unwrap_err()
                .to_string()
                .contains("no session")
        );
        k.ledger.set_session(cook, "s-1").unwrap();
        assert!(wake(&k.ctx(None), cook).unwrap().contains("already awake"));
        k.api.set_agent("p1", None);
        let out = wake(&k.ctx(None), cook).unwrap();
        assert!(out.contains("woke"), "{out}");
        let calls = k.api.calls();
        let resume = calls
            .iter()
            .find(|c| c.starts_with("send_text p1"))
            .expect("resume");
        assert!(
            resume.contains("claude --settings '")
                && resume.contains(".json' --name 'cook-p1@t' --resume 's-1'"),
            "{resume}"
        );
        assert!(calls.contains(&"send_keys p1 enter".to_string()));
    }

    #[test]
    fn a_woken_cook_keeps_its_profile_while_the_config_has_it() {
        let mut k = Kit::new();
        let p: crate::profiles::Profile =
            toml::from_str("when = \"w\"\nargs = [\"--lean\"]").unwrap();
        k.cfg.defaults.profiles.insert("lean".into(), p);
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.set_session(cook, "s-1").unwrap();
        k.ledger.set_profile(cook, Some("lean")).unwrap();
        k.api.set_agent("p1", None);
        let out = wake(&k.ctx(None), cook).unwrap();
        assert!(!out.contains("full"), "{out}");
        assert!(k.api.calls().iter().any(|c| c.contains("claude --lean ")));
        k.cfg.defaults.profiles.clear();
        k.api.set_agent("p1", None);
        let out = wake(&k.ctx(None), cook).unwrap();
        assert!(
            out.contains("as full: the config has no profile lean"),
            "{out}"
        );
    }

    #[test]
    fn wake_without_a_session_starts_the_agent_fresh() {
        // An agent kitchen has no adapter for has no session to resume: it starts again with
        // its role (a sous) or its task's brief (a cook).
        let mut k = Kit::new();
        k.cfg.defaults.agent = Some("opencode".into());
        k.cfg.defaults.agent_cmd = Some(vec!["opencode".into()]);
        let sous = k.agent(Role::Sous, "ps");
        k.ledger.set_kind(sous, "opencode").unwrap();
        assert!(wake(&k.ctx(None), sous).unwrap().contains("already awake"));
        k.api.set_agent("ps", None);
        let out = wake(&k.ctx(None), sous).unwrap();
        assert!(out.contains("started") && out.contains("anew"), "{out}");
        let line = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text ps"))
            .expect("launched");
        assert!(
            line.contains("opencode") && line.contains("Read ") && line.contains("sous.md"),
            "{line}"
        );
        assert!(!line.contains("resume"), "{line}");

        let cook = k.agent(Role::Cook, "p1");
        k.ledger.set_kind(cook, "opencode").unwrap();
        let briefs = k.ctx(None).state_dir.join("briefs");
        std::fs::create_dir_all(&briefs).unwrap();
        let old = briefs.join(format!("{cook}-t-t-1-20261221-1000.md"));
        std::fs::write(&old, "old").unwrap();
        let newest = briefs.join(format!("{cook}-t-t-1-20261221-1100.md"));
        std::fs::write(&newest, "new").unwrap();
        std::fs::write(
            briefs.join(format!("{}-t-t-1-20261221-1200.md", cook + 100)),
            "another agent's",
        )
        .unwrap();
        // Left by an earlier agent with the same id (a failed launch), of another tenant:
        // its name sorts last, but it was never this cook's brief.
        std::fs::write(
            briefs.join(format!("{cook}-zz-z-9-20261221-0900.md")),
            "another tenant's",
        )
        .unwrap();
        super::super::log_prompt(
            &k.ledger,
            cook,
            "sous t",
            &format!("Read {} and follow it.", old.display()),
        )
        .unwrap();
        super::super::log_prompt(
            &k.ledger,
            cook,
            "sous t",
            &format!("Read {} and follow it.", newest.display()),
        )
        .unwrap();
        super::super::log_prompt(&k.ledger, cook, "you", "hi").unwrap();
        k.api.set_agent("p1", None);
        wake(&k.ctx(None), cook).unwrap();
        let line = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text p1"))
            .expect("launched");
        assert!(
            line.contains(&format!("{cook}-t-t-1-20261221-1100.md")),
            "the newest brief this cook was given: {line}"
        );

        // A cook never given a brief (an adopted thread) has nothing to start from.
        let bare = k.agent(Role::Cook, "p2");
        k.ledger.set_kind(bare, "opencode").unwrap();
        std::fs::write(
            briefs.join(format!("{bare}-t-t-2-20261221-1300.md")),
            "stale",
        )
        .unwrap();
        k.api.set_agent("p2", None);
        assert!(
            wake(&k.ctx(None), bare)
                .unwrap_err()
                .to_string()
                .contains("no brief")
        );
    }

    #[test]
    fn an_asleep_codex_cook_resumes_its_session() {
        let mut k = Kit::new();
        k.cfg.tenants[0].agent = Some("codex".into());
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.set_kind(cook, "codex").unwrap();
        k.ledger.set_session(cook, "s-1").unwrap();
        k.api.set_agent("p1", None);
        let out = wake(&k.ctx(None), cook).unwrap();
        assert!(out.contains("woke") && out.contains("s-1"), "{out}");
        let line = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text p1"))
            .expect("resumed");
        assert!(
            line.contains("codex resume 's-1' --add-dir ") && !line.contains("Read "),
            "{line}"
        );
    }

    #[test]
    fn a_message_to_an_asleep_agent_wakes_it_first() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.set_session(cook, "s-1").unwrap();
        k.api.set_agent("p1", None);
        message(&k.ctx(None), cook, "go on").unwrap();
        let calls = k.api.calls();
        let resume = calls
            .iter()
            .position(|c| c.contains("--resume 's-1'"))
            .expect("resumed");
        let prompt = calls
            .iter()
            .position(|c| c == "agent_prompt p1 go on")
            .expect("prompted");
        assert!(resume < prompt, "{calls:#?}");
    }

    #[test]
    fn any_kitchen_prompt_wakes_an_asleep_sous_first() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        k.ledger.set_session(sous, "s-s").unwrap();
        k.api.set_agent("ps", None);
        crate::commands::assign::assign(&k.ctx(None), "t", "T-9", None).unwrap();
        let calls = k.api.calls();
        let resume = calls
            .iter()
            .position(|c| c.contains("--resume 's-s'"))
            .expect("resumed");
        let prompt = calls
            .iter()
            .position(|c| c.starts_with("agent_prompt ps"))
            .expect("prompted");
        assert!(resume < prompt, "{calls:#?}");
    }

    #[test]
    fn a_prompt_to_an_asleep_plain_sous_starts_it_first() {
        // No session to resume: without the start the prompt would go into a bare shell.
        let mut k = Kit::new();
        k.cfg.defaults.agent = Some("opencode".into());
        k.cfg.defaults.agent_cmd = Some(vec!["opencode".into()]);
        let sous = k.agent(Role::Sous, "ps");
        k.ledger.set_kind(sous, "opencode").unwrap();
        k.api.set_agent("ps", None);
        crate::commands::assign::assign(&k.ctx(None), "t", "T-9", None).unwrap();
        let calls = k.api.calls();
        let start = calls
            .iter()
            .position(|c| c.starts_with("send_text ps") && c.contains("opencode"))
            .expect("started");
        let prompt = calls
            .iter()
            .position(|c| c.starts_with("agent_prompt ps"))
            .expect("prompted");
        assert!(start < prompt, "{calls:#?}");
    }

    #[test]
    fn message_refuses_commis_and_empty_text() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let c = commis(&k, cook);
        let err = message(&k.ctx(None), c, "hi").unwrap_err().to_string();
        assert!(err.contains("commis"), "{err}");
        assert!(message(&k.ctx(None), cook, "  ").is_err());
        assert_eq!(k.api.count("agent_prompt"), 0);
    }

    #[test]
    fn compact_prompts_any_resting_agent_with_a_pane() {
        let k = Kit::new();
        let chef = k.agent(Role::Chef, "pc");
        let sous = k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        k.api.set_status("p1", crate::herdr::AgentStatus::Done);
        for (id, pane) in [(chef, "pc"), (sous, "ps"), (cook, "p1")] {
            let out = compact(&k.ctx(None), id).unwrap();
            assert!(out.contains("/compact"), "{out}");
            assert!(
                k.api
                    .calls()
                    .contains(&format!("agent_prompt {pane} /compact"))
            );
        }
        assert_eq!(
            k.ledger.prompts_to(cook).unwrap(),
            [("you".to_string(), "/compact".to_string())]
        );
    }

    #[test]
    fn compact_and_restart_refuse_an_agent_that_does_not_rest() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let c = commis(&k, cook);
        assert!(
            compact(&k.ctx(None), c)
                .unwrap_err()
                .to_string()
                .contains("commis")
        );
        k.api.set_status("p1", crate::herdr::AgentStatus::Working);
        assert!(
            compact(&k.ctx(None), cook)
                .unwrap_err()
                .to_string()
                .contains("at work")
        );
        k.api.set_status("ps", crate::herdr::AgentStatus::Blocked);
        let e = restart_with(&k.ctx(None), sous, std::time::Duration::ZERO)
            .unwrap_err()
            .to_string();
        assert!(e.contains("dialog"), "{e}");
        k.api.set_status("ps", crate::herdr::AgentStatus::Idle);
        k.api.set_agent("ps", None);
        assert!(
            compact(&k.ctx(None), sous)
                .unwrap_err()
                .to_string()
                .contains("not running")
        );
        assert_eq!(k.api.count("agent_prompt"), 0);
    }

    #[test]
    fn compact_of_a_plain_agent_is_refused() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.api.set_status("p1", crate::herdr::AgentStatus::Idle);
        k.ledger.set_kind(cook, "opencode").unwrap();
        let e = compact(&k.ctx(None), cook).unwrap_err().to_string();
        assert!(e.contains("not supported by opencode"), "{e}");
        let e = restart_with(
            &k.ctx(None),
            k.agent(Role::Sous, "ps"),
            std::time::Duration::ZERO,
        );
        assert!(e.is_ok(), "a claude sous restarts as before: {e:?}");
        assert_eq!(
            k.api
                .calls()
                .iter()
                .filter(|c| c.starts_with("agent_prompt p1"))
                .count(),
            0
        );
    }

    #[test]
    fn restart_clears_then_starts_the_role_skill_for_chef_and_sous_only() {
        let k = Kit::new();
        let chef = k.agent(Role::Chef, "pc");
        let sous = k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let zero = std::time::Duration::ZERO;
        assert!(
            restart_with(&k.ctx(None), cook, zero)
                .unwrap_err()
                .to_string()
                .contains("chef and a sous")
        );
        restart_with(&k.ctx(None), sous, zero).unwrap();
        restart_with(&k.ctx(None), chef, zero).unwrap();
        let prompts: Vec<_> = k
            .api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt"))
            .collect();
        assert_eq!(
            prompts,
            [
                "agent_prompt ps /clear",
                "agent_prompt ps /kitchen-sous",
                "agent_prompt pc /clear",
                "agent_prompt pc /kitchen-chef"
            ]
        );
    }

    /// A Codex sous on pane `ps`, restarted; what went to its pane, in order.
    fn restart_codex(menu: bool) -> Vec<String> {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        k.ledger.set_kind(sous, "codex").unwrap();
        if menu {
            k.api.screens.borrow_mut().insert(
                "ps".into(),
                "  Where should the new conversation run?\n\n› 1. Current directory\n  2. New worktree".into(),
            );
        }
        restart_with(&k.ctx(None), sous, std::time::Duration::ZERO).unwrap();
        let role = k
            .ctx(None)
            .state_dir
            .join("roles")
            .join("t")
            .join("sous.md");
        assert!(role.is_file());
        k.api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt") || c.starts_with("send_"))
            .map(|c| c.replace(&role.display().to_string(), "<role>"))
            .collect()
    }

    #[test]
    fn restart_of_a_codex_sous() {
        assert_eq!(
            restart_codex(true),
            [
                "agent_prompt ps /new",
                "send_keys ps 1",
                "agent_prompt ps Read <role> and follow it."
            ]
        );
    }

    #[test]
    fn restart_types_no_key_without_the_menu() {
        assert_eq!(
            restart_codex(false),
            [
                "agent_prompt ps /new",
                "agent_prompt ps Read <role> and follow it."
            ]
        );
    }

    #[test]
    fn compact_of_a_codex_cook() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.set_kind(cook, "codex").unwrap();
        compact(&k.ctx(None), cook).unwrap();
        assert_eq!(k.api.count("agent_prompt p1 /compact"), 1);
    }

    #[test]
    fn a_cook_writes_to_its_own_sous() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        k.agent(Role::Cook, "p1");
        let c = k.ctx(Some("p1"));
        assert_eq!(recipient(&c, "sous").unwrap(), sous);
        assert_eq!(recipient(&c, "7").unwrap(), 7);
        assert!(recipient(&c, "chef").is_err());
        assert!(recipient(&k.ctx(None), "sous").is_err(), "whose?");
        k.ledger.close_agent(sous, "test").unwrap();
        let e = recipient(&c, "sous").unwrap_err().to_string();
        assert!(e.contains("no live sous"), "{e}");
    }

    #[test]
    fn nudge_retro_only_cooks() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        assert!(nudge_retro(&k.ctx(None), sous).is_err());
        nudge_retro(&k.ctx(None), cook).unwrap();
        let p = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("agent_prompt p1"))
            .unwrap();
        assert!(
            p.contains("kitchen retro --template") && p.contains("kitchen retro --file"),
            "{p}"
        );
    }

    #[test]
    fn stop_closes_tab_and_cancels_task() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", cook).unwrap();
        stop(&k.ctx(None), cook).unwrap();
        assert!(k.api.calls().contains(&"close_tab tab-p1".to_string()));
        assert_eq!(k.ledger.task_of(cook).unwrap().unwrap().status, "canceled");
        let a = k.ledger.agent(cook).unwrap().unwrap();
        assert!(a.closed_at.is_some());
    }

    #[test]
    fn stop_in_plan_mode_asks_the_sous_for_a_plan() {
        let k = Kit::new();
        k.ledger
            .set_autonomy_override("t", crate::config::Autonomy::Plan)
            .unwrap();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        stop(&k.ctx(None), cook).unwrap();
        assert_eq!(
            k.api.count("agent_prompt ps A cook slot is free in t"),
            1,
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn stop_keeps_done_status() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", cook).unwrap();
        k.ledger.finish_task(cook, "done", None, None, "—").unwrap();
        stop(&k.ctx(None), cook).unwrap();
        assert_eq!(k.ledger.task_of(cook).unwrap().unwrap().status, "done");
    }

    #[test]
    fn stop_refuses_shared_tab() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.api.add_pane("p2", "w1", crate::herdr::AgentStatus::Idle);
        k.api
            .snapshot
            .borrow_mut()
            .panes
            .iter_mut()
            .find(|p| p.pane_id == "p2")
            .unwrap()
            .tab_id = "tab-p1".into();
        let err = stop(&k.ctx(None), cook).unwrap_err().to_string();
        assert!(err.contains("2 panes"), "{err}");
        assert_eq!(k.api.count("close_tab"), 0);
        assert!(k.ledger.agent(cook).unwrap().unwrap().closed_at.is_none());
    }

    #[test]
    fn stop_refuses_sous() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let err = stop(&k.ctx(None), sous).unwrap_err().to_string();
        assert!(err.contains("close it in Herdr"), "{err}");
    }

    #[test]
    fn stop_closes_commis_and_questions() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let c = commis(&k, cook);
        k.ledger
            .open_question(crate::ledger::NewQuestion {
                tenant: "t".into(),
                agent_id: cook,
                kind: crate::ledger::QKind::Raw,
                text: "x".into(),
                options: vec![],
                type_option: None,
                raw: None,
            })
            .unwrap();
        stop(&k.ctx(None), cook).unwrap();
        assert!(k.ledger.agent(c).unwrap().unwrap().closed_at.is_some());
        assert!(k.ledger.human_queue().unwrap().is_empty());
    }

    #[test]
    fn cross_tenant_message_refused() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.api.add_pane("pu", "w1", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Sous),
                pane_id: "pu".into(),
                name: "sous-u".into(),
                ..Default::default()
            })
            .unwrap();
        let err = message(&k.ctx(Some("pu")), cook, "psst")
            .unwrap_err()
            .to_string();
        assert!(err.contains("belongs to tenant t"), "{err}");
    }
}
