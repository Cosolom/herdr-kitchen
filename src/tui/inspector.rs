//! The inspector tab's view model (canvas `Inspector`): tenants with check counts, a job
//! table with expandable checks, and the selected row's detail. Pure: reads the `Model`.

use chrono::{DateTime, Local, Utc};

use super::model::Model;
use crate::inspector::config::{Job, Reaction};
use crate::inspector::envelope::{CheckResult, Verdict};
use crate::ledger::{CheckState, JobRow, Phase, Purpose, Question, RunRow, Triage};

#[derive(Debug, Clone, PartialEq)]
pub struct InspTenant {
    pub id: String,
    /// The worst verdict among its checks, `None` without any.
    pub worst: Option<Verdict>,
    /// (pass, warn, fail, unknown).
    pub counts: [u32; 4],
    /// The job file does not parse.
    pub error: Option<String>,
    /// Paused, by all or on its own.
    pub held: bool,
}

/// Why a row is paused, most specific first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBy {
    /// The check itself: its job still runs it, its result climbs nothing.
    Check,
    /// The job: its script does not run.
    Job,
    Tenant,
    All,
}

/// What pauses a row: a check row the check, then the job, the tenant, all.
fn held_by(
    m: &Model,
    tenant: &str,
    job: &str,
    check: Option<&str>,
    job_paused: bool,
) -> Option<HeldBy> {
    let h = &m.insp.holds;
    if check.is_some_and(|c| h.check(tenant, job, c).is_some()) {
        Some(HeldBy::Check)
    } else if job_paused {
        Some(HeldBy::Job)
    } else if h.tenant(tenant).is_some() {
        Some(HeldBy::Tenant)
    } else if h.all().is_some() {
        Some(HeldBy::All)
    } else {
        None
    }
}

/// A job row, or one check of a job with several.
#[derive(Debug, Clone, PartialEq)]
pub struct InspRow {
    pub tenant: String,
    pub job: String,
    pub check: Option<String>,
    /// For a check row: it is the job's last check (`└─`).
    pub last: bool,
    pub kind: String,
    pub schedule: String,
    pub last_run: String,
    pub next: String,
    pub verdict: Option<Verdict>,
    pub streak: u32,
    pub reaction: Option<String>,
    pub accepted: bool,
    pub paused: bool,
    /// `●` running, `◌` queued, `‖` paused, else a space.
    pub mark: char,
    pub message: String,
    /// The newest run's directory and cook.
    pub run_path: Option<String>,
    pub agent: Option<i64>,
    /// Where the check's escalation is (the REACTION column shows it instead of the ladder).
    pub stage: Option<EscStage>,
    /// Why the row is paused, if it is.
    pub held: Option<HeldBy>,
    /// A "run now" the bus has not taken yet: the job's (a check row carries its job's, since
    /// `r` there runs the job).
    pub request: Option<RunRequest>,
    /// `→ sous` (s) applies: a check failing, not acked, not with the sous yet; on a job row,
    /// any of its checks.
    pub handable: bool,
    /// The check's WARN triage (a check row only).
    pub triage: Option<Triage>,
    /// A job row with several checks: whether they are shown and how many need a look.
    /// Set by `shown`.
    pub fold: Option<Fold>,
    /// A tenant's row in the tree (its `job` empty, no `check`); `None` on every other row.
    pub head: Option<Head>,
    /// The newest run waits for a cook the gates refused (budget, slots): why.
    pub not_hired: Option<String>,
}

/// Why a queued run's cook was not hired: the gate's refusal or a failed launch, not the
/// transient `waiting …` of a run the bus has not tried yet.
pub fn not_hired(r: &RunRow) -> Option<String> {
    let why = r.reason.as_deref().filter(|w| {
        r.phase == Phase::Queued && r.agent_id.is_none() && !w.starts_with("waiting")
    })?;
    Some(why.to_string())
}

/// A tenant's row in the tree of all tenants (spec 2026-12-04-kitchen-inspector-tree): what
/// it holds, counted from its rows, not from stored check states (a paused check's newer
/// verdict and a triage decision live in the rows only).
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    pub jobs: usize,
    /// Check rows with a verdict other than N/A.
    pub checks: usize,
    /// Check rows that need a look, plus one for a job file error.
    pub bad: usize,
    /// (pass, warn, fail, unknown) over its check rows; an accepted check counts as pass, an
    /// acked one goes to `acked` instead.
    pub counts: [u32; 4],
    /// Check rows whose bad verdict is acked.
    pub acked: u32,
    pub worst: Option<Verdict>,
    /// It has a job file (parsed or not).
    pub file: bool,
    pub error: Option<String>,
    /// Its jobs are shown under it. Set by `tree`.
    pub open: bool,
}

/// A job's checks under its row (canvas `Inspector`, 2026-12-04): open (`▾`) or folded (`▸`
/// with `N checks · K bad`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fold {
    pub open: bool,
    pub checks: usize,
    pub bad: usize,
}

/// A row needs a look: FAIL, WARN or UNKNOWN, neither accepted nor acked.
pub fn bad(r: &InspRow) -> bool {
    !r.accepted
        && !acked(r)
        && matches!(
            r.verdict,
            Some(Verdict::Fail | Verdict::Warn | Verdict::Unknown)
        )
}

/// Its incident is acked: the verdict stays (dimmed), paging stopped, nobody needs to look.
pub fn acked(r: &InspRow) -> bool {
    r.stage == Some(EscStage::Acked)
}

/// The rows the table shows (canvas `Inspector`, prop `view`): a job with several checks
/// folds them when `open` says so, else when none needs a look; `problems` keeps only the
/// rows that need a look and the jobs above them. `last` follows the rows shown.
pub fn shown(
    rows: Vec<InspRow>,
    open: impl Fn(&str) -> Option<bool>,
    problems: bool,
) -> Vec<InspRow> {
    let child: Vec<bool> = (0..rows.len()).map(|i| is_child(&rows, i)).collect();
    let mut out: Vec<InspRow> = Vec::new();
    let mut open_now = true;
    for (i, mut r) in rows.iter().cloned().enumerate() {
        if child[i] {
            if open_now && (!problems || bad(&r)) {
                out.push(r);
            }
            continue;
        }
        let kids: Vec<&InspRow> = rows
            .iter()
            .zip(&child)
            .skip(i + 1)
            .take_while(|(_, c)| **c)
            .map(|(k, _)| k)
            .collect();
        let nbad = kids.iter().filter(|k| bad(k)).count();
        if problems && !bad(&r) && nbad == 0 {
            open_now = false;
            continue;
        }
        open_now = kids.is_empty() || open(&r.job).unwrap_or(nbad > 0);
        if !kids.is_empty() {
            r.fold = Some(Fold {
                open: open_now,
                checks: kids.len(),
                bad: nbad,
            });
        }
        out.push(r);
    }
    let n = out.len();
    for i in 0..n {
        if out[i].check.is_some() && out[i].fold.is_none() {
            let next_child = i + 1 < n
                && out[i + 1].tenant == out[i].tenant
                && out[i + 1].job == out[i].job
                && out[i + 1].check.is_some();
            out[i].last = !next_child;
        }
    }
    out
}

