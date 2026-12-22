//! A WARN is triaged (spec 2026-12-02-kitchen-warn-triage): the checkup's cook or the
//! tenant's sous decides ok (the run counts as PASS) or fail (the ladder starts); nobody in an
//! hour, the human on the pass. Here: the decision, the texts, the pass answer. The bus applies
//! a decision (`exec::Inspector::triage`).

use chrono::Utc;

use crate::commands::Ctx;
use crate::commands::answer::Reply;
use crate::ledger::{Ledger, Question, TriageDecision};

/// A waiting triage goes to the pass after this long.
pub const WAIT: chrono::Duration = chrono::Duration::hours(1);

/// The options of a triage question on the pass, in order: 1 ok, 2 fail.
pub fn options(lang: crate::lang::Lang) -> Vec<String> {
    lang.triage_options()
}

/// The command a cook or the sous runs, as briefs and prompts spell it.
fn how(job: &str) -> String {
    format!(
        "Triage each: `kitchen jobs triage {job}/<check> ok --why \"...\"` when it needs nothing (this run then counts \
         as PASS), or `kitchen jobs triage {job}/<check> fail --why \"...\"` when it needs a fix (the job's ladder \
         starts). If the same WARN keeps coming back with nothing to fix, say in `--why` that the check itself \
         needs a fix. Undecided after an hour, it goes to the human on the pass."
    )
}

fn lines(warns: &[(String, String)]) -> String {
    warns
        .iter()
        .map(|(c, m)| format!("- `{c}`: {m}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The checkup cook's brief paragraph: the run's WARN checks and how to decide them.
pub fn brief(job: &str, warns: &[(String, String)]) -> String {
    format!(
        "These checks came out WARN and wait for your decision before `kitchen done`:\n{}\n{}",
        lines(warns),
        how(job)
    )
}

/// The sous's prompt for one run's WARN checks.
pub fn sous_prompt(
    tenant: &str,
    job: &str,
    run: i64,
    dir: &str,
    warns: &[(String, String)],
) -> String {
    format!(
        "Checks came out WARN in {tenant}, job `{job}` (run {run}, directory {dir}):\n{}\n{}",
        lines(warns),
        how(job)
    )
}

/// The pass question for a WARN nobody triaged in an hour.
pub fn question(
    lang: crate::lang::Lang,
    tenant: &str,
    job: &str,
    check: &str,
    since: &str,
    message: &str,
) -> String {
    lang.triage_question(tenant, job, check, since, message)
}

/// Record a decision on a waiting triage; the bus applies it on its next tick. Its pass
/// question, if open, is closed (answered by someone else).
pub fn decide(
    l: &Ledger,
    tenant: &str,
    job: &str,
    check: &str,
    ok: bool,
    by: &str,
    why: &str,
) -> anyhow::Result<String> {
    record(l, tenant, job, check, ok, by, why, true)
}

#[allow(clippy::too_many_arguments)]
fn record(
    l: &Ledger,
    tenant: &str,
    job: &str,
    check: &str,
    ok: bool,
    by: &str,
    why: &str,
    close: bool,
) -> anyhow::Result<String> {
    let mut s = l
        .check_state(tenant, job, check)?
        .filter(|s| s.triage.as_ref().is_some_and(|t| t.waiting()))
        .ok_or_else(|| {
            crate::commands::exit(
                1,
                format!("{tenant}/{job}/{check} has no WARN waiting for triage"),
            )
        })?;
    let mut t = s.triage.take().expect("filtered");
    let word = if ok { "ok" } else { "fail" };
    if let Some(q) = t.qid.filter(|_| close) {
        l.close_question(q, &format!("triaged {word} by {by}"))?;
    }
    t.decision = Some(TriageDecision {
        ok,
        by: by.into(),
        why: why.into(),
        at: Utc::now(),
        applied: false,
    });
    s.triage = Some(t);
    l.put_check_state(&s)?;
    l.log_event("triage", &serde_json::json!({"tenant": tenant, "job": job, "check": check, "ok": ok, "by": by, "why": why}))?;
    Ok(format!(
        "{tenant}/{job}/{check}: {word} ({}); the bus applies it within {}s",
        if ok {
            "this run counts as PASS"
        } else {
            "the ladder starts"
        },
        crate::bus::TICK.as_secs()
    ))
}

/// The human answers a triage question: 1 ok, 2 fail; free text is the reason, with no
/// decision, so it is refused.
pub fn answer(
    ctx: &Ctx,
    q: &Question,
    s: &crate::ledger::CheckState,
    reply: &Reply,
) -> anyhow::Result<String> {
    let ok = match reply {
        Reply::Option(1) => true,
        Reply::Option(2) => false,
        Reply::Option(n) => anyhow::bail!("option {n} out of range 1..=2"),
        Reply::Text(_) | Reply::Many { .. } => anyhow::bail!("answer 1 (ok) or 2 (fail)"),
    };
    ctx.ledger
        .mark_answered(q.id, if ok { "ok" } else { "fail" })?;
    record(
        ctx.ledger,
        &s.tenant,
        &s.job,
        &s.check,
        ok,
        "you",
        "answered on the pass",
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::envelope::Verdict;
    use crate::ledger::{CheckState, Triage};

    fn waiting(l: &Ledger, qid: Option<i64>) {
        let t = Triage {
            run: 3,
            since: Utc::now(),
            to: "sous".into(),
            qid,
            decision: None,
            keys: None,
        };
        l.put_check_state(&CheckState {
            verdict: Verdict::Warn,
            triage: Some(t),
            ..CheckState::new("t", "j", "c")
        })
        .unwrap();
    }

    #[test]
    fn decide_records_once() {
        let l = Ledger::open_memory().unwrap();
        waiting(&l, None);
        let out = decide(&l, "t", "j", "c", true, "sous", "stage noise").unwrap();
        assert!(out.contains("t/j/c: ok"), "{out}");
        let d = l
            .check_state("t", "j", "c")
            .unwrap()
            .unwrap()
            .triage
            .unwrap()
            .decision
            .unwrap();
        assert_eq!(
            (d.ok, d.by.as_str(), d.why.as_str(), d.applied),
            (true, "sous", "stage noise", false)
        );
        let e = decide(&l, "t", "j", "c", false, "sous", "again").unwrap_err();
        assert!(e.to_string().contains("no WARN waiting"), "{e}");
        assert!(decide(&l, "t", "j", "nope", true, "sous", "x").is_err());
    }

    #[test]
    fn texts_name_the_command() {
        let p = sous_prompt(
            "acme",
            "payments",
            7,
            "/r/run",
            &[("orders.stuck".into(), "3 stuck".into())],
        );
        assert!(
            p.contains("- `orders.stuck`: 3 stuck")
                && p.contains("kitchen jobs triage payments/<check> ok --why"),
            "{p}"
        );
        assert!(
            brief("sentry-sweep", &[("s".into(), "m".into())]).contains("before `kitchen done`")
        );
    }
}
