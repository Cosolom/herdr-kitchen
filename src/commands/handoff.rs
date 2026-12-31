//! `kitchen spawn --to <cook>`: the sous hands an assigned task to a live cook already on the
//! topic. A cook with no open task gets it at once; a busy cook gets it from the bus right
//! after its `kitchen done` (`deliver`).

use anyhow::Context;

use super::spawn::{DENIED, SpawnArgs, Target, prepare};
use super::{Ctx, exit};
use crate::gates;
use crate::herdr::{AgentStatus, HerdrApi};
use crate::ledger::{Handoff, Ledger, Role};

/// Hand `a.task` to the live cook named `to` of `a.tenant`.
pub fn hand(ctx: &Ctx, a: &SpawnArgs, to: &str) -> anyhow::Result<String> {
    if a.worktree || a.model.is_some() || a.profile.is_some() || a.resume || a.allow_commis {
        anyhow::bail!(
            "--to keeps the cook's directory, model, profile and commis setting: drop --worktree, \
             --model, --profile, --resume and --allow-commis"
        );
    }
    let Some(prompt_file) = &a.prompt_file else {
        anyhow::bail!("pass --prompt-file")
    };
    let tenant = ctx.cfg.tenant(&a.tenant)?;
    let caller = ctx.caller()?;
    // Who may hand at all, before anything about the tenant's cooks is read.
    gates::check_handoff(
        ctx.cfg,
        ctx.ledger,
        tenant,
        caller.as_ref(),
        &a.task,
        a.force,
        false,
    )
    .map_err(|d| exit(DENIED, d.to_string()))?;
    // The full name or its ref alone (spec 2026-12-10-kitchen-names-and-steps §4).
    let mut found: Vec<_> = ctx
        .ledger
        .live_agents()?
        .into_iter()
        .filter(|c| {
            c.role == Role::Cook
                && c.tenant.as_deref() == Some(tenant.id.as_str())
                && crate::names::matches(&c.name, to)
                && !c.pane_id.starts_with("starting:")
        })
        .collect();
    if found.len() > 1 {
        let names: Vec<_> = found.iter().map(|c| c.name.as_str()).collect();
        return Err(exit(
            DENIED,
            format!(
                "{to} names several live cooks: {}; pass the full name",
                names.join(", ")
            ),
        ));
    }
    let cook = found
        .pop()
        .ok_or_else(|| exit(DENIED, format!("no live cook {to} in {}", tenant.id)))?;
    let (r, short) = super::spawn::names_of(a)?;
    let new_name = crate::names::compose(r.as_deref().unwrap_or(&a.task), &short);
    let steps = super::spawn::resolve_steps(ctx.cfg, &tenant.id, &a.task, a.steps.as_deref())?;
    let steps_json = steps.as_ref().map(|(tpl, items)| {
        let items: Vec<_> = items
            .iter()
            .map(|s| serde_json::json!([s.title, s.required, s.split]))
            .collect();
        serde_json::json!({"template": tpl, "items": items}).to_string()
    });
    if cook.job.is_some() {
        return Err(exit(
            DENIED,
            format!("{to} is a scheduled cook: it belongs to its job"),
        ));
    }
    let limit = tenant.retro_threshold_k(&ctx.cfg.defaults);
    if let Some(k) = cook.ctx_k
        && k >= i64::from(limit)
    {
        return Err(exit(
            DENIED,
            format!("cook {to} is at {k}k context (threshold {limit}k); hire a fresh cook"),
        ));
    }
    let body = std::fs::read_to_string(prompt_file)
        .with_context(|| format!("reading brief {}", prompt_file.display()))?;
    let sender = ctx.sender()?;
    // The cook keeps the profile it has; its rules go into this brief too.
    let profile = ctx
        .ledger
        .profile_of(cook.id)?
        .and_then(|p| ctx.cfg.profiles(tenant).remove(&p));
    let target = Target {
        name: &new_name,
        adopt: None,
        continuing: true,
        steps: steps.as_ref(),
        profile: profile.as_ref(),
    };

    // One transaction: re-check the gates, consume the assignment for this cook, write the
    // brief and record the handoff. A refusal leaves the assignment unconsumed.
    let (handoff, busy) = ctx.ledger.immediate(|l| {
        let busy = l.task_of(cook.id)?.is_some_and(|t| t.ended_at.is_none());
        gates::check_handoff(ctx.cfg, l, tenant, caller.as_ref(), &a.task, a.force, !busy)
            .map_err(|d| exit(DENIED, d.to_string()))?;
        if let Some(q) = l.queued_handoff(cook.id)? {
            return Err(exit(
                DENIED,
                format!("cook {to} already has {} queued", q.task_id),
            ));
        }
        let mode = gates::effective_autonomy(ctx.cfg, l, tenant);
        if let Some(source) = gates::assignment_source(mode)
            && !l.reserve_assignment(&tenant.id, &a.task, source, cook.id)?
        {
            return Err(exit(
                DENIED,
                format!("no unconsumed {source} assignment for {}", a.task),
            ));
        }
        // The plan approved the cook by the name it takes for this task, or (a plan approved
        // before v15) by the name it has now.
        if let Some(item) = l.reserved_plan_item_for(cook.id, &a.task)?
            && item.name != new_name
            && item.name != cook.name
        {
            return Err(exit(
                DENIED,
                format!("{} was approved for cook {}", a.task, item.name),
            ));
        }
        let (brief, _) = prepare(ctx, a, &target, tenant, &body, cook.id, &cook.kind)?;
        let brief = brief.display().to_string();
        let id = l.add_handoff(&tenant.id, cook.id, &a.task, &a.title, &brief, &sender)?;
        l.set_handoff_names(id, r.as_deref(), &short, steps_json.as_deref())?;
        Ok((
            Handoff {
                id,
                tenant: tenant.id.clone(),
                agent_id: cook.id,
                task_id: a.task.clone(),
                title: a.title.clone(),
                brief,
                sender: sender.clone(),
                r#ref: r.clone(),
                short: Some(short.clone()),
                steps: steps_json.clone(),
            },
            busy,
        ))
    })?;
    ctx.ledger.log_event(
        "task_queued",
        &serde_json::json!({"agent": cook.id, "task": a.task, "busy": busy}),
    )?;
    let queued = " (queued: it gets it after its current task)";
    let who = if new_name == cook.name {
        new_name.clone()
    } else {
        format!("{}, named {new_name} with it", cook.name)
    };
    // A cook that ran `done` may still be writing its summary: the bus delivers once it is idle.
    let idle = ctx
        .api
        .snapshot()
        .ok()
        .and_then(|s| s.pane(&cook.pane_id).map(|p| ready(p.agent_status)));
    if busy || idle != Some(true) {
        return Ok(format!("handed {} to cook {who}{queued}", a.task));
    }
    match deliver(ctx.api, ctx.ledger, &handoff) {
        Ok(true) => Ok(format!("handed {} to cook {who}", a.task)),
        // The bus got there first.
        Ok(false) => Ok(format!("handed {} to cook {who}", a.task)),
        // The bus retries on its next tick.
        Err(e) => Ok(format!(
            "handed {} to cook {who}{queued}; delivery failed: {e:#}",
            a.task
        )),
    }
}