/// The verdict a check shows: its script's, or the triage's decision on that WARN run.
fn effective(v: Verdict, triage: Option<&Triage>, newest: Option<i64>) -> Verdict {
    match triage.and_then(|t| t.decision.as_ref().filter(|_| Some(t.run) == newest)) {
        Some(d) if d.ok => Verdict::Pass,
        Some(_) => Verdict::Fail,
        None => v,
    }
}

/// A requested run waiting for the bus (canvas `Inspector`, prop `run`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunRequest {
    /// The bus starts it on its next tick.
    Soon,
    /// The job is busy: it starts after this run ends.
    After(i64),
}

impl RunRequest {
    /// The NEXT column.
    pub fn next(self) -> &'static str {
        match self {
            RunRequest::Soon => "◌ now",
            RunRequest::After(_) => "◌ after",
        }
    }

    /// The log line's text.
    pub fn text(self) -> String {
        match self {
            RunRequest::Soon => {
                format!("requested · starts within {}s", crate::bus::TICK.as_secs())
            }
            RunRequest::After(id) => format!("requested · starts after run #{id}"),
        }
    }
}

/// A job's pending request: none while the job, its tenant or all are paused (the bus drops
/// it), else after the oldest run that keeps the job busy (`Ledger::busy_run`), else soon.
fn request(j: &JobRow, held: Option<HeldBy>, rs: &[RunRow]) -> Option<RunRequest> {
    if !j.run_requested || held.is_some_and(|h| h != HeldBy::Check) {
        return None;
    }
    let busy = rs
        .iter()
        .filter(|r| {
            matches!(r.phase, Phase::Queued | Phase::Script | Phase::Agent)
                && r.purpose != Purpose::Investigate
        })
        .map(|r| r.id)
        .min();
    Some(busy.map_or(RunRequest::Soon, RunRequest::After))
}

/// Where an escalation is (spec 2026-11-30-kitchen-escalation-status).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscStage {
    /// The escalation question waits for the author.
    OnPass,
    /// Handed to the sous (or its report answered).
    ToSous,
    /// The sous reported; its question waits for the author.
    SousAsks,
    Acked,
    /// Handed to the sous, its `fix-<job>` cook at work (spec 2026-12-05-kitchen-sous-reaction).
    InWork,
    /// Handed to the sous, a verification run requested and not yet taken.
    Verify,
}

impl EscStage {
    pub fn word(self) -> &'static str {
        match self {
            EscStage::OnPass => "on the pass",
            EscStage::ToSous => "→ sous",
            EscStage::SousAsks => "sous asks",
            EscStage::Acked => "acked",
            EscStage::InWork => "◐ in work",
            EscStage::Verify => "◌ verify",
        }
    }

    /// Which of a job's checks the job row shows: what waits for the author first.
    pub fn urgency(self) -> u8 {
        match self {
            EscStage::Acked => 0,
            EscStage::ToSous | EscStage::InWork | EscStage::Verify => 1,
            EscStage::OnPass => 2,
            EscStage::SousAsks => 3,
        }
    }
}

/// One step of an escalation's path; `open` while its question waits for the author.
#[derive(Debug, Clone, PartialEq)]
pub struct EscStep {
    pub at: DateTime<Utc>,
    pub text: String,
    pub open: bool,
}

