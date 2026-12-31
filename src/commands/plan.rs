//! `kitchen plan`: staffing plans in `plan` autonomy. The sous submits; the human decides.

use std::path::Path;

use super::Ctx;
use crate::config::Autonomy;
use crate::ledger::Role;

/// File a staffing plan on the pass. Caller: the tenant's live sous, in `plan` autonomy.
pub fn submit(ctx: &Ctx, file: &Path) -> anyhow::Result<String> {
    use anyhow::Context;
    let sous = ctx
        .caller()?
        .filter(|a| a.role == Role::Sous)
        .ok_or_else(|| {
            anyhow::anyhow!("only the sous submits staffing plans (run it from the sous pane)")
        })?;
    let tenant = ctx.cfg.tenant(sous.tenant.as_deref().unwrap_or_default())?;
    let mode = crate::gates::effective_autonomy(ctx.cfg, ctx.ledger, tenant);
    if mode != Autonomy::Plan {
        anyhow::bail!(
            "{}'s autonomy is {}; plans are for plan mode",
            tenant.id,
            mode.as_str()
        );
    }
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let items =
        crate::plan::parse(&text).with_context(|| format!("invalid plan {}", file.display()))?;
    let (qid, replaced) = ctx.ledger.submit_plan(&tenant.id, sous.id, &items)?;
    ctx.ledger.log_event(
        "plan_submitted",
        &serde_json::json!({"question": qid, "items": items.len()}),
    )?;
    let mut out = format!("plan #{qid} on the pass ({} items)", items.len());
    if let Some(old) = replaced {
        out.push_str(&format!("; replaces #{old}"));
    }
    Ok(out)
}

pub use crate::ledger::Decision;

/// The human's decision on a plan. The decision is recorded first (one transaction, with
/// the `plan` assignments for approved items); delivering it to the sous follows and may
/// be repeated with `deliver` without creating anything again.
pub fn decide(ctx: &Ctx, qid: i64, d: Decision) -> anyhow::Result<String> {
    ctx.require_human()?;
    ctx.ledger.decide_plan(qid, &d)?;
    ctx.ledger
        .log_event("plan_decided", &serde_json::json!({"question": qid}))?;
    let summary = decision_line(ctx, qid)?;
    match send(ctx, qid) {
        Ok(sent) => Ok(match sent {
            Some((d, _)) => format!("{summary}{}", d.sous_note()),
            None => summary,
        }),
        Err(e) => Ok(format!(
            "{summary}; not delivered to the sous ({e:#}); resend with `kitchen plan deliver {qid}`"
        )),
    }
}

fn decision_line(ctx: &Ctx, qid: i64) -> anyhow::Result<String> {
    Ok(message(ctx, qid)?
        .lines()
        .next()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_string())
}

/// The decision message for the sous, built from what the ledger recorded.
fn message(ctx: &Ctx, qid: i64) -> anyhow::Result<String> {
    let q = ctx
        .ledger
        .question(qid)?
        .ok_or_else(|| anyhow::anyhow!("no plan #{qid}"))?;
    let items = ctx.ledger.plan_items(qid)?;
    let comment = q.answer.clone().filter(|c| !c.is_empty());
    let mut lines = vec![];
    match ctx.ledger.close_reason(qid)?.as_deref() {
        Some("rejected") => lines.push(format!("Plan #{qid}: rejected.")),
        Some("returned") => lines.push(format!("Plan #{qid}: returned for changes.")),
        _ if q.status == crate::ledger::QStatus::Answered => {
            let ok: Vec<_> = items.iter().filter(|i| i.approved == Some(true)).collect();
            lines.push(format!(
                "Plan #{qid}: approved {} of {}.",
                ok.len(),
                items.len()
            ));
            for i in &ok {
                let model = i
                    .model
                    .as_ref()
                    .map(|m| format!(" ({m})"))
                    .unwrap_or_default();
                lines.push(format!(
                    "- {}{model}",
                    crate::plan::item_label(&i.task_id, &i.name)
                ));
            }
            let no: Vec<_> = items
                .iter()
                .filter(|i| i.approved != Some(true))
                .map(|i| i.task_id.as_str())
                .collect();
            if !no.is_empty() {
                lines.push(format!("Not approved: {}.", no.join(", ")));
            }
        }
        _ => anyhow::bail!("plan #{qid} is not decided yet"),
    }
    if let Some(c) = &comment
        && q.status != crate::ledger::QStatus::Answered
    {
        lines.push(format!("Comment: {c}"));
    }
    match ctx.ledger.close_reason(qid)?.as_deref() {
        Some("returned") => lines.push("Submit a new plan with kitchen plan submit.".into()),
        Some("rejected") => {}
        _ => lines.push("Hire the approved ones with kitchen spawn.".into()),
    }
    Ok(lines.join("\n"))
}

