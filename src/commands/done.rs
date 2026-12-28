//! `kitchen done` and `kitchen retro`: finish a cook's task behind the retro gate.

use super::{Ctx, exit};
use crate::ledger::Role;

/// Exit code when a retro is required before `done`.
pub const RETRO_REQUIRED: i32 = 3;

fn calling_cook(ctx: &Ctx) -> anyhow::Result<crate::ledger::Agent> {
    ctx.caller()?
        .filter(|a| a.role == Role::Cook)
        .ok_or_else(|| anyhow::anyhow!("must run inside a kitchen cook's pane (HERDR_PANE_ID)"))
}

pub fn done(ctx: &Ctx, status: &str) -> anyhow::Result<String> {
    if !["done", "failed", "canceled"].contains(&status) {
        anyhow::bail!("status must be done, failed or canceled");
    }
    let me = calling_cook(ctx)?;
    let tenant = ctx.cfg.tenant(me.tenant.as_deref().unwrap_or_default())?;
    let k = tenant.retro_threshold_k(&ctx.cfg.defaults);
    // The bus records session ids on its tick; a fast cook may finish first, so
    // fall back to asking Herdr directly.
    let session = me.session_id.clone().or_else(|| {
        let snap = ctx.api.snapshot().ok()?;
        let s = snap.pane(&me.pane_id)?.agent_session.clone()?;
        (s.kind == "id").then(|| {
            let _ = ctx.ledger.set_session(me.id, &s.value);
            s.value
        })
    });
    // A scheduled run (inspector job) skips the steps, the retro and finishes silently.
    let scheduled = me.job.is_some();
    // No open task: the cook said `done` before, then got more work (in chat, a resume). A
    // second `done` hands its newest task in again, for the sous to accept anew.
    let again = !scheduled && ctx.ledger.open_task_row(me.id)?.is_none();
    if again && ctx.ledger.task_of(me.id)?.is_none() {
        anyhow::bail!("no task to finish: kitchen has no task for this cook");
    }
    // Required steps first (spec 2026-12-10-kitchen-names-and-steps §5): only a `done`.
    if status == "done"
        && !scheduled
        && let Some(row) = ctx.ledger.open_task_row(me.id)?
    {
        let list = ctx.ledger.steps(row)?;
        let open: Vec<String> = list
            .open_required()
            .iter()
            .map(|s| format!("{} {}", s.idx, s.title))
            .collect();
        if !open.is_empty() {
            return Err(exit(
                super::steps::STEPS_OPEN,
                format!(
                    "required steps are open: {}. Do them and run `kitchen steps done N`, or \
                     `kitchen steps skip N --why \"...\"` when one does not apply.",
                    open.join(", ")
                ),
            ));
        }
    }
    // Peaks: of this task (recorded with it), and since the first task without a retro (the
    // gate). An adopted or handed-over thread brings a context of its own before them.
    let time =
        |s: &str| chrono::DateTime::parse_from_rfc3339(s).map(|t| t.with_timezone(&chrono::Utc));
    let due = ctx.ledger.retro_due_since(me.id)?;
    let recorded = due.is_none();
    let started = ctx.ledger.task_of(me.id)?.map(|t| t.started_at);
    let started = started.as_deref().map(time).transpose()?;
    let since = [
        started.unwrap_or_default(),
        due.as_deref().map(time).transpose()?.unwrap_or_default(),
    ];
    let usage = session
        .as_deref()
        .and_then(|s| crate::agent::usage(&ctx.lookup, &me.kind, s, &since));
    let peak = |u: &crate::transcript::Usage, i: usize| u.peaks.get(i).map_or(u.ctx_peak, |p| p.1);
    if let Some(u) = &usage
        && peak(u, 1) >= u64::from(k) * 1000
        && !recorded
        && !scheduled
    {
        return Err(exit(
            RETRO_REQUIRED,
            format!(
                "retro required: context peaked at {}k (threshold {k}k). Print the template with \
                 `kitchen retro --template`, write it to a file, run `kitchen retro --file <path>`, \
                 then `kitchen done` again.",
                peak(u, 1) / 1000
            ),
        ));
    }
    let retro = if recorded {
        "✓".to_string()
    } else if scheduled {
        "skipped (scheduled)".to_string()
    } else if usage.is_some() {
        format!("skipped <{k}k")
    } else {
        "—".to_string()
    };
    let (peak, tokens) = (
        usage.as_ref().map(|u| (peak(u, 0) / 1000) as u32),
        usage.as_ref().map(|u| u.total_tokens),
    );
    if again {
        ctx.ledger
            .refinish_task(me.id, status, peak, tokens, &retro)?;
    } else {
        ctx.ledger
            .finish_task(me.id, status, peak, tokens, &retro)?;
    }
    ctx.ledger.set_state(me.id, "done")?;
    let task = me.task_id.clone().unwrap_or_default();
    ctx.ledger.log_event(
        "task_finished",
        &serde_json::json!({"agent": me.id, "task": task, "status": status, "retro": retro, "again": again}),
    )?;
    if !scheduled {
        let _ = ctx.api.notify(
            &format!("{} › {}", tenant.id, me.name),
            &format!("{status}: {task}"),
        );
    }
    let mut out = if again {
        format!("task {task} {status} again (retro: {retro}); your sous checks it and accepts it")
    } else {
        format!("task {task} {status} (retro: {retro})")
    };
    // The task's worktrees stay: kitchen removes them once merged (`kitchen wt gc`). No
    // network and no removal here; a ledger error only warns.
    if !scheduled {
        match ctx.ledger.task_worktrees(&tenant.id, &task) {
            Ok(rows) if !rows.is_empty() => {
                let list: Vec<String> = rows
                    .iter()
                    .map(|w| format!("{} [{}]", w.path, w.branch))
                    .collect();
                out.push_str(&format!(
                    "\nworktrees (kitchen removes them after merge): {}",
                    list.join(", ")
                ));
            }
            Ok(_) => {}
            Err(e) => out.push_str(&format!("\nwarning: worktrees: {e:#}")),
        }
    }
    if let Some(next) = ctx.ledger.queued_handoff(me.id)? {
        out.push_str(&format!(
            "\nnext task {} is queued for you: kitchen sends it after your summary; do not start it yourself.",
            next.task_id
        ));
    }
    Ok(out)
}

