//! `kitchen spawn`: a sous hires a cook for one task.

use std::path::PathBuf;

use super::{Ctx, PREAMBLE, exit, render};
use crate::gates;
use crate::herdr::PaneMeta;
use crate::ledger::{NewAgent, SessionAssignment};

#[derive(Clone)]
pub struct SpawnArgs {
    pub tenant: String,
    pub task: String,
    pub title: String,
    /// The tracker number; the name leads with it (else with the task id).
    pub r#ref: Option<String>,
    /// 2–4 words of what the cook does; required for a new cook and for `--to`. An adopted
    /// thread keeps the name `assign --session` gave it.
    pub short: String,
    /// The step template (`none`: no steps); required when the tenant has templates.
    pub steps: Option<String>,
    /// Required for a new cook; optional with `resume` (a short addendum to the preamble).
    pub prompt_file: Option<PathBuf>,
    pub worktree: bool,
    pub model: Option<String>,
    /// The cook profile (`full` when unset).
    pub profile: Option<String>,
    pub allow_commis: bool,
    pub force: bool,
    /// Adopt the session the human assigned with the task (`kitchen assign --session`).
    pub resume: bool,
    /// Hand the task to this live cook instead of hiring (`spawn --to`).
    pub to: Option<String>,
}

/// Exit code when a spawn gate refuses.
pub const DENIED: i32 = 4;

pub(crate) fn slug(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// A template's steps as resolved for a task: (template name or `none`, its steps).
pub(crate) type Steps = (String, Vec<crate::ledger::StepIn>);

/// (ref, short) from the arguments: `--short` required and slugged, `--ref` checked.
pub(crate) fn names_of(a: &SpawnArgs) -> anyhow::Result<(Option<String>, String)> {
    if a.short.trim().is_empty() {
        anyhow::bail!("pass --short \"<2-4 words>\": the cook is named `<ref or task> <short>`");
    }
    if let Some(r) = &a.r#ref {
        crate::names::check_ref(r)?;
    }
    Ok((a.r#ref.clone(), crate::names::short(&a.short)?))
}

/// (ref, short) read back from a composed name: its lead is the ref unless it is the task id.
fn split_name(name: &str, task: &str) -> Option<(Option<String>, String)> {
    let (lead, short) = name.split_once(' ')?;
    Some(((lead != task).then(|| lead.to_string()), short.to_string()))
}

/// The task's template (spec §5.2): `given`, else the job's `steps` for a `fix-<job>` task.
/// Required when the tenant sees any template; `none` means no steps.
pub(crate) fn resolve_steps(
    cfg: &crate::config::Config,
    tenant: &str,
    task: &str,
    given: Option<&str>,
) -> anyhow::Result<Option<Steps>> {
    let templates = cfg.templates(tenant);
    let list = || {
        templates
            .keys()
            .map(String::as_str)
            .chain([crate::config::NO_STEPS])
            .collect::<Vec<_>>()
            .join(", ")
    };
    let given = given.map(str::to_string).or_else(|| {
        crate::inspector::sous::fix_job(task).and_then(|job| job_steps(cfg, tenant, job))
    });
    match given {
        None if templates.is_empty() => Ok(None),
        None => anyhow::bail!("pass --steps <template>: {}", list()),
        Some(n) if n == crate::config::NO_STEPS => Ok(Some((n, vec![]))),
        Some(n) => match templates.get(&n) {
            Some(t) => Ok(Some((n, t.steps.clone()))),
            None => anyhow::bail!(
                "unknown step template {n:?}; the tenant's templates: {}",
                list()
            ),
        },
    }
}

/// The profile named at hire (`None`: `full`) and what it adds. `adopted`: the agent of the thread
/// a cook continues, whatever the tenant's cooks run.
fn resolve_profile(
    cfg: &crate::config::Config,
    tenant: &crate::config::Tenant,
    given: Option<&str>,
    adopted: Option<&str>,
) -> anyhow::Result<Option<(String, crate::profiles::Profile)>> {
    use crate::profiles::FULL;
    let Some(name) = given.filter(|n| *n != FULL) else {
        return Ok(None);
    };
    let mut known = cfg.profiles(tenant);
    let Some(p) = known.remove(name) else {
        let list: Vec<_> = std::iter::once(FULL)
            .chain(known.keys().map(String::as_str))
            .collect();
        anyhow::bail!(
            "unknown profile {name:?}; the tenant's profiles: {}",
            list.join(", ")
        );
    };
    if let Some(kind) = adopted.filter(|k| *k != p.agent) {
        anyhow::bail!(
            "profile {name} is for {}, the thread is a {kind} one",
            p.agent
        );
    }
    Ok(Some((name.to_string(), p)))
}

/// A job's `steps` from the tenant's checks file; a missing or broken file has none.
fn job_steps(cfg: &crate::config::Config, tenant: &str, job: &str) -> Option<String> {
    let t = cfg.tenant(tenant).ok()?;
    let text = std::fs::read_to_string(crate::inspector::config::jobs_path(t)).ok()?;
    crate::inspector::config::parse_jobs(&text)
        .ok()?
        .into_iter()
        .find(|j| j.id == job)?
        .steps
}

/// Record the open task's names and steps (inside the hiring transaction).
pub(crate) fn record_task(
    l: &crate::ledger::Ledger,
    agent: i64,
    names: Option<&(Option<String>, String)>,
    steps: Option<&Steps>,
) -> anyhow::Result<()> {
    let Some(row) = l.open_task_row(agent)? else {
        return Ok(());
    };
    if let Some((r, short)) = names {
        l.set_task_names(row, r.as_deref(), short)?;
    }
    if let Some((tpl, items)) = steps {
        l.set_steps(row, tpl, items)?;
    }
    Ok(())
}

pub fn spawn(ctx: &Ctx, a: &SpawnArgs) -> anyhow::Result<String> {
    use anyhow::Context;
    // An intake task's cook is named after the tracker task the sous made of it, never
    // `intake-N` (spec 2026-12-12-kitchen-intake).
    if crate::intake::is_intake(&a.task) && a.r#ref.is_none() {
        anyhow::bail!(
            "{} is what the human typed, not a task: create the tracker task first and pass its id \
             as --ref (no tracker: a short slug)",
            a.task
        );
    }
    if let Some(to) = &a.to {
        return super::handoff::hand(ctx, a, to);
    }
    let tenant = ctx.cfg.tenant(&a.tenant)?;
    if let Some(m) = &a.model
        && !super::safe_token(m)
    {
        anyhow::bail!("invalid model name {m:?}: use letters, digits and - . _ :");
    }
    let caller = ctx.caller()?;
    // Who may hire here at all, before anything about the tenant's assignments is read: another
    // tenant's agent learns nothing (the assignment check comes with the full gate below).
    gates::check_spawn(
        ctx.cfg,
        ctx.ledger,
        tenant,
        caller.as_ref(),
        &a.task,
        a.force,
        false,
        true,
    )
    .map_err(|d| exit(DENIED, d.to_string()))?;
    let pending = ctx.ledger.session_assignment(&tenant.id, &a.task)?;
    let adopt = match (a.resume, pending) {
        (true, None) => {
            return Err(exit(
                DENIED,
                format!(
                    "no session assignment for {}; the chef assigns it with --session",
                    a.task
                ),
            ));
        }
        (true, Some(s)) => {
            if a.worktree {
                anyhow::bail!(
                    "--worktree does not go with --resume: the thread keeps its own directory"
                );
            }
            if !a.short.is_empty() || a.r#ref.is_some() {
                anyhow::bail!(
                    "--resume keeps the name {} that `assign --session` gave; drop --short and --ref",
                    s.cook_name
                );
            }
            Some(s)
        }
        (false, Some(s)) => {
            return Err(exit(
                DENIED,
                format!("{} carries session {}; use --resume", a.task, s.session_id),
            ));
        }
        (false, None) => None,
    };
    // `<ref> <short>` (spec 2026-12-10-kitchen-names-and-steps §4); an adopted thread keeps the
    // name `assign --session` composed.
    let (name, names) = match &adopt {
        Some(s) => (s.cook_name.clone(), split_name(&s.cook_name, &a.task)),
        None => {
            let (r, short) = names_of(a)?;
            (
                crate::names::compose(r.as_deref().unwrap_or(&a.task), &short),
                Some((r, short)),
            )
        }
    };
    let steps = resolve_steps(ctx.cfg, &tenant.id, &a.task, a.steps.as_deref())?;
    let profile = resolve_profile(
        ctx.cfg,
        tenant,
        a.profile.as_deref(),
        adopt.as_ref().map(|s| s.kind.as_str()),
    )?;
    gates::check_spawn(
        ctx.cfg,
        ctx.ledger,
        tenant,
        caller.as_ref(),
        &a.task,
        a.force,
        false,
        adopt.is_some(),
    )
    .map_err(|d| exit(DENIED, d.to_string()))?;
    // An adopted thread: its transcript must still be there (and readable, for the token
    // baseline: tokens count from the adoption), and no one may hold the session.
    let adopted_tokens = match &adopt {
        Some(s) => {
            let denied = |e: anyhow::Error| exit(DENIED, format!("{e:#}"));
            let found = super::adopt::locate(ctx, &s.session_id).map_err(denied)?;
            let reader = crate::agent::kind(found.kind).usage_reader(found.transcript.clone());
            let usage = reader.and_then(|mut r| r.read_all().ok()).ok_or_else(|| {
                exit(
                    DENIED,
                    format!("cannot read transcript {}", found.transcript.display()),
                )
            })?;
            super::adopt::ensure_free(ctx, &s.session_id).map_err(denied)?;
            Some(usage.total_tokens as i64)
        }
        None => None,
    };
    let body = match (&a.prompt_file, &adopt) {
        (Some(p), _) => {
            std::fs::read_to_string(p).with_context(|| format!("reading brief {}", p.display()))?
        }
        (None, Some(_)) => format!(
            "Task {}: {}. The work of this task is the conversation above: carry on from where it \
             stopped.",
            a.task, a.title
        ),
        (None, None) => anyhow::bail!("pass --prompt-file"),
    };

    let snap = ctx.api.snapshot()?;
    let ws = snap
        .workspace_by_label(&tenant.workspace)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "tenant workspace '{}' not found in Herdr; run `kitchen start-sous --tenant {}` first",
                tenant.workspace,
                tenant.id
            )
        })?
        .workspace_id
        .clone();

    // Reserve before touching Herdr: one transaction re-checks the gates, registers the
    // cook (state `starting`, placeholder pane), consumes exactly one assignment of the
    // source the autonomy mode requires (an adopted thread: exactly its session assignment),
    // and opens the task row.
    let id = ctx.ledger.immediate(|l| {
        gates::check_spawn(ctx.cfg, l, tenant, caller.as_ref(), &a.task, a.force, false, adopt.is_some())
            .map_err(|d| exit(DENIED, d.to_string()))?;
        let id = l.register_agent(NewAgent {
            tenant: Some(tenant.id.clone()),
            role: Some(crate::ledger::Role::Cook),
            parent_id: caller.as_ref().map(|c| c.id),
            pane_id: format!("starting:{}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()),
            session_id: adopt.as_ref().map(|s| s.session_id.clone()),
            name: name.clone(),
            task_id: Some(a.task.clone()),
            title: Some(a.title.clone()),
            kind: None,
        })?;
        l.set_state(id, "starting")?;
        if let Some(s) = &adopt {
            if !l.reserve_assignment_id(s.id, id)? {
                return Err(exit(DENIED, format!("the session assignment for {} was already used", a.task)));
            }
            // Claude's cost counter starts over in the new process; tokens need the baseline.
            l.set_spend_baseline(id, &crate::ledger::local_day(), 0.0, adopted_tokens.unwrap_or(0))?;
        } else if let Some(source) = gates::assignment_source(gates::effective_autonomy(ctx.cfg, l, tenant))
            && !l.reserve_assignment(&tenant.id, &a.task, source, id)?
        {
            return Err(exit(DENIED, format!("no unconsumed {source} assignment for {}", a.task)));
        }
        // A plan item approved with a model fixes the model (the human approved its cost).
        let mut model = a.model.clone();
        if let Some(approved) = l.reserved_plan_item(id)?.and_then(|i| i.model) {
            match &a.model {
                Some(m) if *m != approved => {
                    return Err(exit(
                        DENIED,
                        format!("{} was approved with model {approved}; spawn it with --model {approved}", a.task),
                    ));
                }
                _ => model = Some(approved),
            }
        }
        l.create_task(&tenant.id, &a.task, &a.title, id)?;
        record_task(l, id, names.as_ref(), steps.as_ref())?;
        // On trial every other cook asked for starts as `full`: the control group. An adopted
        // thread brings its own context, so it is in no group.
        let mut got = true;
        if let Some((n, _)) = &profile {
            let trial = ctx.cfg.defaults.profiles.get(n).and_then(|p| p.trial());
            match trial.filter(|_| adopt.is_none()) {
                Some(period) => got = l.take_turn(id, &tenant.id, n, period)?,
                None => l.set_profile(id, Some(n))?,
            }
        }
        Ok((id, model, got))
    })?;
    let (id, model, got) = id;
    let target = Target {
        name: &name,
        adopt: adopt.as_ref(),
        continuing: false,
        steps: steps.as_ref(),
        profile: profile.as_ref().filter(|_| got).map(|(_, p)| p),
    };
    let started = match &profile {
        None => String::new(),
        Some((n, _)) if got => format!(", profile {n}"),
        Some((n, _)) => format!(
            ", profile full: kitchen compares {n} with full and starts every other cook asked for \
             with {n} as full"
        ),
    };
    match launch(
        ctx,
        a,
        &target,
        model.as_deref(),
        tenant,
        &ws,
        &body,
        id,
        &ctx.sender()?,
    ) {
        Ok(out) => Ok(format!("{out}{started}")),
        Err(e) => {
            ctx.ledger.delete_starting_agent(id)?;
            Err(e)
        }
    }
}