/// A ladder step: `2nd FAIL  escalate`, reached before (`fired`) or by this streak (`now`).
#[derive(Debug, Clone, PartialEq)]
pub struct LadderStep {
    pub when: String,
    pub reaction: String,
    pub fired: bool,
    pub now: bool,
    /// The step this streak reached, its incident acked: the ladder stopped there.
    pub acked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogColor {
    Fail,
    Warn,
    Ok,
    Reaction,
    Dim,
    /// A requested run (cream).
    Request,
    /// Handed to a cook (the cook color).
    Cook,
    /// A new incident after an ack: status and text amber.
    Renewed,
}

/// A WARN triage in the detail (canvas `Inspector`, prop `warn`): a note, then its path.
#[derive(Debug, Clone, PartialEq)]
pub struct TriageView {
    pub note: String,
    /// (`HH:MM` or blank, text, color).
    pub steps: Vec<(String, String, LogColor)>,
}

/// Who decides a waiting triage: `cook <job>` or `sous <tenant>`.
fn decider(row: &InspRow, t: &Triage) -> String {
    if t.to == "cook" {
        format!("cook {}", row.job)
    } else {
        format!("sous {}", row.tenant)
    }
}

/// The REACTION column of a check with a triage: waiting (amber, red on the pass) or ok
/// (dim). A fail shows the ladder as usual: `None`.
pub fn triage_word(t: &Triage) -> Option<(String, LogColor)> {
    match &t.decision {
        // The column is 17 wide: `triage · on pass`.
        None if t.qid.is_some() => Some(("triage · on pass".into(), LogColor::Fail)),
        None if t.to == "cook" => Some(("triage · cook".into(), LogColor::Warn)),
        None => Some(("triage · → sous".into(), LogColor::Warn)),
        Some(d) if d.ok => Some((format!("WARN → ok · {}", d.by), LogColor::Dim)),
        Some(_) => None,
    }
}

fn triage_view(m: &Model, row: &InspRow, t: &Triage) -> TriageView {
    let at = |x: DateTime<Utc>| clock(x, m.now);
    let who = decider(row, t);
    let mut steps = vec![
        (
            at(t.since),
            "▲ WARN from the script".to_string(),
            LogColor::Warn,
        ),
        (
            at(t.since),
            format!("→ {who}"),
            if t.to == "cook" {
                LogColor::Cook
            } else {
                LogColor::Warn
            },
        ),
    ];
    // The checkup's cook was refused: the sous decides instead (`exec`, a denied hire).
    if let Some(why) = &row.not_hired {
        steps.insert(
            1,
            (
                at(t.since),
                format!("◌ cook not hired: {why}"),
                LogColor::Fail,
            ),
        );
    }
    let due = t.since + crate::inspector::triage::WAIT;
    match (t.qid, &t.decision) {
        (Some(q), None) => steps.push((
            at(due),
            format!("asks you: #{q} · ok / fail"),
            LogColor::Fail,
        )),
        (Some(q), Some(_)) => steps.push((at(due), format!("asked #{q}"), LogColor::Dim)),
        (None, None) => steps.push((
            String::new(),
            format!("… on the pass at {} if nobody decides", at(due)),
            LogColor::Dim,
        )),
        (None, Some(_)) => {}
    }
    if let Some(d) = &t.decision {
        let (mark, color) = if d.ok {
            ("✓ ok", LogColor::Ok)
        } else {
            ("✕ fail", LogColor::Fail)
        };
        steps.push((at(d.at), format!("{mark} · {}: {}", d.by, d.why), color));
    }
    let note = match &t.decision {
        None => {
            let wait = if t.qid.is_some() {
                "Nobody decided in an hour: it waits on the pass.".to_string()
            } else {
                format!("Waits for {who}.")
            };
            format!("{wait} ok: this run counts as PASS · fail: the ladder starts.")
        }
        Some(d) if d.ok => {
            "This run counts as PASS. Ok holds for this run only: the next WARN is triaged again."
                .into()
        }
        Some(_) => String::new(),
    };
    TriageView { note, steps }
}

/// A log line: `HH:MM`, a colored status (`FAIL`, `ok`, `→`) and the text.
#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    pub at: String,
    pub status: String,
    pub color: LogColor,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InspDetail {
    pub title: String,
    /// The job's kind, shown dim after the title.
    pub kind_line: String,
    /// `severity · command · run HH:MM · 4.2s`, a checkup's skill, or a routine's schedule.
    pub sub: String,
    pub verdict: Option<Verdict>,
    pub message: String,
    pub ladder: Vec<LadderStep>,
    /// The last runs' verdicts, oldest first.
    pub strip: Vec<Option<Verdict>>,
    /// The escalation's id (none for the ladder's hand-off to the sous) and its path.
    pub escalation: Option<(Option<i64>, Vec<EscStep>)>,
    pub log: Vec<LogLine>,
    /// (ref, text, an open question): the cook and the question waiting on the pass.
    pub linked: Vec<(String, String, bool)>,
    pub cook: Option<i64>,
    pub run_path: Option<String>,
    pub error: Option<String>,
    pub triage: Option<TriageView>,
    /// A job's run in progress: `● run #N running since HH:MM · cook #C at work · …` (its
    /// cell ends the strip, blue). `None` on a check row and when no run is going.
    pub running: Option<String>,
}

/// The line of a job's run in progress (canvas `Inspector`, prop `run = started`).
fn running_line(r: &RunRow, verdict: Option<Verdict>, now: DateTime<Utc>) -> String {
    let who = match (r.phase, r.agent_id) {
        (Phase::Agent, Some(c)) => format!("cook #{c} at work"),
        (Phase::Agent, None) => "a cook at work".into(),
        _ => "script".into(),
    };
    let mut s = format!(
        "● run #{} running since {} · {who}",
        r.id,
        clock(r.started_at, now)
    );
    if let Some(v) =
        verdict.filter(|v| matches!(v, Verdict::Fail | Verdict::Warn | Verdict::Unknown))
    {
        s.push_str(&format!(
            " · the last verdict {} stays until it ends",
            v.as_str()
        ));
    }
    s
}

fn reaction_name(r: Reaction) -> &'static str {
    match r {
        Reaction::Notify => "notify",
        Reaction::CreateTask => "create_task",
        Reaction::RunRunbook => "run_runbook",
        Reaction::Escalate => "escalate",
        Reaction::PageMe => "page_me",
        Reaction::Sous => "sous",
    }
}

fn worst(states: &[&CheckState]) -> Option<Verdict> {
    states
        .iter()
        .map(|s| s.verdict)
        .filter(|v| *v != Verdict::NA)
        .max()
}

pub fn tenants(m: &Model) -> Vec<InspTenant> {
    m.insp_tenants
        .iter()
        .map(|id| {
            let states: Vec<&CheckState> =
                m.insp.states.iter().filter(|s| &s.tenant == id).collect();
            InspTenant {
                id: id.clone(),
                worst: worst(&states),
                counts: m.insp.counts(id),
                error: m
                    .insp
                    .files
                    .iter()
                    .find(|f| &f.tenant == id)
                    .and_then(|f| f.error.clone()),
                held: m.insp.holds.tenant_held(id),
            }
        })
        .collect()
}

/// `6m` since, `—` never.
fn ago(t: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    t.map_or("—".into(), |t| super::model::age(&t.to_rfc3339(), now))
}

/// `14:15` today, else `11-24`.
fn when(t: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let Some(t) = t else { return "—".into() };
    let (t, n) = (t.with_timezone(&Local), now.with_timezone(&Local));
    if t.date_naive() == n.date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%m-%d").to_string()
    }
}

/// The jobs of a tenant in file order (ledger order for jobs the file no longer names).
fn job_order<'a>(m: &'a Model, tenant: &str) -> Vec<&'a JobRow> {
    let rows: Vec<&JobRow> = m.insp.jobs.iter().filter(|j| j.tenant == tenant).collect();
    let defs = m.insp.defs.get(tenant);
    let pos = |id: &str| {
        defs.and_then(|d| d.iter().position(|j| j.id == id))
            .unwrap_or(usize::MAX)
    };
    let mut rows = rows;
    rows.sort_by_key(|j| (pos(&j.id), j.id.clone()));
    rows
}

fn def<'a>(m: &'a Model, tenant: &str, job: &str) -> Option<&'a Job> {
    m.insp.defs.get(tenant)?.iter().find(|j| j.id == job)
}

fn runs<'a>(m: &'a Model, tenant: &str, job: &str) -> &'a [RunRow] {
    m.insp
        .runs
        .get(&(tenant.to_string(), job.to_string()))
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// The newest run's per-check results.
fn results<'a>(m: &'a Model, tenant: &str, job: &str) -> &'a [(CheckResult, u32, Option<String>)] {
    runs(m, tenant, job)
        .first()
        .and_then(|r| m.insp.results.get(&r.id))
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn reaction_at(d: Option<&Job>, streak: u32) -> Option<String> {
    (streak > 0)
        .then(|| {
            d.and_then(|d| d.ladder.get(&streak))
                .map(|r| reaction_name(*r).to_string())
        })
        .flatten()
}