/// The delivered task's names and steps, and the cook's new name (inside the delivery).
fn take_names(l: &Ledger, h: &Handoff, name: &str) -> anyhow::Result<()> {
    let Some(short) = &h.short else { return Ok(()) };
    l.rename_agent(h.agent_id, name)?;
    let steps = h
        .steps
        .as_deref()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .map(|v| {
            let tpl = v["template"]
                .as_str()
                .unwrap_or(crate::config::NO_STEPS)
                .to_string();
            let items = v["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| {
                    Some(crate::ledger::StepIn {
                        title: i[0].as_str()?.to_string(),
                        required: i[1].as_bool().unwrap_or(false),
                        split: i[2].as_bool().unwrap_or(false),
                    })
                })
                .collect();
            (tpl, items)
        });
    super::spawn::record_task(
        l,
        h.agent_id,
        Some(&(h.r#ref.clone(), short.clone())),
        steps.as_ref(),
    )
}

/// A cook's pane can take its next task: not working and not blocked on a dialog.
pub fn ready(status: AgentStatus) -> bool {
    matches!(status, AgentStatus::Idle | AgentStatus::Done)
}

/// Make the handoff the cook's current task and prompt the cook to read its brief. The prompt
/// goes out inside the transaction: a failed prompt rolls back and the handoff stays queued.
/// Returns false, doing nothing, when the handoff is no longer queued (another path delivered
/// it) or the cook has an open task again.
pub fn deliver(api: &dyn HerdrApi, ledger: &Ledger, h: &Handoff) -> anyhow::Result<bool> {
    let cook = ledger
        .agent(h.agent_id)?
        .ok_or_else(|| anyhow::anyhow!("agent #{} is gone", h.agent_id))?;
    let first = format!("Read {} and follow it.", h.brief);
    // A handoff queued before v15 has no short: the cook keeps its name.
    let name = match &h.short {
        Some(short) => crate::names::compose(h.r#ref.as_deref().unwrap_or(&h.task_id), short),
        None => cook.name.clone(),
    };
    let delivered = ledger.immediate(|l| {
        if l.task_of(h.agent_id)?.is_some_and(|t| t.ended_at.is_none())
            || !l.mark_handoff_delivered(h.id)?
        {
            return Ok(false);
        }
        l.start_next_task(h.agent_id, &h.task_id, &h.title)?;
        take_names(l, h, &name)?;
        api.agent_prompt(&cook.pane_id, &first)
            .context("prompting the cook")?;
        Ok(true)
    })?;
    if !delivered {
        return Ok(false);
    }
    super::log_prompt(ledger, h.agent_id, &h.sender, &first)?;
    ledger.log_event(
        "task_handed",
        &serde_json::json!({"agent": h.agent_id, "task": h.task_id, "name": name}),
    )?;
    super::rename::retitle(api, &cook.pane_id, &name, &h.tenant);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::spawn::{DENIED, spawn};
    use crate::commands::testkit::{Kit, exit_code};
    use crate::config::Autonomy;
    use crate::ledger::Role;

    /// A sous (`ps`) and cook `cook-p1` (pane `p1`) on `T-1`, finished when `done`.
    fn kit(done: bool) -> (Kit, i64) {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "first", cook).unwrap();
        if done {
            k.ledger.finish_task(cook, "done", None, None, "—").unwrap();
        }
        (k, cook)
    }

    fn to(k: &Kit, task: &str, cook: &str) -> SpawnArgs {
        let brief = k.dir.path().join(format!("{task}.md"));
        std::fs::write(&brief, "Do the next thing.").unwrap();
        SpawnArgs {
            tenant: "t".into(),
            task: task.into(),
            title: "Next thing".into(),
            r#ref: None,
            short: "next thing".into(),
            steps: None,
            prompt_file: Some(brief),
            worktree: false,
            model: None,
            profile: None,
            allow_commis: false,
            force: false,
            resume: false,
            to: Some(cook.into()),
        }
    }

    fn prompts(k: &Kit) -> Vec<String> {
        k.api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt p1 "))
            .collect()
    }

    fn denied(k: &Kit, a: &SpawnArgs, needle: &str) {
        let e = spawn(&k.ctx(Some("ps")), a).unwrap_err();
        assert_eq!(exit_code(&e), Some(DENIED), "{e:#}");
        assert!(format!("{e:#}").contains(needle), "{needle:?} not in {e:#}");
    }

    #[test]
    fn to_a_done_cook_delivers_at_once() {
        let (k, cook) = kit(true);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        let out = spawn(&k.ctx(Some("ps")), &to(&k, "T-2", "cook-p1")).unwrap();
        assert!(
            out.contains("handed T-2 to cook cook-p1, named T-2 next-thing")
                && !out.contains("queued"),
            "{out}"
        );
        let p = prompts(&k);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].contains("Read ") && p[0].ends_with(" and follow it."),
            "{}",
            p[0]
        );
        let a = k.ledger.agent(cook).unwrap().unwrap();
        assert_eq!(a.task_id.as_deref(), Some("T-2"));
        let t = k.ledger.task_of(cook).unwrap().unwrap();
        assert_eq!(
            (t.task_id.as_str(), t.status.as_str()),
            ("T-2", "in progress")
        );
        assert!(
            !k.ledger.has_assignment("t", "T-2", "human").unwrap(),
            "assignment consumed"
        );
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("report_metadata p1 title=T-2 next-thing"))
        );
        assert_eq!(
            k.ledger.agent(cook).unwrap().unwrap().name,
            "T-2 next-thing"
        );
        let last = k.ledger.prompts_to(cook).unwrap().pop().unwrap();
        assert_eq!(last.0, "sous t");
        assert!(k.ledger.queued_handoff(cook).unwrap().is_none());
        let brief = last
            .1
            .trim_start_matches("Read ")
            .trim_end_matches(" and follow it.");
        let text = std::fs::read_to_string(brief).unwrap();
        assert!(
            text.contains("now named `T-2 next-thing`") && text.ends_with("Do the next thing."),
            "{text}"
        );
    }

    /// Live cook `name` on pane `pane`, its task done.
    fn named(k: &Kit, pane: &str, name: &str) -> i64 {
        let id = k.agent(Role::Cook, pane);
        k.ledger.rename_agent(id, name).unwrap();
        k.ledger.create_task("t", "T-1", "first", id).unwrap();
        k.ledger.finish_task(id, "done", None, None, "—").unwrap();
        id
    }

    #[test]
    fn to_matches_ref_or_full_name() {
        let (k, _) = kit(true);
        let a = named(&k, "p2", "ACME-3609 crowdsec-bans");
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &to(&k, "T-2", "ACME-3609")).unwrap();
        assert_eq!(
            k.ledger.agent(a).unwrap().unwrap().task_id.as_deref(),
            Some("T-2")
        );
        // A cook named before v15 keeps its free-form name.
        let old = named(&k, "p3", "checkout");
        k.ledger.add_assignment("t", "T-3", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &to(&k, "T-3", "checkout")).unwrap();
        assert_eq!(
            k.ledger.agent(old).unwrap().unwrap().task_id.as_deref(),
            Some("T-3")
        );
    }

    #[test]
    fn to_an_ambiguous_ref_names_both() {
        let (k, _) = kit(true);
        named(&k, "p2", "X-1 a");
        named(&k, "p3", "X-1 b");
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        denied(&k, &to(&k, "T-2", "X-1"), "X-1 a");
        denied(&k, &to(&k, "T-2", "X-1"), "X-1 b");
        assert!(k.ledger.has_assignment("t", "T-2", "human").unwrap());
    }

    #[test]
    fn deliver_renames_the_cook() {
        let (mut k, cook) = kit(true);
        let tpl: crate::config::StepTemplate =
            toml::from_str("when = \"w\"\nsteps = [{ title = \"close\", required = true }]")
                .unwrap();
        k.cfg.defaults.step_templates.insert("bugfix".into(), tpl);
        k.ledger.add_assignment("t", "MRK-530", "human").unwrap();
        let a = SpawnArgs {
            short: "New thing".into(),
            steps: Some("bugfix".into()),
            ..to(&k, "MRK-530", "cook-p1")
        };
        spawn(&k.ctx(Some("ps")), &a).unwrap();
        assert_eq!(
            k.ledger.agent(cook).unwrap().unwrap().name,
            "MRK-530 new-thing"
        );
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("tab_rename") && c.ends_with(" MRK-530 new-thing@t")),
            "{:?}",
            k.api.calls()
        );
        let row = k.ledger.open_task_row(cook).unwrap().unwrap();
        assert_eq!(
            k.ledger.task_names(row).unwrap(),
            (None, Some("new-thing".into()))
        );
        let s = k.ledger.steps(row).unwrap();
        assert_eq!((s.template.as_deref(), s.items.len()), (Some("bugfix"), 1));
    }

    #[test]
    fn a_done_cook_still_writing_its_summary_gets_it_from_the_bus() {
        let (k, cook) = kit(true);
        k.api.set_status("p1", crate::herdr::AgentStatus::Working);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        let out = spawn(&k.ctx(Some("ps")), &to(&k, "T-2", "cook-p1")).unwrap();
        assert!(out.contains("queued"), "{out}");
        assert!(prompts(&k).is_empty());
        assert_eq!(
            k.ledger.queued_handoff(cook).unwrap().unwrap().task_id,
            "T-2"
        );
    }

    #[test]
    fn a_handoff_is_delivered_once_even_if_two_paths_race() {
        let (k, cook) = kit(true);
        let id = k
            .ledger
            .add_handoff("t", cook, "T-2", "two", "b.md", "sous t")
            .unwrap();
        let h = k.ledger.queued_handoff(cook).unwrap().unwrap();
        assert_eq!(h.id, id);
        deliver(&k.api, &k.ledger, &h).unwrap();
        deliver(&k.api, &k.ledger, &h).unwrap();
        assert_eq!(prompts(&k).len(), 1, "{:?}", prompts(&k));
        let rows = k
            .ledger
            .tasks_recent(10)
            .unwrap()
            .into_iter()
            .filter(|t| t.task_id == "T-2")
            .count();
        assert_eq!(rows, 1);
    }

    #[test]
    fn to_a_busy_cook_queues() {
        let (k, cook) = kit(false);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        let before = k.ledger.active_cooks("t").unwrap();
        let out = spawn(&k.ctx(Some("ps")), &to(&k, "T-2", "cook-p1")).unwrap();
        assert!(out.contains("queued"), "{out}");
        assert!(prompts(&k).is_empty());
        assert_eq!(
            k.ledger.queued_handoff(cook).unwrap().unwrap().task_id,
            "T-2"
        );
        assert_eq!(
            k.ledger.agent(cook).unwrap().unwrap().task_id.as_deref(),
            Some("T-1")
        );
        assert_eq!(k.ledger.active_cooks("t").unwrap(), before);
        assert!(
            !k.ledger.has_assignment("t", "T-2", "human").unwrap(),
            "assignment consumed"
        );
    }

    #[test]
    fn a_done_cook_needs_a_free_slot_and_a_busy_one_does_not() {
        let (mut k, _) = kit(true);
        k.cfg.tenants[0].max_cooks = 1;
        let other = k.agent(Role::Cook, "p2");
        k.ledger.create_task("t", "T-8", "other", other).unwrap();
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        denied(&k, &to(&k, "T-2", "cook-p1"), "max_cooks");
        assert!(
            k.ledger.has_assignment("t", "T-2", "human").unwrap(),
            "refusal consumes nothing"
        );
        k.ledger.add_assignment("t", "T-3", "human").unwrap();
        let out = spawn(&k.ctx(Some("ps")), &to(&k, "T-3", "cook-p2")).unwrap();
        assert!(out.contains("queued"), "{out}");
    }

    #[test]
    fn refusals() {
        let (k, _) = kit(false);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        denied(&k, &to(&k, "T-2", "nobody"), "no live cook nobody");
        // A second handoff for a cook that already has one queued.
        spawn(&k.ctx(Some("ps")), &to(&k, "T-2", "cook-p1")).unwrap();
        k.ledger.add_assignment("t", "T-3", "human").unwrap();
        denied(&k, &to(&k, "T-3", "cook-p1"), "already has T-2 queued");
        assert!(k.ledger.has_assignment("t", "T-3", "human").unwrap());
    }

    #[test]
    fn refuses_a_closed_cook_and_a_scheduled_one() {
        let (k, cook) = kit(true);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        k.ledger.set_agent_job(cook, "daily").unwrap();
        denied(&k, &to(&k, "T-2", "cook-p1"), "scheduled");
        k.ledger.close_agent(cook, "gone").unwrap();
        denied(&k, &to(&k, "T-2", "cook-p1"), "no live cook cook-p1");
    }

    #[test]
    fn refuses_a_cook_at_the_context_threshold() {
        let (k, cook) = kit(true);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        let limit = k.cfg.tenants[0].retro_threshold_k(&k.cfg.defaults);
        k.ledger.set_usage(cook, 1, limit, limit).unwrap();
        denied(&k, &to(&k, "T-2", "cook-p1"), "hire a fresh cook");
        k.ledger.set_usage(cook, 1, limit - 1, limit).unwrap();
        spawn(&k.ctx(Some("ps")), &to(&k, "T-2", "cook-p1")).unwrap();
    }

    #[test]
    fn refuses_another_tenants_cook_and_a_missing_assignment() {
        let (k, _) = kit(true);
        denied(&k, &to(&k, "T-2", "cook-p1"), "not assigned");
        k.ledger
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Cook),
                pane_id: "pu".into(),
                name: "alien".into(),
                ..Default::default()
            })
            .unwrap();
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        denied(&k, &to(&k, "T-2", "alien"), "no live cook alien");
    }

    fn plan(k: &Kit, task: &str, name: &str) {
        let sous = k.ledger.sous_of("t").unwrap().unwrap().id;
        let item = crate::plan::PlanItemIn {
            task: task.into(),
            title: None,
            name: name.into(),
            model: None,
            note: None,
        };
        let (qid, _) = k.ledger.submit_plan("t", sous, &[item]).unwrap();
        k.ledger
            .decide_plan(qid, &crate::ledger::Decision::Approve(vec![]))
            .unwrap();
    }

    #[test]
    fn plan_mode_needs_an_item_naming_this_cook() {
        let (k, cook) = kit(true);
        k.ledger.set_autonomy_override("t", Autonomy::Plan).unwrap();
        // The cook's first task came from a plan item that named it.
        plan(&k, "T-1", "cook-p1");
        assert!(
            k.ledger
                .reserve_assignment("t", "T-1", "plan", cook)
                .unwrap()
        );
        plan(&k, "T-2", "someone");
        denied(&k, &to(&k, "T-2", "cook-p1"), "approved for cook someone");
        assert!(
            k.ledger.has_assignment("t", "T-2", "plan").unwrap(),
            "refusal consumes nothing"
        );
        plan(&k, "T-3", "T-3 next-thing");
        spawn(&k.ctx(Some("ps")), &to(&k, "T-3", "cook-p1")).unwrap();
        assert_eq!(
            k.ledger.agent(cook).unwrap().unwrap().task_id.as_deref(),
            Some("T-3")
        );
    }

    /// A plan approved before v15 names the cook by its old name (`cook-p1`): `--to` still
    /// carries it out, though the cook takes the new name.
    #[test]
    fn a_plan_item_naming_the_old_name_still_hands() {
        let (k, cook) = kit(true);
        k.ledger.set_autonomy_override("t", Autonomy::Plan).unwrap();
        plan(&k, "T-1", "cook-p1");
        assert!(
            k.ledger
                .reserve_assignment("t", "T-1", "plan", cook)
                .unwrap()
        );
        plan(&k, "T-3", "cook-p1");
        spawn(&k.ctx(Some("ps")), &to(&k, "T-3", "cook-p1")).unwrap();
        assert_eq!(
            k.ledger.agent(cook).unwrap().unwrap().name,
            "T-3 next-thing"
        );
    }

    #[test]
    fn forbidden_flags_and_a_missing_brief() {
        let (k, _) = kit(true);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        for a in [
            SpawnArgs {
                worktree: true,
                ..to(&k, "T-2", "cook-p1")
            },
            SpawnArgs {
                model: Some("opus".into()),
                ..to(&k, "T-2", "cook-p1")
            },
            SpawnArgs {
                profile: Some("full".into()),
                ..to(&k, "T-2", "cook-p1")
            },
            SpawnArgs {
                resume: true,
                ..to(&k, "T-2", "cook-p1")
            },
            SpawnArgs {
                allow_commis: true,
                ..to(&k, "T-2", "cook-p1")
            },
            SpawnArgs {
                prompt_file: None,
                ..to(&k, "T-2", "cook-p1")
            },
        ] {
            assert!(spawn(&k.ctx(Some("ps")), &a).is_err());
        }
        assert!(k.ledger.has_assignment("t", "T-2", "human").unwrap());
    }

    #[test]
    fn a_failed_prompt_leaves_the_handoff_queued() {
        let (k, cook) = kit(true);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        k.api.fail.borrow_mut().insert("agent_prompt");
        let out = spawn(&k.ctx(Some("ps")), &to(&k, "T-2", "cook-p1")).unwrap();
        assert!(out.contains("queued"), "{out}");
        assert_eq!(
            k.ledger.queued_handoff(cook).unwrap().unwrap().task_id,
            "T-2"
        );
        assert!(
            k.ledger.task_of(cook).unwrap().unwrap().ended_at.is_some(),
            "no task opened"
        );
    }

    #[test]
    fn done_tells_the_cook_its_next_task_is_queued() {
        let (k, _) = kit(false);
        k.ledger.add_assignment("t", "T-2", "human").unwrap();
        spawn(&k.ctx(Some("ps")), &to(&k, "T-2", "cook-p1")).unwrap();
        let out = crate::commands::done::done(&k.ctx(Some("p1")), "done").unwrap();
        assert!(out.contains("next task T-2 is queued for you"), "{out}");
    }
}