/// A cook the bus hires for a scheduled job (inspector): no sous caller, no assignment (the
/// job is the author's scope), `max_cooks` and the budget still apply.
#[derive(Clone, Debug)]
pub struct Hire {
    pub tenant: String,
    pub task: String,
    pub title: String,
    pub name: String,
    /// The brief text (the kitchen preamble is put in front of it).
    pub brief: String,
    pub job: String,
    pub model: Option<String>,
}

#[derive(Debug)]
pub enum HireError {
    /// A gate refused (no slot, no budget): the run waits.
    Denied(String),
    /// Anything else (Herdr, ledger, files).
    Failed(anyhow::Error),
}

impl std::fmt::Display for HireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HireError::Denied(m) => write!(f, "denied: {m}"),
            HireError::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

/// Hire a scheduled cook; returns its agent id. The parent is the tenant's live sous, if
/// any; the launch prompt is signed `kitchen`; a missing tenant workspace is created.
pub fn hire(ctx: &Ctx, h: &Hire) -> Result<i64, HireError> {
    use crate::gates::Deny;
    let failed = HireError::Failed;
    let tenant = ctx.cfg.tenant(&h.tenant).map_err(failed)?;
    let denied = |d: Deny| HireError::Denied(d.to_string());
    gates::check_spawn(
        ctx.cfg, ctx.ledger, tenant, None, &h.task, false, true, false,
    )
    .map_err(denied)?;
    let ws = super::setup::ensure_workspace(ctx, tenant).map_err(failed)?;
    let parent = ctx
        .ledger
        .sous_of(&tenant.id)
        .map_err(failed)?
        .map(|s| s.id);
    let reserved = ctx
        .ledger
        .immediate(|l| {
            if let Err(d) =
                gates::check_spawn(ctx.cfg, l, tenant, None, &h.task, false, true, false)
            {
                return Ok(Err(d));
            }
            let id = l.register_agent(NewAgent {
                tenant: Some(tenant.id.clone()),
                role: Some(crate::ledger::Role::Cook),
                parent_id: parent,
                pane_id: format!(
                    "starting:{}",
                    chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
                ),
                session_id: None,
                name: h.name.clone(),
                task_id: Some(h.task.clone()),
                title: Some(h.title.clone()),
                kind: None,
            })?;
            l.set_state(id, "starting")?;
            l.set_agent_job(id, &h.job)?;
            l.create_task(&tenant.id, &h.task, &h.title, id)?;
            Ok(Ok(id))
        })
        .map_err(failed)?;
    let id = reserved.map_err(denied)?;
    let a = SpawnArgs {
        tenant: h.tenant.clone(),
        task: h.task.clone(),
        title: h.title.clone(),
        r#ref: None,
        short: String::new(),
        steps: None,
        prompt_file: None,
        worktree: false,
        model: h.model.clone(),
        profile: None,
        allow_commis: false,
        force: false,
        resume: false,
        to: None,
    };
    let target = Target {
        name: &h.name,
        adopt: None,
        continuing: false,
        steps: None,
        profile: None,
    };
    match launch(
        ctx,
        &a,
        &target,
        h.model.as_deref(),
        tenant,
        &ws,
        &h.brief,
        id,
        "kitchen",
    ) {
        Ok(_) => Ok(id),
        Err(e) => {
            let _ = ctx.ledger.delete_starting_agent(id);
            Err(HireError::Failed(e))
        }
    }
}

