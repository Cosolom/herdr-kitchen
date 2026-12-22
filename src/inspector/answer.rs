//! Answering an escalated check on the pass: hand it to the tenant's sous, or ack it.

use crate::commands::Ctx;
use crate::commands::answer::Reply;
use crate::ledger::Question;

use crate::lang::Lang;

/// The options of every escalation question, in order, in the tenant's language.
pub fn options(lang: Lang, tenant: &str) -> Vec<String> {
    lang.escalation_options(tenant)
}

/// The options of a sous report question (`kitchen jobs report`): ack, with a fix also
/// ack + assign and assign alone, and last a run of the job now (a PASS recovers the check
/// and closes the question; a sous's manual rerun does not reach the ledger). The option
/// after them takes free text for the sous.
pub fn report_options(lang: Lang, fix: bool) -> Vec<String> {
    lang.report_options(fix)
}

/// Whether `o` is the "run the check now" option, in any language (a question keeps the
/// language it was opened in).
pub fn is_run_now(o: &str) -> bool {
    [Lang::En, Lang::Ru]
        .iter()
        .any(|l| l.report_options(false).last().is_some_and(|r| r == o))
}

/// Option 1 (or free text): prompt the tenant's sous with the check and the human's words.
/// Option 2: ack (stop paging; the check is still watched and recovers as usual).
pub fn answer_check(ctx: &Ctx, q: &Question, reply: &Reply) -> anyhow::Result<String> {
    if let Some(s) = ctx.ledger.triage_state(q.id)? {
        return super::triage::answer(ctx, q, &s, reply);
    }
    let key = ctx
        .ledger
        .check_key(q.id)?
        .ok_or_else(|| anyhow::anyhow!("question #{} names no check", q.id))?;
    let mut parts = key.splitn(3, '/');
    let (Some(tenant), Some(job), Some(check)) = (parts.next(), parts.next(), parts.next()) else {
        anyhow::bail!("question #{}: bad check key {key:?}", q.id);
    };
    // A sous report's question: `<tenant>/<job>/<check> report`.
    let check = check.strip_suffix(" report").unwrap_or(check);
    let reported = ctx.ledger.report_states(q.id)?;
    if !reported.is_empty() && !matches!(reply, Reply::Text(_)) {
        return answer_report(ctx, q, &reported, reply);
    }
    // One escalation may stand for several bad checks of the job (one per bad run): the
    // answer is for all of them.
    let mut checks: Vec<String> = ctx
        .ledger
        .check_states(Some(tenant))?
        .into_iter()
        .filter(|s| s.job == job && (s.question_id == Some(q.id) || s.check == check))
        .map(|s| s.check)
        .collect();
    if checks.is_empty() {
        checks.push(check.to_string());
    }
    match reply {
        Reply::Option(2) => {
            for c in &checks {
                ctx.ledger.ack_check(tenant, job, c)?;
                ctx.ledger.log_event(
                    "ack",
                    &serde_json::json!({"tenant": tenant, "job": job, "check": c}),
                )?;
            }
            ctx.ledger.mark_answered(q.id, "ack")?;
            Ok(format!(
                "ack #{}: {key} stops paging and is still watched",
                q.id
            ))
        }
        Reply::Option(1) | Reply::Text(_) => {
            let sous = ctx.ledger.sous_of(tenant)?.ok_or_else(|| {
                anyhow::anyhow!("no sous runs for {tenant}: start one (`kitchen start-sous --tenant {tenant}`) or ack")
            })?;
            let dir = ctx
                .ledger
                .runs(tenant, job, 1)?
                .into_iter()
                .next()
                .and_then(|r| r.path)
                .unwrap_or_default();
            let (which, report) = match checks.as_slice() {
                [c] => (
                    format!("Check `{c}`"),
                    format!("run `kitchen jobs report {job}/{c} --note \"...\"`"),
                ),
                _ => (
                    format!(
                        "Checks {}",
                        checks
                            .iter()
                            .map(|c| format!("`{c}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    format!(
                        "run `kitchen jobs report {job} --note \"...\"` (one finding on all its bad checks), or `kitchen jobs report {job}/<check> --note \"...\"` per check when the findings differ"
                    ),
                ),
            };
            let mut text = format!(
                "The human hands you an escalated scheduled check: {}\n{which} of job `{job}`. Run directory: {dir}\nHandle it within this tenant's rules.\nWhen you are done, {report} (add `--fix \"...\"` if the check or the system needs a change). Do not leave the finding only in this chat.",
                q.text
            );
            if let Reply::Text(t) = reply {
                text.push_str(&format!("\nThe human says: {t}"));
            }
            let desc = match reply {
                Reply::Text(t) => format!("to sous: {t}"),
                _ => "to sous".into(),
            };
            ctx.ledger.mark_answered(q.id, &desc)?;
            for c in &checks {
                if let Some(mut s) = ctx.ledger.check_state(tenant, job, c)? {
                    s.handed_at = Some(chrono::Utc::now());
                    ctx.ledger.put_check_state(&s)?;
                }
            }
            match ctx.prompt_or_queue(&sous, &ctx.sender()?, &text) {
                Ok(d) => Ok(format!(
                    "handed #{} to sous {tenant}{}",
                    q.id,
                    d.sous_note()
                )),
                Err(e) => {
                    ctx.ledger.mark_delivery_failed(q.id)?;
                    Err(e.context(format!("prompting sous {tenant}")))
                }
            }
        }
        Reply::Option(n) => anyhow::bail!("option {n} out of range 1..=2"),
        Reply::Many { .. } => {
            anyhow::bail!("question #{} takes one answer: --option N or --text", q.id)
        }
    }
}

/// A sous report's options (see `report_options`): kitchen acks and/or assigns `fix-<job>`
/// with the sous's fix as the task description. Free text takes the escalation's path.
/// One finding may cover several checks of the job: an ack is for all of them.
fn answer_report(
    ctx: &Ctx,
    q: &Question,
    states: &[crate::ledger::CheckState],
    reply: &Reply,
) -> anyhow::Result<String> {
    let Reply::Option(n) = reply else {
        unreachable!("free text is forwarded by answer_check")
    };
    let s = &states[0];
    if q.options
        .get(usize::from(*n).wrapping_sub(1))
        .is_some_and(|o| is_run_now(o))
    {
        // The question stays open: the run's PASS closes it as recovered; a bad run leaves
        // it for an ack or another answer.
        return crate::commands::jobs::run(ctx, &format!("{}/{}", s.tenant, s.job));
    }
    let fix = s
        .note
        .as_deref()
        .and_then(|n| n.split_once("\nFix: "))
        .map(|(_, f)| f.to_string());
    let (ack, assign) = match (n, &fix) {
        (1, _) => (true, false),
        (2, Some(_)) => (true, true),
        (3, Some(_)) => (false, true),
        _ => anyhow::bail!("option {n} out of range 1..={}", q.options.len()),
    };
    let task = format!("fix-{}", s.job);
    let desc = match (ack, assign) {
        (true, true) => format!("ack, assigned {task}"),
        (false, true) => format!("assigned {task}"),
        _ => "ack".to_string(),
    };
    ctx.ledger.mark_answered(q.id, &desc)?;
    let mut out = format!("#{}: {desc}", q.id);
    if ack {
        for s in states {
            ctx.ledger.ack_check(&s.tenant, &s.job, &s.check)?;
            ctx.ledger.log_event(
                "ack",
                &serde_json::json!({"tenant": s.tenant, "job": s.job, "check": s.check}),
            )?;
        }
    }
    if assign {
        let assigned = crate::commands::assign::assign(ctx, &s.tenant, &task, fix.as_deref())?;
        out = if ack {
            format!("#{}: ack; {assigned}", q.id)
        } else {
            format!("#{}: {assigned}", q.id)
        };
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::inspector::envelope::Verdict;
    use crate::ledger::{CheckState, QStatus, Role};

    #[test]
    fn run_now_is_known_in_every_language() {
        for l in [Lang::En, Lang::Ru] {
            for fix in [false, true] {
                let o = report_options(l, fix);
                assert!(
                    is_run_now(o.last().unwrap())
                        && !o[..o.len() - 1].iter().any(|x| is_run_now(x)),
                    "{o:?}"
                );
            }
        }
    }

    fn escalate(k: &Kit, sous: i64) -> Question {
        k.ledger
            .put_check_state(&CheckState {
                streak: 2,
                verdict: Verdict::Fail,
                question_id: Some(1),
                ..CheckState::new("t", "server", "disk")
            })
            .unwrap();
        let q = k
            .ledger
            .open_check_question(
                "t",
                sous,
                "t/server/disk",
                "disk FAIL ×2: 93% used",
                &options(Lang::En, "t"),
            )
            .unwrap();
        k.ledger.question(q).unwrap().unwrap()
    }

    #[test]
    fn ack_stops_paging_and_answers() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let q = escalate(&k, sous);
        let out = crate::commands::answer::answer(&k.ctx(None), q.id, Reply::Option(2)).unwrap();
        assert!(out.contains("ack"), "{out}");
        assert!(
            k.ledger
                .check_state("t", "server", "disk")
                .unwrap()
                .unwrap()
                .acked_at
                .is_some()
        );
        assert_eq!(
            k.ledger.question(q.id).unwrap().unwrap().status,
            QStatus::Answered
        );
        assert_eq!(
            k.api.count("send_keys"),
            0,
            "nothing is typed into the sous pane"
        );
    }

    #[test]
    fn ack_from_the_inspector_answers_the_open_questions_too() {
        // `a` in the inspector and `kitchen jobs ack` do what the pass's ack option does: the
        // check's open escalation and sous report questions leave the pass as answered `ack`.
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let q = escalate(&k, sous);
        let r = k
            .ledger
            .open_check_question(
                "t",
                sous,
                "t/server/disk",
                "sous reports",
                &report_options(Lang::En, false),
            )
            .unwrap();
        let mut s = k
            .ledger
            .check_state("t", "server", "disk")
            .unwrap()
            .unwrap();
        s.report_qid = Some(r);
        k.ledger.put_check_state(&s).unwrap();
        crate::commands::jobs::ack(&k.ctx(None), "t/server/disk").unwrap();
        for id in [q.id, r] {
            let q = k.ledger.question(id).unwrap().unwrap();
            assert_eq!(
                (q.status, q.answer.as_deref()),
                (QStatus::Answered, Some("ack")),
                "#{id}"
            );
        }
        assert!(
            k.ledger
                .check_state("t", "server", "disk")
                .unwrap()
                .unwrap()
                .acked_at
                .is_some()
        );
        // Again: nothing left to answer, no error.
        crate::commands::jobs::ack(&k.ctx(None), "t/server/disk").unwrap();
    }

    #[test]
    fn ack_from_the_inspector_answers_the_questions_of_the_whole_escalation() {
        // disk and cpu share escalation #q; cpu also has a sous report open. Acking disk acks
        // cpu with it (one escalation), so cpu's report question goes too.
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let q = escalate(&k, sous);
        let r = k
            .ledger
            .open_check_question(
                "t",
                sous,
                "t/server/cpu",
                "sous reports on cpu",
                &report_options(Lang::En, false),
            )
            .unwrap();
        k.ledger
            .put_check_state(&CheckState {
                streak: 1,
                verdict: Verdict::Fail,
                question_id: Some(q.id),
                report_qid: Some(r),
                ..CheckState::new("t", "server", "cpu")
            })
            .unwrap();
        crate::commands::jobs::ack(&k.ctx(None), "t/server/disk").unwrap();
        assert!(
            k.ledger
                .check_state("t", "server", "cpu")
                .unwrap()
                .unwrap()
                .acked_at
                .is_some()
        );
        for id in [q.id, r] {
            assert_eq!(
                k.ledger.question(id).unwrap().unwrap().status,
                QStatus::Answered,
                "#{id}"
            );
        }
    }

    #[test]
    fn forward_prompts_the_sous_with_the_check() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let q = escalate(&k, sous);
        crate::commands::answer::answer(&k.ctx(None), q.id, Reply::Option(1)).unwrap();
        let p = k.ledger.prompts_to(sous).unwrap();
        assert_eq!(p[0].0, "you");
        assert!(
            p[0].1.contains("`disk`") && p[0].1.contains("server") && p[0].1.contains("93% used"),
            "{}",
            p[0].1
        );
        assert!(
            p[0].1.contains("kitchen jobs report server/disk --note"),
            "{}",
            p[0].1
        );
        assert_eq!(
            k.ledger.question(q.id).unwrap().unwrap().status,
            QStatus::Answered
        );
        assert!(
            k.ledger
                .check_state("t", "server", "disk")
                .unwrap()
                .unwrap()
                .handed_at
                .is_some(),
            "the hand-off is recorded"
        );
        let q2 = {
            k.ledger
                .put_check_state(&CheckState::new("t", "server", "cpu"))
                .unwrap();
            k.ledger
                .open_check_question(
                    "t",
                    sous,
                    "t/server/cpu",
                    "cpu FAIL",
                    &options(Lang::En, "t"),
                )
                .unwrap()
        };
        crate::commands::answer::answer(&k.ctx(None), q2, Reply::Text("restart the worker".into()))
            .unwrap();
        let p = k.ledger.prompts_to(sous).unwrap();
        assert!(p.last().unwrap().1.contains("restart the worker"));
    }

    /// `t/server/disk` failing, a sous on `ps`, and its report on the pass.
    fn reported(k: &Kit, fix: Option<&str>) -> (i64, Question) {
        let sous = k.agent(Role::Sous, "ps");
        k.ledger
            .put_check_state(&CheckState {
                streak: 2,
                verdict: Verdict::Fail,
                ..CheckState::new("t", "server", "disk")
            })
            .unwrap();
        crate::commands::jobs::report(&k.ctx(Some("ps")), "server/disk", "lock left over", fix)
            .unwrap();
        let qid = k
            .ledger
            .check_state("t", "server", "disk")
            .unwrap()
            .unwrap()
            .report_qid
            .unwrap();
        (sous, k.ledger.question(qid).unwrap().unwrap())
    }

    fn answer(k: &Kit, q: &Question, r: Reply) -> anyhow::Result<String> {
        crate::commands::answer::answer(&k.ctx(None), q.id, r)
    }

    fn state(k: &Kit) -> CheckState {
        k.ledger
            .check_state("t", "server", "disk")
            .unwrap()
            .unwrap()
    }

    #[test]
    fn ack_of_one_finding_acks_every_check_it_covers() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        for c in ["disk", "cpu"] {
            k.ledger
                .put_check_state(&CheckState {
                    streak: 2,
                    verdict: Verdict::Fail,
                    ..CheckState::new("t", "server", c)
                })
                .unwrap();
        }
        crate::commands::jobs::report(&k.ctx(Some("ps")), "server", "one cause", None).unwrap();
        let qid = state(&k).report_qid.unwrap();
        let q = k.ledger.question(qid).unwrap().unwrap();
        answer(&k, &q, Reply::Option(1)).unwrap();
        for c in ["disk", "cpu"] {
            assert!(
                k.ledger
                    .check_state("t", "server", c)
                    .unwrap()
                    .unwrap()
                    .acked_at
                    .is_some(),
                "{c}"
            );
        }
    }

    #[test]
    fn report_ack_acks_and_prompts_nobody() {
        let k = Kit::new();
        let (sous, q) = reported(&k, None);
        let before = k.ledger.prompts_to(sous).unwrap().len();
        answer(&k, &q, Reply::Option(1)).unwrap();
        assert!(state(&k).acked_at.is_some());
        let q = k.ledger.question(q.id).unwrap().unwrap();
        assert_eq!(
            (q.status, q.answer.as_deref()),
            (QStatus::Answered, Some("ack"))
        );
        assert_eq!(k.ledger.prompts_to(sous).unwrap().len(), before);
    }

    #[test]
    fn report_ack_and_assign_does_both() {
        let k = Kit::new();
        let (sous, q) = reported(&k, Some("clear the lock"));
        answer(&k, &q, Reply::Option(2)).unwrap();
        assert!(state(&k).acked_at.is_some());
        assert!(k.ledger.has_assignment("t", "fix-server", "human").unwrap());
        let p = k.ledger.prompts_to(sous).unwrap();
        let last = &p.last().unwrap().1;
        assert!(
            last.contains("fix-server") && last.contains("clear the lock"),
            "{last}"
        );
        assert_eq!(
            k.ledger.question(q.id).unwrap().unwrap().answer.as_deref(),
            Some("ack, assigned fix-server")
        );
    }

    #[test]
    fn report_assign_keeps_watching() {
        let k = Kit::new();
        let (_, q) = reported(&k, Some("clear the lock"));
        answer(&k, &q, Reply::Option(3)).unwrap();
        assert!(state(&k).acked_at.is_none());
        assert!(k.ledger.has_assignment("t", "fix-server", "human").unwrap());
        assert_eq!(
            k.ledger.question(q.id).unwrap().unwrap().answer.as_deref(),
            Some("assigned fix-server")
        );
    }

    #[test]
    fn an_answer_for_a_sous_in_a_dialog_is_queued() {
        for reply in [Reply::Option(1), Reply::Text("look at the cron".into())] {
            let k = Kit::new();
            let sous = k.agent(Role::Sous, "ps");
            let q = escalate(&k, sous);
            k.api.set_status("ps", crate::herdr::AgentStatus::Blocked);
            let out = crate::commands::answer::answer(&k.ctx(None), q.id, reply).unwrap();
            assert!(out.contains("queued"), "{out}");
            assert_eq!(k.api.count("agent_prompt"), 0, "no prompt into a dialog");
            let rows = k.ledger.queued_prompts(Some(sous)).unwrap();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].text.contains("Check `disk`"), "{}", rows[0].text);
            assert_eq!(
                k.ledger.question(q.id).unwrap().unwrap().status,
                QStatus::Answered,
                "off the pass"
            );
        }
    }

    #[test]
    fn report_free_text_goes_to_the_sous() {
        let k = Kit::new();
        let (sous, q) = reported(&k, None);
        answer(&k, &q, Reply::Text("check the cron too".into())).unwrap();
        let p = k.ledger.prompts_to(sous).unwrap();
        assert!(
            p.last()
                .unwrap()
                .1
                .contains("The human says: check the cron too"),
            "{:?}",
            p.last()
        );
        assert!(
            p.last().unwrap().1.contains("Check `disk` of job `server`"),
            "{:?}",
            p.last()
        );
        assert!(state(&k).handed_at.is_some(), "the check itself is handed");
        assert_eq!(
            k.ledger.question(q.id).unwrap().unwrap().answer.as_deref(),
            Some("to sous: check the cron too")
        );
        assert!(state(&k).acked_at.is_none());
    }

    #[test]
    fn report_answer_after_recovery_is_refused() {
        let k = Kit::new();
        let (_, q) = reported(&k, None);
        k.ledger.close_question(q.id, "recovered").unwrap();
        let e = answer(&k, &q, Reply::Option(1)).unwrap_err();
        assert!(format!("{e:#}").contains("closed"), "{e:#}");
        assert!(state(&k).acked_at.is_none());
    }

    #[test]
    fn report_assign_without_a_sous_still_records() {
        let k = Kit::new();
        let (sous, q) = reported(&k, Some("clear the lock"));
        k.ledger.close_agent(sous, "pane_closed").unwrap();
        let out = answer(&k, &q, Reply::Option(3)).unwrap();
        assert!(out.contains("no sous running"), "{out}");
        assert!(k.ledger.has_assignment("t", "fix-server", "human").unwrap());
    }

    #[test]
    fn report_assign_option_without_a_fix_is_refused() {
        let k = Kit::new();
        let (_, q) = reported(&k, None);
        assert!(answer(&k, &q, Reply::Option(3)).is_err());
        assert!(k.ledger.question(q.id).unwrap().unwrap().status.is_open());
    }

    fn requested(k: &Kit) -> bool {
        k.ledger
            .jobs(Some("t"))
            .unwrap()
            .into_iter()
            .any(|j| j.id == "server" && j.run_requested && !j.verify_requested)
    }

    #[test]
    fn report_run_now_requests_a_run_and_keeps_the_question() {
        let k = Kit::new();
        k.ledger
            .sync_jobs("t", &[("server", "check", "every 15m")])
            .unwrap();
        let (sous, q) = reported(&k, None);
        let before = k.ledger.prompts_to(sous).unwrap().len();
        let out = answer(&k, &q, Reply::Option(2)).unwrap();
        assert!(out.contains("run requested: t/server"), "{out}");
        assert!(requested(&k), "a plain run, not a verify run");
        assert!(
            k.ledger.question(q.id).unwrap().unwrap().status.is_open(),
            "a PASS closes it, as recovered"
        );
        assert!(state(&k).acked_at.is_none());
        assert_eq!(k.ledger.prompts_to(sous).unwrap().len(), before);
    }

    #[test]
    fn report_run_now_with_a_fix_is_the_last_option() {
        let k = Kit::new();
        k.ledger
            .sync_jobs("t", &[("server", "check", "every 15m")])
            .unwrap();
        let (_, q) = reported(&k, Some("clear the lock"));
        answer(&k, &q, Reply::Option(4)).unwrap();
        assert!(requested(&k));
        assert!(!k.ledger.has_assignment("t", "fix-server", "human").unwrap());
    }

    #[test]
    fn report_run_now_of_a_paused_job_is_refused() {
        let k = Kit::new();
        k.ledger
            .sync_jobs("t", &[("server", "check", "every 15m")])
            .unwrap();
        k.ledger.set_paused("t", "server", true).unwrap();
        let (_, q) = reported(&k, None);
        let e = answer(&k, &q, Reply::Option(2)).unwrap_err();
        assert!(format!("{e:#}").contains("paused"), "{e:#}");
        assert!(!requested(&k));
    }

    /// One escalation for two bad checks of `server` (as the bus opens it for one bad run).
    fn shared(k: &Kit, sous: i64) -> i64 {
        let q = k
            .ledger
            .open_check_question(
                "t",
                sous,
                "t/server/CWT",
                "t › server: 2 checks are bad",
                &options(Lang::En, "t"),
            )
            .unwrap();
        for c in ["CWT", "HTB"] {
            let s = CheckState {
                streak: 1,
                verdict: Verdict::Fail,
                question_id: Some(q),
                ..CheckState::new("t", "server", c)
            };
            k.ledger.put_check_state(&s).unwrap();
        }
        k.ledger
            .put_check_state(&CheckState {
                streak: 1,
                verdict: Verdict::Fail,
                ..CheckState::new("t", "server", "other")
            })
            .unwrap();
        q
    }

    #[test]
    fn ack_of_a_shared_escalation_acks_every_check_on_it() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let q = shared(&k, sous);
        crate::commands::answer::answer(&k.ctx(None), q, Reply::Option(2)).unwrap();
        for c in ["CWT", "HTB"] {
            assert!(
                k.ledger
                    .check_state("t", "server", c)
                    .unwrap()
                    .unwrap()
                    .acked_at
                    .is_some(),
                "{c}"
            );
        }
        assert!(
            k.ledger
                .check_state("t", "server", "other")
                .unwrap()
                .unwrap()
                .acked_at
                .is_none(),
            "not on the question"
        );
    }

    #[test]
    fn forward_of_a_shared_escalation_names_every_check() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let q = shared(&k, sous);
        crate::commands::answer::answer(&k.ctx(None), q, Reply::Option(1)).unwrap();
        let p = &k.ledger.prompts_to(sous).unwrap()[0].1;
        assert!(p.contains("Checks `CWT`, `HTB` of job `server`"), "{p}");
        assert!(
            p.contains("kitchen jobs report server --note")
                && p.contains("kitchen jobs report server/<check> --note"),
            "{p}"
        );
        for c in ["CWT", "HTB"] {
            assert!(
                k.ledger
                    .check_state("t", "server", c)
                    .unwrap()
                    .unwrap()
                    .handed_at
                    .is_some(),
                "{c}"
            );
        }
    }

    #[test]
    fn forward_without_a_sous_is_refused() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let q = escalate(&k, sous);
        k.ledger.close_agent(sous, "pane_closed").unwrap();
        let e = crate::commands::answer::answer(&k.ctx(None), q.id, Reply::Option(1))
            .unwrap_err()
            .to_string();
        assert!(e.contains("start-sous"), "{e}");
        assert_eq!(
            k.ledger.question(q.id).unwrap().unwrap().status,
            QStatus::Open,
            "still on the pass"
        );
    }
}