/// The rows of a tenant: each job, then one row per check of a job with several.
pub fn rows(m: &Model, tenant: &str) -> Vec<InspRow> {
    let mut out = Vec::new();
    for j in job_order(m, tenant) {
        let d = def(m, tenant, &j.id);
        let rs = runs(m, tenant, &j.id);
        let newest = rs.first();
        let states: Vec<&CheckState> = m
            .insp
            .states
            .iter()
            .filter(|s| s.tenant == tenant && s.job == j.id)
            .collect();
        let streak = states.iter().map(|s| s.streak).max().unwrap_or(0);
        let mark = if j.paused {
            '‖'
        } else {
            match newest.map(|r| r.phase) {
                Some(Phase::Script | Phase::Agent) => '●',
                Some(Phase::Queued) => '◌',
                _ => ' ',
            }
        };
        let res = results(m, tenant, &j.id);
        let newest_id = newest.map(|r| r.id);
        let triage_of = |c: &str| {
            states
                .iter()
                .find(|s| s.check == c)
                .and_then(|s| s.triage.clone())
        };
        // A triage decided on the newest run changes the job's verdict too.
        let job_verdict = if res.iter().any(|(r, _, _)| {
            triage_of(&r.check).is_some_and(|t| t.decision.is_some() && Some(t.run) == newest_id)
        }) {
            res.iter()
                .filter(|(r, _, _)| !r.accepted && r.verdict != Verdict::NA)
                .map(|(r, _, _)| effective(r.verdict, triage_of(&r.check).as_ref(), newest_id))
                .max()
                .or(j.last_verdict)
        } else {
            j.last_verdict
        };
        let worst_msg = res
            .iter()
            .filter(|(r, _, _)| !r.accepted && r.verdict != Verdict::Pass)
            .max_by_key(|(r, _, _)| r.verdict)
            .map(|(r, _, _)| r.message.clone())
            .or_else(|| newest.and_then(|r| r.reason.clone()))
            .unwrap_or_default();
        let base = InspRow {
            tenant: tenant.into(),
            job: j.id.clone(),
            check: None,
            last: false,
            kind: j.kind.clone(),
            schedule: j.schedule.clone(),
            last_run: ago(j.last_run_at, m.now),
            next: when(j.next_due, m.now),
            verdict: job_verdict,
            streak,
            reaction: reaction_at(d, streak),
            accepted: false,
            paused: j.paused,
            mark,
            message: worst_msg,
            run_path: newest.and_then(|r| r.path.clone()),
            agent: newest.and_then(|r| r.agent_id),
            stage: states
                .iter()
                .filter_map(|s| stage(m, s))
                .max_by_key(|s| s.urgency()),
            held: held_by(m, tenant, &j.id, None, j.paused),
            request: request(j, held_by(m, tenant, &j.id, None, j.paused), rs),
            handable: states.iter().any(|s| handable(s)),
            triage: None,
            fold: None,
            head: None,
            not_hired: newest.and_then(not_hired),
        };
        // The checks: the newest run's, plus a run failure still open.
        let mut checks: Vec<(String, Verdict, String, bool)> = res
            .iter()
            .map(|(r, _, _)| (r.check.clone(), r.verdict, r.message.clone(), r.accepted))
            .collect();
        for s in &states {
            if !checks.iter().any(|c| c.0 == s.check) && (s.streak > 0 || res.is_empty()) {
                checks.push((s.check.clone(), s.verdict, String::new(), false));
            }
        }
        if checks.len() == 1 {
            // One check: the job row is the check (ack and detail target it).
            let (c, v, msg, acc) = checks.remove(0);
            let s = states.iter().find(|s| s.check == c);
            let triage = s.and_then(|s| s.triage.clone());
            out.push(InspRow {
                held: held_by(m, tenant, &j.id, Some(&c), j.paused),
                // The check's own verdict: a checkup's job keeps its last verdict until its cook
                // is done, while the newest run already recorded the check.
                verdict: Some(effective(v, triage.as_ref(), newest_id)),
                triage,
                check: Some(c),
                message: if msg.is_empty() {
                    base.message.clone()
                } else {
                    msg
                },
                accepted: acc,
                stage: s.and_then(|s| stage(m, s)).or(base.stage),
                handable: s.is_some_and(|s| handable(s)),
                ..base
            });
            continue;
        }
        let n = checks.len();
        out.push(base.clone());
        for (i, (c, v, msg, acc)) in checks.into_iter().enumerate() {
            let s = states.iter().find(|s| s.check == c);
            let streak = s.map_or(0, |s| s.streak);
            let triage = s.and_then(|s| s.triage.clone());
            out.push(InspRow {
                held: held_by(m, tenant, &j.id, Some(&c), j.paused),
                verdict: Some(effective(v, triage.as_ref(), newest_id)),
                triage,
                check: Some(c),
                last: i + 1 == n,
                streak,
                reaction: reaction_at(d, streak),
                accepted: acc,
                mark: ' ',
                message: msg,
                stage: s.and_then(|s| stage(m, s)),
                handable: s.is_some_and(|s| handable(s)),
                ..base.clone()
            });
        }
    }
    out
}

/// A check `→ sous` can hand: failing, not acked, not with the sous yet (`kitchen jobs hand`).
fn handable(s: &CheckState) -> bool {
    s.streak > 0 && s.acked_at.is_none() && s.handed_at.is_none()
}

/// Whether a row is a check row inside an expanded job (drawn with `├─` / `└─`).
pub fn is_child(rows: &[InspRow], i: usize) -> bool {
    let r = &rows[i];
    r.check.is_some()
        && i > 0
        && rows[..i]
            .iter()
            .rev()
            .any(|p| p.tenant == r.tenant && p.job == r.job && p.check.is_none())
}

/// What a row stands for, across tenants: the selection, folds and clicks keep this, never an
/// index or a job name alone (two tenants may both have a job `server`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowKey {
    Tenant(String),
    Job(String, String),
    /// A check under its job (a job with one check is a `Job` row).
    Check(String, String, String),
}