/// Who is launched: the cook's resolved name and, for an adopted thread, its assignment.
pub(super) struct Target<'a> {
    pub name: &'a str,
    pub adopt: Option<&'a SessionAssignment>,
    /// A live cook taking its next task (`spawn --to`): the brief says it is the same cook.
    pub continuing: bool,
    /// The task's template and steps, for the brief.
    pub steps: Option<&'a Steps>,
    /// What the cook starts with besides its command (`None`: `full`).
    pub profile: Option<&'a crate::profiles::Profile>,
}

/// The brief's steps rule: the template and its steps, or an optional plan.
fn steps_rule(ctx: &Ctx, tenant: &str, steps: Option<&Steps>) -> String {
    let cmds = "Mark the step you start with `kitchen steps start N` and each once it is done: `kitchen steps done N`. Add your own big steps (never small \
                ones) with `kitchen steps add \"<title>\"`. A required step that does not apply: `kitchen steps \
                skip N --why \"...\"`. The wrong template: `kitchen steps template <name|none> --why \"...\"`. \
                `kitchen steps` prints the list. `kitchen done --status done` waits for every required step.";
    match steps {
        Some((tpl, items)) if !items.is_empty() => {
            let when = ctx.cfg.templates(tenant).get(tpl).map(|t| format!(" ({})", t.when)).unwrap_or_default();
            let lines: String = items
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let req = if s.required { " (required)" } else { "" };
                    let split = if s.split { " (split it first)" } else { "" };
                    format!("   {}. {}{req}{split}\n", i + 1, s.title)
                })
                .collect();
            let split = if items.iter().any(|s| s.split) {
                " A step marked \"split it first\" is the work itself: once you know what it takes, and before \
                 you start it, break it into the concrete steps you will take (3–8, each one you can finish and \
                 check): `kitchen steps split N \"<step>\" \"<step>\" ...`. They take its place on the board, \
                 and the progress counts them; it cannot be started or marked done itself."
            } else {
                ""
            };
            format!("8. **Steps.** Your task follows the template **`{tpl}`**{when}:\n{lines}   {cmds}{split}\n")
        }
        _ => "8. **Steps.** No step template. If the task has several big steps, write them once at the \
              start with `kitchen steps add \"<title>\"` and mark each with `kitchen steps done N`: the board \
              shows the progress.\n"
            .to_string(),
    }
}

/// The brief's part about what the cook's profile left out.
fn profile_rules(p: Option<&crate::profiles::Profile>) -> String {
    match p.and_then(|p| p.rules.as_deref()).map(str::trim) {
        Some(rules) if !rules.is_empty() => format!(
            "9. **The human's own rules.** Your session started without their global instructions. \
             These hold:\n\n{rules}\n"
        ),
        _ => String::new(),
    }
}

/// Open the cook's tab, bind its pane, then start Claude in it. On a launch failure the
/// tab is closed; the caller releases the reservation. `sender` signs the launch prompt.
///
/// The brief is Claude's first argument; an adopted thread gets `--resume <session>` before
/// it. Claude sends it after any start-up dialog (folder trust, resume from summary), which a
/// prompt typed into the pane could not get past.
#[allow(clippy::too_many_arguments)]
fn launch(
    ctx: &Ctx,
    a: &SpawnArgs,
    target: &Target,
    model: Option<&str>,
    tenant: &crate::config::Tenant,
    ws: &str,
    body: &str,
    id: i64,
    sender: &str,
) -> anyhow::Result<String> {
    let name = target.name;
    // Before the tab: a failure here leaves no tab behind and the reservation still starting.
    let mut r = ctx.cfg.resolve(crate::ledger::Role::Cook, Some(tenant))?;
    // An adopted thread goes on in the agent it is, whatever the config runs for cooks now.
    if let Some(s) = target.adopt
        && s.kind != r.kind
    {
        let cmd = crate::agent::default_cmd(&s.kind).ok_or_else(|| {
            anyhow::anyhow!(
                "session {} is a {} session, which has no default command",
                s.session_id,
                s.kind
            )
        })?;
        r = crate::config::Resolved {
            kind: s.kind.clone(),
            cmd,
            model: None,
            effort: None,
        };
    }
    if let Some(p) = target.profile {
        r.cmd.extend(p.args.iter().cloned());
    }
    // Before `prepare`: the worktree copies Claude's settings by the agent's kind.
    ctx.ledger.set_kind(id, &r.kind)?;
    let (brief, cwd) = prepare(ctx, a, target, tenant, body, id, &r.kind)?;
    let first = format!("Read {} and follow it.", brief.display());
    let tab = super::agent_tab(name, &tenant.id);
    let cmd = crate::agent::kind(&r.kind).line(
        ctx,
        &crate::agent::Launch {
            role: crate::ledger::Role::Cook,
            tenant: Some(tenant),
            cmd: &r.cmd,
            name: &tab,
            dir: &cwd,
            model: model.or(r.model.as_deref()),
            effort: r.effort.as_deref(),
            resume: target.adopt.map(|s| s.session_id.as_str()),
            first: Some(&first),
        },
    )?;
    let pane = ctx
        .api
        .tab_create(ws, &tab, &cwd, &super::pane_env(ctx, Some(&tenant.id)))?;
    ctx.ledger.set_pane(id, &pane)?;
    ctx.ledger.set_state(id, "unknown")?;
    let started = ctx
        .api
        .send_text(&pane, &cmd)
        .and_then(|_| ctx.api.send_keys(&pane, &["enter"]));
    if let Err(e) = started {
        let tab = ctx
            .api
            .snapshot()
            .ok()
            .and_then(|s| s.pane(&pane).map(|p| p.tab_id.clone()));
        if let Some(tab) = tab {
            let _ = ctx.api.close_tab(&tab);
        }
        ctx.ledger.set_state(id, "starting")?;
        return Err(e.context("launching the cook"));
    }
    // The launch prompt is the cook's first turn: signed by whoever hired it.
    super::log_prompt(ctx.ledger, id, sender, &first)?;
    let mut hired =
        serde_json::json!({"agent": id, "tenant": tenant.id, "task": a.task, "pane": pane});
    if let Some(s) = target.adopt {
        hired["resumed"] = s.session_id.clone().into();
    }
    ctx.ledger.log_event("cook_hired", &hired)?;
    let _ = ctx.api.report_metadata(&PaneMeta {
        pane_id: pane.clone(),
        agent: Some(r.kind.clone()),
        // The name leads with the task number (spec 2026-12-10-kitchen-names-and-steps).
        title: Some(name.to_string()),
        display_agent: Some(format!("cook {name}")),
        ..Default::default()
    });
    Ok(format!(
        "cook #{id} {name} → {pane} (brief: {})",
        brief.display()
    ))
}

/// The line that tells an adopted thread it is now a cook.
const ADOPTED: &str = "You are continuing your own earlier conversation. From now on you work as a kitchen \
cook under the rules below. Keep the work you already did; do not restart the task.\n\n";