pub fn retro(ctx: &Ctx, file: &std::path::Path) -> anyhow::Result<String> {
    use anyhow::Context;
    let me = calling_cook(ctx)?;
    let dir = ctx.state_dir.join("retros");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{}.md", me.id));
    std::fs::copy(file, &dest).with_context(|| format!("copying {}", file.display()))?;
    ctx.ledger.set_retro(me.id, &dest.display().to_string())?;
    Ok(format!("retro recorded: {}", dest.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::{Kit, exit_code};

    fn transcript_with_peak(k: &Kit, session: &str, ctx_tokens: u64) {
        let proj = k.dir.path().join("projects").join("C--x");
        std::fs::create_dir_all(&proj).unwrap();
        let line = serde_json::json!({"type":"assistant","message":{"usage":{
            "input_tokens": 0, "cache_creation_input_tokens": 0,
            "cache_read_input_tokens": ctx_tokens, "output_tokens": 100}}});
        std::fs::write(proj.join(format!("{session}.jsonl")), line.to_string()).unwrap();
    }

    fn cook_with_task(k: &Kit, session: &str) -> i64 {
        let a = k.agent(Role::Cook, "p1");
        k.ledger.set_session(a, session).unwrap();
        k.ledger.create_task("t", "T-1", "Do it", a).unwrap();
        a
    }

    #[test]
    fn done_waits_for_required_steps() {
        let mut k = Kit::new();
        let (_, row) = crate::commands::steps::tests::cook(&mut k);
        let e = done(&k.ctx(Some("p1")), "done").unwrap_err();
        assert_eq!(
            exit_code(&e),
            Some(crate::commands::steps::STEPS_OPEN),
            "{e}"
        );
        assert!(
            e.to_string().contains("4 deploy") && e.to_string().contains("5 close"),
            "{e}"
        );
        k.ledger.mark_step(row, 4, "done", None).unwrap();
        k.ledger
            .mark_step(row, 5, "skipped", Some("closed by QA"))
            .unwrap();
        done(&k.ctx(Some("p1")), "done").unwrap();
    }

    #[test]
    fn done_failed_passes_with_open_steps() {
        let mut k = Kit::new();
        crate::commands::steps::tests::cook(&mut k);
        done(&k.ctx(Some("p1")), "failed").unwrap();
    }

    #[test]
    fn done_without_steps_rows_passes() {
        let k = Kit::new();
        cook_with_task(&k, "s1");
        done(&k.ctx(Some("p1")), "done").unwrap();
    }

    #[test]
    fn a_second_done_hands_the_task_in_again() {
        // More work in chat after `done`: the cook runs `kitchen done` again.
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        done(&k.ctx(Some("p1")), "done").unwrap();
        k.ledger
            .accept_task("t", &k.ledger.task_of(a).unwrap().unwrap().task_id)
            .unwrap();
        let out = done(&k.ctx(Some("p1")), "done").unwrap();
        assert!(out.contains("again"), "{out}");
        assert_eq!(
            k.ledger.task_of(a).unwrap().unwrap().accepted_at,
            None,
            "to be accepted anew"
        );
        assert_eq!(k.ledger.events_of_kind("task_finished").unwrap().len(), 2);
    }

    #[test]
    fn done_without_any_task_is_refused() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        k.ledger.set_session(a, "s1").unwrap();
        let e = done(&k.ctx(Some("p1")), "done").unwrap_err();
        assert!(e.to_string().contains("no task"), "{e}");
        assert!(k.ledger.events_of_kind("task_finished").unwrap().is_empty());
    }

    #[test]
    fn done_requires_retro_over_threshold() {
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        transcript_with_peak(&k, "s1", 250_000);
        let e = done(&k.ctx(Some("p1")), "done").unwrap_err();
        assert_eq!(exit_code(&e), Some(RETRO_REQUIRED));
        assert!(e.to_string().contains("kitchen retro"), "{e}");
        assert_eq!(k.ledger.task_of(a).unwrap().unwrap().status, "in progress");

        let f = k.dir.path().join("r.md");
        std::fs::write(&f, "# Retro\nlearned things").unwrap();
        retro(&k.ctx(Some("p1")), &f).unwrap();
        done(&k.ctx(Some("p1")), "done").unwrap();
        let t = k.ledger.task_of(a).unwrap().unwrap();
        assert_eq!(t.status, "done");
        assert_eq!(t.retro.as_deref(), Some("✓"));
    }

    #[test]
    fn a_codex_cook_over_the_threshold_owes_a_retro() {
        use crate::agent::codex::tests::{ID, ROLLOUT, rollout};
        let k = Kit::new();
        let a = cook_with_task(&k, ID);
        k.ledger.set_kind(a, "codex").unwrap();
        let c = k.ctx(Some("p1"));
        let body = ROLLOUT.replace("\"input_tokens\":3000,", "\"input_tokens\":250000,");
        rollout(&c.lookup.codex_home, "2026-12-21", ID, &body);
        let e = done(&c, "done").unwrap_err();
        assert_eq!(exit_code(&e), Some(RETRO_REQUIRED), "{e}");
        assert!(e.to_string().contains("250k"), "{e}");
    }

    /// Turns of `session` with their contexts, at seconds from now.
    fn timed_turns(k: &Kit, session: &str, turns: &[(i64, u64)]) {
        let proj = k.dir.path().join("projects").join("C--x");
        std::fs::create_dir_all(&proj).unwrap();
        let lines: Vec<String> = turns
            .iter()
            .map(|(s, ctx)| {
                let at = chrono::Utc::now() + chrono::Duration::seconds(*s);
                serde_json::json!({"type": "assistant", "timestamp": at.to_rfc3339(),
                    "message": {"usage": {"cache_read_input_tokens": ctx, "output_tokens": 1}}})
                .to_string()
            })
            .collect();
        std::fs::write(proj.join(format!("{session}.jsonl")), lines.join("\n")).unwrap();
    }

    /// Move the times of the agent's tasks (oldest first) and its retro to seconds from now.
    fn at(k: &Kit, agent: i64, starts: &[i64], retro: Option<i64>) {
        let t = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339();
        k.ledger
            .backdate(
                agent,
                &starts.iter().map(|s| t(*s)).collect::<Vec<_>>(),
                retro.map(t),
            )
            .unwrap();
    }

    #[test]
    fn a_next_task_is_not_asked_a_retro_for_the_peak_of_the_one_before() {
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        k.ledger.finish_task(a, "done", None, None, "✓").unwrap();
        k.ledger.set_retro(a, "r.md").unwrap();
        k.ledger.start_next_task(a, "T-2", "next").unwrap();
        at(&k, a, &[-900, -300], Some(-600));
        timed_turns(&k, "s1", &[(-800, 260_000), (-200, 90_000)]);
        done(&k.ctx(Some("p1")), "done").unwrap();
        let t = k.ledger.task_of(a).unwrap().unwrap();
        assert_eq!(t.ctx_peak_k, Some(90), "its own peak");
        assert_eq!(t.retro.as_deref(), Some("skipped <200k"));
    }

    #[test]
    fn a_next_task_over_the_threshold_needs_its_own_retro() {
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        k.ledger.finish_task(a, "done", None, None, "✓").unwrap();
        k.ledger.set_retro(a, "r.md").unwrap();
        k.ledger.start_next_task(a, "T-2", "next").unwrap();
        at(&k, a, &[-900, -300], Some(-600));
        timed_turns(&k, "s1", &[(-800, 260_000), (-200, 210_000)]);
        let e = done(&k.ctx(Some("p1")), "done").unwrap_err();
        assert_eq!(exit_code(&e), Some(RETRO_REQUIRED), "{e}");
        assert!(e.to_string().contains("210k"), "{e}");
    }

    #[test]
    fn a_retro_the_task_before_still_owes_is_not_lost() {
        // Below the threshold at its `done`, then it grew in chat; no retro was written.
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        k.ledger
            .finish_task(a, "done", None, None, "skipped <200k")
            .unwrap();
        k.ledger.start_next_task(a, "T-2", "next").unwrap();
        at(&k, a, &[-900, -300], None);
        timed_turns(&k, "s1", &[(-500, 260_000), (-200, 90_000)]);
        let e = done(&k.ctx(Some("p1")), "done").unwrap_err();
        assert_eq!(exit_code(&e), Some(RETRO_REQUIRED), "{e}");
        k.ledger.set_retro(a, "r.md").unwrap();
        done(&k.ctx(Some("p1")), "done").unwrap();
    }

    #[test]
    fn an_adopted_threads_earlier_peak_asks_no_retro() {
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        at(&k, a, &[-300], None);
        timed_turns(&k, "s1", &[(-800, 260_000), (-200, 90_000)]);
        done(&k.ctx(Some("p1")), "done").unwrap();
    }

    #[test]
    fn scheduled_cook_skips_retro_and_notification_in_done() {
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        k.ledger.set_agent_job(a, "daily-wrap").unwrap();
        transcript_with_peak(&k, "s1", 250_000);
        let out = done(&k.ctx(Some("p1")), "done").unwrap();
        assert!(out.contains("skipped (scheduled)"), "{out}");
        assert_eq!(
            k.ledger.task_of(a).unwrap().unwrap().retro.as_deref(),
            Some("skipped (scheduled)")
        );
        assert_eq!(k.api.count("notify"), 0, "green scheduled runs are silent");
    }

    fn record(k: &Kit, agent: i64, task: &str, path: &str) {
        k.ledger
            .add_worktree(&crate::ledger::NewWorktree {
                tenant: "t".into(),
                task_id: task.into(),
                agent_id: agent,
                repo: "c:/code/.git".into(),
                path: path.into(),
                branch: format!("kitchen/{}", task.to_lowercase()),
                created_oid: "abc".into(),
                is_cwd: false,
                base: None,
            })
            .unwrap();
    }

    #[test]
    fn done_lists_the_task_worktrees() {
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        record(&k, a, "T-1", "c:/code/.claude/worktrees/t-1");
        record(&k, a, "T-9", "c:/code/.claude/worktrees/t-9");
        let out = done(&k.ctx(Some("p1")), "done").unwrap();
        assert!(out.contains("worktrees (kitchen removes them after merge): c:/code/.claude/worktrees/t-1 [kitchen/t-1]"), "{out}");
        assert!(!out.contains("t-9"), "another task's worktree: {out}");
    }

    #[test]
    fn done_without_worktrees_is_unchanged() {
        let k = Kit::new();
        cook_with_task(&k, "s1");
        let out = done(&k.ctx(Some("p1")), "done").unwrap();
        assert!(!out.contains("worktrees"), "{out}");
    }

    #[test]
    fn done_skips_retro_under_threshold() {
        let k = Kit::new();
        let a = cook_with_task(&k, "s1");
        transcript_with_peak(&k, "s1", 50_000);
        done(&k.ctx(Some("p1")), "failed").unwrap();
        let t = k.ledger.task_of(a).unwrap().unwrap();
        assert_eq!(t.status, "failed");
        assert_eq!(t.retro.as_deref(), Some("skipped <200k"));
        assert!(
            k.api.count("notify t › cook-p1 | failed: T-1") == 1,
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn done_reads_session_from_herdr_when_ledger_lacks_it() {
        // The bus samples session ids on a tick; a fast cook can finish first.
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "Do it", a).unwrap();
        k.api
            .snapshot
            .borrow_mut()
            .panes
            .iter_mut()
            .find(|p| p.pane_id == "p1")
            .unwrap()
            .agent_session = Some(crate::herdr::AgentSession {
            source: "herdr:claude".into(),
            kind: "id".into(),
            value: "s9".into(),
        });
        transcript_with_peak(&k, "s9", 250_000);
        let e = done(&k.ctx(Some("p1")), "done").unwrap_err();
        assert_eq!(exit_code(&e), Some(RETRO_REQUIRED));
        assert_eq!(
            k.ledger.agent(a).unwrap().unwrap().session_id.as_deref(),
            Some("s9")
        );
    }

    #[test]
    fn done_without_transcript_records_dash() {
        let k = Kit::new();
        let a = cook_with_task(&k, "missing");
        done(&k.ctx(Some("p1")), "done").unwrap();
        assert_eq!(
            k.ledger.task_of(a).unwrap().unwrap().retro.as_deref(),
            Some("—")
        );
    }

    #[test]
    fn done_outside_a_cook_pane_fails() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        assert!(done(&k.ctx(None), "done").is_err());
        assert!(done(&k.ctx(Some("ps")), "done").is_err());
        assert!(done(&k.ctx(Some("p1")), "weird").is_err());
    }
}