/// The key of row `i`.
pub fn key_of(rows: &[InspRow], i: usize) -> RowKey {
    let r = &rows[i];
    if r.head.is_some() {
        return RowKey::Tenant(r.tenant.clone());
    }
    match (&r.check, is_child(rows, i)) {
        (Some(c), true) => RowKey::Check(r.tenant.clone(), r.job.clone(), c.clone()),
        _ => RowKey::Job(r.tenant.clone(), r.job.clone()),
    }
}

/// The tenant's row in the tree, folded (`tree` opens it).
pub fn head(m: &Model, tenant: &str) -> InspRow {
    let rows = rows(m, tenant);
    let checks: Vec<&InspRow> = rows
        .iter()
        .filter(|r| r.check.is_some() && r.verdict != Some(Verdict::NA))
        .collect();
    let mut counts = [0; 4];
    let mut acked_n = 0;
    for r in &checks {
        let v = if r.accepted {
            Some(Verdict::Pass)
        } else {
            r.verdict
        };
        if acked(r) && v != Some(Verdict::Pass) {
            acked_n += 1;
            continue;
        }
        match v {
            Some(Verdict::Pass) => counts[0] += 1,
            Some(Verdict::Warn) => counts[1] += 1,
            Some(Verdict::Fail) => counts[2] += 1,
            Some(Verdict::Unknown) => counts[3] += 1,
            _ => {}
        }
    }
    let file = m.insp.files.iter().find(|f| f.tenant == tenant);
    let error = file.and_then(|f| f.error.clone());
    let bad = checks.iter().filter(|r| bad(r)).count() + usize::from(error.is_some());
    // An accepted check counts as PASS, as in `counts`; an acked one is not counted.
    let worst = checks
        .iter()
        .filter(|r| !acked(r))
        .filter_map(|r| {
            if r.accepted {
                Some(Verdict::Pass)
            } else {
                r.verdict
            }
        })
        .max();
    let h = &m.insp.holds;
    let held = if h.all().is_some() {
        Some(HeldBy::All)
    } else if h.tenant(tenant).is_some() {
        Some(HeldBy::Tenant)
    } else {
        None
    };
    InspRow {
        tenant: tenant.into(),
        job: String::new(),
        check: None,
        last: false,
        kind: String::new(),
        schedule: String::new(),
        last_run: String::new(),
        next: String::new(),
        verdict: worst,
        streak: 0,
        reaction: None,
        accepted: false,
        paused: held.is_some(),
        mark: ' ',
        message: String::new(),
        run_path: None,
        agent: None,
        stage: None,
        held,
        request: None,
        handable: false,
        triage: None,
        fold: None,
        not_hired: None,
        head: Some(Head {
            jobs: m.insp.jobs.iter().filter(|j| j.tenant == tenant).count(),
            checks: checks.len(),
            bad,
            counts,
            acked: acked_n,
            worst,
            file: file.is_some(),
            error,
            open: false,
        }),
    }
}

/// What needs a look in every tenant, as their rows count it (the inspector tab's number).
pub fn bad_total(m: &Model) -> usize {
    m.insp_tenants
        .iter()
        .filter_map(|t| head(m, t).head)
        .map(|h| h.bad)
        .sum()
}

/// The tree of all tenants (spec 2026-12-04-kitchen-inspector-tree): each tenant's row, then,
/// when it is open, its rows as `shown` gives them. A tenant opens by `open_tenant`, else when
/// it has anything bad; under `problems` a tenant with nothing bad is gone.
pub fn tree(
    m: &Model,
    open_tenant: impl Fn(&str) -> Option<bool>,
    open_job: impl Fn(&str, &str) -> Option<bool>,
    problems: bool,
) -> Vec<InspRow> {
    let mut out = Vec::new();
    for t in &m.insp_tenants {
        let mut h = head(m, t);
        let hd = h.head.as_mut().expect("a head row");
        if problems && hd.bad == 0 {
            continue;
        }
        hd.open = hd.jobs > 0 && open_tenant(t).unwrap_or(hd.bad > 0);
        let open = hd.open;
        out.push(h);
        if open {
            out.extend(shown(rows(m, t), |j| open_job(t, j), problems));
        }
    }
    out
}

/// A tenant row's detail in the tree (spec 2026-12-04-kitchen-inspector-tree, "Focus on a
/// tenant row").
#[derive(Debug, Clone, PartialEq)]
pub struct TenantDetail {
    pub title: String,
    /// `tenant_line`: the job file, jobs, checks, prod (or the file's error).
    pub sub: String,
    pub message: String,
    /// Paused (its own pause or all).
    pub held: bool,
    /// Its checks' verdicts, worst first (an accepted check as PASS).
    pub strip: Vec<Verdict>,
    /// The checks that need a look: (verdict, `check · job J`).
    pub needs: Vec<(Verdict, String)>,
    /// Nothing needs a look: its jobs, `job · schedule`.
    pub jobs: Vec<String>,
    /// The job file does not parse (listed first under NEEDS A LOOK).
    pub error: Option<String>,
}

pub fn tenant_detail(m: &Model, row: &InspRow) -> TenantDetail {
    let t = &row.tenant;
    let h = row
        .head
        .clone()
        .unwrap_or_else(|| head(m, t).head.expect("a head row"));
    let rs = rows(m, t);
    let checks: Vec<&InspRow> = rs
        .iter()
        .filter(|r| r.check.is_some() && r.verdict != Some(Verdict::NA))
        .collect();
    let mut strip: Vec<Verdict> = checks
        .iter()
        .filter_map(|r| {
            if r.accepted {
                Some(Verdict::Pass)
            } else {
                r.verdict
            }
        })
        .collect();
    strip.sort_by(|a, b| b.cmp(a));
    let needs: Vec<(Verdict, String)> = checks
        .iter()
        .filter(|r| bad(r))
        .map(|r| {
            (
                r.verdict.unwrap_or(Verdict::Unknown),
                format!("{} · job {}", r.check.as_deref().unwrap_or_default(), r.job),
            )
        })
        .collect();
    let jobs = if needs.is_empty() && h.error.is_none() {
        job_order(m, t)
            .iter()
            .map(|j| format!("{} · {}", j.id, j.schedule))
            .collect()
    } else {
        Vec::new()
    };
    let holds = &m.insp.holds;
    let at = |x: Option<DateTime<Utc>>| x.map_or("—".into(), |x| clock(x, m.now));
    let message = if holds.all().is_some() {
        // P would only add the tenant's own pause.
        format!(
            "All checks paused at {}: resume them with ▶ resume all above.",
            at(holds.all())
        )
    } else if holds.tenant(t).is_some() {
        format!(
            "Tenant {t} paused at {}: nothing runs. Resume with P.",
            at(holds.tenant(t))
        )
    } else if h.error.is_some() && needs.is_empty() {
        "The job file does not parse: fix it; the jobs last loaded from it, if any, keep running."
            .into()
    } else if h.jobs == 0 && t == crate::inspector::sched::CHEF {
        // The chef's jobs live in the home's kitchen.toml.
        "No jobs yet: a [[job]] in the home's kitchen.toml adds them.".into()
    } else if h.jobs == 0 {
        "No checks yet: a .kitchen/checks.toml in the repo adds them.".into()
    } else if h.checks == 0 {
        format!(
            "{} job{}, no results yet: r runs it now.",
            h.jobs,
            plural(h.jobs)
        )
    } else if !needs.is_empty() {
        format!("{} of {} checks need a look.", needs.len(), h.checks)
    } else {
        format!("All {} checks pass. Kitchen stays silent.", h.checks)
    };
    TenantDetail {
        title: t.clone(),
        sub: tenant_line(m, t),
        message,
        held: row.held.is_some(),
        strip,
        needs,
        jobs,
        error: h.error.clone(),
    }
}