/// Send the recorded decision to the tenant's live sous; a no-op once delivered.
pub fn deliver(ctx: &Ctx, qid: i64) -> anyhow::Result<String> {
    Ok(match send(ctx, qid)? {
        None => format!("plan #{qid}: decision already delivered"),
        Some((super::Delivery::Sent, sous)) => format!("plan #{qid}: decision sent to {sous}"),
        Some((queued, _)) => format!("plan #{qid}: decided{}", queued.sous_note()),
    })
}

/// `deliver`'s work: how the decision went and to whom, `None` when it was delivered before.
fn send(ctx: &Ctx, qid: i64) -> anyhow::Result<Option<(super::Delivery, String)>> {
    ctx.require_human()?;
    let q = ctx
        .ledger
        .question(qid)?
        .ok_or_else(|| anyhow::anyhow!("no plan #{qid}"))?;
    if q.kind != crate::ledger::QKind::Plan {
        anyhow::bail!("#{qid} is not a plan");
    }
    let text = message(ctx, qid)?;
    let sous = ctx
        .ledger
        .sous_of(&q.tenant)?
        .ok_or_else(|| anyhow::anyhow!("no live sous in {}", q.tenant))?;
    // Claim the delivery first, so two boards (or a board and the CLI) never both send it;
    // a failed send gives the claim back.
    if !ctx.ledger.claim_decision_delivery(qid)? {
        return Ok(None);
    }
    match ctx.prompt_or_queue(&sous, &ctx.sender()?, &text) {
        Ok(d) => Ok(Some((d, sous.name))),
        Err(e) => {
            ctx.ledger.release_decision_delivery(qid)?;
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::config::Autonomy;
    use crate::ledger::{QKind, Role};

    const PLAN: &str = "[[item]]\ntask = \"T-1\"\ntitle = \"Fix\"\nshort = \"fixer\"\nmodel = \"sonnet\"\n\
                        [[item]]\ntask = \"T-2\"\nshort = \"docs\"\n\
                        [[item]]\ntask = \"T-3\"\nshort = \"tests\"\n";

    pub(crate) fn plan_file(k: &Kit, text: &str) -> std::path::PathBuf {
        let p = k.dir.path().join("plan.toml");
        std::fs::write(&p, text).unwrap();
        p
    }

    pub(crate) fn submitted(k: &Kit) -> i64 {
        k.ledger.set_autonomy_override("t", Autonomy::Plan).unwrap();
        k.agent(Role::Sous, "ps");
        let out = submit(&k.ctx(Some("ps")), &plan_file(k, PLAN)).unwrap();
        out.trim_start_matches("plan #")
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    #[test]
    fn submit_files_a_plan_item_on_the_pass() {
        let k = Kit::new();
        let qid = submitted(&k);
        let q = k.ledger.question(qid).unwrap().unwrap();
        assert_eq!(q.kind, QKind::Plan);
        assert_eq!(q.text, "staffing plan · 3 items");
        assert_eq!(q.notified_at, None, "the bus notifies it");
        let items = k.ledger.plan_items(qid).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(
            (
                items[0].idx,
                items[0].task_id.as_str(),
                items[0].name.as_str()
            ),
            (1, "T-1", "T-1 fixer")
        );
        assert_eq!(items[0].model.as_deref(), Some("sonnet"));
        assert_eq!(items[0].approved, None);
        assert_eq!(k.ledger.human_queue().unwrap().len(), 1);
    }

    #[test]
    fn submit_requires_sous_and_plan_mode() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.agent(Role::Cook, "p1");
        let f = plan_file(&k, PLAN);
        let err = submit(&k.ctx(Some("ps")), &f).unwrap_err().to_string();
        assert!(err.contains("autonomy is command"), "{err}");
        k.ledger.set_autonomy_override("t", Autonomy::Plan).unwrap();
        assert!(
            submit(&k.ctx(Some("p1")), &f)
                .unwrap_err()
                .to_string()
                .contains("only the sous")
        );
        assert!(
            submit(&k.ctx(None), &f)
                .unwrap_err()
                .to_string()
                .contains("only the sous")
        );
        submit(&k.ctx(Some("ps")), &f).unwrap();
    }

    #[test]
    fn submit_supersedes_previous() {
        let k = Kit::new();
        let first = submitted(&k);
        let out = submit(&k.ctx(Some("ps")), &plan_file(&k, PLAN)).unwrap();
        assert!(out.contains(&format!("replaces #{first}")), "{out}");
        let old = k.ledger.question(first).unwrap().unwrap();
        assert!(!old.status.is_open());
        assert_eq!(k.ledger.human_queue().unwrap().len(), 1);
    }

    fn assignments(k: &Kit) -> Vec<String> {
        ["T-1", "T-2", "T-3"]
            .into_iter()
            .filter(|t| k.ledger.has_assignment("t", t, "plan").unwrap())
            .map(String::from)
            .collect()
    }

    #[test]
    fn approve_selected_writes_plan_assignments() {
        let k = Kit::new();
        let qid = submitted(&k);
        let out = decide(&k.ctx(None), qid, Decision::Approve(vec![1, 3])).unwrap();
        assert!(out.contains("approved 2 of 3"), "{out}");
        assert_eq!(assignments(&k), vec!["T-1", "T-3"]);
        let items = k.ledger.plan_items(qid).unwrap();
        assert_eq!(
            items.iter().map(|i| i.approved).collect::<Vec<_>>(),
            vec![Some(true), Some(false), Some(true)]
        );
        let p = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("agent_prompt ps"))
            .unwrap();
        assert!(p.contains(&format!("Plan #{qid}: approved 2 of 3.")), "{p}");
        assert!(
            p.contains("- T-1 fixer (sonnet)") && p.contains("- T-3 tests"),
            "{p}"
        );
        assert!(p.contains("Not approved: T-2."), "{p}");
        assert!(
            k.ledger
                .question(qid)
                .unwrap()
                .unwrap()
                .decision_delivered_at
                .is_some()
        );
        assert!(k.ledger.human_queue().unwrap().is_empty());
    }

    #[test]
    fn approve_all_when_no_items_given_and_bad_index_refused() {
        let k = Kit::new();
        let qid = submitted(&k);
        assert!(decide(&k.ctx(None), qid, Decision::Approve(vec![4])).is_err());
        decide(&k.ctx(None), qid, Decision::Approve(vec![])).unwrap();
        assert_eq!(assignments(&k), vec!["T-1", "T-2", "T-3"]);
    }

    #[test]
    fn approve_after_supersede_refused() {
        let k = Kit::new();
        let first = submitted(&k);
        submit(&k.ctx(Some("ps")), &plan_file(&k, PLAN)).unwrap();
        let err = decide(&k.ctx(None), first, Decision::Approve(vec![]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("was replaced"), "{err}");
        assert!(assignments(&k).is_empty());
    }

    #[test]
    fn decide_twice_refused() {
        let k = Kit::new();
        let qid = submitted(&k);
        decide(&k.ctx(None), qid, Decision::Reject(None)).unwrap();
        assert!(decide(&k.ctx(None), qid, Decision::Approve(vec![])).is_err());
        assert!(assignments(&k).is_empty());
    }

    #[test]
    fn decide_from_agent_refused() {
        let k = Kit::new();
        let qid = submitted(&k);
        k.agent(Role::Chef, "pc");
        for pane in ["ps", "pc"] {
            let err = decide(&k.ctx(Some(pane)), qid, Decision::Approve(vec![]))
                .unwrap_err()
                .to_string();
            assert!(err.contains("only the human"), "{err}");
        }
        assert!(assignments(&k).is_empty());
    }

    #[test]
    fn failed_delivery_keeps_decision_and_resend_adds_nothing() {
        let k = Kit::new();
        let qid = submitted(&k);
        k.api.fail.borrow_mut().insert("agent_prompt");
        let out = decide(&k.ctx(None), qid, Decision::Approve(vec![1])).unwrap();
        assert!(out.contains("not delivered"), "{out}");
        assert_eq!(k.ledger.undelivered_plans().unwrap().len(), 1);
        k.api.fail.borrow_mut().clear();
        deliver(&k.ctx(None), qid).unwrap();
        assert!(k.ledger.undelivered_plans().unwrap().is_empty());
        assert_eq!(assignments(&k), vec!["T-1"]);
        deliver(&k.ctx(None), qid).unwrap();
        assert_eq!(
            k.api.count("agent_prompt ps"),
            2,
            "one failed + one delivered; no third"
        );
    }

    #[test]
    fn a_decision_for_a_sous_in_a_dialog_is_queued() {
        let k = Kit::new();
        let qid = submitted(&k);
        k.api.set_status("ps", crate::herdr::AgentStatus::Blocked);
        let out = decide(&k.ctx(None), qid, Decision::Approve(vec![1])).unwrap();
        assert!(out.contains("queued"), "{out}");
        assert_eq!(k.ledger.queued_prompts(None).unwrap().len(), 1);
        assert!(k.ledger.undelivered_plans().unwrap().is_empty());
    }

    #[test]
    fn deliver_is_human_only_and_claims_before_sending() {
        let k = Kit::new();
        let qid = submitted(&k);
        k.api.fail.borrow_mut().insert("agent_prompt");
        decide(&k.ctx(None), qid, Decision::Approve(vec![])).unwrap();
        k.api.fail.borrow_mut().clear();
        let err = deliver(&k.ctx(Some("ps")), qid).unwrap_err().to_string();
        assert!(err.contains("only the human"), "{err}");
        // A claim already taken (another board is sending) is not sent twice.
        k.ledger.mark_decision_delivered(qid).unwrap();
        let before = k.api.count("agent_prompt ps");
        assert!(deliver(&k.ctx(None), qid).unwrap().contains("already"));
        assert_eq!(k.api.count("agent_prompt ps"), before);
    }

    #[test]
    fn return_and_reject_send_the_comment() {
        let k = Kit::new();
        let qid = submitted(&k);
        decide(
            &k.ctx(None),
            qid,
            Decision::Return("split T-1 in two".into()),
        )
        .unwrap();
        let p = k
            .api
            .calls()
            .into_iter()
            .rfind(|c| c.starts_with("agent_prompt ps"))
            .unwrap();
        assert!(
            p.contains("returned for changes") && p.contains("Comment: split T-1 in two"),
            "{p}"
        );
        assert!(p.contains("kitchen plan submit"), "{p}");
        assert!(assignments(&k).is_empty());
    }

    #[test]
    fn spawn_uses_the_approved_model() {
        let k = Kit::new();
        let qid = submitted(&k); // T-1 approved as fixer (sonnet)
        decide(&k.ctx(None), qid, Decision::Approve(vec![1])).unwrap();
        let brief = k.dir.path().join("brief.md");
        std::fs::write(&brief, "Do it.").unwrap();
        let mut a = crate::commands::spawn::SpawnArgs {
            tenant: "t".into(),
            task: "T-1".into(),
            title: "Fix".into(),
            r#ref: None,
            short: "fixer".into(),
            steps: None,
            prompt_file: Some(brief),
            worktree: false,
            model: Some("opus".into()),
            profile: None,
            allow_commis: false,
            force: false,
            resume: false,
            to: None,
        };
        let err = crate::commands::spawn::spawn(&k.ctx(Some("ps")), &a)
            .unwrap_err()
            .to_string();
        assert!(err.contains("approved with model sonnet"), "{err}");
        assert!(
            k.ledger.has_assignment("t", "T-1", "plan").unwrap(),
            "refusal keeps the approval"
        );
        a.model = None;
        crate::commands::spawn::spawn(&k.ctx(Some("ps")), &a).unwrap();
        let launch = k
            .api
            .calls()
            .into_iter()
            .rfind(|c| c.starts_with("send_text"))
            .unwrap();
        assert!(launch.contains("--model sonnet"), "{launch}");
    }

    #[test]
    fn spawn_after_approve_allows_two_refuses_third() {
        let k = Kit::new();
        let qid = submitted(&k);
        decide(&k.ctx(None), qid, Decision::Approve(vec![1, 2])).unwrap();
        let brief = k.dir.path().join("brief.md");
        std::fs::write(&brief, "Do it.").unwrap();
        let args = |task: &str| crate::commands::spawn::SpawnArgs {
            tenant: "t".into(),
            task: task.into(),
            title: task.into(),
            r#ref: None,
            short: task.to_lowercase(),
            steps: None,
            prompt_file: Some(brief.clone()),
            worktree: false,
            model: None,
            profile: None,
            allow_commis: false,
            force: false,
            resume: false,
            to: None,
        };
        crate::commands::spawn::spawn(&k.ctx(Some("ps")), &args("T-1")).unwrap();
        crate::commands::spawn::spawn(&k.ctx(Some("ps")), &args("T-2")).unwrap();
        let err = crate::commands::spawn::spawn(&k.ctx(Some("ps")), &args("T-3"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("not in an approved plan"), "{err}");
    }

    #[test]
    fn submit_rejects_bad_file() {
        let k = Kit::new();
        k.ledger.set_autonomy_override("t", Autonomy::Plan).unwrap();
        k.agent(Role::Sous, "ps");
        let f = plan_file(&k, "[[item]]\ntask = \"T\"\nname = \"x\"\n");
        assert!(submit(&k.ctx(Some("ps")), &f).is_err());
        assert!(k.ledger.human_queue().unwrap().is_empty());
    }
}
