//! The reaction ladder: per check, consecutive `FAIL`/`UNKNOWN` runs climb the job's ladder;
//! `WARN` is triaged (ok or fail, by a cook, the sous or the human); `PASS` recovers. Pure: the caller stores the state and acts, and
//! fires `HireCook`, `Runbook`, `Escalate` and `ToSous` once per job run (`exec::react_job`).

use chrono::{DateTime, Duration, Utc};

use super::config::Job;
use super::envelope::CheckResult;
use crate::ledger::CheckState;

/// How often `page_me` repeats until ack or recovery.
pub const PAGE_EVERY: Duration = Duration::minutes(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fire {
    Notify,
    /// A WARN to triage: the caller records who decides (spec 2026-12-02-kitchen-warn-triage).
    Triage,
    /// A script verdict ended a waiting triage: close its pass question, if any.
    TriageEnded {
        qid: Option<i64>,
    },
    HireCook,
    Runbook,
    Escalate,
    /// Hand the check to the tenant's sous (once per streak; per job run by the caller).
    ToSous,
    Page,
    /// Back to PASS; the escalation to close, if one was open.
    /// Close the escalation and the sous's report question, if any.
    Recovered {
        question_id: Option<i64>,
        report_qid: Option<i64>,
    },
    /// An acked check reported a key its incident had not seen: the old incident ends (close
    /// its report question, no "recovered") and a new one starts; first in its run's fires.
    /// `question_id`: the old incident's escalation, closed unless another bad check of the job
    /// still shares it (a "fix did not hold" question stays open after an ack).
    NewIncident {
        question_id: Option<i64>,
        report_qid: Option<i64>,
        keys: Vec<String>,
    },
    /// The incident's keys reached `KEYS_PER_INCIDENT`: no new key is kept from now on.
    KeysFull,
}

/// At most this many keys are kept per incident; past it new keys neither count nor lift an
/// ack (dropping old ones would make them new again when they return).
pub const KEYS_PER_INCIDENT: usize = 1000;

impl Fire {
    /// The name in the ledger and the log (the ladder's word where there is one).
    pub fn name(&self) -> &'static str {
        match self {
            Fire::Notify => "notify",
            Fire::Triage => "triage",
            Fire::TriageEnded { .. } => "triage_ended",
            Fire::HireCook => "create_task",
            Fire::Runbook => "run_runbook",
            Fire::Escalate => "escalate",
            Fire::ToSous => "sous",
            Fire::Page => "page_me",
            Fire::Recovered { .. } => "recovered",
            Fire::NewIncident { .. } => "new_incident",
            Fire::KeysFull => "keys_full",
        }
    }
}