fn question(m: &Model, id: Option<i64>) -> Option<&Question> {
    id.and_then(|id| m.insp.questions.get(&id))
}

/// `HH:MM` today, else `MM-DD`.
pub fn clock(t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    when(Some(t), now)
}

/// ` · snoozed till HH:MM` for a question snoozed past now.
/// ` till HH:MM` for a snoozed question, else empty.
pub fn snoozed_till(m: &Model, qid: i64) -> String {
    question(m, Some(qid))
        .map(|q| snoozed(q, m.now).replace(" · snoozed", ""))
        .unwrap_or_default()
}

fn snoozed(q: &Question, now: DateTime<Utc>) -> String {
    q.snooze_until
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
        .filter(|t| *t > now)
        .map(|t| {
            format!(
                " · snoozed till {}",
                t.with_timezone(&Local).format("%H:%M")
            )
        })
        .unwrap_or_default()
}

/// Where a check's escalation is, newest open step first (see `EscStage`).
pub fn stage(m: &Model, s: &CheckState) -> Option<EscStage> {
    let open = |id: Option<i64>| question(m, id).is_some_and(|q| q.status.is_open());
    if s.acked_at.is_some() {
        Some(EscStage::Acked)
    } else if open(s.report_qid) {
        Some(EscStage::SousAsks)
    } else if open(s.question_id) {
        Some(EscStage::OnPass)
    } else if s.handed_at.is_some() && verify_pending(m, &s.tenant, &s.job) {
        Some(EscStage::Verify)
    } else if s.handed_at.is_some() && fix_cook(m, &s.tenant, &s.job).is_some_and(|n| !finished(n))
    {
        Some(EscStage::InWork)
    } else if s.handed_at.is_some() || question(m, s.report_qid).is_some() {
        Some(EscStage::ToSous)
    } else {
        None
    }
}

/// The live cook of the tenant on the job's fix task (`fix-<job>`), if any.
pub fn fix_cook<'a>(m: &'a Model, tenant: &str, job: &str) -> Option<&'a crate::tui::model::Node> {
    fn find<'a>(
        n: &'a crate::tui::model::Node,
        tenant: &str,
        task: &str,
    ) -> Option<&'a crate::tui::model::Node> {
        if n.role == crate::tui::model::NodeRole::Cook
            && n.tenant.as_deref() == Some(tenant)
            && n.task_id.as_deref() == Some(task)
        {
            return Some(n);
        }
        n.children.iter().find_map(|c| find(c, tenant, task))
    }
    find(&m.tree, tenant, &crate::inspector::sous::fix_task(job))
}

/// The fix cook said `done` (or failed) and rests: its sous need not have accepted it yet.
fn finished(n: &crate::tui::model::Node) -> bool {
    use crate::tui::model::Disp;
    matches!(n.disp, Disp::Done | Disp::Failed)
        || (matches!(n.disp, Disp::Idle | Disp::Unread) && n.task_status.as_deref() == Some("done"))
}

/// A verification run of the job is requested and not yet taken.
fn verify_pending(m: &Model, tenant: &str, job: &str) -> bool {
    m.insp
        .jobs
        .iter()
        .any(|j| j.tenant == tenant && j.id == job && j.run_requested && j.verify_requested)
}

/// The escalation's path: its id (the escalation question, else the report's; none for the
/// ladder's hand-off to the sous) and steps.
fn esc_path(m: &Model, s: &CheckState) -> Option<(Option<i64>, Vec<EscStep>)> {
    let id = s.question_id.or(s.report_qid);
    if id.is_none() {
        // The ladder's `sous` step: no question, the sous and its fix cook.
        let at = s.handed_at?;
        let mut steps = vec![EscStep {
            at,
            text: format!(
                "→ sous {} (ladder) · assigned {}",
                s.tenant,
                crate::inspector::sous::fix_task(&s.job)
            ),
            open: false,
        }];
        if let Some(n) = fix_cook(m, &s.tenant, &s.job) {
            let word = if finished(n) { "done" } else { "at work" };
            steps.push(EscStep {
                at,
                text: format!("cook {} {word}", n.name),
                open: false,
            });
        }
        if verify_pending(m, &s.tenant, &s.job) {
            steps.push(EscStep {
                at,
                text: "◌ verify run · next tick".into(),
                open: false,
            });
        }
        return Some((None, steps));
    }
    let mut steps = Vec::new();
    if let (Some(qid), Some(at)) = (s.question_id, s.escalated_at) {
        let q = question(m, Some(qid));
        let open = q.is_some_and(|q| q.status.is_open());
        let snooze = q
            .filter(|_| open)
            .map(|q| snoozed(q, m.now))
            .unwrap_or_default();
        steps.push(EscStep {
            at,
            text: format!("on the pass{snooze}"),
            open,
        });
    }
    if let Some(at) = s.handed_at {
        steps.push(EscStep {
            at,
            text: format!("→ sous {}", s.tenant),
            open: false,
        });
    }
    if let (Some(note), Some(at)) = (&s.note, s.noted_at) {
        steps.push(EscStep {
            at,
            text: format!("sous: {}", note.replacen("\nFix: ", ". Fix: ", 1)),
            open: false,
        });
    }
    let mut answered_ack = false;
    if let (Some(rid), Some(at)) = (s.report_qid, s.noted_at) {
        let step = match question(m, Some(rid)) {
            Some(q) if q.status.is_open() => EscStep {
                at,
                text: format!("asks you: #{rid}{}", snoozed(q, m.now)),
                open: true,
            },
            Some(q) => {
                answered_ack = q.answer.as_deref().is_some_and(|a| a.starts_with("ack"));
                let answer = q
                    .answer
                    .as_deref()
                    .map(|a| format!(" → {a}"))
                    .unwrap_or_default();
                EscStep {
                    at,
                    text: format!("asked #{rid}{answer}"),
                    open: false,
                }
            }
            None => EscStep {
                at,
                text: format!("asked #{rid}"),
                open: false,
            },
        };
        steps.push(step);
    }
    if let Some(at) = s.acked_at.filter(|_| !answered_ack) {
        steps.push(EscStep {
            at,
            text: "ack".into(),
            open: false,
        });
    }
    // In time order: the ladder may hand to the sous before the escalation (stable: steps of
    // one moment keep their order).
    steps.sort_by_key(|s| s.at);
    Some((id, steps))
}

