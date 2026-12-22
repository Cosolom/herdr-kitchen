//! `kitchen decline`: the sous turns down a task it was assigned (not this tenant's work, or
//! nothing to do). The assignment goes away and the reason reaches whoever assigned it: for a
//! check's `fix-<job>`, the author on the pass (as a sous report on the job's handed check);
//! for any other task, the chef.

use super::{Ctx, exit};
use crate::ledger::Role;

pub fn decline(ctx: &Ctx, task: &str, why: &str) -> anyhow::Result<String> {
    let sous = match ctx.caller()? {
        Some(a) if a.role == Role::Sous => a,
        _ => anyhow::bail!("only the tenant's sous declines a task (run it from the sous pane)"),
    };
    let tenant = sous
        .tenant
        .clone()
        .ok_or_else(|| anyhow::anyhow!("the sous has no tenant"))?;
    let why = why.trim();
    if why.is_empty() {
        anyhow::bail!("say why: --why \"...\"");
    }
    let dropped = ctx.ledger.drop_assignments(&tenant, task)?;
    if dropped == 0 {
        return Err(exit(1, format!("no open assignment of {task} in {tenant}")));
    }
    ctx.ledger.log_event(
        "assign_declined",
        &serde_json::json!({"tenant": tenant, "task": task, "why": why}),
    )?;
    let lang = ctx.cfg.lang(&tenant);
    // A check's fix: the job's handed bad check carries the reason to the pass.
    if let Some(job) = crate::inspector::sous::fix_job(task) {
        let handed = ctx
            .ledger
            .check_states(Some(&tenant))?
            .into_iter()
            .find(|s| s.job == job && s.handed_at.is_some() && s.streak > 0);
        if let Some(s) = handed {
            let note = lang.declined_note(task, why);
            let out = super::jobs::report_state(ctx, &sous, s, &note, None)?;
            return Ok(format!("declined {task}; {out}"));
        }
    }
    let text = lang.declined_text(&tenant, task, why);
    let told = match super::setup::chef_say_as(ctx, &text, &format!("sous {tenant}")) {
        Ok(_) => "the chef is told".to_string(),
        Err(e) => format!("could not tell the chef: {e:#}"),
    };
    Ok(format!("declined {task}; {told}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::{Kit, exit_code};
    use crate::inspector::envelope::Verdict;
    use crate::ledger::CheckState;

    /// A sous of `t` on `ps`, `t/server/disk` failing twice.
    fn kit() -> Kit {
        let k = Kit::new();
        k.ledger
            .sync_jobs("t", &[("server", "check", "every 15m")])
            .unwrap();
        k.ledger
            .put_check_state(&CheckState {
                streak: 2,
                verdict: Verdict::Fail,
                ..CheckState::new("t", "server", "disk")
            })
            .unwrap();
        k.agent(Role::Sous, "ps");
        k
    }

    #[test]
    fn only_the_sous_declines() {
        let k = kit();
        k.ledger.add_assignment("t", "T-9", "human").unwrap();
        assert!(
            decline(&k.ctx(None), "T-9", "x")
                .unwrap_err()
                .to_string()
                .contains("only the tenant's sous")
        );
        k.agent(Role::Cook, "p1");
        assert!(
            decline(&k.ctx(Some("p1")), "T-9", "x").is_err(),
            "not a cook"
        );
        assert!(
            decline(&k.ctx(Some("ps")), "T-9", " ")
                .unwrap_err()
                .to_string()
                .contains("--why")
        );
        assert!(
            k.ledger.has_assignment("t", "T-9", "human").unwrap(),
            "still assigned"
        );
    }

    #[test]
    fn declining_nothing_assigned_is_refused() {
        let k = kit();
        assert_eq!(
            exit_code(&decline(&k.ctx(Some("ps")), "T-9", "x").unwrap_err()),
            Some(1)
        );
    }

    #[test]
    fn a_declined_fix_goes_to_the_pass_as_the_sous_report() {
        let k = kit();
        // The ladder's `sous` step (or `jobs hand`): the check handed, `fix-server` assigned.
        let mut s = k
            .ledger
            .check_state("t", "server", "disk")
            .unwrap()
            .unwrap();
        s.handed_at = Some(chrono::Utc::now());
        k.ledger.put_check_state(&s).unwrap();
        k.ledger.add_assignment("t", "fix-server", "human").unwrap();
        let out = decline(
            &k.ctx(Some("ps")),
            "fix-server",
            "the bug is in kitchen, not this repo",
        )
        .unwrap();
        assert!(
            !k.ledger.has_assignment("t", "fix-server", "human").unwrap(),
            "the assignment is gone"
        );
        let s = k
            .ledger
            .check_state("t", "server", "disk")
            .unwrap()
            .unwrap();
        assert_eq!(
            s.note.as_deref(),
            Some("declined fix-server: the bug is in kitchen, not this repo")
        );
        let qid = s.report_qid.expect("a report question");
        assert!(
            out.starts_with("declined fix-server; reported server/disk: pass #"),
            "{out}"
        );
        let q = k.ledger.question(qid).unwrap().unwrap();
        assert_eq!(
            q.text,
            "sous t on server/disk: declined fix-server: the bug is in kitchen, not this repo"
        );
        assert_eq!(
            q.options,
            vec![
                "Ack: stop paging, keep watching".to_string(),
                "Run the check now: a PASS closes this".to_string()
            ],
            "no assign-the-fix option: the sous just declined it"
        );
        assert!(
            s.handed_at.is_some(),
            "still handed: the ladder does not hand it again"
        );
        assert_eq!(k.ledger.events_of_kind("assign_declined").unwrap().len(), 1);
    }

    #[test]
    fn a_declined_task_goes_to_the_chef() {
        let k = kit();
        k.api.add_pane("pc", "w1", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(crate::ledger::NewAgent {
                role: Some(Role::Chef),
                pane_id: "pc".into(),
                name: "chef".into(),
                ..Default::default()
            })
            .unwrap();
        k.ledger.add_assignment("t", "T-9", "human").unwrap();
        let out = decline(&k.ctx(Some("ps")), "T-9", "belongs to nova").unwrap();
        assert_eq!(out, "declined T-9; the chef is told");
        assert!(!k.ledger.has_assignment("t", "T-9", "human").unwrap());
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("agent_prompt pc")
                    && c.contains("sous t declined T-9: belongs to nova")),
            "{:#?}",
            k.api.calls()
        );
    }
}