/// Worktree (if asked) and the brief file with the kitchen preamble. An adopted thread runs
/// in its own directory.
pub(super) fn prepare(
    ctx: &Ctx,
    a: &SpawnArgs,
    target: &Target,
    tenant: &crate::config::Tenant,
    body: &str,
    id: i64,
    kind: &str,
) -> anyhow::Result<(PathBuf, PathBuf)> {
    let cwd = if let Some(s) = target.adopt {
        s.cwd.clone()
    } else if a.worktree {
        let repo = crate::worktrees::repos::repo_at(&tenant.root).ok_or_else(|| {
            anyhow::anyhow!("--worktree: {} is not a git repo", tenant.root.display())
        })?;
        super::wt::make_cwd_worktree(ctx, tenant, &repo, &a.task, id)?
    } else {
        tenant.root.clone()
    };
    let retro_k = tenant.retro_threshold_k(&ctx.cfg.defaults).to_string();
    let lead = if target.adopt.is_some() {
        ADOPTED.to_string()
    } else if target.continuing {
        format!(
            "You are the same cook, now named `{}` after this task. Your previous task is closed; \
             do not reopen it. This is your next task. What you learned about this repository still holds; re-read only what this \
             task needs.\n\n",
            target.name
        )
    } else {
        String::new()
    };
    // A fix of a scheduled check: kitchen runs the check on `done`, so `done` waits for the fix
    // to be live (spec 2026-12-05-kitchen-sous-reaction).
    let fix_rule = crate::inspector::sous::fix_job(&a.task).map_or(String::new(), |job| {
        format!(
            "   - This task fixes the scheduled check `{job}`. Run `kitchen done --status done` only once the \
             fix is live (deployed where the check looks) and you checked it: kitchen then runs the check at \
             once. Not live yet: say what is left and do not call `done`. A fix that cannot go live: \
             `--status failed` with the reason.\n"
        )
    });
    let repos = {
        let list: Vec<String> = crate::worktrees::tenant_repos(tenant)
            .into_iter()
            .map(|r| r.top)
            .collect();
        if list.is_empty() {
            String::new()
        } else {
            format!(
                "   - The tenant's repos: {}.\n",
                list.iter()
                    .map(|r| format!("`{r}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    };
    let preamble = render(
        &crate::agent::render_for(PREAMBLE, kind),
        &[
            (
                "access",
                &crate::allow::brief_rule(ctx.cfg.allow(&tenant.id)),
            ),
            ("repos", &repos),
            ("fix_rule", &fix_rule),
            (
                "steps",
                &format!(
                    "{}{}",
                    steps_rule(ctx, &tenant.id, target.steps),
                    profile_rules(target.profile)
                ),
            ),
            ("lead", &lead),
            ("tenant", &tenant.id),
            ("task", &a.task),
            ("title", &a.title),
            ("name", target.name),
            ("allow_commis", if a.allow_commis { "yes" } else { "no" }),
            ("retro_k", &retro_k),
            (
                "language_rule",
                &crate::lang::Lang::agent_rule(ctx.cfg.language(Some(&tenant.id))),
            ),
        ],
    );
    let briefs = ctx.state_dir.join("briefs");
    std::fs::create_dir_all(&briefs)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    // The agent id makes the name unique; `create_new` refuses to overwrite anyway.
    let brief = briefs.join(format!(
        "{id}-{}-{}-{stamp}.md",
        slug(&tenant.id),
        slug(&a.task)
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&brief)?;
    // An agent with no skills reads its role's rules at the top of its brief.
    let role = if kind == "claude" {
        String::new()
    } else {
        format!(
            "{}\n\n",
            crate::agent::role_text(crate::ledger::Role::Cook).trim_end()
        )
    };
    std::io::Write::write_all(&mut f, format!("{role}{preamble}{body}").as_bytes())?;
    Ok((brief, cwd))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::{Kit, exit_code};
    use crate::ledger::Role;

    fn args(k: &Kit) -> SpawnArgs {
        let brief = k.dir.path().join("brief.md");
        std::fs::write(&brief, "Fix the thing.").unwrap();
        SpawnArgs {
            tenant: "t".into(),
            task: "T-1".into(),
            title: "Fix the thing".into(),
            r#ref: None,
            short: "fixer".into(),
            steps: None,
            prompt_file: Some(brief),
            worktree: false,
            model: Some("haiku".into()),
            profile: None,
            allow_commis: false,
            force: false,
            resume: false,
            to: None,
        }
    }

    /// A kit whose cooks may start `lean`, with `n` tasks T-1.. assigned.
    fn lean_kit(n: usize, trial: Option<&str>) -> Kit {
        let mut k = Kit::new();
        k.cfg.tenants[0].max_cooks = 9;
        let p = crate::profiles::Profile {
            when: "code".into(),
            args: ["--strict-mcp-config", "--settings", "C:/lean.json"]
                .map(String::from)
                .to_vec(),
            rules: Some("Speak Russian to the human.".into()),
            agent: "claude".into(),
            trial: trial.map(String::from),
        };
        k.cfg.defaults.profiles.insert("lean".into(), p);
        k.agent(Role::Sous, "ps");
        for i in 1..=n {
            k.ledger
                .add_assignment("t", &format!("T-{i}"), "human")
                .unwrap();
        }
        k
    }

    /// Hire a cook for `T-i` with `profile`: what `spawn` said and the line it typed.
    fn hired(k: &Kit, i: usize, profile: Option<&str>) -> (String, String) {
        let a = SpawnArgs {
            task: format!("T-{i}"),
            profile: profile.map(String::from),
            ..args(k)
        };
        let out = spawn(&k.ctx(Some("ps")), &a).unwrap();
        let calls = k.api.calls();
        let line = calls.iter().rev().find(|c| c.starts_with("send_text "));
        (out, line.unwrap().clone())
    }

    #[test]
    fn a_profile_adds_its_arguments_and_rules() {
        let k = lean_kit(1, None);
        let (out, line) = hired(&k, 1, Some("lean"));
        assert!(out.ends_with(", profile lean"), "{out}");
        assert!(
            line.contains("claude --strict-mcp-config --settings C:/lean.json --name"),
            "{line}"
        );
        assert_eq!(
            line.matches("--settings").count(),
            1,
            "only its own: {line}"
        );
        assert!(brief_text(&k).contains("Speak Russian to the human."));
        let cook = k.ledger.live_agents().unwrap().pop().unwrap();
        assert_eq!(
            k.ledger.profile_of(cook.id).unwrap().as_deref(),
            Some("lean")
        );
        assert!(k.ledger.trials().unwrap().is_empty(), "no trial asked for");
    }

    #[test]
    fn full_is_the_default_and_starts_as_before() {
        let k = lean_kit(2, Some("7d"));
        for (i, given) in [(1, None), (2, Some("full"))] {
            let (out, line) = hired(&k, i, given);
            assert!(!out.contains("profile"), "{out}");
            assert!(!line.contains("--strict-mcp-config"), "{line}");
        }
        assert!(!brief_text(&k).contains("own rules"));
        assert!(k.ledger.trials().unwrap().is_empty());
    }

    #[test]
    fn on_trial_every_other_cook_is_full_and_says_so() {
        let k = lean_kit(3, Some("7d"));
        let lean: Vec<bool> = (1..=3)
            .map(|i| {
                let (out, line) = hired(&k, i, Some("lean"));
                let lean = line.contains("--strict-mcp-config");
                assert_eq!(out.contains("compares lean with full"), !lean, "{out}");
                lean
            })
            .collect();
        assert_eq!(lean, [true, false, true]);
    }

    #[test]
    fn an_unknown_profile_is_refused_before_anything_starts() {
        let k = lean_kit(1, None);
        let a = SpawnArgs {
            profile: Some("thin".into()),
            ..args(&k)
        };
        let e = spawn(&k.ctx(Some("ps")), &a).unwrap_err().to_string();
        assert!(e.contains("full, lean"), "{e}");
        assert!(k.ledger.has_assignment("t", "T-1", "human").unwrap());
    }

    #[test]
    fn spawn_records_agent_and_consumes_assignment() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let out = spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        assert!(out.starts_with("cook #"), "{out}");

        let calls = k.api.calls();
        let tab = calls
            .iter()
            .find(|c| c.starts_with("tab_create w1 T-1 fixer@t "))
            .expect("tab named <name>@<tenant>");
        assert!(
            tab.contains("KITCHEN_HOME") && tab.contains("KITCHEN_TENANT"),
            "{tab}"
        );
        let launch = calls
            .iter()
            .find(|c| c.starts_with("send_text"))
            .expect("send_text");
        assert!(
            launch.contains("claude --settings '")
                && launch.contains(".json' --name 'T-1 fixer@t' --model haiku 'Read "),
            "{launch}"
        );
        assert!(calls.iter().any(|c| c.ends_with(" enter")));
        // The name leads with the task: the pane title is the name alone.
        assert!(
            calls.iter().any(|c| c.contains("title=T-1 fixer")),
            "{calls:?}"
        );

        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.name == "T-1 fixer")
            .unwrap();
        assert_eq!(cook.parent_id, Some(sous));
        assert_eq!(cook.task_id.as_deref(), Some("T-1"));
        assert_eq!(
            k.ledger.task_of(cook.id).unwrap().unwrap().status,
            "in progress"
        );
        assert!(
            !k.ledger.has_assignment("t", "T-1", "human").unwrap(),
            "assignment consumed"
        );
        let first = &k.ledger.prompts_to(cook.id).unwrap()[0];
        assert_eq!(
            first.0, "sous t",
            "the launch prompt is signed by the hiring sous"
        );
        assert!(
            first.1.starts_with("Read ") && first.1.ends_with(" and follow it."),
            "{}",
            first.1
        );

        let briefs: Vec<_> = std::fs::read_dir(k.dir.path().join("state").join("briefs"))
            .unwrap()
            .collect();
        assert_eq!(briefs.len(), 1);
        let text = std::fs::read_to_string(briefs[0].as_ref().unwrap().path()).unwrap();
        assert!(
            text.contains("**cook `T-1 fixer`**") && text.ends_with("Fix the thing."),
            "{text}"
        );
        // The brief is English for the model; the cook still talks to the human in their language.
        assert!(
            text.contains("**Language.**") && text.contains("the language the human writes in"),
            "{text}"
        );
        assert!(!text.contains("{language_rule}"), "{text}");
        assert!(text.contains("**200k tokens**"));
    }

    fn with_bugfix(k: &mut Kit) {
        let tpl: crate::config::StepTemplate = toml::from_str(
            "when = \"a bug in code that ships to prod\"\nsteps = [\"fix\", { title = \"deploy\", required = true }]",
        )
        .unwrap();
        k.cfg.defaults.step_templates.insert("bugfix".into(), tpl);
    }

    #[test]
    fn a_cook_of_another_agent_is_launched_and_recorded_as_it() {
        let mut k = Kit::new();
        k.cfg.tenants[0].cook = Some(crate::config::RoleCfg {
            agent: Some("codex".into()),
            ..Default::default()
        });
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                model: None,
                ..args(&k)
            },
        )
        .unwrap();
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.role == Role::Cook)
            .unwrap();
        assert_eq!(cook.kind, "codex");
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains(" codex --add-dir ")
                && launch.contains(" 'Read ")
                && !launch.contains("--settings"),
            "{launch}"
        );
    }

    #[test]
    fn a_plain_cooks_brief_starts_with_the_cook_role() {
        let k = Kit::new();
        let a = args(&k);
        let target = Target {
            name: "fixer",
            adopt: None,
            continuing: false,
            steps: None,
            profile: None,
        };
        let t = k.cfg.tenant("t").unwrap();
        let (brief, _) = prepare(&k.ctx(None), &a, &target, t, "The work.", 7, "codex").unwrap();
        let text = std::fs::read_to_string(brief).unwrap();
        assert!(text.starts_with("# Kitchen cook"), "{text}");
        assert!(
            text.contains("kitchen ask") && !text.contains("AskUserQuestion"),
            "{text}"
        );
        assert!(
            text.contains("# Kitchen brief — you are a cook") && text.ends_with("The work."),
            "{text}"
        );
        let (brief, _) = prepare(&k.ctx(None), &a, &target, t, "The work.", 8, "claude").unwrap();
        assert!(
            std::fs::read_to_string(brief)
                .unwrap()
                .starts_with("# Kitchen brief")
        );
    }

    #[test]
    fn spawn_composes_the_name() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger
            .add_assignment("t", "fix-emergency-channel", "human")
            .unwrap();
        let a = SpawnArgs {
            task: "fix-emergency-channel".into(),
            r#ref: Some("ACME-3609".into()),
            short: "CrowdSec bans".into(),
            ..args(&k)
        };
        spawn(&k.ctx(Some("ps")), &a).unwrap();
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.role == Role::Cook)
            .unwrap();
        assert_eq!(cook.name, "ACME-3609 crowdsec-bans");
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("tab_create w1 ACME-3609 crowdsec-bans@t ")),
            "{:?}",
            k.api.calls()
        );
        let t = k.ledger.task_of(cook.id).unwrap().unwrap();
        assert_eq!(
            (t.r#ref.as_deref(), t.short.as_deref()),
            (Some("ACME-3609"), Some("crowdsec-bans"))
        );
    }

    #[test]
    fn spawn_without_ref_uses_the_task_id() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                short: "fix thing".into(),
                ..args(&k)
            },
        )
        .unwrap();
        assert!(
            k.ledger
                .live_agents()
                .unwrap()
                .iter()
                .any(|a| a.name == "T-1 fix-thing")
        );
    }

    #[test]
    fn an_intake_task_is_hired_only_with_a_ref() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "intake-1", "human").unwrap();
        let a = SpawnArgs {
            task: "intake-1".into(),
            short: "key alert".into(),
            ..args(&k)
        };
        let e = spawn(&k.ctx(Some("ps")), &a).unwrap_err().to_string();
        assert!(e.contains("--ref"), "{e}");
        // A handoff to a live cook is held to the same rule.
        let e = spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                to: Some("x".into()),
                ..a.clone()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("--ref"), "{e}");
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                r#ref: Some("NOV-812".into()),
                ..a
            },
        )
        .unwrap();
        assert!(
            k.ledger
                .live_agents()
                .unwrap()
                .iter()
                .any(|a| a.name == "NOV-812 key-alert")
        );
    }

    #[test]
    fn spawn_refuses_a_bad_ref() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let e = spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                r#ref: Some("a b".into()),
                ..args(&k)
            },
        )
        .unwrap_err();
        assert!(e.to_string().contains("--ref"), "{e}");
    }

    #[test]
    fn spawn_requires_steps_when_templates_exist() {
        let mut k = Kit::new();
        with_bugfix(&mut k);
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let e = spawn(&k.ctx(Some("ps")), &args(&k)).unwrap_err();
        assert!(
            e.to_string().contains("--steps") && e.to_string().contains("bugfix"),
            "{e}"
        );
        let e = spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                steps: Some("nope".into()),
                ..args(&k)
            },
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("nope") && e.to_string().contains("bugfix"),
            "{e}"
        );
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                steps: Some("bugfix".into()),
                ..args(&k)
            },
        )
        .unwrap();
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.role == Role::Cook)
            .unwrap();
        let s = k
            .ledger
            .steps(k.ledger.open_task_row(cook.id).unwrap().unwrap())
            .unwrap();
        assert_eq!(s.template.as_deref(), Some("bugfix"));
        let got: Vec<(&str, bool)> = s
            .items
            .iter()
            .map(|x| (x.title.as_str(), x.required))
            .collect();
        assert_eq!(got, [("fix", false), ("deploy", true)]);
        let text = brief_text(&k);
        assert!(
            text.contains("bugfix") && text.contains("a bug in code that ships to prod"),
            "{text}"
        );
        assert!(
            text.contains("2. deploy (required)") && text.contains("kitchen steps done N"),
            "{text}"
        );
        assert!(
            !text.contains("split"),
            "no split step, no split rule: {text}"
        );
    }

    #[test]
    fn the_brief_asks_to_split_a_split_step() {
        let mut k = Kit::new();
        let tpl: crate::config::StepTemplate =
            toml::from_str("when = \"x\"\nsteps = [{ title = \"fix\", split = true }, { title = \"deploy\", required = true }]")
                .unwrap();
        k.cfg.defaults.step_templates.insert("bugfix".into(), tpl);
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                steps: Some("bugfix".into()),
                ..args(&k)
            },
        )
        .unwrap();
        let text = brief_text(&k);
        assert!(
            text.contains("1. fix (split it first)") && text.contains("kitchen steps split N"),
            "{text}"
        );
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.role == Role::Cook)
            .unwrap();
        let s = k
            .ledger
            .steps(k.ledger.open_task_row(cook.id).unwrap().unwrap())
            .unwrap();
        assert!(s.items[0].split && !s.items[1].split);
    }

    #[test]
    fn spawn_steps_none_gives_an_empty_list() {
        let mut k = Kit::new();
        with_bugfix(&mut k);
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                steps: Some("none".into()),
                ..args(&k)
            },
        )
        .unwrap();
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.role == Role::Cook)
            .unwrap();
        let s = k
            .ledger
            .steps(k.ledger.open_task_row(cook.id).unwrap().unwrap())
            .unwrap();
        assert_eq!((s.template.as_deref(), s.items.len()), (Some("none"), 0));
    }

    #[test]
    fn spawn_steps_optional_without_templates() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.role == Role::Cook)
            .unwrap();
        let s = k
            .ledger
            .steps(k.ledger.open_task_row(cook.id).unwrap().unwrap())
            .unwrap();
        assert!(s.items.is_empty() && s.template.is_none());
        // The brief still offers an optional plan.
        assert!(brief_text(&k).contains("kitchen steps add"));
    }

    #[test]
    fn fix_task_takes_the_jobs_template() {
        let mut k = Kit::new();
        with_bugfix(&mut k);
        let root = k.cfg.tenants[0].root.clone();
        std::fs::create_dir_all(root.join(".kitchen")).unwrap();
        std::fs::write(
            root.join(".kitchen").join("checks.toml"),
            "[[job]]\nid = \"server\"\ncommand = [\"x\"]\nschedule = \"every 1h\"\nsteps = \"bugfix\"\n",
        )
        .unwrap();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "fix-server", "human").unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                task: "fix-server".into(),
                ..args(&k)
            },
        )
        .unwrap();
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.role == Role::Cook)
            .unwrap();
        let s = k
            .ledger
            .steps(k.ledger.open_task_row(cook.id).unwrap().unwrap())
            .unwrap();
        assert_eq!(s.template.as_deref(), Some("bugfix"));
    }

    #[test]
    fn spawn_brief_names_the_tenant_language() {
        let mut k = Kit::new();
        k.cfg.tenants[0].language = Some(crate::lang::Lang::Ru);
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        let dir = k.dir.path().join("state").join("briefs");
        let brief = std::fs::read_dir(dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let text = std::fs::read_to_string(brief).unwrap();
        assert!(
            text.contains("in **Russian**") && text.contains("kitchen jobs report --note"),
            "{text}"
        );
    }

    #[test]
    fn fix_task_brief_says_done_only_when_live() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "fix-server", "human").unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                task: "fix-server".into(),
                ..args(&k)
            },
        )
        .unwrap();
        let text = brief_text(&k);
        assert!(
            text.contains("only once the fix is live") && text.contains("scheduled check `server`"),
            "{text}"
        );
        assert!(!text.contains("{fix_rule}"), "{text}");
    }

    #[test]
    fn a_brief_says_what_the_human_allows() {
        for (allow, named) in [(vec![], false), (vec![crate::allow::Allow::Ship], true)] {
            let mut k = Kit::new();
            k.cfg.tenants[0].allow = Some(allow);
            k.agent(Role::Sous, "ps");
            k.ledger.add_assignment("t", "T-1", "human").unwrap();
            spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
            let text = brief_text(&k);
            assert_eq!(text.contains("     - `ship`: merge"), named, "{text}");
            assert!(
                text.contains("one question a task") && !text.contains("{access}"),
                "{text}"
            );
        }
    }

    #[test]
    fn a_plain_task_brief_has_no_fix_rule() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        let text = brief_text(&k);
        assert!(
            !text.contains("only once the fix is live") && !text.contains("{fix_rule}"),
            "{text}"
        );
    }

    #[test]
    fn spawn_rejects_unsafe_model_and_quotes_the_prompt() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let mut a = args(&k);
        a.model = Some("haiku; Remove-Item -Recurse C:/".into());
        let e = spawn(&k.ctx(Some("ps")), &a).unwrap_err().to_string();
        assert!(e.contains("model"), "{e}");
        assert_eq!(k.api.count("tab_create"), 0);
        a.model = Some("claude-haiku-5-5".into());
        spawn(&k.ctx(Some("ps")), &a).unwrap();
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains(" 'Read "),
            "prompt is single-quoted: {launch}"
        );
    }

    #[test]
    fn a_cook_in_a_worktree_keeps_its_own_style() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        // A worktree's own local settings set the style.
        let root = crate::worktrees::testgit::init(&k.cfg.tenants[0].root);
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::write(
            root.join(".claude/settings.local.json"),
            r#"{"outputStyle":"Explanatory"}"#,
        )
        .unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                worktree: true,
                ..args(&k)
            },
        )
        .unwrap();
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        // Only the cook's own key is added: prompt suggestions off.
        let file = launch
            .split_once("--settings '")
            .expect("flag")
            .1
            .split_once('\'')
            .unwrap()
            .0;
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"promptSuggestionEnabled": false}),
            "{launch}"
        );
    }

    #[test]
    fn a_plain_cook_s_worktree_gets_no_claude_settings() {
        let mut k = Kit::new();
        k.cfg.tenants[0].agent = Some("codex".into());
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let root = crate::worktrees::testgit::init(&k.cfg.tenants[0].root);
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::write(root.join(".claude/settings.local.json"), "{}").unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                worktree: true,
                ..args(&k)
            },
        )
        .unwrap();
        let wt = root.join(".claude").join("worktrees").join("t-1");
        assert!(wt.is_dir());
        assert!(
            !wt.join(".claude").join("settings.local.json").exists(),
            "Claude's settings serve a Claude cook only"
        );
    }

    #[test]
    fn spawn_worktree_is_recorded_as_cwd() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        crate::worktrees::testgit::init(&k.cfg.tenants[0].root);
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                worktree: true,
                ..args(&k)
            },
        )
        .unwrap();
        let rows = k.ledger.task_worktrees("t", "T-1").unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].is_cwd);
        assert!(
            rows[0].path.ends_with("/.claude/worktrees/t-1"),
            "{}",
            rows[0].path
        );
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.role == Role::Cook)
            .unwrap();
        assert_eq!(rows[0].agent_id, cook.id);
    }

    #[test]
    fn spawn_worktree_refuses_a_folder_that_is_not_its_own() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let root = crate::worktrees::testgit::init(&k.cfg.tenants[0].root);
        std::fs::create_dir_all(root.join(".claude").join("worktrees").join("t-1")).unwrap();
        let e = spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                worktree: true,
                ..args(&k)
            },
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("exists and is not this task's worktree"), "{e}");
    }

    #[test]
    fn a_brief_lists_the_tenant_repos_and_the_worktree_rule() {
        let mut k = Kit::new();
        let code = crate::worktrees::testgit::init(&k.dir.path().join("code"));
        k.cfg.tenants[0].repos = vec![code.to_string_lossy().into_owned()];
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        let brief = std::fs::read_dir(k.dir.path().join("state").join("briefs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let text = std::fs::read_to_string(brief).unwrap();
        // git names the repo by its canonical path (a CI runner's temp is a short or linked one).
        let top = crate::config::normalize(&crate::worktrees::repos::canonical(&code));
        assert!(text.contains(&top), "{text}");
        assert!(text.contains("kitchen wt add <repo>"), "{text}");
        assert!(!text.contains("{repos}"), "{text}");
    }

    #[test]
    fn a_settings_failure_opens_no_tab_and_leaves_no_cook() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let state = k.dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("agent-settings"), "not a dir").unwrap();
        assert!(spawn(&k.ctx(Some("ps")), &args(&k)).is_err());
        assert_eq!(k.api.count("tab_create"), 0, "{:#?}", k.api.calls());
        assert!(
            !k.ledger
                .live_agents()
                .unwrap()
                .iter()
                .any(|a| a.role == Role::Cook)
        );
        // The assignment is released: a retry can hire.
        assert!(k.ledger.has_assignment("t", "T-1", "human").unwrap());
    }

    #[test]
    fn spawn_uses_cook_cmd_with_tenant_override() {
        let mut k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        k.cfg.defaults.cook_cmd = Some(vec![
            "claude".into(),
            "--settings".into(),
            "lean.json".into(),
        ]);
        let mut a = args(&k);
        a.model = None;
        spawn(&k.ctx(Some("ps")), &a).unwrap();
        let launch = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains("claude --settings lean.json --name 'T-1 fixer@t' 'Read "),
            "{launch}"
        );

        k.cfg.tenants[0].cook_cmd = Some(vec!["claude-t".into()]);
        a.task = "T-2".into();
        spawn(&k.ctx(Some("ps")), &a).unwrap();
        let launch = k
            .api
            .calls()
            .into_iter()
            .rfind(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(
            launch.contains("claude-t --settings '")
                && launch.contains(".json' --name 'T-2 fixer@t' 'Read "),
            "{launch}"
        );
    }

    #[test]
    fn spawn_refuses_unassigned_task_without_side_effects() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let e = spawn(&k.ctx(Some("ps")), &args(&k)).unwrap_err();
        assert_eq!(exit_code(&e), Some(4));
        assert!(e.to_string().contains("not assigned"), "{e}");
        assert_eq!(k.api.count("tab_create"), 0);
    }

    fn plan_mode(k: &Kit) {
        k.ledger
            .set_autonomy_override("t", crate::config::Autonomy::Plan)
            .unwrap();
    }

    fn plan_assignment(k: &Kit, task: &str) {
        // Stand-in for an approved plan item until `plan approve` exists.
        k.ledger.add_assignment("t", task, "plan").unwrap();
    }

    #[test]
    fn spawn_in_plan_mode_consumes_the_plan_assignment_not_the_human_one() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        plan_mode(&k);
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        plan_assignment(&k, "T-1");
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        assert!(
            k.ledger.has_assignment("t", "T-1", "human").unwrap(),
            "human row untouched"
        );
        assert!(
            !k.ledger.has_assignment("t", "T-1", "plan").unwrap(),
            "plan row consumed"
        );
    }

    #[test]
    fn spawn_consumes_exactly_one_assignment() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        plan_mode(&k);
        plan_assignment(&k, "T-1");
        plan_assignment(&k, "T-1");
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        assert!(
            k.ledger.has_assignment("t", "T-1", "plan").unwrap(),
            "one left"
        );
    }

    #[test]
    fn failed_tab_create_releases_everything() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        k.api.fail.borrow_mut().insert("tab_create");
        assert!(spawn(&k.ctx(Some("ps")), &args(&k)).is_err());
        assert!(
            k.ledger.has_assignment("t", "T-1", "human").unwrap(),
            "assignment released"
        );
        assert_eq!(k.ledger.live_agents().unwrap().len(), 1, "only the sous");
        assert_eq!(k.ledger.active_cooks("t").unwrap(), 0);
    }

    #[test]
    fn failed_launch_closes_the_tab_and_releases() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        k.api.fail.borrow_mut().insert("send_text");
        assert!(spawn(&k.ctx(Some("ps")), &args(&k)).is_err());
        assert_eq!(k.api.count("close_tab"), 1);
        assert!(k.ledger.has_assignment("t", "T-1", "human").unwrap());
        assert_eq!(k.ledger.live_agents().unwrap().len(), 1);
    }

    #[test]
    fn cook_pane_is_bound_before_claude_launches() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.name == "T-1 fixer")
            .unwrap();
        assert!(cook.pane_id.starts_with("fp"), "{}", cook.pane_id);
        assert_eq!(cook.state, "unknown");
    }

    #[test]
    fn brief_file_name_carries_the_agent_id() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let out = spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        let id: i64 = out
            .trim_start_matches("cook #")
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let name = std::fs::read_dir(k.dir.path().join("state").join("briefs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with(&format!("{id}-")), "{name}");
    }

    #[test]
    fn force_is_for_the_human_not_for_another_tenants_agent() {
        let k = Kit::new();
        k.api.add_pane("pu", "w1", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Sous),
                pane_id: "pu".into(),
                name: "sous-u".into(),
                ..Default::default()
            })
            .unwrap();
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let mut a = args(&k);
        a.force = true;
        let e = spawn(&k.ctx(Some("pu")), &a).unwrap_err();
        assert_eq!(exit_code(&e), Some(4), "{e}");
        assert_eq!(k.api.count("tab_create"), 0);
        spawn(&k.ctx(None), &a).unwrap();
    }

    fn hire_args() -> Hire {
        Hire {
            tenant: "t".into(),
            task: "daily-wrap-1123-1900".into(),
            title: "⏲ daily-wrap".into(),
            name: "daily-wrap".into(),
            brief: "Scheduled run of job `daily-wrap`.".into(),
            job: "daily-wrap".into(),
            model: None,
        }
    }

    #[test]
    fn hire_needs_no_assignment_and_parents_the_sous() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let id = hire(&k.ctx(None), &hire_args()).unwrap();
        let cook = k.ledger.agent(id).unwrap().unwrap();
        assert_eq!(cook.parent_id, Some(sous));
        assert_eq!(cook.job.as_deref(), Some("daily-wrap"));
        assert_eq!(cook.title.as_deref(), Some("⏲ daily-wrap"));
        assert_ne!(cook.pane_id, "", "the pane is bound");
        assert_eq!(k.ledger.task_of(id).unwrap().unwrap().status, "in progress");
        let briefs: Vec<_> = std::fs::read_dir(k.dir.path().join("state").join("briefs"))
            .unwrap()
            .collect();
        let text = std::fs::read_to_string(briefs[0].as_ref().unwrap().path()).unwrap();
        assert!(
            text.contains("**cook `daily-wrap`**")
                && text.ends_with("Scheduled run of job `daily-wrap`."),
            "{text}"
        );
    }

    #[test]
    fn hire_without_a_sous_has_no_parent() {
        let k = Kit::new();
        let id = hire(&k.ctx(None), &hire_args()).unwrap();
        assert_eq!(k.ledger.agent(id).unwrap().unwrap().parent_id, None);
    }

    #[test]
    fn hire_consumes_no_human_assignment() {
        let k = Kit::new();
        k.ledger
            .add_assignment("t", "daily-wrap-1123-1900", "human")
            .unwrap();
        hire(&k.ctx(None), &hire_args()).unwrap();
        assert!(
            k.ledger
                .has_assignment("t", "daily-wrap-1123-1900", "human")
                .unwrap(),
            "left for the human's own cook"
        );
    }

    #[test]
    fn hire_respects_max_cooks_and_budget() {
        let mut k = Kit::new();
        k.cfg.tenants[0].max_cooks = 0;
        match hire(&k.ctx(None), &hire_args()) {
            Err(HireError::Denied(m)) => {
                assert!(m.contains("max_cooks") || m.contains("cooks"), "{m}")
            }
            other => panic!("expected a denial, got {other:?}"),
        }
        k.cfg.tenants[0].max_cooks = 3;
        k.cfg.tenants[0].daily_budget_usd = 0.0;
        assert!(matches!(
            hire(&k.ctx(None), &hire_args()),
            Err(HireError::Denied(_))
        ));
        assert_eq!(k.api.count("tab_create"), 0);
        assert!(
            k.ledger.live_agents().unwrap().is_empty(),
            "a denial leaves no cook behind"
        );
    }

    #[test]
    fn hire_creates_a_missing_workspace() {
        let k = Kit::new();
        k.api.snapshot.borrow_mut().workspaces.clear();
        hire(&k.ctx(None), &hire_args()).unwrap();
        assert_eq!(
            k.api.count("workspace_create ws-t"),
            1,
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn scheduled_launch_prompt_is_from_kitchen() {
        let k = Kit::new();
        let id = hire(&k.ctx(None), &hire_args()).unwrap();
        assert_eq!(k.ledger.prompts_to(id).unwrap()[0].0, "kitchen");
    }

    #[test]
    fn spawn_requires_tenant_workspace() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        k.api.snapshot.borrow_mut().workspaces.clear();
        let e = spawn(&k.ctx(Some("ps")), &args(&k))
            .unwrap_err()
            .to_string();
        assert!(e.contains("start-sous"), "{e}");
    }

    // ----- adopting an existing thread (`--resume`) -----

    /// A session that ran in the tenant root, 50 000 tokens so far, assigned as cook
    /// `umbrella` for T-9.
    fn adoptable(k: &Kit, id: &str) {
        let dir = k.dir.path().join("projects").join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let root = k.cfg.tenants[0].root.clone();
        let lines = [
            serde_json::json!({"type": "user", "cwd": root.to_string_lossy()}).to_string(),
            serde_json::json!({"type": "assistant", "message": {"usage": {"input_tokens": 49_000, "output_tokens": 1_000}}})
                .to_string(),
        ];
        std::fs::write(dir.join(format!("{id}.jsonl")), lines.join("\n") + "\n").unwrap();
        k.ledger
            .add_session_assignment("t", "T-9", id, "claude", "umbrella", &root)
            .unwrap();
    }

    fn resume_args() -> SpawnArgs {
        SpawnArgs {
            tenant: "t".into(),
            task: "T-9".into(),
            title: "Umbrella".into(),
            r#ref: None,
            short: String::new(),
            steps: None,
            prompt_file: None,
            worktree: false,
            model: None,
            profile: None,
            allow_commis: false,
            force: false,
            resume: true,
            to: None,
        }
    }

    fn brief_text(k: &Kit) -> String {
        let f = std::fs::read_dir(k.dir.path().join("state").join("briefs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        std::fs::read_to_string(f.path()).unwrap()
    }

    #[test]
    fn spawn_resume_continues_the_session_in_a_kitchen_tab() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        adoptable(&k, "s-1");
        let out = spawn(&k.ctx(Some("ps")), &resume_args()).unwrap();
        assert!(out.starts_with("cook #"), "{out}");

        let calls = k.api.calls();
        let at = |p: &str| {
            calls
                .iter()
                .position(|c| c.starts_with(p))
                .unwrap_or_else(|| panic!("{p}: {calls:#?}"))
        };
        let tab = at("tab_create w1 umbrella@t ");
        let pane = calls[tab + 1..]
            .iter()
            .find_map(|c| c.strip_prefix("send_text "))
            .unwrap()
            .split(' ')
            .next()
            .unwrap();
        // The brief rides on the resume command, like a new cook's: Claude sends it after any
        // start-up dialog (folder trust, resume from summary).
        let resume = at(&format!("send_text {pane} claude --settings '"));
        assert!(
            calls[resume].contains(".json' --name 'umbrella@t' --resume 's-1' 'Read "),
            "{}",
            calls[resume]
        );
        assert!(tab < resume, "{calls:#?}");
        assert!(
            !calls.iter().any(|c| c.starts_with("agent_prompt")),
            "{calls:#?}"
        );

        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.name == "umbrella")
            .expect("cook");
        assert_eq!(cook.session_id.as_deref(), Some("s-1"));
        assert!(
            k.ledger.session_assignment("t", "T-9").unwrap().is_none(),
            "consumed"
        );
        let brief = brief_text(&k);
        assert!(
            brief.contains("You are continuing your own earlier conversation."),
            "{brief}"
        );
        assert!(
            brief.contains("The work of this task is the conversation above"),
            "{brief}"
        );
        k.ledger.set_usage(cook.id, 52_000, 1, 1).unwrap();
        assert_eq!(
            k.ledger
                .tokens_today("t", &crate::ledger::local_day())
                .unwrap(),
            Some(2_000)
        );
        let ev = k.ledger.events_of_kind("cook_hired").unwrap();
        assert!(
            ev.iter().any(|e| e.contains("\"resumed\":\"s-1\"")),
            "{ev:?}"
        );
    }

    #[test]
    fn spawn_resume_refuses_when_the_session_is_open_in_a_pane() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        adoptable(&k, "s-1");
        k.api.add_pane("px", "w1", crate::herdr::AgentStatus::Idle);
        k.api.set_session("px", "id", "s-1");
        let e = spawn(&k.ctx(Some("ps")), &resume_args()).unwrap_err();
        assert_eq!(exit_code(&e), Some(4), "{e}");
        assert!(e.to_string().contains("close it first"), "{e}");
        assert!(
            k.ledger
                .live_agents()
                .unwrap()
                .iter()
                .all(|a| a.role != Role::Cook)
        );
        assert!(
            k.ledger.session_assignment("t", "T-9").unwrap().is_some(),
            "not consumed"
        );
    }

    #[test]
    fn spawn_resume_keeps_the_assigned_name() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        adoptable(&k, "s-1");
        let e = spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                short: "other".into(),
                ..resume_args()
            },
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("umbrella") && e.to_string().contains("--short"),
            "{e}"
        );
        spawn(&k.ctx(Some("ps")), &resume_args()).unwrap();
        assert!(
            k.ledger
                .live_agents()
                .unwrap()
                .iter()
                .any(|a| a.name == "umbrella")
        );
    }

    #[test]
    fn resume_without_a_session_assignment_is_refused() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-9", "human").unwrap();
        let e = spawn(&k.ctx(Some("ps")), &resume_args()).unwrap_err();
        assert_eq!(exit_code(&e), Some(4), "{e}");
        assert!(
            e.to_string().contains("no session assignment for T-9"),
            "{e}"
        );
        assert!(
            k.ledger.has_assignment("t", "T-9", "human").unwrap(),
            "plain row untouched"
        );
    }

    #[test]
    fn plain_spawn_refuses_a_session_assignment() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        adoptable(&k, "s-1");
        let a = SpawnArgs {
            task: "T-9".into(),
            ..args(&k)
        };
        let e = spawn(&k.ctx(Some("ps")), &a).unwrap_err();
        assert_eq!(exit_code(&e), Some(4), "{e}");
        assert!(e.to_string().contains("use --resume"), "{e}");
    }

    #[test]
    fn resume_works_in_plan_mode_with_the_session_assignment() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        plan_mode(&k);
        adoptable(&k, "s-1");
        spawn(&k.ctx(Some("ps")), &resume_args()).unwrap();
        assert!(k.ledger.session_assignment("t", "T-9").unwrap().is_none());
    }

    #[test]
    fn resume_still_needs_the_sous() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.agent(Role::Chef, "pc");
        adoptable(&k, "s-1");
        let e = spawn(&k.ctx(Some("pc")), &resume_args()).unwrap_err();
        assert_eq!(exit_code(&e), Some(4), "{e}");
    }

    #[test]
    fn spawn_without_resume_still_needs_short_and_prompt_file() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        let e = spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                short: String::new(),
                ..args(&k)
            },
        )
        .unwrap_err();
        assert!(e.to_string().contains("--short"), "{e}");
        let e = spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                prompt_file: None,
                ..args(&k)
            },
        )
        .unwrap_err();
        assert!(e.to_string().contains("--prompt-file"), "{e}");
    }

    #[test]
    fn spawn_resume_with_a_brief_appends_it() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        adoptable(&k, "s-1");
        let brief = k.dir.path().join("b.md");
        std::fs::write(&brief, "Do not touch prod.").unwrap();
        spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                prompt_file: Some(brief),
                ..resume_args()
            },
        )
        .unwrap();
        let text = brief_text(&k);
        assert!(
            text.contains("You are continuing") && text.ends_with("Do not touch prod."),
            "{text}"
        );
    }

    #[test]
    fn spawn_resume_refuses_a_worktree() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        adoptable(&k, "s-1");
        let e = spawn(
            &k.ctx(Some("ps")),
            &SpawnArgs {
                worktree: true,
                ..resume_args()
            },
        )
        .unwrap_err();
        assert!(e.to_string().contains("--worktree"), "{e}");
    }

    #[test]
    fn spawn_resume_refuses_when_the_transcript_is_gone() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        adoptable(&k, "s-1");
        std::fs::remove_file(k.dir.path().join("projects").join("p").join("s-1.jsonl")).unwrap();
        let e = spawn(&k.ctx(Some("ps")), &resume_args()).unwrap_err();
        assert_eq!(exit_code(&e), Some(4), "{e}");
        assert!(e.to_string().contains("no transcript"), "{e}");
        assert!(
            k.ledger.session_assignment("t", "T-9").unwrap().is_some(),
            "not consumed"
        );
        assert!(!k.api.calls().iter().any(|c| c.starts_with("tab_create")));
    }

    #[test]
    fn failed_launch_of_an_adopted_cook_leaves_no_baseline() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        adoptable(&k, "s-1");
        k.api.fail.borrow_mut().insert("tab_create");
        assert!(spawn(&k.ctx(Some("ps")), &resume_args()).is_err());
        k.api.fail.borrow_mut().clear();
        // SQLite may hand the deleted id to the next cook: it must not inherit a baseline.
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        let cook = k
            .ledger
            .live_agents()
            .unwrap()
            .into_iter()
            .find(|a| a.name == "T-1 fixer")
            .unwrap();
        k.ledger.set_usage(cook.id, 1_000, 1, 1).unwrap();
        assert_eq!(
            k.ledger
                .tokens_today("t", &crate::ledger::local_day())
                .unwrap(),
            Some(1_000)
        );
    }

    #[test]
    fn another_tenants_sous_learns_nothing_about_a_session_assignment() {
        let mut k = Kit::new();
        let mut u = k.cfg.tenants[0].clone();
        u.id = "u".into();
        u.root = k.dir.path().join("repo-u");
        k.cfg.tenants.push(u);
        k.api.add_pane("pu", "w1", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Sous),
                pane_id: "pu".into(),
                name: "sous-u".into(),
                ..Default::default()
            })
            .unwrap();
        adoptable(&k, "s-1");
        for a in [
            resume_args(),
            SpawnArgs {
                short: "x".into(),
                ..resume_args()
            },
            SpawnArgs {
                task: "T-9".into(),
                ..args(&k)
            },
        ] {
            let e = spawn(&k.ctx(Some("pu")), &a).unwrap_err().to_string();
            assert!(!e.contains("s-1") && !e.contains("umbrella"), "{e}");
        }
    }

    #[test]
    fn a_normal_brief_has_no_adopted_line() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.ledger.add_assignment("t", "T-1", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &args(&k)).unwrap();
        let text = brief_text(&k);
        assert!(
            !text.contains("You are continuing") && !text.contains("{lead}"),
            "{text}"
        );
        assert!(!text.contains("You are the same cook"), "{text}");
    }

    #[test]
    fn a_continuing_brief_tells_the_cook_it_is_the_same_cook() {
        let k = Kit::new();
        let a = args(&k);
        let target = Target {
            name: "fixer",
            adopt: None,
            continuing: true,
            steps: None,
            profile: None,
        };
        let (brief, _) = prepare(
            &k.ctx(None),
            &a,
            &target,
            k.cfg.tenant("t").unwrap(),
            "Next thing.",
            7,
            "claude",
        )
        .unwrap();
        let text = std::fs::read_to_string(brief).unwrap();
        assert!(text.contains("You are the same cook, now named `fixer` after this task. Your previous task is closed"), "{text}");
        assert!(
            !text.contains("continuing your own earlier conversation"),
            "{text}"
        );
        assert!(text.ends_with("Next thing."), "{text}");
    }
}