/// `1st`, `2nd`, `3rd`, `11th`, `22nd`.
fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// `30m`, `2h`, `45s`.
fn short(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 && s.is_multiple_of(3600) {
        format!("{}h", s / 3600)
    } else if s >= 60 && s.is_multiple_of(60) {
        format!("{}m", s / 60)
    } else {
        format!("{s}s")
    }
}

fn ladder_steps(d: Option<&Job>, streak: u32) -> Vec<LadderStep> {
    let Some(d) = d else { return Vec::new() };
    d.ladder
        .iter()
        .map(|(n, r)| {
            let after = d
                .page_after
                .filter(|_| *r == Reaction::PageMe)
                .map(|a| format!(" or {}", short(a)))
                .unwrap_or_default();
            LadderStep {
                when: format!("{} FAIL{after}", ordinal(*n)),
                reaction: reaction_name(*r).to_string(),
                fired: *n < streak,
                now: *n == streak && streak > 0,
                acked: false,
            }
        })
        .collect()
}

/// `severity p1 · bash x.sh · run 13:45 · 4.2s`, `skill <s> · <command>`, or the schedule.
fn sub_line(d: Option<&Job>, row: &InspRow, newest: Option<&RunRow>, now: DateTime<Utc>) -> String {
    let Some(d) = d else {
        return row.schedule.clone();
    };
    let command = d.command.as_ref().map(|c| c.join(" "));
    let mut parts: Vec<String> = Vec::new();
    match (&d.skill, &command) {
        (Some(skill), Some(c)) => parts.extend([format!("skill {skill}"), c.clone()]),
        (_, Some(c)) => {
            if let Some(sev) = &d.severity {
                parts.push(format!("severity {sev}"));
            }
            parts.push(c.clone());
        }
        (_, None) => return row.schedule.clone(),
    }
    if let Some(r) = newest {
        parts.push(format!("run {}", clock(r.started_at, now)));
        if let Some(end) = r.ended_at {
            parts.push(format!(
                "{:.1}s",
                (end - r.started_at).num_milliseconds() as f64 / 1000.0
            ));
        }
    }
    parts.join(" · ")
}

fn log_lines(m: &Model, row: &InspRow, rs: &[RunRow], state: Option<&CheckState>) -> Vec<LogLine> {
    let mut out = Vec::new();
    for (i, r) in rs.iter().take(8).enumerate() {
        let (status, color) = match r.verdict {
            Some(Verdict::Fail) => ("FAIL".to_string(), LogColor::Fail),
            Some(Verdict::Pass) => ("ok".to_string(), LogColor::Ok),
            Some(Verdict::Warn) => ("WARN".to_string(), LogColor::Warn),
            Some(Verdict::Unknown) => ("?".to_string(), LogColor::Warn),
            Some(Verdict::NA) => ("n/a".to_string(), LogColor::Dim),
            None => (format!("{:?}", r.phase).to_lowercase(), LogColor::Dim),
        };
        let res = m
            .insp
            .results
            .get(&r.id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let msg = res
            .iter()
            .filter(|(x, _, _)| {
                !x.accepted
                    && x.verdict != Verdict::Pass
                    && row.check.as_ref().is_none_or(|c| *c == x.check)
            })
            .max_by_key(|(x, _, _)| x.verdict)
            .map(|(x, _, _)| x.message.clone())
            .or_else(|| r.reason.clone());
        let at = clock(r.started_at, m.now);
        let kind = if r.verify { "verify run" } else { "run" };
        let text = format!(
            "{kind} #{}{}",
            r.id,
            msg.map(|s| format!(" · {s}")).unwrap_or_default()
        );
        out.push(LogLine {
            at: at.clone(),
            status,
            color,
            text,
        });
        // A new incident after an ack (spec 2026-12-05-kitchen-incident-keys): its new keys.
        for (c, keys) in m
            .insp
            .new_keys
            .get(&r.id)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if row.check.as_ref().is_none_or(|x| x == c) {
                let more = keys.len().saturating_sub(3);
                let shown = keys.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                let more = if more > 0 {
                    format!(" +{more}")
                } else {
                    String::new()
                };
                let who = if row.check.is_some() {
                    String::new()
                } else {
                    format!("{c} ")
                };
                out.push(LogLine {
                    at: at.clone(),
                    status: "↻".into(),
                    color: LogColor::Renewed,
                    text: format!("{who}new after ack: {shown}{more}"),
                });
            }
        }
        if i == 0 {
            for (x, streak, reaction) in res {
                if let Some(rx) = reaction {
                    out.push(LogLine {
                        at: at.clone(),
                        status: "→".into(),
                        color: LogColor::Reaction,
                        text: format!("{} {streak} → {rx}", x.check),
                    });
                }
            }
        }
    }
    if let Some(at) = state.and_then(|s| s.acked_at) {
        out.insert(
            0,
            LogLine {
                at: clock(at, m.now),
                status: "ack".into(),
                color: LogColor::Dim,
                text: "paging stopped".into(),
            },
        );
    }
    if let Some(q) = row.request {
        out.insert(
            0,
            LogLine {
                at: String::new(),
                status: "◌".into(),
                color: LogColor::Request,
                text: q.text(),
            },
        );
    }
    out
}