/// One check result against the check's previous state: the new state and what to do.
pub fn step(
    prev: Option<&CheckState>,
    tenant: &str,
    job: &Job,
    r: &CheckResult,
    now: DateTime<Utc>,
) -> (CheckState, Vec<Fire>) {
    use super::config::Reaction;
    use super::envelope::Verdict;
    let mut s = prev
        .cloned()
        .unwrap_or_else(|| CheckState::new(tenant, &job.id, &r.check));
    let mut fires = Vec::new();
    if r.accepted || r.verdict == Verdict::NA {
        return (s, fires);
    }
    // A script verdict ends a triage: a waiting one with its question, a decided one quietly.
    if r.verdict != Verdict::Warn
        && let Some(t) = s.triage.take()
        && t.waiting()
    {
        fires.push(Fire::TriageEnded { qid: t.qid });
    }
    let mut full = false;
    if matches!(r.verdict, Verdict::Fail | Verdict::Unknown)
        && let Some(keys) = &r.keys
    {
        // No stored keys: the first keyed result of the incident is a baseline (an ack given
        // before holds); it grows from empty under the same cap.
        let baseline = s.keys.is_none();
        let stored = s.keys.clone().unwrap_or_default();
        let new: Vec<String> = keys
            .iter()
            .filter(|k| stored.binary_search(k).is_err())
            .cloned()
            .collect();
        let was_full = stored.len() >= KEYS_PER_INCIDENT;
        if !baseline && s.acked_at.is_some() && !new.is_empty() && !was_full {
            fires.push(Fire::NewIncident {
                question_id: s.question_id,
                report_qid: s.report_qid,
                keys: new.clone(),
            });
            s = CheckState::new(tenant, &job.id, &r.check);
        }
        let mut grown = stored;
        for k in new {
            if grown.len() >= KEYS_PER_INCIDENT {
                break;
            }
            grown.push(k);
        }
        grown.sort();
        full = !was_full && grown.len() >= KEYS_PER_INCIDENT;
        s.keys = Some(grown);
    }
    match r.verdict {
        Verdict::Fail | Verdict::Unknown => {
            s.streak += 1;
            if s.streak == 1 {
                s.since = Some(now);
            }
            s.verdict = r.verdict;
            // An acked incident climbs silently: the human knows; only something new (a new
            // key, above) or a recovery speaks again.
            let ladder = if s.acked_at.is_some() {
                None
            } else {
                job.ladder.get(&s.streak)
            };
            match ladder {
                Some(Reaction::Notify) => fires.push(Fire::Notify),
                Some(Reaction::CreateTask) if s.cook_id.is_none() => fires.push(Fire::HireCook),
                Some(Reaction::RunRunbook) => fires.push(Fire::Runbook),
                Some(Reaction::Escalate) if s.question_id.is_none() => fires.push(Fire::Escalate),
                Some(Reaction::Sous) if s.handed_at.is_none() => fires.push(Fire::ToSous),
                Some(Reaction::PageMe) if s.acked_at.is_none() => {
                    fires.push(Fire::Page);
                    s.paged_at = Some(now);
                }
                _ => {}
            }
        }
        Verdict::Warn => {
            // Triaged: ok or fail. A triage still waiting keeps waiting.
            s.verdict = Verdict::Warn;
            // A decision the bus has not applied yet is kept for it.
            if s.triage
                .as_ref()
                .is_none_or(|t| t.decision.as_ref().is_some_and(|d| d.applied))
            {
                s.triage = None;
                fires.push(Fire::Triage);
            }
        }
        Verdict::Pass => {
            if s.streak > 0 {
                fires.push(Fire::Recovered {
                    question_id: s.question_id,
                    report_qid: s.report_qid,
                });
                s = CheckState::new(tenant, &job.id, &r.check);
            }
            s.verdict = Verdict::Pass;
        }
        Verdict::NA => {}
    }
    if full {
        fires.push(Fire::KeysFull);
    }
    (s, fires)
}