/// The tenant line above the table: its job file, jobs and checks, and prod access.
pub fn tenant_line(m: &Model, tenant: &str) -> String {
    let file = match m.insp.files.iter().find(|f| f.tenant == tenant) {
        Some(f) => {
            let p = f.path.replace('\\', "/");
            match p.rfind(".kitchen/") {
                Some(i) => p[i..].to_string(),
                None => p.rsplit('/').next().unwrap_or(&p).to_string(),
            }
        }
        None if tenant == crate::inspector::sched::CHEF => "kitchen.toml".into(),
        None => ".kitchen/checks.toml".into(),
    };
    if let Some(e) = m
        .insp
        .files
        .iter()
        .find(|f| f.tenant == tenant)
        .and_then(|f| f.error.as_ref())
    {
        return format!("{file}: {e}");
    }
    let jobs = m.insp.jobs.iter().filter(|j| j.tenant == tenant).count();
    // As the tenant's row counts them: its check rows (a run failure's `!run` too).
    let checks = head(m, tenant).head.map_or(0, |h| h.checks);
    let mut line = format!(
        "{file} · {jobs} job{} · {checks} check{}",
        plural(jobs),
        plural(checks)
    );
    let prod: Vec<&str> = m
        .insp
        .defs
        .get(tenant)
        .into_iter()
        .flatten()
        .filter(|j| j.prod)
        .map(|j| j.id.as_str())
        .collect();
    if !prod.is_empty() {
        line.push_str(&format!(" · prod: read ({})", prod.join(", ")));
    }
    line
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// The check a row's detail is about: the row's, else the job's most urgent escalation.
fn row_state<'a>(m: &'a Model, row: &InspRow) -> Option<&'a CheckState> {
    let mut states = m
        .insp
        .states
        .iter()
        .filter(|s| s.tenant == row.tenant && s.job == row.job);
    match &row.check {
        Some(c) => states.find(|s| s.check == *c),
        None => states
            .filter(|s| stage(m, s).is_some())
            .max_by_key(|s| stage(m, s).map(EscStage::urgency)),
    }
}

/// The question of a row's escalation still waiting on the pass (the sous's report first).
pub fn open_question(m: &Model, row: &InspRow) -> Option<i64> {
    let s = row_state(m, row)?;
    [s.report_qid, s.question_id]
        .into_iter()
        .flatten()
        .find(|id| question(m, Some(*id)).is_some_and(|q| q.status.is_open()))
}

/// What the row's pause means (canvas `Inspector`, prop `pause`).
/// `tree`: the tenant's pause is resumed on its row there, not with a button above.
fn held_message(m: &Model, row: &InspRow, child: bool, tree: bool) -> Option<String> {
    let h = &m.insp.holds;
    let at = |t: Option<DateTime<Utc>>| t.map_or("—".into(), |t| clock(t, m.now));
    Some(match row.held? {
        HeldBy::Check => format!(
            "Paused by you at {}. Job {} still runs it and its verdict shows here, but it climbs nothing: no notify, no cook, no pass question, no page. On resume its streak goes on where it stopped.",
            at(row
                .check
                .as_deref()
                .and_then(|c| h.check(&row.tenant, &row.job, c))),
            row.job
        ),
        HeldBy::Job => format!(
            "Job {} paused: its script does not run; {}",
            row.job,
            if child {
                "this check keeps its last verdict."
            } else {
                "its checks keep their last verdicts."
            }
        ),
        HeldBy::Tenant => format!(
            "Tenant {} paused at {}: nothing runs. {}; this job's own pause, if any, stays.",
            row.tenant,
            at(h.tenant(&row.tenant)),
            if tree {
                "Resume it on the tenant's row (P)"
            } else {
                "Resume with the button above"
            }
        ),
        HeldBy::All => format!(
            "All checks paused at {}: nothing runs. Resume with the button above; this job's own pause, if any, stays.",
            at(h.all())
        ),
    })
}

/// A job or check row's detail; `tree`: drawn in the tree of all tenants.
pub fn detail(m: &Model, row: &InspRow, child: bool, tree: bool) -> InspDetail {
    let d = def(m, &row.tenant, &row.job);
    let rs = runs(m, &row.tenant, &row.job);
    let title = match (&row.check, child) {
        (Some(c), true) => format!("{} › {} / {c}", row.tenant, row.job),
        _ => format!("{} › {}", row.tenant, row.job),
    };
    let state = row_state(m, row);
    let escalation = state.and_then(|s| esc_path(m, s));
    let mut linked = Vec::new();
    if let Some(c) = row.agent {
        let busy = rs.first().is_some_and(|r| r.phase == Phase::Agent);
        linked.push((
            format!("cook #{c}"),
            if busy { "at work" } else { "done" }.to_string(),
            false,
        ));
    }
    if let Some(q) = question(m, open_question(m, row)) {
        linked.push((
            format!("pass #{}", q.id),
            q.text.lines().next().unwrap_or_default().to_string(),
            true,
        ));
    }
    InspDetail {
        title,
        kind_line: row.kind.clone(),
        sub: sub_line(d, row, rs.first(), m.now),
        verdict: row.verdict,
        message: held_message(m, row, child, tree).unwrap_or_else(|| row.message.clone()),
        ladder: {
            let mut l = ladder_steps(d, row.streak);
            if acked(row) {
                for s in l.iter_mut().filter(|s| s.now) {
                    (s.now, s.acked) = (false, true);
                }
            }
            // A WARN's step comes first: lit while it waits, fired once a fail climbed on.
            if let Some(t) = &row.triage {
                let failed = t.decision.as_ref().is_some_and(|d| !d.ok);
                l.insert(
                    0,
                    LadderStep {
                        when: "WARN".into(),
                        reaction: "triage: ok / fail".into(),
                        fired: failed,
                        now: t.waiting(),
                        acked: false,
                    },
                );
            }
            l
        },
        triage: row.triage.as_ref().map(|t| triage_view(m, row, t)),
        strip: rs.iter().rev().map(|r| r.verdict).collect(),
        escalation,
        log: log_lines(m, row, rs, state),
        linked,
        cook: row.agent,
        run_path: row.run_path.clone(),
        error: m
            .insp
            .files
            .iter()
            .find(|f| f.tenant == row.tenant)
            .and_then(|f| f.error.clone()),
        running: rs
            .first()
            .filter(|r| {
                !child && row.held.is_none() && matches!(r.phase, Phase::Script | Phase::Agent)
            })
            .map(|r| running_line(r, row.verdict, m.now)),
    }
}