/// Page again: every `PAGE_EVERY` after a page until ack or recovery, and once when an
/// escalation has waited `page_after` since it was opened.
pub fn repage(s: &CheckState, job: &Job, now: DateTime<Utc>) -> bool {
    if s.acked_at.is_some() || s.streak == 0 {
        return false;
    }
    match s.paged_at {
        Some(p) => now - p >= PAGE_EVERY,
        None => match (s.question_id, job.page_after, s.escalated_at) {
            (Some(_), Some(after), Some(opened)) => {
                now - opened >= Duration::from_std(after).unwrap_or(Duration::MAX)
            }
            _ => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::config::parse_jobs;
    use crate::inspector::envelope::Verdict;

    fn job(ladder: &str, extra: &str) -> Job {
        parse_jobs(&format!(
            "[[job]]\nid = \"server\"\ncommand = [\"x\"]\nschedule = \"every 15m\"\nrunbook = [\"rb\"]\n{ladder}\n{extra}\n"
        ))
        .unwrap()
        .remove(0)
    }

    fn res(v: Verdict) -> CheckResult {
        CheckResult {
            check: "disk".into(),
            verdict: v,
            message: "93%".into(),
            accepted: false,
            keys: None,
        }
    }

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-11-23T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    /// Feed verdicts in order; return each step's fires and the final state.
    fn run(j: &Job, verdicts: &[Verdict]) -> (CheckState, Vec<Vec<Fire>>) {
        let mut s: Option<CheckState> = None;
        let mut all = Vec::new();
        for (i, v) in verdicts.iter().enumerate() {
            let (n, f) = step(
                s.as_ref(),
                "t",
                j,
                &res(*v),
                t0() + Duration::minutes(15 * i as i64),
            );
            s = Some(n);
            all.push(f);
        }
        (s.unwrap(), all)
    }

    #[test]
    fn ladder_climbs_one_step_per_fail() {
        let j = job(
            "ladder = { 1 = \"notify\", 2 = \"create_task\", 3 = \"run_runbook\", 4 = \"escalate\", 5 = \"page_me\" }",
            "",
        );
        let (s, fires) = run(&j, &[Verdict::Fail; 6]);
        assert_eq!(
            fires,
            vec![
                vec![Fire::Notify],
                vec![Fire::HireCook],
                vec![Fire::Runbook],
                vec![Fire::Escalate],
                vec![Fire::Page],
                vec![]
            ]
        );
        assert_eq!(s.streak, 6);
        assert_eq!(s.since, Some(t0()));
        assert_eq!(s.paged_at, Some(t0() + Duration::minutes(60)));
        assert_eq!(
            (s.tenant.as_str(), s.job.as_str(), s.check.as_str()),
            ("t", "server", "disk")
        );
    }

    #[test]
    fn sous_fires_once_per_streak() {
        let j = job("ladder = { 1 = \"sous\", 2 = \"escalate\" }", "");
        let (_, fires) = run(&j, &[Verdict::Fail, Verdict::Fail]);
        assert_eq!(fires, vec![vec![Fire::ToSous], vec![Fire::Escalate]]);
        assert_eq!(Fire::ToSous.name(), "sous");
        // Already handed (the author's "to sous" or an earlier hand-off): not again.
        let s = CheckState {
            handed_at: Some(t0()),
            ..CheckState::new("t", "server", "disk")
        };
        let (_, f) = step(Some(&s), "t", &j, &res(Verdict::Fail), t0());
        assert_eq!(f, vec![]);
    }

    #[test]
    fn unknown_climbs_like_fail() {
        let (s, fires) = run(&job("", ""), &[Verdict::Unknown, Verdict::Fail]);
        assert_eq!(fires, vec![vec![Fire::ToSous], vec![Fire::Escalate]]);
        assert_eq!(s.verdict, Verdict::Fail);
    }

    fn waiting(qid: Option<i64>) -> crate::ledger::Triage {
        crate::ledger::Triage {
            run: 1,
            since: t0(),
            to: "sous".into(),
            qid,
            decision: None,
            keys: None,
        }
    }

    #[test]
    fn warn_starts_a_triage_and_a_script_verdict_ends_a_waiting_one() {
        let j = job("", "");
        let (s, f) = step(None, "t", &j, &res(Verdict::Warn), t0());
        assert_eq!(
            (s.verdict, s.streak, f),
            (Verdict::Warn, 0, vec![Fire::Triage]),
            "the caller records the triage"
        );
        let s = CheckState {
            triage: Some(waiting(Some(6))),
            ..s
        };
        let (n, f) = step(Some(&s), "t", &j, &res(Verdict::Warn), t0());
        assert_eq!(
            (f, n.triage.clone()),
            (vec![], s.triage.clone()),
            "still waiting: no second triage"
        );
        let (n, f) = step(Some(&s), "t", &j, &res(Verdict::Pass), t0());
        assert_eq!(
            (f, n.triage),
            (vec![Fire::TriageEnded { qid: Some(6) }], None)
        );
        let (n, f) = step(Some(&s), "t", &j, &res(Verdict::Fail), t0());
        assert_eq!(
            (f, n.triage, n.streak),
            (
                vec![Fire::TriageEnded { qid: Some(6) }, Fire::ToSous],
                None,
                1
            )
        );
    }

    #[test]
    fn a_warn_after_a_decision_is_triaged_again() {
        let j = job("", "");
        let decided = crate::ledger::Triage {
            decision: Some(crate::ledger::TriageDecision {
                ok: true,
                by: "sous".into(),
                why: "noise".into(),
                at: t0(),
                applied: true,
            }),
            ..waiting(None)
        };
        let s = CheckState {
            triage: Some(decided),
            ..CheckState::new("t", "server", "disk")
        };
        let (_, f) = step(Some(&s), "t", &j, &res(Verdict::Warn), t0());
        assert_eq!(f, vec![Fire::Triage]);
        let (n, f) = step(Some(&s), "t", &j, &res(Verdict::Pass), t0());
        assert_eq!(
            (f, n.triage),
            (vec![], None),
            "a decided triage ends quietly with the next run"
        );
    }

    #[test]
    fn pass_recovers_resets_and_carries_the_question() {
        let j = job("", "");
        let (mut s, _) = run(&j, &[Verdict::Fail, Verdict::Fail]);
        s.question_id = Some(9);
        s.report_qid = Some(11);
        s.note = Some("false alarm".into());
        s.escalated_at = Some(t0());
        s.cook_id = Some(4);
        s.acked_at = Some(t0());
        let (n, f) = step(Some(&s), "t", &j, &res(Verdict::Pass), t0());
        assert_eq!(
            f,
            vec![Fire::Recovered {
                question_id: Some(9),
                report_qid: Some(11)
            }]
        );
        assert_eq!(
            n,
            CheckState {
                verdict: Verdict::Pass,
                ..CheckState::new("t", "server", "disk")
            }
        );
        let (_, f) = step(Some(&n), "t", &j, &res(Verdict::Pass), t0());
        assert!(f.is_empty(), "PASS on PASS is silent");
    }

    #[test]
    fn accepted_and_na_change_nothing() {
        let j = job("", "");
        let (s, _) = run(&j, &[Verdict::Fail]);
        let mut acc = res(Verdict::Unknown);
        acc.accepted = true;
        let (n, f) = step(Some(&s), "t", &j, &acc, t0());
        assert_eq!((n.clone(), f), (s.clone(), vec![]));
        let (n, f) = step(Some(&s), "t", &j, &res(Verdict::NA), t0());
        assert_eq!((n, f), (s, vec![]));
    }

    #[test]
    fn no_second_escalate_or_cook_in_one_streak() {
        let j = job("ladder = { 1 = \"create_task\", 2 = \"escalate\" }", "");
        let mut s = CheckState {
            streak: 0,
            cook_id: Some(3),
            question_id: Some(5),
            ..CheckState::new("t", "server", "disk")
        };
        let (n, f) = step(Some(&s), "t", &j, &res(Verdict::Fail), t0());
        assert!(f.is_empty(), "cook still on it: {f:?}");
        s = n;
        let (_, f) = step(Some(&s), "t", &j, &res(Verdict::Fail), t0());
        assert!(f.is_empty(), "escalation still open: {f:?}");
    }

    #[test]
    fn page_repeats_every_ten_minutes_until_ack() {
        let j = job("ladder = { 1 = \"page_me\" }", "");
        let (mut s, f) = run(&j, &[Verdict::Fail]);
        assert_eq!(f, vec![vec![Fire::Page]]);
        assert!(!repage(&s, &j, t0() + Duration::minutes(5)));
        assert!(repage(&s, &j, t0() + Duration::minutes(10)));
        s.paged_at = Some(t0() + Duration::minutes(10)); // the caller records the page
        assert!(!repage(
            &s,
            &j,
            t0() + Duration::minutes(10) + Duration::seconds(10)
        ));
        s.acked_at = Some(t0() + Duration::minutes(11));
        assert!(!repage(&s, &j, t0() + Duration::minutes(30)));
    }

    #[test]
    fn acked_incident_does_not_page_on_the_next_step() {
        let j = job("ladder = { 1 = \"escalate\", 2 = \"page_me\" }", "");
        let (mut s, _) = run(&j, &[Verdict::Fail]);
        s.acked_at = Some(t0());
        let (n, f) = step(
            Some(&s),
            "t",
            &j,
            &res(Verdict::Fail),
            t0() + Duration::minutes(15),
        );
        assert!(f.is_empty(), "{f:?}");
        assert_eq!(n.paged_at, None);
    }

    #[test]
    fn page_after_counts_from_the_escalation() {
        let j = job(
            "ladder = { 1 = \"notify\", 3 = \"escalate\" }",
            "page_after = \"30m\"",
        );
        let (mut s, _) = run(&j, &[Verdict::Fail, Verdict::Fail, Verdict::Fail]);
        let opened = t0() + Duration::hours(2); // the streak began two hours earlier
        s.question_id = Some(1);
        s.escalated_at = Some(opened);
        assert!(!repage(&s, &j, opened + Duration::minutes(29)));
        assert!(repage(&s, &j, opened + Duration::minutes(30)));
        s.question_id = None;
        assert!(
            !repage(&s, &j, opened + Duration::minutes(40)),
            "no open escalation, no page"
        );
    }

    fn keyed(v: Verdict, keys: &[&str]) -> CheckResult {
        CheckResult {
            keys: Some(keys.iter().map(|k| k.to_string()).collect()),
            ..res(v)
        }
    }

    fn ks(keys: &[&str]) -> Option<Vec<String>> {
        Some(keys.iter().map(|k| k.to_string()).collect())
    }

    const ACME: &str = "ladder = { 1 = \"escalate\", 3 = \"page_me\" }";

    fn acked(keys: Option<Vec<String>>) -> CheckState {
        CheckState {
            verdict: Verdict::Fail,
            streak: 4,
            since: Some(t0()),
            question_id: Some(7),
            escalated_at: Some(t0()),
            report_qid: Some(8),
            cook_id: Some(3),
            handed_at: Some(t0()),
            paged_at: Some(t0()),
            acked_at: Some(t0()),
            keys,
            ..CheckState::new("t", "server", "disk")
        }
    }

    #[test]
    fn first_keys_are_a_baseline() {
        let (n, f) = step(
            Some(&acked(None)),
            "t",
            &job(ACME, ""),
            &keyed(Verdict::Fail, &["A", "B"]),
            t0(),
        );
        assert!(f.is_empty(), "{f:?}");
        assert!(n.acked_at.is_some());
        assert_eq!(n.keys, ks(&["A", "B"]));
    }

    #[test]
    fn a_new_key_on_an_acked_check_starts_a_new_incident() {
        let now = t0() + Duration::hours(1);
        let (n, f) = step(
            Some(&acked(ks(&["A"]))),
            "t",
            &job(ACME, ""),
            &keyed(Verdict::Fail, &["A", "B"]),
            now,
        );
        assert_eq!(
            f,
            vec![
                Fire::NewIncident {
                    question_id: Some(7),
                    report_qid: Some(8),
                    keys: vec!["B".into()]
                },
                Fire::Escalate
            ]
        );
        assert_eq!(n.streak, 1);
        assert_eq!(n.since, Some(now));
        assert_eq!(n.verdict, Verdict::Fail);
        assert_eq!(
            (
                n.acked_at,
                n.question_id,
                n.escalated_at,
                n.cook_id,
                n.handed_at,
                n.paged_at,
                n.report_qid,
                n.triage
            ),
            (None, None, None, None, None, None, None, None)
        );
        assert_eq!(n.keys, ks(&["A", "B"]));
        assert_eq!(f[0].name(), "new_incident");
    }

    #[test]
    fn a_key_that_returns_is_not_new() {
        let j = job(ACME, "");
        let (n, f) = step(
            Some(&acked(ks(&["A", "B"]))),
            "t",
            &j,
            &keyed(Verdict::Fail, &["B"]),
            t0(),
        );
        assert!(f.is_empty(), "{f:?}");
        assert_eq!(n.keys, ks(&["A", "B"]), "a key that left is still known");
        let (n, f) = step(
            Some(&n),
            "t",
            &j,
            &keyed(Verdict::Unknown, &["A", "B"]),
            t0(),
        );
        assert!(f.is_empty(), "{f:?}");
        assert!(n.acked_at.is_some());
    }

    #[test]
    fn not_acked_keys_grow_and_the_ladder_runs_as_today() {
        let j = job(ACME, "");
        let (n, f) = step(None, "t", &j, &keyed(Verdict::Fail, &["A"]), t0());
        assert_eq!((f, n.keys.clone()), (vec![Fire::Escalate], ks(&["A"])));
        let (n, f) = step(Some(&n), "t", &j, &keyed(Verdict::Fail, &["B"]), t0());
        assert_eq!((f, n.streak, n.keys), (vec![], 2, ks(&["A", "B"])));
    }

    #[test]
    fn a_result_without_keys_keeps_them() {
        let (n, f) = step(
            Some(&acked(ks(&["A"]))),
            "t",
            &job(ACME, ""),
            &res(Verdict::Fail),
            t0(),
        );
        assert!(f.is_empty(), "{f:?}");
        assert_eq!(n.keys, ks(&["A"]));
        assert!(n.acked_at.is_some());
    }

    #[test]
    fn pass_clears_the_keys() {
        let (n, _) = step(
            Some(&acked(ks(&["A"]))),
            "t",
            &job(ACME, ""),
            &keyed(Verdict::Pass, &[]),
            t0(),
        );
        assert_eq!(n.keys, None);
    }

    #[test]
    fn keys_full_stops_growth_and_new_incidents() {
        let j = job("", "");
        let many: Vec<String> = (0..KEYS_PER_INCIDENT - 1)
            .map(|i| format!("k{i:04}"))
            .collect();
        let s = CheckState {
            streak: 5,
            verdict: Verdict::Fail,
            keys: Some(many),
            ..CheckState::new("t", "server", "disk")
        };
        let (n, f) = step(Some(&s), "t", &j, &keyed(Verdict::Fail, &["x", "y"]), t0());
        assert_eq!(f, vec![Fire::KeysFull]);
        assert_eq!(n.keys.as_ref().unwrap().len(), KEYS_PER_INCIDENT);
        assert!(n.keys.as_ref().unwrap().contains(&"x".to_string()));
        let n = CheckState {
            acked_at: Some(t0()),
            ..n
        };
        let (m, f) = step(Some(&n), "t", &j, &keyed(Verdict::Fail, &["z"]), t0());
        assert!(
            f.is_empty(),
            "full: no new incident, no second keys_full: {f:?}"
        );
        assert_eq!((m.keys, m.acked_at.is_some()), (n.keys, true));
        assert_eq!(Fire::KeysFull.name(), "keys_full");
    }

    #[test]
    fn an_acked_incident_climbs_silently() {
        // Codex #4: acked at the 1st FAIL's notify, the 2nd FAIL must not escalate.
        let j = job(
            "ladder = { 1 = \"notify\", 2 = \"escalate\", 3 = \"create_task\" }",
            "",
        );
        let (s, f) = step(None, "t", &j, &keyed(Verdict::Fail, &["A", "B"]), t0());
        assert_eq!(f, vec![Fire::Notify]);
        let s = CheckState {
            acked_at: Some(t0()),
            ..s
        };
        let (s, f) = step(Some(&s), "t", &j, &keyed(Verdict::Fail, &["A"]), t0());
        assert!(f.is_empty(), "a key that left wakes nobody: {f:?}");
        let (s, f) = step(Some(&s), "t", &j, &res(Verdict::Fail), t0());
        assert!(f.is_empty(), "{f:?}");
        assert_eq!(s.streak, 3);
    }

    #[test]
    fn a_baseline_is_capped_too() {
        let many: Vec<String> = (0..KEYS_PER_INCIDENT + 1)
            .map(|i| format!("k{i:04}"))
            .collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let (n, f) = step(
            Some(&acked(None)),
            "t",
            &job(ACME, ""),
            &keyed(Verdict::Fail, &many),
            t0(),
        );
        assert_eq!(f, vec![Fire::KeysFull]);
        assert_eq!(n.keys.unwrap().len(), KEYS_PER_INCIDENT);
        assert!(n.acked_at.is_some());
    }

    #[test]
    fn warn_keys_wait_in_the_triage() {
        let (n, f) = step(
            Some(&acked(ks(&["A"]))),
            "t",
            &job(ACME, ""),
            &keyed(Verdict::Warn, &["B"]),
            t0(),
        );
        assert_eq!(
            f,
            vec![Fire::Triage],
            "the caller records the triage with the run's keys"
        );
        assert!(n.acked_at.is_some());
        assert_eq!(n.keys, ks(&["A"]));
    }

    #[test]
    fn fire_names() {
        assert_eq!(Fire::HireCook.name(), "create_task");
        assert_eq!(
            Fire::Recovered {
                question_id: None,
                report_qid: None
            }
            .name(),
            "recovered"
        );
    }
}
