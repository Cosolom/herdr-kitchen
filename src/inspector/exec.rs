//! The inspector on the bus: one `tick` per bus tick runs due jobs, reads finished runs,
//! climbs the reaction ladder and hires scheduled cooks. It never blocks and never fails
//! the bus: each step logs its own errors.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, Utc};
use serde_json::json;

use super::brief;
use super::config::{Job, Kind, Wake};
use super::envelope::{CheckResult, Exit, Verdict, read_outcome, run_check};
use super::react::{self, Fire};
use super::runner::{Finished, Procs, RunEnv, RunSpec, prune_runs, run_dir};
use super::sched::{CHEF, Scheduler};
use crate::commands::Ctx;
use crate::commands::spawn::{Hire, HireError, hire};
use crate::config::Config;
use crate::herdr::HerdrApi;
use crate::ledger::{CheckState, Ledger, Phase, Purpose, RunRow, Triage};

/// At most this many cooks are hired per tick; the rest wait for the next one.
const HIRES_PER_TICK: u32 = 2;
/// A run still waiting for a slot after this long ends as a `FAIL` of its job.
const QUEUE_LIMIT: chrono::Duration = chrono::Duration::hours(24);
/// Run directories older than this are pruned (once a day).
const KEEP_RUNS: std::time::Duration = std::time::Duration::from_secs(14 * 86400);

pub struct Inspector {
    home: PathBuf,
    state_dir: PathBuf,
    procs: Box<dyn Procs>,
    exe: PathBuf,
    sched: Scheduler,
    /// The last `kitchen.toml` that loaded: a broken edit does not stop the jobs.
    cfg: Option<Config>,
    /// Finished processes not yet processed (no config yet).
    backlog: Vec<Finished>,
    /// Runs a previous bus left running: their `<job>!run` reacts on the first tick.
    interrupted: Vec<RunRow>,
    pruned_on: Option<chrono::NaiveDate>,
    hires_left: u32,
}

/// One step of `tick` after the runner and the config.
type Step = fn(&mut Inspector, &Ctx, DateTime<Local>) -> anyhow::Result<()>;

/// What a run's checks fired that concerns their job as a whole (see `react_job`).
#[derive(Default)]
struct JobFires {
    runbook: bool,
    escalate: bool,
    hire: bool,
    /// Hand the job's bad checks to the sous (the ladder's `sous` step).
    sous: bool,
    /// Escalations of checks that recovered.
    close: Vec<i64>,
    /// The run wakes its checkup cook: it triages the run's WARN checks (else the sous does).
    to_cook: bool,
    /// WARN checks that started a triage in this run, with their message.
    triage: Vec<(String, String)>,
    /// Checks that started a new incident after an ack in this run: on a verification run
    /// they get their ladder (it is not the fix that failed).
    renewed: Vec<String>,
    /// Only these checks were applied (a triage decision on the tick): the verify rule judges
    /// them alone, not every bad check of the run again. `None`: the whole run.
    only: Option<Vec<String>>,
}

/// The brief of a checkup's own run: the job's brief, plus the WARN checks its cook triages.
fn checkup_brief(
    l: &Ledger,
    tenant: &str,
    job: &Job,
    run_id: i64,
    dir: Option<&Path>,
) -> anyhow::Result<String> {
    let mut b = brief::job_brief(job, run_id, dir, true);
    let mut warns = Vec::new();
    for s in l.check_states(Some(tenant))? {
        if s.job == job.id
            && s.triage
                .as_ref()
                .is_some_and(|t| t.waiting() && t.to == "cook")
        {
            let msg = l
                .last_result(tenant, &job.id, &s.check)?
                .map(|(r, _)| r.message)
                .unwrap_or_default();
            warns.push((s.check, msg));
        }
    }
    if !warns.is_empty() {
        b.push_str("\n\n");
        b.push_str(&super::triage::brief(&job.id, &warns));
    }
    Ok(b)
}

/// A job keeps one tab: its new cook replaces the done cooks of its earlier runs, whose
/// summaries stayed readable until now. A cook still working, or one the sous handed its
/// next task, stays.
fn retire_done_cooks(ctx: &Ctx, tenant: &str, job: &str, new: i64) {
    let l = ctx.ledger;
    let result = (|| -> anyhow::Result<()> {
        for a in l.live_agents()? {
            if a.id == new || a.tenant.as_deref() != Some(tenant) || a.job.as_deref() != Some(job) {
                continue;
            }
            let ended = l.task_of(a.id)?.is_some_and(|t| t.ended_at.is_some());
            if !ended || l.queued_handoff(a.id)?.is_some() {
                continue;
            }
            if crate::commands::agent::retire(ctx.api, l, &a, "replaced")? {
                l.log_event(
                    "cook_replaced",
                    &json!({"agent": a.id, "by": new, "tenant": tenant, "job": job}),
                )?;
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        log(format!("closing done cooks of {tenant}/{job}: {e:#}"));
    }
}

/// The latest result of each check, with its streak.
pub(super) fn last_results(
    l: &Ledger,
    tenant: &str,
    job: &str,
    checks: &[CheckState],
) -> anyhow::Result<Vec<(CheckResult, u32)>> {
    let mut out = Vec::new();
    for s in checks {
        out.push(l.last_result(tenant, job, &s.check)?.unwrap_or_else(|| {
            (
                CheckResult {
                    check: s.check.clone(),
                    verdict: s.verdict,
                    message: String::new(),
                    accepted: false,
                    keys: None,
                },
                s.streak,
            )
        }));
    }
    Ok(out)
}

/// The brief of a job's `create_task` cook: every bad check of the job. `None`: none is bad.
fn investigation_brief(
    l: &Ledger,
    tenant: &str,
    job: &Job,
    bad: &[CheckState],
    dir: &Path,
) -> anyhow::Result<Option<String>> {
    if bad.is_empty() {
        return Ok(None);
    }
    Ok(Some(brief::checks_brief(
        tenant,
        job,
        &last_results(l, tenant, &job.id, bad)?,
        dir,
    )))
}

/// The hired cook investigates every bad check of its brief.
fn set_cook(l: &Ledger, bad: Vec<CheckState>, agent: i64) -> anyhow::Result<()> {
    for s in bad {
        // The stored row: an escalation or a hand-off in the same run may have changed it.
        let mut s = l.check_state(&s.tenant, &s.job, &s.check)?.unwrap_or(s);
        s.cook_id = Some(agent);
        l.put_check_state(&s)?;
    }
    Ok(())
}

/// After a clean run (envelopes read, no run failure): a check of the job the run did not
/// report is gone (the script no longer has it; `expects` names the checks that must be
/// there, and those come back as missing). Its state goes, its report and triage questions
/// close, its escalation too unless a bad check of the job still points at it. Found live: a
/// fix cook dropped a site from a smoke script, and its check stayed FAIL for good.
/// What a run left bad when its cook ended `canceled`: a FAIL or UNKNOWN it reported (not
/// accepted), or a WARN not triaged ok. `["orders FAIL", "ads WARN not triaged"]`.
fn still_bad(l: &Ledger, run: &RunRow) -> anyhow::Result<Vec<String>> {
    let mut out = vec![];
    for (r, _, _) in l.results(run.id)? {
        if r.accepted || r.check == crate::inspector::envelope::run_check(&run.job) {
            continue;
        }
        match r.verdict {
            Verdict::Fail | Verdict::Unknown => {
                out.push(format!("{} {}", r.check, r.verdict.as_str()))
            }
            Verdict::Warn => {
                let decided = l
                    .check_state(&run.tenant, &run.job, &r.check)?
                    .and_then(|s| s.triage)
                    .and_then(|t| t.decision);
                match decided {
                    Some(d) if d.ok => {}
                    Some(_) => out.push(format!("{} WARN triaged fail", r.check)),
                    None => out.push(format!("{} WARN not triaged", r.check)),
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn forget_gone(
    l: &Ledger,
    run: &RunRow,
    job: &Job,
    reported: &[CheckResult],
) -> anyhow::Result<()> {
    let run_check = run_check(&job.id);
    let states: Vec<CheckState> = l
        .check_states(Some(&run.tenant))?
        .into_iter()
        .filter(|s| s.job == job.id)
        .collect();
    // N/A on a check still bad says the same: it does not apply any more (found live: a sous
    // reported a non-store site N/A and its old FAIL stayed). A clean N/A state stays quiet.
    let bad = |s: &CheckState| {
        s.streak > 0 || s.verdict != Verdict::Pass || s.question_id.is_some() || s.triage.is_some()
    };
    let gone_check = |s: &CheckState| match reported.iter().find(|r| r.check == s.check) {
        None => true,
        Some(r) => r.verdict == Verdict::NA && bad(s),
    };
    let (gone, kept): (Vec<_>, Vec<_>) = states
        .into_iter()
        .partition(|s| s.check != run_check && gone_check(s));
    for s in gone {
        l.delete_check_state(&s.tenant, &s.job, &s.check)?;
        let shared = |q: i64| {
            kept.iter()
                .any(|k| k.streak > 0 && (k.question_id == Some(q) || k.report_qid == Some(q)))
        };
        let qids = [
            s.question_id.filter(|q| !shared(*q)),
            s.report_qid.filter(|q| !shared(*q)),
            s.triage.as_ref().and_then(|t| t.qid),
        ];
        for q in qids.into_iter().flatten() {
            if l.question(q)?.is_some_and(|q| q.status.is_open()) {
                l.close_question(q, "check gone")?;
            }
        }
        l.log_event("check_gone", &json!({"tenant": s.tenant, "job": s.job, "check": s.check, "run": run.id, "verdict": s.verdict.as_str()}))?;
    }
    Ok(())
}

/// The reaction a result records: the ladder's step when one fired, else the first fire (a
/// new incident's keys go in `new_keys`, not here).
fn reaction(fires: &[Fire]) -> Option<&'static str> {
    let bookkeeping = |f: &&Fire| matches!(f, Fire::NewIncident { .. } | Fire::KeysFull);
    fires
        .iter()
        .find(|f| !bookkeeping(f))
        .or(fires.first())
        .map(Fire::name)
}

pub(super) fn log(msg: impl std::fmt::Display) {
    crate::logline::emit(
        crate::logline::Out::Stderr,
        &format!("[{}] inspector: {msg}", Local::now().format("%H:%M:%S")),
    );
}

pub(super) fn notify(ctx: &Ctx, title: &str, body: &str) {
    if let Err(e) = ctx.api.notify(title, body) {
        log(format!("notify failed: {e:#}"));
    }
}

/// The first line of a run's `stderr.txt`, if any.
fn stderr_line(run: &RunRow) -> Option<String> {
    let text = std::fs::read_to_string(Path::new(run.path.as_deref()?).join("stderr.txt")).ok()?;
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(String::from)
}

impl Inspector {
    /// `exe` is the kitchen binary chef deliveries run (`kitchen jobs deliver`). Runs left
    /// `running` by a previous bus end `UNKNOWN` "bus restarted" here.
    /// During a reload (`maintenance` marker) they end `UNKNOWN` "maintenance" with no
    /// reactions; the job runs again when it is next due.
    pub fn new(
        home: PathBuf,
        state_dir: PathBuf,
        procs: Box<dyn Procs>,
        exe: PathBuf,
        ledger: &Ledger,
    ) -> Inspector {
        let maintenance = crate::maintenance::active(&state_dir);
        let reason = if maintenance {
            "maintenance"
        } else {
            "bus restarted"
        };
        let mut interrupted = ledger.fail_interrupted_runs(reason).unwrap_or_else(|e| {
            log(format!("failing interrupted runs: {e:#}"));
            Vec::new()
        });
        if maintenance {
            interrupted.clear();
        }
        Inspector {
            home,
            state_dir,
            procs,
            exe,
            sched: Scheduler::default(),
            cfg: None,
            backlog: Vec::new(),
            interrupted,
            pruned_on: None,
            hires_left: 0,
        }
    }

    /// The last good `kitchen.toml` this inspector loaded (the bus shares it per tick).
    pub fn config(&self) -> Option<&Config> {
        self.cfg.as_ref()
    }

    /// One pass. The runner is polled first (deadlines hold even when `kitchen.toml` is
    /// broken); every later step logs its own error and the others still run.
    pub fn tick(&mut self, api: &dyn HerdrApi, ledger: &Ledger, now: DateTime<Local>) {
        self.hires_left = HIRES_PER_TICK;
        self.backlog.extend(self.procs.poll());
        match crate::config::load(&self.home) {
            Ok(c) => self.cfg = Some(c),
            Err(e) => log(format!("{e:#}; using the last good config")),
        }
        let Some(cfg) = self.cfg.clone() else { return };
        if let Err(e) = self.sched.reload(&cfg, ledger) {
            log(format!("reloading jobs: {e:#}"));
        }
        let ctx = Ctx::for_bus(api, ledger, &cfg, self.state_dir.clone());
        for run in std::mem::take(&mut self.interrupted) {
            let msg = run.reason.clone().unwrap_or_else(|| "bus restarted".into());
            if let Err(e) = self.run_failure(&ctx, &run, Verdict::Unknown, &msg, now) {
                log(format!("run {}: {e:#}", run.id));
            }
        }
        for f in std::mem::take(&mut self.backlog) {
            if let Err(e) = self.finished(&ctx, &f, now) {
                log(format!("run {}: {e:#}", f.run_id));
            }
        }
        self.prune(ledger, now);
        let steps: [(&str, Step); 7] = [
            ("triage", Self::triage),
            ("agent runs", Self::agent_runs),
            ("fix cooks", Self::fix_cooks),
            ("sous hand-offs", |_, ctx, _| super::sous::retell(ctx)),
            ("queued runs", Self::queued),
            ("due jobs", Self::due),
            ("paging", Self::repage),
        ];
        for (name, step) in steps {
            if let Err(e) = step(self, &ctx, now) {
                log(format!("{name}: {e:#}"));
            }
        }
    }

    fn finish(
        &self,
        l: &Ledger,
        run: &RunRow,
        v: Verdict,
        reason: Option<&str>,
    ) -> anyhow::Result<()> {
        l.finish_run(run.id, v, reason)?;
        l.log_event(
            "job_run",
            &json!({"tenant": run.tenant, "job": run.job, "run": run.id, "phase": "finish", "verdict": v.as_str(), "reason": reason}),
        )
    }

    /// A failure of the run itself (`<job>!run`), then the run ends with `v`.
    fn run_failure(
        &mut self,
        ctx: &Ctx,
        run: &RunRow,
        v: Verdict,
        msg: &str,
        now: DateTime<Local>,
    ) -> anyhow::Result<()> {
        if let Some(job) = self.sched.job(&run.tenant, &run.job).cloned() {
            let r = CheckResult {
                check: run_check(&job.id),
                verdict: v,
                message: msg.to_string(),
                accepted: false,
                keys: None,
            };
            let mut jf = JobFires::default();
            self.apply(ctx, &run.tenant, &job, run, &r, &mut jf, now)?;
            self.react_job(ctx, &run.tenant, &job, run, jf, now)?;
        }
        if run.phase != Phase::Done {
            self.finish(ctx.ledger, run, v, Some(msg))?;
        }
        Ok(())
    }

    /// A clean run closes an open `<job>!run` incident.
    fn run_ok(
        &mut self,
        ctx: &Ctx,
        job: &Job,
        run: &RunRow,
        now: DateTime<Local>,
    ) -> anyhow::Result<()> {
        let mut jf = JobFires::default();
        self.apply_clean(ctx, job, run, &mut jf, now)?;
        self.react_job(ctx, &run.tenant, job, run, jf, now)
    }

    /// `PASS` for `<job>!run` when it has a streak to end.
    fn apply_clean(
        &mut self,
        ctx: &Ctx,
        job: &Job,
        run: &RunRow,
        jf: &mut JobFires,
        now: DateTime<Local>,
    ) -> anyhow::Result<()> {
        let check = run_check(&job.id);
        if ctx
            .ledger
            .check_state(&run.tenant, &job.id, &check)?
            .is_some_and(|s| s.streak > 0)
        {
            let r = CheckResult {
                check,
                verdict: Verdict::Pass,
                message: "clean run".into(),
                accepted: false,
                keys: None,
            };
            self.apply(ctx, &run.tenant, job, run, &r, jf, now)?;
        }
        Ok(())
    }

    /// One check result: climb the ladder, act on what concerns the check alone, store the
    /// state and result. `create_task`, `escalate` and closing an escalation concern the job:
    /// they go into `jf`, for `react_job` once the whole run is applied.
    #[allow(clippy::too_many_arguments)]
    fn apply(
        &mut self,
        ctx: &Ctx,
        tenant: &str,
        job: &Job,
        run: &RunRow,
        r: &CheckResult,
        jf: &mut JobFires,
        now: DateTime<Local>,
    ) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let prev = l.check_state(tenant, &job.id, &r.check)?;
        if l.holds()?.check_held(tenant, &job.id, &r.check) {
            // Paused: recorded and shown, but the ladder does not move (nor does recovery).
            return l.record_result(
                run.id,
                tenant,
                &job.id,
                r,
                prev.map_or(0, |s| s.streak),
                None,
                None,
            );
        }
        let (s, fires) = react::step(prev.as_ref(), tenant, job, r, now.with_timezone(&Utc));
        let s = self.act(ctx, tenant, job, run, r, s, &fires, jf, now)?;
        l.put_check_state(&s)?;
        let new_keys = fires.iter().find_map(|f| match f {
            Fire::NewIncident { keys, .. } => Some(keys.as_slice()),
            _ => None,
        });
        l.record_result(
            run.id,
            tenant,
            &job.id,
            r,
            s.streak,
            reaction(&fires),
            new_keys,
        )
    }

    /// Carry out what one step fired for the check alone (job-wide fires go into `jf`) and log
    /// each; the state as it should be stored.
    #[allow(clippy::too_many_arguments)]
    fn act(
        &mut self,
        ctx: &Ctx,
        tenant: &str,
        job: &Job,
        run: &RunRow,
        r: &CheckResult,
        mut s: CheckState,
        fires: &[Fire],
        jf: &mut JobFires,
        now: DateTime<Local>,
    ) -> anyhow::Result<CheckState> {
        let l = ctx.ledger;
        let title = format!("{tenant} › {}/{}", job.id, r.check);
        let line = format!("{} ×{}: {}", r.verdict.as_str(), s.streak, r.message);
        // On a verification run only a check that started a new incident climbs its ladder;
        // the others are the fix not holding (`react_job`).
        let held = run.verify && !fires.iter().any(|f| matches!(f, Fire::NewIncident { .. }));
        for f in fires {
            match f {
                Fire::Escalate | Fire::ToSous | Fire::HireCook if held => {}
                Fire::Notify => notify(ctx, &title, &line),
                Fire::Triage => {
                    let to = if jf.to_cook { "cook" } else { "sous" };
                    s.triage = Some(Triage {
                        run: run.id,
                        since: now.with_timezone(&Utc),
                        to: to.into(),
                        qid: None,
                        decision: None,
                        keys: r.keys.clone(),
                    });
                    jf.triage.push((r.check.clone(), r.message.clone()));
                }
                Fire::TriageEnded { qid } => {
                    if let Some(q) = qid {
                        l.close_question(
                            *q,
                            &format!("settled by the script: {}", r.verdict.as_str()),
                        )?;
                    }
                }
                Fire::Page => notify(ctx, &format!("‼ {title}"), &line),
                Fire::Recovered {
                    question_id,
                    report_qid,
                } => {
                    notify(ctx, &title, "recovered");
                    // Both may stand for other checks of the job too: `react_job` closes them
                    // once no bad check points at them.
                    jf.close.extend(*question_id);
                    jf.close.extend(*report_qid);
                }
                Fire::Runbook => jf.runbook = true,
                Fire::Escalate => jf.escalate = true,
                Fire::ToSous => jf.sous = true,
                Fire::HireCook => jf.hire = true,
                Fire::NewIncident {
                    question_id,
                    report_qid,
                    keys,
                } => {
                    // The acked incident ends without "recovered": its sous report question
                    // closes, and so does its escalation if the ack left it open and no other
                    // bad check of the job shares it.
                    let shared = |q: i64| -> anyhow::Result<bool> {
                        Ok(l.check_states(Some(tenant))?.iter().any(|o| {
                            o.job == job.id
                                && o.check != r.check
                                && o.streak > 0
                                && (o.question_id == Some(q) || o.report_qid == Some(q))
                        }))
                    };
                    if let Some(q) = question_id
                        && l.question(*q)?.is_some_and(|q| q.status.is_open())
                        && !shared(*q)?
                    {
                        l.close_question(*q, "new incident")?;
                    }
                    if let Some(q) = report_qid
                        && l.question(*q)?.is_some_and(|q| q.status.is_open())
                        && !shared(*q)?
                    {
                        l.close_question(*q, "new incident")?;
                    }
                    jf.renewed.push(r.check.clone());
                    let shown: Vec<&String> = keys.iter().take(20).collect();
                    l.log_event(
                        "new_incident",
                        &json!({"tenant": tenant, "job": job.id, "check": r.check, "run": run.id, "keys": shown}),
                    )?;
                }
                Fire::KeysFull => {
                    l.log_event(
                        "keys_full",
                        &json!({"tenant": tenant, "job": job.id, "check": r.check, "run": run.id}),
                    )?;
                }
            }
            l.log_event(
                "reaction",
                &json!({"tenant": tenant, "job": job.id, "check": r.check, "step": s.streak, "fire": f.name()}),
            )?;
        }
        Ok(s)
    }

    /// What a run's checks asked of the job, once per run: one runbook, one escalation, one
    /// cook, whatever number of checks fired them. An escalation a recovered check left is
    /// closed only when no bad check of the job still points at it.
    fn react_job(
        &mut self,
        ctx: &Ctx,
        tenant: &str,
        job: &Job,
        run: &RunRow,
        mut jf: JobFires,
        now: DateTime<Local>,
    ) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let bad: Vec<CheckState> = l
            .check_states(Some(tenant))?
            .into_iter()
            .filter(|s| s.job == job.id && s.streak > 0)
            .collect();
        for q in std::mem::take(&mut jf.close) {
            if !bad
                .iter()
                .any(|s| s.question_id == Some(q) || s.report_qid == Some(q))
            {
                l.close_question(q, "recovered")?;
            }
        }
        let mut bad = bad;
        if run.verify {
            // A fix was checked: a bad result goes to the human, not to another cook. A check
            // that started a new incident on this run is not the fix failing: it keeps its ladder.
            // (`act` dropped the job-wide steps of the held checks.)
            let (renewed, held): (Vec<_>, Vec<_>) =
                bad.into_iter().partition(|s| jf.renewed.contains(&s.check));
            let held: Vec<CheckState> = held
                .into_iter()
                .filter(|s| jf.only.as_ref().is_none_or(|o| o.contains(&s.check)))
                .collect();
            if !held.is_empty() {
                self.fix_did_not_hold(ctx, tenant, job, held, now)?;
            }
            bad = renewed;
        }
        if !jf.triage.is_empty() && !jf.to_cook {
            self.ask_sous_to_triage(ctx, tenant, job, run, &jf.triage);
        }
        if jf.runbook {
            self.start_runbook(tenant, job, run);
        }
        if jf.escalate {
            self.escalate(ctx, tenant, job, bad.clone(), now)?;
        }
        if jf.sous {
            super::sous::hand(ctx, tenant, job, run, &bad)?;
        }
        if jf.hire && !l.investigating(tenant, &job.id)? {
            let rid = l.begin_run(
                tenant,
                &job.id,
                Purpose::Investigate,
                Phase::Queued,
                None,
                false,
            )?;
            l.set_run_check(rid, bad.first().map_or("", |s| s.check.as_str()))?;
            let dir = run.path.clone().unwrap_or_default();
            l.set_run_path(rid, &dir)?;
            let Some(b) = investigation_brief(l, tenant, job, &bad, Path::new(&dir))? else {
                return self.finish(
                    l,
                    &l.run(rid)?.expect("just begun"),
                    Verdict::NA,
                    Some("no bad check to investigate"),
                );
            };
            if let Some(agent) = self.try_hire(ctx, rid, tenant, job, b, now)? {
                set_cook(l, bad, agent)?;
            }
        }
        Ok(())
    }

    /// A checkup's cook was refused (budget, slots): the WARN checks of its run waiting for
    /// that cook go to the sous instead, once (their triage then names the sous, and the
    /// cook's brief, if it is hired later, leaves them out).
    fn triage_without_cook(
        &self,
        ctx: &Ctx,
        run_id: i64,
        tenant: &str,
        job: &Job,
    ) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let mut warns = Vec::new();
        for mut s in l.check_states(Some(tenant))? {
            let Some(t) = s
                .triage
                .as_mut()
                .filter(|t| s.job == job.id && t.run == run_id && t.waiting() && t.to == "cook")
            else {
                continue;
            };
            t.to = "sous".into();
            let msg = l
                .last_result(tenant, &job.id, &s.check)?
                .map(|(r, _)| r.message)
                .unwrap_or_default();
            warns.push((s.check.clone(), msg));
            l.put_check_state(&s)?;
        }
        if !warns.is_empty()
            && let Some(run) = l.run(run_id)?
        {
            self.ask_sous_to_triage(ctx, tenant, job, &run, &warns);
        }
        Ok(())
    }

    /// The run's new WARN checks go to the tenant's sous to triage. Without a sous, or when the
    /// prompt fails, they wait: the pass gets them after `triage::WAIT`.
    fn ask_sous_to_triage(
        &self,
        ctx: &Ctx,
        tenant: &str,
        job: &Job,
        run: &RunRow,
        warns: &[(String, String)],
    ) {
        let res = (|| -> anyhow::Result<()> {
            let Some(sous) = ctx.ledger.sous_of(tenant)? else {
                log(format!(
                    "triage {tenant}/{}: no sous; the pass gets it in an hour",
                    job.id
                ));
                return Ok(());
            };
            let text = super::triage::sous_prompt(
                tenant,
                &job.id,
                run.id,
                run.path.as_deref().unwrap_or(""),
                warns,
            );
            ctx.prompt(&sous, "kitchen", &text)
        })();
        if let Err(e) = res {
            log(format!(
                "triage {tenant}/{}: prompting the sous: {e:#}",
                job.id
            ));
        }
    }

    /// Triages on the tick: a decision is applied through the ladder (ok as a PASS, fail as a
    /// FAIL of the WARN run); one waiting past `triage::WAIT` becomes a pass question. A
    /// paused check waits.
    fn triage(&mut self, ctx: &Ctx, now: DateTime<Local>) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let now_utc = now.with_timezone(&Utc);
        let holds = l.holds()?;
        for s in l.check_states(None)? {
            let Some(t) = s.triage.clone() else { continue };
            if holds.check_held(&s.tenant, &s.job, &s.check) {
                continue;
            }
            let Some(job) = self.sched.job(&s.tenant, &s.job).cloned() else {
                continue;
            };
            match &t.decision {
                Some(d) if !d.applied => {
                    let Some(run) = l.run(t.run)? else { continue };
                    let (v, word) = if d.ok {
                        (Verdict::Pass, "ok")
                    } else {
                        (Verdict::Fail, "fail")
                    };
                    // A fail carries the WARN run's keys: on an acked check a new one starts a new incident.
                    let keys = if d.ok { None } else { t.keys.clone() };
                    let r = CheckResult {
                        check: s.check.clone(),
                        verdict: v,
                        message: format!("triaged {word} by {}: {}", d.by, d.why),
                        accepted: false,
                        keys,
                    };
                    let mut jf = JobFires {
                        only: Some(vec![s.check.clone()]),
                        ..JobFires::default()
                    };
                    let (n, fires) = react::step(Some(&s), &s.tenant, &job, &r, now_utc);
                    let mut n =
                        self.act(ctx, &s.tenant, &job, &run, &r, n, &fires, &mut jf, now)?;
                    for f in &fires {
                        if let Fire::NewIncident { keys, .. } = f {
                            l.set_new_keys(run.id, &s.check, keys)?;
                        }
                    }
                    let mut t = t.clone();
                    t.decision.as_mut().expect("matched").applied = true;
                    n.triage = Some(t);
                    l.put_check_state(&n)?;
                    l.log_event("triage_applied", &json!({"tenant": s.tenant, "job": s.job, "check": s.check, "ok": d.ok, "run": run.id}))?;
                    self.react_job(ctx, &s.tenant, &job, &run, jf, now)?;
                }
                None if t.qid.is_none() && now_utc - t.since >= super::triage::WAIT => {
                    let agent = match l.sous_of(&s.tenant)? {
                        Some(a) => Some(a.id),
                        None => l
                            .run(t.run)?
                            .and_then(|r| r.agent_id)
                            .or(l.chef()?.map(|c| c.id)),
                    };
                    let msg = l
                        .last_result(&s.tenant, &s.job, &s.check)?
                        .map(|(r, _)| r.message)
                        .unwrap_or_default();
                    let since = t.since.with_timezone(&Local).format("%H:%M").to_string();
                    let lang = ctx.cfg.lang(&s.tenant);
                    let text =
                        super::triage::question(lang, &s.tenant, &s.job, &s.check, &since, &msg);
                    let Some(agent) = agent else {
                        notify(ctx, &format!("{} › {}/{}", s.tenant, s.job, s.check), &text);
                        continue;
                    };
                    let key = format!("{}/{}/{} triage", s.tenant, s.job, s.check);
                    let qid = l.open_check_question(
                        &s.tenant,
                        agent,
                        &key,
                        &text,
                        &super::triage::options(lang),
                    )?;
                    let mut n = s.clone();
                    n.triage = Some(Triage {
                        qid: Some(qid),
                        ..t
                    });
                    l.put_check_state(&n)?;
                    l.log_event("triage_to_pass", &json!({"tenant": s.tenant, "job": s.job, "check": s.check, "question": qid}))?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// One escalation per job: the bad checks without one join the job's open escalation,
    /// or get a new pass question that lists them all.
    fn escalate(
        &mut self,
        ctx: &Ctx,
        tenant: &str,
        job: &Job,
        bad: Vec<CheckState>,
        now: DateTime<Local>,
    ) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let now_utc = now.with_timezone(&Utc);
        let mut open = None;
        for s in &bad {
            if let Some(q) = s.question_id
                && l.question(q)?.is_some_and(|q| q.status.is_open())
            {
                open = Some((q, s.escalated_at));
                break;
            }
        }
        let lang = ctx.cfg.lang(tenant);
        let text_of = |results: &[(CheckResult, u32)]| match results {
            [(r, streak)] => format!(
                "{tenant} › {}: {}",
                job.id,
                lang.bad_check_line(&r.check, r.verdict.as_str(), *streak, &r.message)
            ),
            _ => format!(
                "{tenant} › {}: {}:\n{}",
                job.id,
                lang.bad_checks(results.len()),
                brief::bad_lines(lang, results)
            ),
        };
        let (fresh, on): (Vec<CheckState>, Vec<CheckState>) =
            bad.into_iter().partition(|s| s.question_id.is_none());
        let Some(first) = fresh.first() else {
            return Ok(());
        };
        let (qid, at) = match open {
            Some((q, at)) => {
                // The question lists every check on it, with its newest message: the human never
                // acks a check the text did not show.
                let all: Vec<CheckState> = on
                    .into_iter()
                    .filter(|s| s.question_id == Some(q))
                    .chain(fresh.iter().cloned())
                    .collect();
                let text = text_of(&last_results(l, tenant, &job.id, &all)?);
                l.set_question_text(q, &text)?;
                notify(ctx, &format!("{tenant} › {}", job.id), &text);
                (q, at)
            }
            None => {
                let results = last_results(l, tenant, &job.id, &fresh)?;
                let Some(sous) = l.sous_of(tenant)? else {
                    let body = format!("{} {}", brief::bad_lines(lang, &results), lang.no_sous());
                    notify(ctx, &format!("{tenant} › {}", job.id), &body);
                    return l.log_event("reaction", &json!({"tenant": tenant, "job": job.id, "fire": "escalate", "fallback": "no sous"}));
                };
                let text = text_of(&results);
                let key = format!("{tenant}/{}/{}", job.id, first.check);
                (
                    l.open_check_question(
                        tenant,
                        sous.id,
                        &key,
                        &text,
                        &super::answer::options(lang, tenant),
                    )?,
                    Some(now_utc),
                )
            }
        };
        for mut s in fresh {
            s.question_id = Some(qid);
            s.escalated_at = at.or(Some(now_utc));
            l.put_check_state(&s)?;
        }
        Ok(())
    }

    fn start_runbook(&mut self, tenant: &str, job: &Job, run: &RunRow) {
        let (Some(argv), Some(root), Some(dir)) =
            (&job.runbook, self.sched.root(tenant), &run.path)
        else {
            return;
        };
        let spec = RunSpec {
            run_id: run.id,
            purpose: Purpose::Runbook,
            tenant: tenant.into(),
            job: job.id.clone(),
            argv: argv.clone(),
            cwd: root.to_path_buf(),
            out_dir: Path::new(dir).join("runbook"),
            prod: job.prod,
            timeout: job.timeout,
            env: RunEnv::Job,
        };
        if let Err(e) = self.procs.start(spec) {
            log(format!("runbook of {tenant}/{}: {e:#}", job.id));
        }
    }

    /// Hire a scheduled cook for a run. `Ok(None)`: the run waits in `queued` (no slot, no
    /// budget, the per-tick limit, or a failed launch, retried next tick).
    fn try_hire(
        &mut self,
        ctx: &Ctx,
        run_id: i64,
        tenant: &str,
        job: &Job,
        brief_text: String,
        now: DateTime<Local>,
    ) -> anyhow::Result<Option<i64>> {
        let l = ctx.ledger;
        if self.hires_left == 0 {
            l.set_run_phase(run_id, Phase::Queued, Some("waiting: hire limit per tick"))?;
            return Ok(None);
        }
        self.hires_left -= 1;
        let h = Hire {
            tenant: tenant.into(),
            task: brief::task_id(&job.id, now),
            title: brief::title(job),
            // `<job> <kind>` (spec 2026-12-10-kitchen-names-and-steps §4).
            name: crate::names::compose(&job.id, job.kind().as_str()),
            brief: brief_text,
            job: job.id.clone(),
            model: None,
        };
        match hire(ctx, &h) {
            Ok(agent) => {
                l.set_run_agent(run_id, agent)?;
                l.set_run_phase(run_id, Phase::Agent, None)?;
                retire_done_cooks(ctx, tenant, &job.id, agent);
                Ok(Some(agent))
            }
            Err(HireError::Denied(m)) => {
                l.set_run_phase(run_id, Phase::Queued, Some(&m))?;
                self.triage_without_cook(ctx, run_id, tenant, job)?;
                Ok(None)
            }
            Err(HireError::Failed(e)) => {
                log(format!("hiring for {tenant}/{}: {e:#}", job.id));
                l.set_run_phase(run_id, Phase::Queued, Some(&format!("hire failed: {e:#}")))?;
                Ok(None)
            }
        }
    }

    fn finished(&mut self, ctx: &Ctx, f: &Finished, now: DateTime<Local>) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let Some(run) = l.run(f.run_id)? else {
            return Ok(());
        };
        match f.purpose {
            Purpose::Runbook => {
                l.log_event("runbook", &json!({"tenant": run.tenant, "job": run.job, "run": run.id, "exit": format!("{:?}", f.exit)}))
            }
            Purpose::Deliver => {
                if f.exit == Exit::Code(0) {
                    if let Some(job) = self.sched.job(&run.tenant, &run.job).cloned() {
                        self.run_ok(ctx, &job, &run, now)?;
                    }
                    self.finish(l, &run, Verdict::Pass, None)
                } else {
                    let msg = stderr_line(&run).unwrap_or_else(|| format!("delivery ended {:?}", f.exit));
                    self.run_failure(ctx, &run, Verdict::Fail, &msg, now)
                }
            }
            _ => {
                let Some(job) = self.sched.job(&run.tenant, &run.job).cloned() else {
                    return self.finish(l, &run, Verdict::Unknown, Some("job removed"));
                };
                let root = self.sched.root(&run.tenant).map(Path::to_path_buf).unwrap_or_default();
                let out = PathBuf::from(run.path.clone().unwrap_or_default());
                let o = read_outcome(&job, &f.exit, &root, &out, &f.stdout, f.truncated);
                // A verification run wakes no cook: its result goes to the pass.
                let wake = job.kind() == Kind::Checkup
                    && !run.verify
                    && (job.wake == Wake::Always || !matches!(o.verdict, Verdict::Pass | Verdict::NA));
                // The cook it wakes triages the run's WARN checks.
                let mut jf = JobFires { to_cook: wake, ..JobFires::default() };
                for r in &o.checks {
                    self.apply(ctx, &run.tenant, &job, &run, r, &mut jf, now)?;
                }
                match &o.run_failure {
                    Some(rf) => self.apply(ctx, &run.tenant, &job, &run, rf, &mut jf, now)?,
                    None => {
                        self.apply_clean(ctx, &job, &run, &mut jf, now)?;
                        forget_gone(l, &run, &job, &o.checks)?;
                    }
                }
                self.react_job(ctx, &run.tenant, &job, &run, jf, now)?;
                if wake {
                    l.set_script_verdict(run.id, o.verdict)?;
                    l.set_run_phase(run.id, Phase::Queued, Some("waiting for a cook"))?;
                    let b = checkup_brief(l, &run.tenant, &job, run.id, Some(&out))?;
                    self.try_hire(ctx, run.id, &run.tenant, &job, b, now)?;
                    Ok(())
                } else {
                    let reason: Vec<&str> =
                        o.run_failure.iter().map(|r| r.message.as_str()).chain(o.notes.iter().map(String::as_str)).collect();
                    let reason = reason.join("; ");
                    self.finish(l, &run, o.verdict, Some(reason.as_str()).filter(|r| !r.is_empty()))
                }
            }
        }
    }

    /// Runs waiting on a cook: done when its task ends (`kitchen done`), not when its tab closes.
    fn agent_runs(&mut self, ctx: &Ctx, now: DateTime<Local>) -> anyhow::Result<()> {
        let l = ctx.ledger;
        for run in l.runs_in(Phase::Agent)? {
            let Some(agent) = run.agent_id else { continue };
            let ended = l
                .task_of(agent)?
                .filter(|t| t.ended_at.is_some())
                .map(|t| t.status);
            let closed = l.agent(agent)?.is_none_or(|a| a.closed_at.is_some());
            let status = match (ended, closed) {
                (Some(s), _) => s,
                (None, true) => "closed without done".into(),
                (None, false) => continue,
            };
            if run.purpose == Purpose::Investigate {
                let v = if status == "done" {
                    Verdict::Pass
                } else {
                    Verdict::Fail
                };
                self.finish(l, &run, v, Some(&format!("cook {status}")))?;
                if status == "done" {
                    self.verify_fix(l, &run, agent)?;
                }
            } else if status == "done" {
                if let Some(job) = self.sched.job(&run.tenant, &run.job).cloned() {
                    self.run_ok(ctx, &job, &run, now)?;
                }
                self.finish(l, &run, run.script_verdict.unwrap_or(Verdict::Pass), None)?;
                if run
                    .script_verdict
                    .is_some_and(|v| matches!(v, Verdict::Fail | Verdict::Unknown))
                {
                    self.verify_fix(l, &run, agent)?;
                }
            } else if status == "canceled" {
                // Nothing needed doing (the cook skill's `canceled`): a clean run, unless the run
                // left a check bad; then it stays bad and says which.
                let open = still_bad(l, &run)?;
                if open.is_empty() {
                    if let Some(job) = self.sched.job(&run.tenant, &run.job).cloned() {
                        self.run_ok(ctx, &job, &run, now)?;
                    }
                    self.finish(l, &run, Verdict::Pass, Some("cook canceled: nothing to do"))?;
                } else {
                    let msg = format!("cook canceled with {} still open", open.join(", "));
                    self.run_failure(ctx, &run, Verdict::Fail, &msg, now)?;
                }
            } else {
                self.run_failure(ctx, &run, Verdict::Fail, &format!("cook {status}"), now)?;
            }
        }
        Ok(())
    }

    /// The job's cook finished its fix (`kitchen done --status done`): run the job's own
    /// command at once, as a verification run, instead of waiting for the next scheduled run.
    /// Only for a job with a command and with a check still bad.
    fn verify_fix(&self, l: &Ledger, run: &RunRow, agent: i64) -> anyhow::Result<()> {
        if !self.wants_verify(l, &run.tenant, &run.job)? {
            return Ok(());
        }
        l.request_verify(&run.tenant, &run.job)?;
        l.log_event(
            "verify_requested",
            &json!({"tenant": run.tenant, "job": run.job, "run": run.id, "agent": agent}),
        )
    }

    /// A fix is worth a verification run: the job has a command and a check still bad.
    fn wants_verify(&self, l: &Ledger, tenant: &str, job: &str) -> anyhow::Result<bool> {
        if self
            .sched
            .job(tenant, job)
            .is_none_or(|j| j.command.is_none())
        {
            return Ok(false);
        }
        Ok(l.check_states(Some(tenant))?
            .iter()
            .any(|s| s.job == job && s.streak > 0))
    }

    /// A `fix-<job>` cook (the sous's, after the ladder's `sous` step or an assigned fix) ended
    /// `done`: run the job's command at once, as for the job's own fix cook. Each finished fix
    /// task is looked at once.
    fn fix_cooks(&mut self, ctx: &Ctx, _now: DateTime<Local>) -> anyhow::Result<()> {
        let l = ctx.ledger;
        for f in l.fix_tasks_ended()? {
            if f.status == "done"
                && let Some(job) = super::sous::fix_job(&f.task_id)
                && self.wants_verify(l, &f.tenant, job)?
            {
                l.request_verify(&f.tenant, job)?;
                l.log_event("verify_requested", &json!({"tenant": f.tenant, "job": job, "task": f.task_id, "agent": f.agent_id}))?;
            }
            l.mark_fix_checked(f.row)?;
        }
        Ok(())
    }

    /// A verification run found checks still bad: the fix did not hold. No new cook in this
    /// streak; one pass question (ack, or hand to the sous) replaces the job's open escalation.
    fn fix_did_not_hold(
        &mut self,
        ctx: &Ctx,
        tenant: &str,
        job: &Job,
        bad: Vec<CheckState>,
        now: DateTime<Local>,
    ) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let results = last_results(l, tenant, &job.id, &bad)?;
        let lang = ctx.cfg.lang(tenant);
        let lines = brief::bad_lines(lang, &results);
        l.log_event("fix_failed", &json!({"tenant": tenant, "job": job.id, "checks": bad.iter().map(|s| &s.check).collect::<Vec<_>>()}))?;
        let Some(sous) = l.sous_of(tenant)? else {
            notify(
                ctx,
                &format!("{tenant} › {}", job.id),
                &format!("fix did not hold: {lines} (no sous)"),
            );
            return Ok(());
        };
        let mut old: Vec<i64> = bad.iter().filter_map(|s| s.question_id).collect();
        old.dedup();
        for q in old {
            if l.question(q)?.is_some_and(|q| q.status.is_open()) {
                l.close_question(q, "fix did not hold")?;
            }
        }
        let text = format!(
            "{tenant} › {}: {}:\n{lines}",
            job.id,
            lang.fix_did_not_hold()
        );
        let key = format!("{tenant}/{}/{}", job.id, bad[0].check);
        let qid = l.open_check_question(
            tenant,
            sous.id,
            &key,
            &text,
            &super::answer::options(lang, tenant),
        )?;
        let now_utc = now.with_timezone(&Utc);
        for mut s in bad {
            s.question_id = Some(qid);
            s.escalated_at = Some(now_utc);
            l.put_check_state(&s)?;
        }
        Ok(())
    }

    /// Runs waiting for a slot: retried; dropped when their job is paused or gone; a `FAIL`
    /// after a day.
    fn queued(&mut self, ctx: &Ctx, now: DateTime<Local>) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let holds = l.holds()?;
        for run in l.runs_in(Phase::Queued)? {
            if run.purpose == Purpose::Investigate && holds.tenant_held(&run.tenant) {
                continue; // waits for the resume
            }
            let job = self.sched.job(&run.tenant, &run.job).cloned();
            let paused = holds.tenant_held(&run.tenant)
                || l.jobs(Some(&run.tenant))?
                    .iter()
                    .find(|j| j.id == run.job)
                    .is_none_or(|j| j.paused);
            let Some(job) = job.filter(|_| !paused || run.purpose == Purpose::Investigate) else {
                self.finish(l, &run, Verdict::NA, Some("job paused or removed"))?;
                continue;
            };
            // Wall clock: `started_at` is the ledger's own timestamp.
            if Utc::now() - run.started_at > QUEUE_LIMIT {
                let msg = "no free slot for 24 h";
                if run.purpose == Purpose::Investigate {
                    self.finish(l, &run, Verdict::Fail, Some(msg))?;
                } else {
                    self.run_failure(ctx, &run, Verdict::Fail, msg, now)?;
                }
                continue;
            }
            let dir = run.path.as_deref().map(Path::new);
            // An investigation briefs the job's checks that are bad now, not when it queued.
            let bad: Vec<CheckState> = if run.purpose == Purpose::Investigate {
                l.check_states(Some(&run.tenant))?
                    .into_iter()
                    .filter(|s| s.job == job.id && s.streak > 0)
                    .collect()
            } else {
                vec![]
            };
            let b = match run.purpose {
                Purpose::Script => checkup_brief(l, &run.tenant, &job, run.id, dir)?,
                Purpose::Agent => brief::job_brief(&job, run.id, None, false),
                Purpose::Investigate => match investigation_brief(
                    l,
                    &run.tenant,
                    &job,
                    &bad,
                    dir.unwrap_or(Path::new("")),
                )? {
                    Some(b) => b,
                    None => {
                        self.finish(l, &run, Verdict::NA, Some("the checks recovered"))?;
                        continue;
                    }
                },
                _ => continue,
            };
            if let Some(agent) = self.try_hire(ctx, run.id, &run.tenant, &job, b, now)?
                && run.purpose == Purpose::Investigate
            {
                set_cook(l, bad, agent)?;
            }
        }
        Ok(())
    }

    /// Start what is due: scripts as child processes, routines as cooks, chef jobs as a
    /// `kitchen jobs deliver` child (one at a time). Each run is recorded before it starts.
    fn due(&mut self, ctx: &Ctx, now: DateTime<Local>) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let mut chef_busy = false;
        for j in l.jobs(Some(CHEF))? {
            chef_busy |= l.job_busy(CHEF, &j.id)?;
        }
        for d in self.sched.due(l, now)? {
            let job = &d.job;
            let is_chef = d.tenant == CHEF;
            if is_chef && !d.skipped && chef_busy {
                continue; // stays due; delivered after the running one
            }
            let (purpose, phase) = match (is_chef, job.kind()) {
                (true, _) => (Purpose::Deliver, Phase::Script),
                (false, Kind::Routine) => (Purpose::Agent, Phase::Queued),
                _ => (Purpose::Script, Phase::Script),
            };
            let phase = if d.skipped { Phase::Skipped } else { phase };
            let rid = l.begin_run(
                &d.tenant,
                &job.id,
                purpose,
                phase,
                d.next_due.map(|t| t.with_timezone(&Utc)),
                d.took_request,
            )?;
            if d.skipped {
                l.log_event(
                    "job_skipped",
                    &json!({"tenant": d.tenant, "job": job.id, "run": rid}),
                )?;
                continue;
            }
            let root = self
                .sched
                .root(&d.tenant)
                .map(Path::to_path_buf)
                .unwrap_or_default();
            let dir = run_dir(&root, &job.id, rid, now);
            l.set_run_path(rid, &dir.display().to_string())?;
            l.log_event(
                "job_run",
                &json!({"tenant": d.tenant, "job": job.id, "run": rid, "phase": "start"}),
            )?;
            let Some(run) = l.run(rid)? else { continue };
            if purpose == Purpose::Agent {
                self.try_hire(
                    ctx,
                    rid,
                    &d.tenant,
                    job,
                    brief::job_brief(job, rid, None, false),
                    now,
                )?;
                continue;
            }
            let argv = if is_chef {
                chef_busy = true;
                vec![
                    self.exe.display().to_string(),
                    "jobs".into(),
                    "deliver".into(),
                    "--run".into(),
                    rid.to_string(),
                ]
            } else {
                job.command.clone().unwrap_or_default()
            };
            let spec = RunSpec {
                run_id: rid,
                purpose,
                tenant: d.tenant.clone(),
                job: job.id.clone(),
                argv,
                cwd: root,
                out_dir: dir,
                prod: job.prod && !is_chef,
                timeout: job.timeout,
                env: RunEnv::Job,
            };
            if let Err(e) = self.procs.start(spec) {
                self.run_failure(ctx, &run, Verdict::Unknown, &format!("{e:#}"), now)?;
            }
        }
        Ok(())
    }

    /// `page_me` repeats every 10 minutes, and an escalation unanswered past `page_after` pages.
    fn repage(&mut self, ctx: &Ctx, now: DateTime<Local>) -> anyhow::Result<()> {
        let l = ctx.ledger;
        let now_utc = now.with_timezone(&Utc);
        // Checks sharing one escalation page once for it.
        let mut paged = HashSet::new();
        let holds = l.holds()?;
        for mut s in l.check_states(None)? {
            if holds.check_held(&s.tenant, &s.job, &s.check) {
                continue;
            }
            let Some(job) = self.sched.job(&s.tenant, &s.job) else {
                continue;
            };
            if react::repage(&s, job, now_utc) {
                if s.question_id.is_none_or(|q| paged.insert(q)) {
                    notify(
                        ctx,
                        &format!("‼ {} › {}/{}", s.tenant, s.job, s.check),
                        &format!(
                            "still {} ×{}: ack with `kitchen jobs ack {}/{}/{}`",
                            s.verdict.as_str(),
                            s.streak,
                            s.tenant,
                            s.job,
                            s.check
                        ),
                    );
                }
                s.paged_at = Some(now_utc);
                l.put_check_state(&s)?;
            }
        }
        Ok(())
    }

    /// Once a day: drop run directories older than 14 days, except those an open escalation
    /// still points at.
    fn prune(&mut self, l: &Ledger, now: DateTime<Local>) {
        if self.pruned_on == Some(now.date_naive()) {
            return;
        }
        self.pruned_on = Some(now.date_naive());
        let keep: HashSet<PathBuf> = l
            .check_states(None)
            .unwrap_or_default()
            .iter()
            .filter(|s| s.question_id.is_some())
            .filter_map(|s| {
                l.runs(&s.tenant, &s.job, 1)
                    .ok()?
                    .into_iter()
                    .next()?
                    .path
                    .map(PathBuf::from)
            })
            .collect();
        for (tenant, root) in self.sched.roots() {
            if tenant != CHEF {
                prune_runs(&root, KEEP_RUNS, &keep);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::herdr::AgentStatus;
    use crate::herdr::fake::FakeHerdr;
    use crate::inspector::envelope::{Exit, Verdict};
    use crate::inspector::runner::{FakeProcs, RunSpec};
    use crate::ledger::{CheckState, NewAgent, NewQuestion, Phase, Purpose, QKind, QStatus, Role};
    use chrono::{Duration, TimeZone};

    struct H {
        dir: tempfile::TempDir,
        api: FakeHerdr,
        ledger: Ledger,
        procs: FakeProcs,
        insp: Inspector,
    }

    fn at(h: u32, m: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 11, 23, h, m, 0).unwrap()
    }

    fn env(check: &str, verdict: &str) -> String {
        format!(r#"{{"check":"{check}","verdict":"{verdict}","message":"{check} is {verdict}"}}"#)
    }

    const SERVER: &str =
        "[[job]]\nid = \"server\"\ncommand = [\"sh\", \"s.sh\"]\nschedule = \"every 15m\"\n";

    impl H {
        fn new(checks: &str) -> H {
            Self::with(checks, 3, "")
        }

        fn with(checks: &str, max_cooks: u32, home_extra: &str) -> H {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("home")).unwrap();
            std::fs::create_dir_all(dir.path().join("t").join(".kitchen")).unwrap();
            let api = FakeHerdr::new();
            api.add_workspace("w1", "ws-t");
            let ledger = Ledger::open_memory().unwrap();
            let procs = FakeProcs::default();
            let insp = Inspector::new(
                dir.path().join("home"),
                dir.path().join("state"),
                Box::new(procs.clone()),
                PathBuf::from("kitchen-exe"),
                &ledger,
            );
            let h = H {
                dir,
                api,
                ledger,
                procs,
                insp,
            };
            h.write_home(max_cooks, home_extra);
            h.write_checks(checks);
            h
        }

        fn root(&self) -> PathBuf {
            self.dir.path().join("t")
        }

        fn write_home(&self, max_cooks: u32, extra: &str) {
            let root = self.root().display().to_string().replace('\\', "/");
            std::fs::write(
                self.dir.path().join("home").join("kitchen.toml"),
                format!("{extra}\n[[tenant]]\nid = \"t\"\nworkspace = \"ws-t\"\nroot = \"{root}\"\nmax_cooks = {max_cooks}\n"),
            )
            .unwrap();
        }

        fn write_checks(&self, text: &str) {
            std::fs::write(self.root().join(".kitchen").join("checks.toml"), text).unwrap();
        }

        fn tick(&mut self, now: DateTime<Local>) {
            self.insp.tick(&self.api, &self.ledger, now);
        }

        fn sous(&self) -> i64 {
            self.api.add_pane("ps", "w1", AgentStatus::Idle);
            self.ledger
                .register_agent(NewAgent {
                    tenant: Some("t".into()),
                    role: Some(Role::Sous),
                    pane_id: "ps".into(),
                    name: "sous-t".into(),
                    ..Default::default()
                })
                .unwrap()
        }

        fn last(&self) -> RunSpec {
            self.procs
                .started()
                .last()
                .cloned()
                .expect("nothing started")
        }

        /// Start the due run at `now`, finish it with `exit`/`stdout`, read the result a minute later.
        fn cycle(&mut self, now: DateTime<Local>, exit: Exit, stdout: &str) -> i64 {
            let before = self.procs.started().len();
            self.tick(now);
            assert_eq!(
                self.procs.started().len(),
                before + 1,
                "a run starts at {now}"
            );
            let id = self.last().run_id;
            self.procs.finish(id, exit, stdout);
            self.tick(now + Duration::minutes(1));
            id
        }

        fn state(&self, job: &str, check: &str) -> Option<CheckState> {
            self.ledger.check_state("t", job, check).unwrap()
        }

        fn notes(&self) -> Vec<String> {
            self.api
                .calls()
                .into_iter()
                .filter(|c| c.starts_with("notify "))
                .collect()
        }

        fn check_questions(&self) -> Vec<crate::ledger::Question> {
            self.ledger
                .open_questions()
                .unwrap()
                .into_iter()
                .filter(|q| q.kind == QKind::Check)
                .collect()
        }

        fn job_cooks(&self) -> Vec<crate::ledger::Agent> {
            self.ledger
                .live_agents()
                .unwrap()
                .into_iter()
                .filter(|a| a.job.is_some())
                .collect()
        }

        fn fifteen(&self, n: i64) -> DateTime<Local> {
            at(9, 0) + Duration::minutes(15 * n)
        }
    }

    #[test]
    fn due_script_job_starts_once() {
        let mut h = H::new(SERVER);
        h.tick(at(9, 0));
        let s = h.last();
        assert_eq!(s.argv, vec!["sh".to_string(), "s.sh".to_string()]);
        assert_eq!(
            (s.purpose, s.tenant.as_str(), s.job.as_str(), s.prod),
            (Purpose::Script, "t", "server", false)
        );
        assert_eq!(s.cwd, h.root());
        assert!(
            s.out_dir
                .starts_with(h.root().join(".kitchen").join("runs").join("server")),
            "{}",
            s.out_dir.display()
        );
        let run = h.ledger.run(s.run_id).unwrap().unwrap();
        assert_eq!(run.phase, Phase::Script);
        assert_eq!(
            run.path.as_deref(),
            Some(s.out_dir.display().to_string().as_str())
        );
        h.tick(at(9, 0));
        h.tick(at(9, 5));
        assert_eq!(
            h.procs.started().len(),
            1,
            "no second run while the first runs or before it is due"
        );
    }

    #[test]
    fn finished_run_records_results_and_notifies_fail() {
        let mut h = H::new(SERVER);
        let id = h.cycle(
            at(9, 0),
            Exit::Code(0),
            &[env("disk", "FAIL"), env("cpu", "PASS")].join("\n"),
        );
        let run = h.ledger.run(id).unwrap().unwrap();
        assert_eq!((run.phase, run.verdict), (Phase::Done, Some(Verdict::Fail)));
        assert_eq!(h.ledger.results(id).unwrap().len(), 2);
        assert_eq!(h.state("server", "disk").unwrap().streak, 1);
        // The default ladder's first step is `sous`; without a sous it falls back to a notification.
        let n = h.notes();
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(
            n[0].contains("t › server")
                && n[0].contains("disk is FAIL")
                && n[0].contains("no sous"),
            "{n:?}"
        );
    }

    #[test]
    fn default_ladder_hands_the_first_fail_to_the_sous() {
        let mut h = H::new(SERVER);
        h.sous();
        h.cycle(at(9, 0), Exit::Code(0), &env("disk", "FAIL"));
        let s = h.state("server", "disk").unwrap();
        assert!(s.handed_at.is_some() && s.question_id.is_none(), "{s:?}");
        let p: Vec<String> = h
            .api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt ps "))
            .collect();
        assert!(
            p.iter()
                .any(|c| c.contains("the ladder hands it to you") && c.contains("fix-server")),
            "{p:?}"
        );
        assert!(h.notes().is_empty(), "no notification: {:?}", h.notes());
    }

    #[test]
    fn second_fail_escalates_to_the_pass() {
        let mut h = H::new(SERVER);
        let sous = h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "FAIL"));
        let qs = h.check_questions();
        assert_eq!(qs.len(), 1);
        assert_eq!(
            (qs[0].owner.as_str(), qs[0].agent_id, qs[0].tenant.as_str()),
            ("human", sous, "t")
        );
        assert!(qs[0].text.contains("disk"), "{}", qs[0].text);
        assert_eq!(
            qs[0].options,
            crate::inspector::answer::options(crate::lang::Lang::En, "t")
        );
        let s = h.state("server", "disk").unwrap();
        assert_eq!(s.question_id, Some(qs[0].id));
        assert!(s.escalated_at.is_some());
    }

    #[test]
    fn escalation_in_the_configured_language() {
        let mut h = H::with(SERVER, 3, "[defaults]\nlanguage = \"ru\"\n");
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "FAIL"));
        let qs = h.check_questions();
        assert_eq!(
            qs[0].text, "t › server: проверка `disk` FAIL 2 раз(а) подряд: disk is FAIL",
            "{}",
            qs[0].text
        );
        assert_eq!(qs[0].options, crate::lang::Lang::Ru.escalation_options("t"));
    }

    #[test]
    fn no_duplicate_escalation_or_cook() {
        let ladder = "ladder = { 1 = \"create_task\", 2 = \"create_task\", 3 = \"escalate\", 4 = \"escalate\" }\n";
        let mut h = H::new(&format!("{SERVER}{ladder}"));
        let sous = h.sous();
        let dialog = h
            .ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id: sous,
                kind: QKind::Dialog,
                text: "Which?".into(),
                options: vec!["a".into(), "b".into()],
                type_option: None,
                raw: None,
            })
            .unwrap();
        for n in 0..4 {
            h.cycle(h.fifteen(n), Exit::Code(0), &env("disk", "FAIL"));
        }
        let cooks = h.job_cooks();
        assert_eq!(cooks.len(), 1, "one investigation cook: {cooks:?}");
        assert_eq!(cooks[0].parent_id, Some(sous));
        assert_eq!(h.check_questions().len(), 1);
        assert_eq!(
            h.ledger.question(dialog).unwrap().unwrap().status,
            QStatus::Open,
            "the sous dialog is untouched"
        );
        let inv: Vec<_> = h
            .ledger
            .runs("t", "server", 50)
            .unwrap()
            .into_iter()
            .filter(|r| r.purpose == Purpose::Investigate)
            .collect();
        assert_eq!(inv.len(), 1);
        assert_eq!(
            (inv[0].phase, inv[0].check.as_deref()),
            (Phase::Agent, Some("disk"))
        );
        assert_eq!(
            h.state("server", "disk").unwrap().cook_id,
            Some(cooks[0].id)
        );
    }

    const SITES: [&str; 5] = ["CWT", "HTB", "MTB", "SLZ", "TSO"];

    fn five_fails() -> String {
        SITES.map(|s| env(s, "FAIL")).join("\n")
    }

    impl H {
        /// Every brief written so far, oldest first.
        fn briefs(&self) -> Vec<String> {
            let Ok(rd) = std::fs::read_dir(self.dir.path().join("state").join("briefs")) else {
                return vec![];
            };
            let mut paths: Vec<_> = rd.map(|e| e.unwrap().path()).collect();
            paths.sort();
            paths
                .iter()
                .map(|p| std::fs::read_to_string(p).unwrap())
                .collect()
        }

        fn investigations(&self) -> Vec<RunRow> {
            self.ledger
                .runs("t", "server", 50)
                .unwrap()
                .into_iter()
                .filter(|r| r.purpose == Purpose::Investigate)
                .collect()
        }
    }

    #[test]
    fn one_bad_run_hires_one_cook_for_all_its_checks() {
        let mut h = H::with(
            &format!("{SERVER}ladder = {{ 1 = \"create_task\" }}\n"),
            5,
            "",
        );
        h.cycle(h.fifteen(0), Exit::Code(0), &five_fails());
        h.tick(h.fifteen(0) + Duration::minutes(2));
        assert_eq!(
            h.job_cooks().len(),
            1,
            "one cook for one bad run: {:?}",
            h.job_cooks()
        );
        assert_eq!(h.investigations().len(), 1, "{:?}", h.investigations());
        let briefs = h.briefs();
        assert_eq!(briefs.len(), 1);
        for s in SITES {
            assert!(
                briefs[0].contains(&format!("`{s}`")),
                "{s} missing from the brief:\n{}",
                briefs[0]
            );
        }
        let cook = h.job_cooks()[0].id;
        for s in SITES {
            assert_eq!(h.state("server", s).unwrap().cook_id, Some(cook), "{s}");
        }
    }

    #[test]
    fn no_new_cook_while_the_jobs_cook_is_live() {
        let mut h = H::with(
            &format!("{SERVER}ladder = {{ 1 = \"create_task\", 2 = \"create_task\" }}\n"),
            5,
            "",
        );
        h.cycle(h.fifteen(0), Exit::Code(0), &env("CWT", "FAIL"));
        assert_eq!(h.job_cooks().len(), 1);
        // The next run: the same check again, and checks failing for the first time.
        h.cycle(h.fifteen(1), Exit::Code(0), &five_fails());
        h.tick(h.fifteen(1) + Duration::minutes(2));
        assert_eq!(h.job_cooks().len(), 1, "{:?}", h.job_cooks());
        assert_eq!(h.investigations().len(), 1);
    }

    #[test]
    fn no_new_cook_while_the_jobs_cook_is_queued() {
        let mut h = H::with(
            &format!("{SERVER}ladder = {{ 1 = \"create_task\" }}\n"),
            0,
            "",
        );
        h.cycle(h.fifteen(0), Exit::Code(0), &env("CWT", "FAIL"));
        h.cycle(h.fifteen(1), Exit::Code(0), &five_fails());
        let inv = h.investigations();
        assert_eq!(inv.len(), 1, "{inv:?}");
        assert_eq!(inv[0].phase, Phase::Queued);
        h.write_home(1, "");
        h.tick(h.fifteen(1) + Duration::minutes(5));
        assert_eq!(h.job_cooks().len(), 1);
        let briefs = h.briefs();
        assert_eq!(briefs.len(), 1);
        for s in SITES {
            assert!(
                briefs[0].contains(&format!("`{s}`")),
                "the queued hire briefs every bad check, {s}:\n{}",
                briefs[0]
            );
        }
    }

    #[test]
    fn one_bad_run_escalates_once() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"escalate\" }}\n"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &five_fails());
        let qs = h.check_questions();
        assert_eq!(qs.len(), 1, "{qs:?}");
        for s in SITES {
            assert!(
                qs[0].text.contains(&format!("`{s}`")),
                "{s}: {}",
                qs[0].text
            );
            assert_eq!(
                h.state("server", s).unwrap().question_id,
                Some(qs[0].id),
                "{s}"
            );
        }
        // A later run with the escalation still open adds no question.
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &[five_fails(), env("XYZ", "FAIL")].join("\n"),
        );
        assert_eq!(h.check_questions().len(), 1);
        assert_eq!(
            h.state("server", "XYZ").unwrap().question_id,
            Some(qs[0].id)
        );
    }

    #[test]
    fn shared_escalation_pages_once() {
        let mut h = H::new(&format!(
            "{SERVER}ladder = {{ 1 = \"escalate\" }}\npage_after = \"30m\"\n"
        ));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &five_fails());
        let pages = |h: &H| h.notes().iter().filter(|n| n.contains("‼")).count();
        let opened = h.state("server", "CWT").unwrap().escalated_at.unwrap();
        h.tick((opened + Duration::minutes(31)).with_timezone(&Local));
        assert_eq!(pages(&h), 1, "{:?}", h.notes());
    }

    #[test]
    fn one_bad_run_starts_one_runbook() {
        let mut h = H::new(&format!(
            "{SERVER}runbook = [\"rb\"]\nladder = {{ 1 = \"run_runbook\" }}\n"
        ));
        h.cycle(h.fifteen(0), Exit::Code(0), &five_fails());
        let rb = h
            .procs
            .started()
            .into_iter()
            .filter(|s| s.purpose == Purpose::Runbook)
            .count();
        assert_eq!(rb, 1);
    }

    #[test]
    fn shared_escalation_closes_when_the_last_check_recovers() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"escalate\" }}\n"));
        h.sous();
        h.cycle(
            h.fifteen(0),
            Exit::Code(0),
            &[env("a", "FAIL"), env("b", "FAIL")].join("\n"),
        );
        let q = h.check_questions()[0].id;
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &[env("a", "PASS"), env("b", "FAIL")].join("\n"),
        );
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Open,
            "b is still bad"
        );
        h.cycle(
            h.fifteen(2),
            Exit::Code(0),
            &[env("a", "PASS"), env("b", "PASS")].join("\n"),
        );
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Closed
        );
    }

    fn hold_check(h: &H, check: &str, on: bool) {
        let c = crate::ledger::Hold::Check {
            tenant: "t".into(),
            job: "server".into(),
            check: check.into(),
        };
        h.ledger.set_hold(&c, on).unwrap();
    }

    #[test]
    fn held_check_records_but_climbs_nothing() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"escalate\" }}\n"));
        h.sous();
        hold_check(&h, "disk", true);
        let id = h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        assert!(h.check_questions().is_empty());
        assert!(h.notes().is_empty(), "{:?}", h.notes());
        assert!(h.state("server", "disk").is_none_or(|s| s.streak == 0));
        assert_eq!(
            h.ledger.results(id).unwrap().len(),
            1,
            "the result is still recorded"
        );
        hold_check(&h, "disk", false);
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "FAIL"));
        assert_eq!(h.check_questions().len(), 1);
        assert_eq!(h.state("server", "disk").unwrap().streak, 1);
    }

    #[test]
    fn held_check_with_open_escalation_recovers_after_resume() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"escalate\" }}\n"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        let q = h.check_questions()[0].id;
        hold_check(&h, "disk", true);
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "PASS"));
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Open,
            "held: no recovery"
        );
        hold_check(&h, "disk", false);
        h.cycle(h.fifteen(2), Exit::Code(0), &env("disk", "PASS"));
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Closed
        );
    }

    #[test]
    fn tenant_hold_starts_nothing_and_resume_does_not_unpause_jobs() {
        let mut h = H::new(SERVER);
        let t = crate::ledger::Hold::Tenant("t".into());
        h.ledger.set_hold(&t, true).unwrap();
        h.tick(at(9, 0));
        assert!(h.procs.started().is_empty());
        h.ledger.request_run("t", "server").unwrap();
        h.tick(at(9, 1));
        assert!(h.procs.started().is_empty());
        let r = h.ledger.runs("t", "server", 1).unwrap();
        assert_eq!(
            r[0].phase,
            Phase::Skipped,
            "a request under a hold is skipped: {r:?}"
        );
        h.ledger.set_paused("t", "server", true).unwrap();
        h.ledger.set_hold(&t, false).unwrap();
        h.tick(at(9, 30));
        assert!(h.procs.started().is_empty(), "the job's own pause stays");
    }

    #[test]
    fn all_hold_silences_a_run_already_running() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"create_task\" }}\n"));
        h.tick(at(9, 0));
        let id = h.last().run_id;
        h.ledger.set_hold(&crate::ledger::Hold::All, true).unwrap();
        h.procs.finish(id, Exit::Code(0), &env("disk", "FAIL"));
        h.tick(at(9, 1));
        assert!(h.job_cooks().is_empty());
        assert!(h.investigations().is_empty());
        assert_eq!(h.ledger.results(id).unwrap().len(), 1);
        assert_eq!(h.ledger.run(id).unwrap().unwrap().phase, Phase::Done);
    }

    #[test]
    fn held_tenant_stops_repaging() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"page_me\" }}\n"));
        h.cycle(at(9, 0), Exit::Code(0), &env("disk", "FAIL"));
        let pages = |h: &H| h.notes().iter().filter(|n| n.contains("‼")).count();
        assert_eq!(pages(&h), 1);
        h.ledger
            .set_hold(&crate::ledger::Hold::Tenant("t".into()), true)
            .unwrap();
        h.tick(at(9, 12));
        assert_eq!(pages(&h), 1);
    }

    #[test]
    fn escalate_without_sous_notifies() {
        let mut h = H::new(SERVER);
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "FAIL"));
        assert!(h.check_questions().is_empty());
        assert_eq!(h.notes().len(), 2, "{:?}", h.notes());
        assert_eq!(h.state("server", "disk").unwrap().question_id, None);
    }

    #[test]
    fn recovery_closes_escalation_and_notifies() {
        let mut h = H::new(SERVER);
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "FAIL"));
        let q = h.check_questions()[0].id;
        h.cycle(h.fifteen(2), Exit::Code(0), &env("disk", "PASS"));
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Closed
        );
        assert!(
            h.notes().last().unwrap().contains("recovered"),
            "{:?}",
            h.notes()
        );
        let s = h.state("server", "disk").unwrap();
        assert_eq!((s.streak, s.question_id), (0, None));
    }

    #[test]
    fn recovery_closes_the_report_question() {
        let mut h = H::new(SERVER);
        let sous = h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "FAIL"));
        let q = h.check_questions()[0].id;
        h.ledger.mark_answered(q, "to sous").unwrap();
        let r = h
            .ledger
            .open_check_question(
                "t",
                sous,
                "t/server/disk",
                "sous t on server/disk: x",
                &["Ack".into()],
            )
            .unwrap();
        let mut s = h.state("server", "disk").unwrap();
        s.report_qid = Some(r);
        h.ledger.put_check_state(&s).unwrap();
        h.cycle(h.fifteen(2), Exit::Code(0), &env("disk", "PASS"));
        for id in [q, r] {
            assert_eq!(
                h.ledger.question(id).unwrap().unwrap().status,
                QStatus::Closed,
                "#{id}"
            );
        }
    }

    #[test]
    fn a_shared_report_question_stays_while_one_of_its_checks_is_bad() {
        let mut h = H::new(SERVER);
        let sous = h.sous();
        let both = [env("disk", "FAIL"), env("cpu", "FAIL")].join("\n");
        h.cycle(h.fifteen(0), Exit::Code(0), &both);
        h.cycle(h.fifteen(1), Exit::Code(0), &both);
        let r = h
            .ledger
            .open_check_question(
                "t",
                sous,
                "t/server/cpu report",
                "sous t on server (cpu, disk): x",
                &["Ack".into()],
            )
            .unwrap();
        for c in ["disk", "cpu"] {
            let mut s = h.state("server", c).unwrap();
            s.report_qid = Some(r);
            h.ledger.put_check_state(&s).unwrap();
        }
        h.cycle(
            h.fifteen(2),
            Exit::Code(0),
            &[env("disk", "PASS"), env("cpu", "FAIL")].join("\n"),
        );
        assert!(
            h.ledger.question(r).unwrap().unwrap().status.is_open(),
            "cpu still stands on it"
        );
        h.cycle(
            h.fifteen(3),
            Exit::Code(0),
            &[env("disk", "PASS"), env("cpu", "PASS")].join("\n"),
        );
        assert_eq!(
            h.ledger.question(r).unwrap().unwrap().status,
            QStatus::Closed
        );
    }

    #[test]
    fn timeout_then_clean_run_recovers() {
        let mut h = H::new(SERVER);
        h.cycle(h.fifteen(0), Exit::Timeout, "");
        let s = h.state("server", "server!run").unwrap();
        assert_eq!((s.streak, s.verdict), (1, Verdict::Unknown));
        assert!(h.notes()[0].contains("timeout"), "{:?}", h.notes());
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "PASS"));
        assert_eq!(h.state("server", "server!run").unwrap().streak, 0);
        assert!(h.notes().last().unwrap().contains("recovered"));
    }

    const CHECKUP: &str = "[[job]]\nid = \"daily-checkup\"\ncommand = [\"sh\", \"c.sh\"]\nskill = \"daily-checkup\"\nschedule = \"0 9 * * *\"\nladder = { 9 = \"notify\" }\n";

    /// Start a cron job at 09:00 (the first tick only records its next due time).
    fn start_daily(h: &mut H) {
        h.tick(at(8, 0));
        h.tick(at(9, 0));
    }

    // ----- WARN triage (spec 2026-12-02-kitchen-warn-triage) -----

    const SERVER_LADDER: &str = "[[job]]\nid = \"server\"\ncommand = [\"sh\", \"s.sh\"]\nschedule = \"every 15m\"\nladder = { 1 = \"notify\", 2 = \"escalate\" }\n";

    fn prompts(h: &H) -> Vec<String> {
        h.api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("agent_prompt ps "))
            .collect()
    }

    #[test]
    fn a_warn_goes_to_the_sous_once_and_does_not_notify() {
        let mut h = H::new(SERVER_LADDER);
        h.sous();
        let run = h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "WARN"));
        let t = h.state("server", "disk").unwrap().triage.expect("a triage");
        assert_eq!((t.run, t.to.as_str(), t.waiting()), (run, "sous", true));
        let p = prompts(&h);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].contains("- `disk`: disk is WARN")
                && p[0].contains("kitchen jobs triage server/<check> ok"),
            "{}",
            p[0]
        );
        assert!(
            h.notes().is_empty(),
            "no WARN notification: {:?}",
            h.notes()
        );
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "WARN"));
        assert_eq!(
            prompts(&h).len(),
            1,
            "a triage still waiting is not asked again"
        );
        assert_eq!(h.state("server", "disk").unwrap().triage.unwrap().run, run);
    }

    #[test]
    fn ok_counts_the_run_as_pass_and_the_next_warn_is_triaged_again() {
        let mut h = H::new(SERVER_LADDER);
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "WARN"));
        crate::inspector::triage::decide(
            &h.ledger,
            "t",
            "server",
            "disk",
            true,
            "sous",
            "stage noise",
        )
        .unwrap();
        h.tick(h.fifteen(0) + Duration::minutes(2));
        let s = h.state("server", "disk").unwrap();
        assert_eq!((s.verdict, s.streak), (Verdict::Pass, 0));
        assert!(
            s.triage
                .as_ref()
                .unwrap()
                .decision
                .as_ref()
                .unwrap()
                .applied,
            "{s:?}"
        );
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "WARN"));
        assert!(h.state("server", "disk").unwrap().triage.unwrap().waiting());
        assert_eq!(prompts(&h).len(), 2);
    }

    #[test]
    fn fail_climbs_the_ladder_like_a_fail() {
        let mut h = H::new(SERVER_LADDER);
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "WARN"));
        crate::inspector::triage::decide(
            &h.ledger,
            "t",
            "server",
            "disk",
            false,
            "sous",
            "disk fills fast",
        )
        .unwrap();
        h.tick(h.fifteen(0) + Duration::minutes(2));
        let s = h.state("server", "disk").unwrap();
        assert_eq!((s.verdict, s.streak), (Verdict::Fail, 1));
        assert!(
            h.notes()
                .iter()
                .any(|n| n.contains("triaged fail by sous: disk fills fast")),
            "{:?}",
            h.notes()
        );
        h.cycle(h.fifteen(1), Exit::Code(0), &env("disk", "FAIL"));
        assert_eq!(h.state("server", "disk").unwrap().streak, 2);
        assert_eq!(h.check_questions().len(), 1, "2nd FAIL escalates");
    }

    #[test]
    fn nobody_decides_in_an_hour_the_pass_asks_and_its_answer_decides() {
        let mut h = H::new(SERVER_LADDER);
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "WARN"));
        h.tick(h.fifteen(0) + Duration::minutes(30));
        assert!(h.check_questions().is_empty());
        // Wall clock: the triage's `since` is the tick's time.
        h.tick(h.fifteen(0) + Duration::minutes(62));
        let qs = h.check_questions();
        assert_eq!(qs.len(), 1);
        assert!(
            qs[0].text.contains("nobody triaged it in an hour")
                && qs[0].options[0].starts_with("ok:"),
            "{:?}",
            qs[0]
        );
        let cfg = crate::config::load(&h.dir.path().join("home")).unwrap();
        let ctx = Ctx::for_bus(&h.api, &h.ledger, &cfg, h.dir.path().join("state"));
        crate::commands::answer::answer(&ctx, qs[0].id, crate::commands::answer::Reply::Option(1))
            .unwrap();
        let d = h
            .state("server", "disk")
            .unwrap()
            .triage
            .unwrap()
            .decision
            .unwrap();
        assert_eq!((d.ok, d.by.as_str()), (true, "you"));
        assert_eq!(
            h.ledger.question(qs[0].id).unwrap().unwrap().status,
            QStatus::Answered
        );
    }

    #[test]
    fn a_script_verdict_settles_a_waiting_triage_and_closes_its_question() {
        let mut h = H::new(SERVER_LADDER);
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "WARN"));
        h.tick(h.fifteen(0) + Duration::minutes(62));
        let q = h.check_questions()[0].id;
        // The ticks after the WARN started the next run; it ends PASS.
        let next = h.last().run_id;
        h.procs.finish(next, Exit::Code(0), &env("disk", "PASS"));
        h.tick(h.fifteen(0) + Duration::minutes(63));
        assert_eq!(h.state("server", "disk").unwrap().triage, None);
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Closed
        );
    }

    #[test]
    fn a_checkup_warn_is_triaged_by_its_cook() {
        let mut h = H::new(CHECKUP);
        h.sous();
        start_daily(&mut h);
        let run = h.last().run_id;
        h.procs.finish(run, Exit::Code(0), &env("ads", "WARN"));
        h.tick(at(9, 1));
        assert_eq!(
            h.state("daily-checkup", "ads").unwrap().triage.unwrap().to,
            "cook"
        );
        assert!(
            prompts(&h).is_empty(),
            "the sous is not asked: {:?}",
            prompts(&h)
        );
        let briefs = h.briefs();
        assert!(
            briefs[0].contains("- `ads`: ads is WARN")
                && briefs[0].contains("before `kitchen done`"),
            "{}",
            briefs[0]
        );
    }

    #[test]
    fn a_checkup_warn_goes_to_the_sous_when_its_cook_is_refused() {
        // No slot for the checkup's cook (here max_cooks = 0; live: the daily budget spent):
        // its WARN would wait an hour for a cook that never comes. The sous decides instead.
        let mut h = H::with(CHECKUP, 0, "");
        h.sous();
        start_daily(&mut h);
        let run = h.last().run_id;
        h.procs.finish(run, Exit::Code(0), &env("ads", "WARN"));
        h.tick(at(9, 1));
        let r = h.ledger.run(run).unwrap().unwrap();
        assert_eq!((r.phase, r.agent_id), (Phase::Queued, None), "{r:?}");
        assert_eq!(
            h.state("daily-checkup", "ads").unwrap().triage.unwrap().to,
            "sous"
        );
        let p = prompts(&h);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("- `ads`: ads is WARN"), "{}", p[0]);
        // The next ticks retry the hire; the sous is asked once.
        h.tick(at(9, 2));
        assert_eq!(prompts(&h).len(), 1);
    }

    #[test]
    fn checkup_keeps_the_script_verdict_after_its_cook_is_done() {
        let mut h = H::new(CHECKUP);
        start_daily(&mut h);
        let run = h.last().run_id;
        h.procs
            .finish(run, Exit::Code(0), &env("awin.orders", "FAIL"));
        h.tick(at(9, 1));
        let r = h.ledger.run(run).unwrap().unwrap();
        assert_eq!(
            (r.phase, r.script_verdict),
            (Phase::Agent, Some(Verdict::Fail))
        );
        let cook = r.agent_id.expect("a cook reads the envelopes");
        let a = h.ledger.agent(cook).unwrap().unwrap();
        assert_eq!(
            (a.job.as_deref(), a.title.as_deref()),
            (Some("daily-checkup"), Some("scheduled checkup"))
        );
        h.ledger
            .finish_task(cook, "done", None, None, "skipped (scheduled)")
            .unwrap();
        h.tick(at(9, 30)); // the tab stays open; the task ended
        let r = h.ledger.run(run).unwrap().unwrap();
        assert_eq!((r.phase, r.verdict), (Phase::Done, Some(Verdict::Fail)));
    }

    #[test]
    fn checkup_hires_cook_only_on_fail_by_default() {
        let mut h = H::new(CHECKUP);
        start_daily(&mut h);
        let run = h.last().run_id;
        h.procs
            .finish(run, Exit::Code(0), &env("awin.orders", "PASS"));
        h.tick(at(9, 1));
        assert!(h.job_cooks().is_empty());
        let r = h.ledger.run(run).unwrap().unwrap();
        assert_eq!((r.phase, r.verdict), (Phase::Done, Some(Verdict::Pass)));
    }

    const WRAP: &str =
        "[[job]]\nid = \"daily-wrap\"\nskill = \"daily-wrap\"\nschedule = \"0 9 * * *\"\n";

    #[test]
    fn scheduled_cook_is_job_and_kind() {
        let mut h = H::with(WRAP, 1, "");
        start_daily(&mut h);
        let cooks = h.job_cooks();
        assert_eq!(cooks.len(), 1);
        assert_eq!(cooks[0].name, "daily-wrap routine");
    }

    #[test]
    fn routine_without_slot_is_queued_then_started() {
        let mut h = H::with(WRAP, 0, "");
        start_daily(&mut h);
        let r = h.ledger.runs("t", "daily-wrap", 1).unwrap().remove(0);
        assert_eq!(r.phase, Phase::Queued);
        assert!(r.reason.as_deref().unwrap_or("").contains("cooks"), "{r:?}");
        h.tick(at(9, 1));
        assert!(h.job_cooks().is_empty());
        h.write_home(1, "");
        h.tick(at(9, 2));
        let r = h.ledger.run(r.id).unwrap().unwrap();
        assert_eq!(r.phase, Phase::Agent);
        assert_eq!(h.job_cooks().len(), 1);
    }

    #[test]
    fn the_next_run_closes_the_done_cook_of_the_last_one() {
        let mut h = H::new(WRAP);
        start_daily(&mut h);
        let old = h.job_cooks()[0].clone();
        let old_tab = h
            .api
            .snapshot()
            .unwrap()
            .pane(&old.pane_id)
            .unwrap()
            .tab_id
            .clone();
        h.ledger
            .finish_task(old.id, "done", None, None, "skipped (scheduled)")
            .unwrap();
        h.tick(at(9, 5));
        assert_eq!(
            h.job_cooks().len(),
            1,
            "the done cook stays readable until the next run"
        );
        h.tick(at(9, 0) + Duration::days(1));
        let cooks = h.job_cooks();
        assert_eq!(cooks.len(), 1, "{cooks:?}");
        assert_ne!(cooks[0].id, old.id);
        assert!(h.ledger.agent(old.id).unwrap().unwrap().closed_at.is_some());
        let ev = h.ledger.events_of_kind("cook_replaced").unwrap();
        assert!(
            ev.len() == 1 && ev[0].contains(&format!("\"agent\":{}", old.id)),
            "{ev:?}"
        );
        assert!(
            h.api.calls().contains(&format!("close_tab {old_tab}")),
            "{:#?}",
            h.api.calls()
        );
    }

    #[test]
    fn another_jobs_done_cook_stays_open() {
        let later = WRAP
            .replace("daily-wrap", "late-wrap")
            .replace("0 9", "0 10");
        let mut h = H::with(&format!("{WRAP}{later}"), 5, "");
        start_daily(&mut h);
        let wrap = h.job_cooks()[0].id;
        h.ledger
            .finish_task(wrap, "done", None, None, "skipped (scheduled)")
            .unwrap();
        h.tick(at(10, 0));
        assert_eq!(h.job_cooks().len(), 2, "{:?}", h.job_cooks());
        assert_eq!(h.api.count("close_tab"), 0);
    }

    const SOUS_LADDER: &str = "ladder = { 1 = \"sous\", 2 = \"escalate\" }\n";

    impl H {
        fn sous_prompts(&self) -> Vec<String> {
            self.api
                .calls()
                .into_iter()
                .filter(|c| c.starts_with("agent_prompt ps "))
                .collect()
        }

        fn assigned(&self) -> usize {
            self.ledger.events_of_kind("assigned").unwrap().len()
        }
    }

    #[test]
    fn sous_step_hands_bad_checks_to_the_sous() {
        let mut h = H::new(&format!("{SERVER}{SOUS_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        assert!(h.state("server", "disk").unwrap().handed_at.is_some());
        assert!(h.ledger.has_assignment("t", "fix-server", "human").unwrap());
        let p = h.sous_prompts();
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].contains("fix-server")
                && p[0].contains("disk")
                && p[0].contains("only once the fix is live"),
            "{}",
            p[0]
        );
        assert!(h.check_questions().is_empty(), "nothing on the pass");
        let ev = h.ledger.events_of_kind("assigned").unwrap();
        assert!(ev[0].contains("\"source\":\"ladder\""), "{ev:?}");
    }

    #[test]
    fn escalate_and_sous_in_one_run_keep_the_question_on_every_check() {
        // disk reaches its 2nd FAIL (escalate) while cpu has its 1st (sous): the hand-off
        // must not write back the copy it read before the escalation set `question_id`.
        let mut h = H::new(&format!("{SERVER}{SOUS_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &[env("disk", "FAIL"), env("cpu", "FAIL")].join("\n"),
        );
        let (disk, cpu) = (
            h.state("server", "disk").unwrap(),
            h.state("server", "cpu").unwrap(),
        );
        assert!(disk.question_id.is_some(), "{disk:?}");
        assert_eq!(
            cpu.question_id, disk.question_id,
            "cpu joined the escalation: {cpu:?}"
        );
        assert!(
            cpu.handed_at.is_some(),
            "and was handed to the sous: {cpu:?}"
        );
    }

    #[test]
    fn sous_step_retries_the_prompt_until_the_sous_takes_it() {
        // Found in the lab: the sous was blocked on a dialog, the prompt failed, nothing retried.
        let mut h = H::new(&format!("{SERVER}{SOUS_LADDER}"));
        h.sous();
        h.api.fail.borrow_mut().insert("agent_prompt");
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        let s = h.state("server", "disk").unwrap();
        assert!(s.handed_at.is_some() && s.told_at.is_none(), "{s:?}");
        let tries = h.sous_prompts().len();
        h.api.fail.borrow_mut().clear();
        h.tick(h.fifteen(0) + Duration::minutes(2));
        assert_eq!(
            h.sous_prompts().len(),
            tries + 1,
            "the retry reached the sous"
        );
        assert!(h.state("server", "disk").unwrap().told_at.is_some());
        h.tick(h.fifteen(0) + Duration::minutes(3));
        assert_eq!(h.sous_prompts().len(), tries + 1, "told once");
        assert_eq!(h.assigned(), 1);
    }

    #[test]
    fn sous_step_in_plan_mode_adds_a_plan_assignment() {
        let mut h = H::with(
            &format!("{SERVER}{SOUS_LADDER}"),
            3,
            "[defaults]\nautonomy = \"plan\"",
        );
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        assert!(h.ledger.has_assignment("t", "fix-server", "plan").unwrap());
        assert!(!h.ledger.has_assignment("t", "fix-server", "human").unwrap());
    }

    #[test]
    fn sous_step_in_auto_mode_adds_no_assignment() {
        let mut h = H::with(
            &format!("{SERVER}{SOUS_LADDER}"),
            3,
            "[defaults]\nautonomy = \"auto\"",
        );
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        assert_eq!(h.assigned(), 0);
        assert_eq!(h.sous_prompts().len(), 1);
    }

    #[test]
    fn sous_step_hands_once_and_a_new_check_joins() {
        let mut h = H::new(&format!(
            "{SERVER}ladder = {{ 1 = \"sous\", 3 = \"escalate\" }}\n"
        ));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &format!("{}\n{}", env("disk", "FAIL"), env("cpu", "FAIL")),
        );
        let p = h.sous_prompts();
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p[1].contains("cpu") && !p[1].contains("disk"),
            "only the new check: {}",
            p[1]
        );
        assert_eq!(h.assigned(), 1, "the pending assignment stays one");
    }

    #[test]
    fn sous_step_keeps_an_existing_assignment() {
        let mut h = H::new(&format!("{SERVER}{SOUS_LADDER}"));
        h.sous();
        h.ledger.add_assignment("t", "fix-server", "human").unwrap();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        assert_eq!(h.assigned(), 0);
        assert_eq!(h.sous_prompts().len(), 1);
    }

    #[test]
    fn sous_step_without_a_sous_notifies() {
        let mut h = H::new(&format!("{SERVER}{SOUS_LADDER}"));
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        assert_eq!(h.assigned(), 0);
        assert!(
            h.notes().iter().any(|n| n.contains("no sous")),
            "{:?}",
            h.notes()
        );
        assert!(h.state("server", "disk").unwrap().handed_at.is_none());
    }

    #[test]
    fn verify_run_does_not_hand_again() {
        let mut h = H::new(&format!(
            "{SERVER}ladder = {{ 1 = \"create_task\", 2 = \"sous\" }}\n"
        ));
        h.sous();
        h.fix_cook_ends("done");
        let v = h.last().run_id;
        h.procs.finish(v, Exit::Code(0), &env("disk", "FAIL"));
        h.tick(h.fifteen(0) + Duration::minutes(6));
        assert!(
            h.sous_prompts().iter().all(|p| !p.contains("fix-server")),
            "{:?}",
            h.sous_prompts()
        );
        assert!(
            h.check_questions()
                .iter()
                .any(|q| q.text.contains("fix did not hold"))
        );
    }

    impl H {
        /// A hand-hired cook of tenant `t` working on `task`, which then ends with `status`.
        fn hand_cook_ends(&self, pane: &str, task: &str, status: &str) -> i64 {
            self.api.add_pane(pane, "w1", AgentStatus::Idle);
            let id = self
                .ledger
                .register_agent(NewAgent {
                    tenant: Some("t".into()),
                    role: Some(Role::Cook),
                    pane_id: pane.into(),
                    name: "fixer".into(),
                    ..Default::default()
                })
                .unwrap();
            self.ledger.create_task("t", task, "fix it", id).unwrap();
            self.ledger
                .finish_task(id, status, None, None, "—")
                .unwrap();
            id
        }

        fn verify_events(&self) -> Vec<String> {
            self.ledger.events_of_kind("verify_requested").unwrap()
        }
    }

    #[test]
    fn fix_cook_done_requests_a_verify_run() {
        let mut h = H::new(&format!("{SERVER}{SOUS_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.hand_cook_ends("pc", "fix-server", "done");
        h.tick(h.fifteen(0) + Duration::minutes(5));
        let ev = h.verify_events();
        assert!(
            ev.len() == 1 && ev[0].contains("\"task\":\"fix-server\""),
            "{ev:?}"
        );
        assert_eq!(
            h.verify_runs("server").len(),
            1,
            "the job's command runs now"
        );
        h.tick(h.fifteen(0) + Duration::minutes(7));
        assert_eq!(h.verify_events().len(), 1, "once per finished task");
    }

    #[test]
    fn fix_cook_failed_does_not_verify() {
        let mut h = H::new(&format!("{SERVER}{SOUS_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        h.hand_cook_ends("pc", "fix-server", "failed");
        h.tick(h.fifteen(0) + Duration::minutes(5));
        assert!(h.verify_events().is_empty());
        assert!(
            h.ledger.fix_tasks_ended().unwrap().is_empty(),
            "marked: it never fires later"
        );
    }

    #[test]
    fn fix_task_of_unknown_job_or_recovered_job_does_not_verify() {
        let mut h = H::new(&format!("{SERVER}{SOUS_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "PASS"));
        h.hand_cook_ends("pc", "fix-server", "done");
        h.hand_cook_ends("pd", "fix-nope", "done");
        h.tick(h.fifteen(0) + Duration::minutes(5));
        assert!(h.verify_events().is_empty());
        assert!(h.ledger.fix_tasks_ended().unwrap().is_empty());
    }

    const FIX: &str = "ladder = { 1 = \"create_task\", 2 = \"escalate\" }\n";

    impl H {
        /// A failing run hires the fix cook; the cook ends with `status`; the next tick (before
        /// the job is due again) handles the end. Returns the cook.
        fn fix_cook_ends(&mut self, status: &str) -> i64 {
            self.cycle(self.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
            let cook = self.job_cooks()[0].id;
            self.ledger
                .finish_task(cook, status, None, None, "—")
                .unwrap();
            self.tick(self.fifteen(0) + Duration::minutes(5));
            cook
        }

        fn verify_runs(&self, job: &str) -> Vec<RunRow> {
            self.ledger
                .runs("t", job, 50)
                .unwrap()
                .into_iter()
                .filter(|r| r.verify)
                .collect()
        }
    }

    #[test]
    fn done_fix_cook_starts_a_verify_run_at_once() {
        let mut h = H::new(&format!("{SERVER}{FIX}"));
        h.sous();
        h.fix_cook_ends("done");
        let v = h.verify_runs("server");
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!((v[0].purpose, v[0].phase), (Purpose::Script, Phase::Script));
        assert_eq!(
            h.last().run_id,
            v[0].id,
            "the job's own command runs now, not at 09:15"
        );
        assert_eq!(h.investigations()[0].verdict, Some(Verdict::Pass));
    }

    #[test]
    fn failed_fix_cook_starts_no_verify_run() {
        let mut h = H::new(&format!("{SERVER}{FIX}"));
        h.fix_cook_ends("failed");
        assert!(h.verify_runs("server").is_empty());
    }

    #[test]
    fn verify_pass_recovers() {
        let mut h = H::new(&format!("{SERVER}{FIX}"));
        h.sous();
        h.fix_cook_ends("done");
        let v = h.last().run_id;
        h.procs.finish(v, Exit::Code(0), &env("disk", "PASS"));
        h.tick(h.fifteen(0) + Duration::minutes(6));
        assert_eq!(h.state("server", "disk").unwrap().streak, 0);
        assert!(
            h.notes().iter().any(|n| n.contains("recovered")),
            "{:?}",
            h.notes()
        );
        assert!(h.check_questions().is_empty());
        assert_eq!(
            h.ledger.run(v).unwrap().unwrap().verdict,
            Some(Verdict::Pass)
        );
    }

    #[test]
    fn verify_fail_asks_the_human_and_hires_no_one() {
        let mut h = H::new(&format!("{SERVER}{FIX}"));
        h.sous();
        let cook = h.fix_cook_ends("done");
        let v = h.last().run_id;
        h.procs.finish(v, Exit::Code(0), &env("disk", "FAIL"));
        h.tick(h.fifteen(0) + Duration::minutes(6));
        let qs = h.check_questions();
        assert_eq!(
            qs.len(),
            1,
            "one question, not an escalation besides it: {qs:?}"
        );
        assert!(
            qs[0].text.contains("fix did not hold") && qs[0].text.contains("disk is FAIL"),
            "{}",
            qs[0].text
        );
        assert_eq!(
            qs[0].options,
            crate::inspector::answer::options(crate::lang::Lang::En, "t")
        );
        let s = h.state("server", "disk").unwrap();
        assert_eq!((s.streak, s.question_id), (2, Some(qs[0].id)));
        assert_eq!(h.investigations().len(), 1, "no second fix cook");
        assert!(
            h.job_cooks().iter().all(|a| a.id == cook),
            "{:?}",
            h.job_cooks()
        );
        assert!(h.verify_runs("server").len() == 1, "no verify of a verify");
    }

    #[test]
    fn verify_without_the_bad_check_recovers_it_as_gone() {
        // Found live: the fix cook dropped a site from the smoke script; the verify run no
        // longer reported its check, which stayed FAIL and made "fix did not hold".
        let mut h = H::new(&format!("{SERVER}{FIX}"));
        h.sous();
        h.fix_cook_ends("done");
        let v = h.last().run_id;
        h.procs.finish(v, Exit::Code(0), &env("cpu", "PASS"));
        h.tick(h.fifteen(0) + Duration::minutes(6));
        assert!(
            h.state("server", "disk").is_none(),
            "a check the job no longer reports is gone"
        );
        assert!(h.check_questions().is_empty(), "{:?}", h.check_questions());
        assert!(
            !h.ledger
                .events_of_kind("fix_failed")
                .unwrap()
                .iter()
                .any(|_| true)
        );
        assert_eq!(h.ledger.events_of_kind("check_gone").unwrap().len(), 1);
    }

    #[test]
    fn a_check_left_out_of_a_clean_run_is_gone_and_its_escalation_closed() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"escalate\" }}\n"));
        h.sous();
        h.cycle(
            h.fifteen(0),
            Exit::Code(0),
            &[env("a", "FAIL"), env("b", "FAIL"), env("c", "PASS")].join("\n"),
        );
        let q = h.check_questions()[0].id;
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &[env("b", "FAIL"), env("c", "PASS")].join("\n"),
        );
        assert!(h.state("server", "a").is_none());
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Open,
            "b still points at it"
        );
        h.cycle(h.fifteen(2), Exit::Code(0), &env("c", "PASS"));
        assert!(h.state("server", "b").is_none());
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Closed
        );
        assert!(h.state("server", "c").is_some());
    }

    #[test]
    fn a_bad_check_reported_na_by_a_clean_run_is_gone() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"escalate\" }}\n"));
        h.sous();
        h.cycle(
            h.fifteen(0),
            Exit::Code(0),
            &[env("bfi", "FAIL"), env("c", "PASS")].join("\n"),
        );
        let q = h.check_questions()[0].id;
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &[env("bfi", "N/A"), env("c", "PASS")].join("\n"),
        );
        assert!(
            h.state("server", "bfi").is_none(),
            "N/A: the check does not apply, its FAIL goes"
        );
        assert_eq!(
            h.ledger.question(q).unwrap().unwrap().status,
            QStatus::Closed
        );
        let gone = h.ledger.events_of_kind("check_gone").unwrap().len();
        h.cycle(
            h.fifteen(2),
            Exit::Code(0),
            &[env("bfi", "N/A"), env("c", "PASS")].join("\n"),
        );
        assert_eq!(
            h.ledger.events_of_kind("check_gone").unwrap().len(),
            gone,
            "a clean N/A is not gone again"
        );
    }

    #[test]
    fn a_failed_run_or_an_expected_check_is_not_gone() {
        let mut h = H::new(&format!("{SERVER}expects = [\"e\"]\n"));
        h.cycle(
            h.fifteen(0),
            Exit::Code(0),
            &[env("a", "FAIL"), env("e", "PASS")].join("\n"),
        );
        h.cycle(h.fifteen(1), Exit::Code(0), "");
        assert!(
            h.state("server", "a").is_some(),
            "no envelopes: a run failure, not a report"
        );
        h.cycle(h.fifteen(2), Exit::Code(0), &env("b", "PASS"));
        assert!(h.state("server", "a").is_none());
        assert_eq!(
            h.state("server", "e").unwrap().verdict,
            Verdict::Unknown,
            "expected: missing, not gone"
        );
    }

    #[test]
    fn checkup_cook_done_on_a_bad_run_verifies_without_waking_a_cook() {
        let mut h = H::new(CHECKUP);
        h.sous();
        start_daily(&mut h);
        let run = h.last().run_id;
        h.procs
            .finish(run, Exit::Code(0), &env("awin.orders", "FAIL"));
        h.tick(at(9, 1));
        let cook = h.ledger.run(run).unwrap().unwrap().agent_id.unwrap();
        h.ledger
            .finish_task(cook, "done", None, None, "skipped (scheduled)")
            .unwrap();
        h.tick(at(9, 30));
        let v = h.verify_runs("daily-checkup");
        assert_eq!(v.len(), 1, "{v:?}");
        h.procs
            .finish(v[0].id, Exit::Code(0), &env("awin.orders", "FAIL"));
        h.tick(at(9, 31));
        let v = h.ledger.run(v[0].id).unwrap().unwrap();
        assert_eq!(
            (v.phase, v.agent_id),
            (Phase::Done, None),
            "a verify run wakes no cook"
        );
        assert!(
            h.check_questions()
                .iter()
                .any(|q| q.text.contains("fix did not hold")),
            "{:?}",
            h.check_questions()
        );
    }

    #[test]
    fn create_task_without_slot_is_queued_not_dropped() {
        let mut h = H::with(
            &format!("{SERVER}ladder = {{ 1 = \"create_task\" }}\n"),
            0,
            "",
        );
        h.cycle(at(9, 0), Exit::Code(0), &env("disk", "FAIL"));
        let inv = h.ledger.runs_in(Phase::Queued).unwrap();
        assert_eq!(inv.len(), 1);
        assert_eq!(
            (inv[0].purpose, inv[0].check.as_deref()),
            (Purpose::Investigate, Some("disk"))
        );
        h.write_home(1, "");
        h.tick(at(9, 5));
        assert_eq!(h.job_cooks().len(), 1);
        assert_eq!(
            h.state("server", "disk").unwrap().cook_id,
            Some(h.job_cooks()[0].id)
        );
    }

    #[test]
    fn queued_run_fails_after_a_day() {
        let mut h = H::with(WRAP, 0, "");
        start_daily(&mut h);
        let r = h.ledger.runs("t", "daily-wrap", 1).unwrap().remove(0);
        h.tick(at(9, 1));
        assert_eq!(
            h.ledger.run(r.id).unwrap().unwrap().phase,
            Phase::Queued,
            "still waiting within the day"
        );
        h.ledger.backdate_run_for_test(r.id, 25);
        h.tick(at(9, 2));
        let r = h.ledger.run(r.id).unwrap().unwrap();
        assert_eq!((r.phase, r.verdict), (Phase::Done, Some(Verdict::Fail)));
        assert_eq!(h.state("daily-wrap", "daily-wrap!run").unwrap().streak, 1);
    }

    #[test]
    fn failed_scheduled_cook_counts_as_job_fail() {
        let mut h = H::new(WRAP);
        start_daily(&mut h);
        let cook = h.job_cooks()[0].id;
        h.ledger
            .finish_task(cook, "failed", None, None, "skipped (scheduled)")
            .unwrap();
        h.tick(at(9, 5));
        let r = h.ledger.runs("t", "daily-wrap", 1).unwrap().remove(0);
        assert_eq!((r.phase, r.verdict), (Phase::Done, Some(Verdict::Fail)));
        let s = h.state("daily-wrap", "daily-wrap!run").unwrap();
        assert_eq!(s.streak, 1);
        assert!(
            h.notes().iter().any(|n| n.contains("cook failed")),
            "{:?}",
            h.notes()
        );
    }

    // ----- `kitchen done --status canceled`: nothing needed doing -----
    // Found live (nova, 2026-12-07): sentry-sweep's cook triaged its one WARN ok and ended
    // `canceled`, as the cook skill says; the bus read `sentry-sweep!run FAIL: cook canceled`
    // and the ladder handed a fix to the sous.

    /// A checkup run whose cook was woken by `envs` and ended `status`.
    fn checkup_cook_ends(h: &mut H, envs: &str, ok_warns: &[&str], status: &str) -> i64 {
        start_daily(h);
        let run = h.last().run_id;
        h.procs.finish(run, Exit::Code(0), envs);
        h.tick(at(9, 1));
        let cook = h.job_cooks()[0].id;
        for c in ok_warns {
            crate::inspector::triage::decide(
                &h.ledger,
                "t",
                "daily-checkup",
                c,
                true,
                &format!("cook #{cook}"),
                "noise",
            )
            .unwrap();
        }
        h.ledger.finish_task(cook, status, None, None, "—").unwrap();
        h.tick(at(9, 5));
        run
    }

    #[test]
    fn canceled_with_every_warn_ok_is_a_clean_run() {
        let mut h = H::new(CHECKUP);
        h.sous();
        let run = checkup_cook_ends(
            &mut h,
            &format!("{}\n{}", env("ads", "WARN"), env("orders", "PASS")),
            &["ads"],
            "canceled",
        );
        let r = h.ledger.run(run).unwrap().unwrap();
        assert_eq!(
            (r.phase, r.verdict),
            (Phase::Done, Some(Verdict::Pass)),
            "{r:?}"
        );
        assert!(
            h.state("daily-checkup", "daily-checkup!run")
                .is_none_or(|s| s.streak == 0)
        );
        assert!(
            !h.notes().iter().any(|n| n.contains("canceled")),
            "{:?}",
            h.notes()
        );
    }

    #[test]
    fn canceled_with_a_check_still_failing_stays_bad_and_says_why() {
        let mut h = H::new(CHECKUP);
        h.sous();
        let run = checkup_cook_ends(
            &mut h,
            &format!("{}\n{}", env("ads", "WARN"), env("orders", "FAIL")),
            &["ads"],
            "canceled",
        );
        let r = h.ledger.run(run).unwrap().unwrap();
        assert_eq!(r.verdict, Some(Verdict::Fail));
        assert!(
            r.reason
                .as_deref()
                .unwrap_or_default()
                .contains("orders FAIL"),
            "{r:?}"
        );
        assert_eq!(
            h.state("daily-checkup", "daily-checkup!run")
                .unwrap()
                .streak,
            1
        );
    }

    #[test]
    fn canceled_with_a_warn_left_untriaged_stays_bad() {
        let mut h = H::new(CHECKUP);
        h.sous();
        let run = checkup_cook_ends(&mut h, &env("ads", "WARN"), &[], "canceled");
        let r = h.ledger.run(run).unwrap().unwrap();
        assert_eq!(r.verdict, Some(Verdict::Fail));
        assert!(
            r.reason
                .as_deref()
                .unwrap_or_default()
                .contains("ads WARN not triaged"),
            "{r:?}"
        );
    }

    /// A routine (no command): `canceled` is a clean run and recovers an earlier FAIL.
    #[test]
    fn a_canceled_routine_recovers_an_earlier_fail() {
        let mut h = H::new(WRAP);
        start_daily(&mut h);
        let cook = h.job_cooks()[0].id;
        h.ledger
            .finish_task(cook, "failed", None, None, "—")
            .unwrap();
        h.tick(at(9, 5));
        assert_eq!(h.state("daily-wrap", "daily-wrap!run").unwrap().streak, 1);
        let next = Local.with_ymd_and_hms(2026, 11, 24, 9, 0, 0).unwrap();
        h.tick(next);
        let cook = h
            .job_cooks()
            .into_iter()
            .find(|a| a.id != cook)
            .expect("the next run's cook")
            .id;
        h.ledger
            .finish_task(cook, "canceled", None, None, "—")
            .unwrap();
        h.tick(next + Duration::minutes(5));
        assert_eq!(h.state("daily-wrap", "daily-wrap!run").unwrap().streak, 0);
        let r = h.ledger.runs("t", "daily-wrap", 1).unwrap().remove(0);
        assert_eq!(r.verdict, Some(Verdict::Pass), "{r:?}");
    }

    #[test]
    fn cook_closed_without_done_is_a_fail() {
        let mut h = H::new(WRAP);
        start_daily(&mut h);
        let cook = h.job_cooks()[0].id;
        h.ledger.close_agent(cook, "pane_closed").unwrap();
        h.tick(at(9, 5));
        let r = h.ledger.runs("t", "daily-wrap", 1).unwrap().remove(0);
        assert_eq!(r.verdict, Some(Verdict::Fail));
    }

    #[test]
    fn restart_fails_interrupted_runs() {
        let mut h = H::new(SERVER);
        h.tick(at(9, 0));
        let id = h.last().run_id;
        // A new bus: the old process is gone with the old bus.
        h.insp = Inspector::new(
            h.dir.path().join("home"),
            h.dir.path().join("state"),
            Box::new(FakeProcs::default()),
            PathBuf::from("kitchen-exe"),
            &h.ledger,
        );
        h.tick(at(9, 1));
        let r = h.ledger.run(id).unwrap().unwrap();
        assert_eq!(
            (r.phase, r.verdict, r.reason.as_deref()),
            (Phase::Done, Some(Verdict::Unknown), Some("bus restarted"))
        );
        assert_eq!(h.state("server", "server!run").unwrap().streak, 1);
    }

    #[test]
    fn restart_in_maintenance_runs_no_reactions() {
        let mut h = H::new(SERVER);
        h.tick(at(9, 0));
        let id = h.last().run_id;
        crate::maintenance::set(&h.dir.path().join("state")).unwrap();
        h.insp = Inspector::new(
            h.dir.path().join("home"),
            h.dir.path().join("state"),
            Box::new(FakeProcs::default()),
            PathBuf::from("kitchen-exe"),
            &h.ledger,
        );
        h.tick(at(9, 1));
        let r = h.ledger.run(id).unwrap().unwrap();
        assert_eq!(
            (r.phase, r.verdict, r.reason.as_deref()),
            (Phase::Done, Some(Verdict::Unknown), Some("maintenance"))
        );
        assert!(
            h.state("server", "server!run")
                .is_none_or(|s| s.streak == 0)
        );
    }

    #[test]
    fn hires_per_tick_are_capped() {
        let three = ["a", "b", "c"]
            .map(|id| format!("[[job]]\nid = \"{id}\"\nprompt = \"p\"\nschedule = \"every 1h\"\n"))
            .join("");
        let mut h = H::with(&three, 5, "");
        h.tick(at(9, 0));
        assert_eq!(h.job_cooks().len(), 2);
        assert_eq!(h.ledger.runs_in(Phase::Queued).unwrap().len(), 1);
        h.tick(at(9, 1));
        assert_eq!(h.job_cooks().len(), 3);
    }

    // ----- incident keys (spec 2026-12-05-kitchen-incident-keys) -----

    const ACME_LADDER: &str = "ladder = { 1 = \"escalate\", 2 = \"escalate\", 3 = \"page_me\" }\n";

    fn kenv(check: &str, verdict: &str, keys: &[&str]) -> String {
        format!(
            r#"{{"check":"{check}","verdict":"{verdict}","message":"{check} is {verdict}","keys":{}}}"#,
            serde_json::to_string(keys).unwrap()
        )
    }

    impl H {
        /// What `a` / `kitchen jobs ack` does: ack the check and answer its open question.
        fn ack(&self, check: &str) {
            let q = self.state("server", check).unwrap().question_id;
            self.ledger.ack_check("t", "server", check).unwrap();
            if let Some(q) = q {
                self.ledger.mark_answered(q, "ack").unwrap();
            }
        }
    }

    #[test]
    fn an_acked_check_with_a_new_key_goes_back_on_the_pass() {
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &kenv("disk", "FAIL", &["A"]));
        let q1 = h.check_questions()[0].id;
        h.ack("disk");
        h.cycle(h.fifteen(1), Exit::Code(0), &kenv("disk", "FAIL", &["A"]));
        assert!(h.check_questions().is_empty(), "nothing new: silent");
        let notes = h.notes().len();
        let run = h.cycle(
            h.fifteen(2),
            Exit::Code(0),
            &kenv("disk", "FAIL", &["A", "B"]),
        );
        let qs = h.check_questions();
        assert_eq!(qs.len(), 1, "{qs:?}");
        assert_ne!(qs[0].id, q1);
        let s = h.state("server", "disk").unwrap();
        assert_eq!(
            (s.streak, s.acked_at, s.question_id),
            (1, None, Some(qs[0].id))
        );
        assert!(
            !h.notes()[notes..].iter().any(|n| n.contains("recovered")),
            "{:?}",
            h.notes()
        );
        let ev = h.ledger.events_of_kind("new_incident").unwrap();
        assert_eq!(ev.len(), 1);
        assert!(
            ev[0].contains(r#""keys":["B"]"#) && ev[0].contains(&format!(r#""run":{run}"#)),
            "{}",
            ev[0]
        );
        assert_eq!(
            h.ledger.new_keys(run).unwrap(),
            vec![("disk".to_string(), vec!["B".to_string()])]
        );
        let r = h.ledger.results(run).unwrap();
        assert_eq!(
            r[0].2.as_deref(),
            Some("escalate"),
            "the run's reaction is the ladder's step"
        );
    }

    #[test]
    fn a_new_incident_never_reuses_a_question_left_open() {
        // Codex #1: an ack that left its question open (`ack_check` alone, or a "fix did not
        // hold" question opened after the ack) must not take the new incident's escalation.
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &kenv("disk", "FAIL", &["A"]));
        let q1 = h.check_questions()[0].id;
        h.ledger.ack_check("t", "server", "disk").unwrap();
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &kenv("disk", "FAIL", &["A", "B"]),
        );
        let qs = h.check_questions();
        assert_eq!(qs.len(), 1, "{qs:?}");
        assert_ne!(qs[0].id, q1);
        assert!(
            qs[0].text.contains("1 time(s)"),
            "the new incident's text: {}",
            qs[0].text
        );
        assert_eq!(
            h.ledger.close_reason(q1).unwrap().as_deref(),
            Some("new incident")
        );
    }

    #[test]
    fn a_new_incident_keeps_a_question_another_check_shares() {
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        h.sous();
        h.cycle(
            h.fifteen(0),
            Exit::Code(0),
            &[kenv("disk", "FAIL", &["A"]), env("cpu", "FAIL")].join("\n"),
        );
        let q1 = h.check_questions()[0].id;
        h.ledger.ack_check("t", "server", "disk").unwrap();
        let mut cpu = h.state("server", "cpu").unwrap();
        cpu.acked_at = None; // cpu still on the question, not acked
        h.ledger.put_check_state(&cpu).unwrap();
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &[kenv("disk", "FAIL", &["A", "B"]), env("cpu", "FAIL")].join("\n"),
        );
        assert!(
            h.ledger.question(q1).unwrap().unwrap().status.is_open(),
            "cpu still needs it"
        );
        assert_eq!(h.state("server", "cpu").unwrap().question_id, Some(q1));
    }

    #[test]
    fn run_failure_during_a_keyed_incident_keeps_keys_and_ack() {
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &kenv("disk", "FAIL", &["A"]));
        h.ack("disk");
        h.cycle(h.fifteen(1), Exit::Code(2), "");
        let s = h.state("server", "disk").unwrap();
        assert_eq!(s.keys, Some(vec!["A".to_string()]));
        assert!(s.acked_at.is_some());
    }

    #[test]
    fn a_new_incident_closes_the_old_report_question() {
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        let sous = h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &kenv("disk", "FAIL", &["A"]));
        let r = h
            .ledger
            .open_check_question(
                "t",
                sous,
                "t/server/disk report",
                "sous: x",
                &["Ack".into()],
            )
            .unwrap();
        let mut s = h.state("server", "disk").unwrap();
        s.report_qid = Some(r);
        h.ledger.put_check_state(&s).unwrap();
        h.ack("disk");
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &kenv("disk", "FAIL", &["A", "B"]),
        );
        assert_eq!(
            h.ledger.question(r).unwrap().unwrap().status,
            QStatus::Closed
        );
        assert_eq!(
            h.ledger.close_reason(r).unwrap().as_deref(),
            Some("new incident")
        );
    }

    #[test]
    fn a_new_key_on_a_verify_run_gets_its_ladder() {
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        h.sous();
        h.cycle(
            h.fifteen(0),
            Exit::Code(0),
            &[kenv("disk", "FAIL", &["A"]), env("cpu", "FAIL")].join("\n"),
        );
        h.ack("disk");
        h.ledger.request_verify("t", "server").unwrap();
        let v = h.cycle(
            h.fifteen(0) + Duration::minutes(5),
            Exit::Code(0),
            &[kenv("disk", "FAIL", &["A", "B"]), env("cpu", "FAIL")].join("\n"),
        );
        assert!(h.ledger.run(v).unwrap().unwrap().verify);
        let (disk, cpu) = (
            h.state("server", "disk").unwrap(),
            h.state("server", "cpu").unwrap(),
        );
        let qs = h.check_questions();
        assert_eq!(qs.len(), 2, "{qs:?}");
        let held = qs
            .iter()
            .find(|q| q.text.contains("fix did not hold"))
            .expect("cpu's fix did not hold");
        assert!(!held.text.contains("disk"), "{}", held.text);
        assert_eq!(cpu.question_id, Some(held.id));
        assert!(
            disk.question_id.is_some_and(|q| q != held.id),
            "disk escalates anew: {disk:?}"
        );
        assert_eq!((disk.streak, disk.acked_at), (1, None));
    }

    #[test]
    fn on_a_verify_run_a_held_check_fires_nothing_for_a_renewed_one() {
        // Codex #6: cpu reaches create_task on the verify run while disk starts anew; the
        // verify rule still holds cpu's step, and disk's step is only a notify.
        let mut h = H::new(&format!(
            "{SERVER}ladder = {{ 1 = \"notify\", 2 = \"create_task\" }}\n"
        ));
        h.sous();
        h.cycle(
            h.fifteen(0),
            Exit::Code(0),
            &[kenv("disk", "FAIL", &["A"]), env("cpu", "FAIL")].join("\n"),
        );
        h.ledger.ack_check("t", "server", "disk").unwrap();
        h.ledger.request_verify("t", "server").unwrap();
        h.cycle(
            h.fifteen(0) + Duration::minutes(5),
            Exit::Code(0),
            &[kenv("disk", "FAIL", &["A", "B"]), env("cpu", "FAIL")].join("\n"),
        );
        assert!(
            h.investigations().is_empty(),
            "no cook: {:?}",
            h.investigations()
        );
        assert!(
            h.check_questions()
                .iter()
                .any(|q| q.text.contains("fix did not hold") && q.text.contains("cpu"))
        );
    }

    #[test]
    fn a_later_triage_on_a_verify_run_keeps_the_renewed_escalation() {
        // Codex #7: deciding a WARN of the same verify run must not re-judge the renewed check.
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &kenv("disk", "FAIL", &["A"]));
        h.ack("disk");
        h.ledger.request_verify("t", "server").unwrap();
        h.cycle(
            h.fifteen(0) + Duration::minutes(5),
            Exit::Code(0),
            &[kenv("disk", "FAIL", &["A", "B"]), env("cpu", "WARN")].join("\n"),
        );
        let q2 = h
            .state("server", "disk")
            .unwrap()
            .question_id
            .expect("disk escalated anew");
        crate::inspector::triage::decide(&h.ledger, "t", "server", "cpu", true, "sous", "noise")
            .unwrap();
        h.tick(h.fifteen(0) + Duration::minutes(7));
        assert!(h.ledger.question(q2).unwrap().unwrap().status.is_open());
        assert_eq!(h.state("server", "disk").unwrap().question_id, Some(q2));
        assert!(
            !h.check_questions()
                .iter()
                .any(|q| q.text.contains("fix did not hold")),
            "{:?}",
            h.check_questions()
        );
    }

    #[test]
    fn a_triaged_fail_applies_the_warn_keys() {
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &kenv("disk", "FAIL", &["A"]));
        let q1 = h.check_questions()[0].id;
        h.ack("disk");
        let warn_run = h.cycle(h.fifteen(1), Exit::Code(0), &kenv("disk", "WARN", &["B"]));
        let s = h.state("server", "disk").unwrap();
        assert!(s.acked_at.is_some(), "a WARN does not lift the ack at once");
        assert_eq!(s.triage.as_ref().unwrap().keys, Some(vec!["B".to_string()]));
        crate::inspector::triage::decide(&h.ledger, "t", "server", "disk", false, "sous", "real")
            .unwrap();
        h.tick(h.fifteen(1) + Duration::minutes(2));
        let s = h.state("server", "disk").unwrap();
        assert_eq!((s.streak, s.acked_at), (1, None), "{s:?}");
        let qs = h.check_questions();
        assert!(qs.len() == 1 && qs[0].id != q1, "{qs:?}");
        // Codex #11: the WARN run's log shows the new incident.
        assert_eq!(
            h.ledger.new_keys(warn_run).unwrap(),
            vec![("disk".to_string(), vec!["B".to_string()])]
        );
    }

    #[test]
    fn a_check_joining_an_open_escalation_rewrites_its_text() {
        let mut h = H::new(&format!("{SERVER}{ACME_LADDER}"));
        h.sous();
        h.cycle(h.fifteen(0), Exit::Code(0), &env("disk", "FAIL"));
        let q1 = h.check_questions()[0].id;
        let notes = h.notes().len();
        h.cycle(
            h.fifteen(1),
            Exit::Code(0),
            &[env("disk", "FAIL"), env("cpu", "FAIL")].join("\n"),
        );
        let qs = h.check_questions();
        assert_eq!(qs.len(), 1, "{qs:?}");
        assert_eq!(qs[0].id, q1, "cpu joins the open escalation");
        assert!(
            qs[0].text.contains("disk is FAIL") && qs[0].text.contains("cpu is FAIL"),
            "{}",
            qs[0].text
        );
        assert!(
            h.notes()[notes..].iter().any(|n| n.contains("cpu")),
            "the human hears of it: {:?}",
            h.notes()
        );
    }

    #[test]
    fn ignored_keys_reach_the_run_reason() {
        let mut h = H::new(SERVER);
        let long = "k".repeat(201);
        let run = h.cycle(
            h.fifteen(0),
            Exit::Code(0),
            &kenv("disk", "FAIL", &[long.as_str()]),
        );
        let r = h.ledger.run(run).unwrap().unwrap();
        assert!(
            r.reason
                .as_deref()
                .unwrap_or("")
                .contains("keys ignored: disk"),
            "{r:?}"
        );
    }

    #[test]
    fn page_repeats_and_ack_stops_it() {
        let mut h = H::new(&format!("{SERVER}ladder = {{ 1 = \"page_me\" }}\n"));
        h.cycle(at(9, 0), Exit::Code(0), &env("disk", "FAIL"));
        let pages = |h: &H| h.notes().iter().filter(|n| n.contains("‼")).count();
        assert_eq!(pages(&h), 1);
        h.tick(at(9, 5));
        assert_eq!(pages(&h), 1);
        h.tick(at(9, 11));
        assert_eq!(pages(&h), 2);
        h.tick(at(9, 12));
        assert_eq!(pages(&h), 2, "paged_at was recorded");
        h.ledger.ack_check("t", "server", "disk").unwrap();
        h.tick(at(9, 40));
        assert_eq!(pages(&h), 2);
    }

    #[test]
    fn broken_home_config_still_enforces_timeouts() {
        let mut h = H::new(SERVER);
        h.tick(at(9, 0));
        std::fs::write(h.dir.path().join("home").join("kitchen.toml"), "[[tenant").unwrap();
        let polls = h.procs.polls();
        h.tick(at(9, 1));
        assert_eq!(
            h.procs.polls(),
            polls + 1,
            "the runner is polled (deadlines enforced) without a config"
        );
        let id = h.last().run_id;
        h.procs.finish(id, Exit::Timeout, "");
        h.tick(at(9, 2));
        assert_eq!(
            h.ledger.run(id).unwrap().unwrap().verdict,
            Some(Verdict::Unknown),
            "the last good config is used"
        );
    }

    fn chef_job(id: &str) -> String {
        format!("[[job]]\nid = \"{id}\"\nprompt = \"Weekly drift.\"\nschedule = \"every 1h\"\n")
    }

    #[test]
    fn chef_job_is_started_as_a_child_process() {
        let mut h = H::with("", 3, &chef_job("drift"));
        h.tick(at(9, 0));
        let s = h.last();
        assert_eq!(s.purpose, Purpose::Deliver);
        assert_eq!(
            s.argv,
            [
                "kitchen-exe",
                "jobs",
                "deliver",
                "--run",
                &s.run_id.to_string()
            ]
            .map(String::from)
            .to_vec()
        );
        assert_eq!(s.cwd, h.dir.path().join("home"));
        h.procs.finish(s.run_id, Exit::Code(0), "sent to chef");
        h.tick(at(9, 1));
        let r = h.ledger.run(s.run_id).unwrap().unwrap();
        assert_eq!((r.phase, r.verdict), (Phase::Done, Some(Verdict::Pass)));
    }

    #[test]
    fn two_due_chef_jobs_deliver_one_at_a_time() {
        let mut h = H::with("", 3, &format!("{}{}", chef_job("a"), chef_job("b")));
        h.tick(at(9, 0));
        assert_eq!(h.procs.started().len(), 1);
        h.tick(at(9, 0));
        assert_eq!(h.procs.started().len(), 1, "the second waits for the first");
        h.procs.finish(h.last().run_id, Exit::Code(0), "");
        h.tick(at(9, 1));
        let jobs: Vec<String> = h.procs.started().iter().map(|s| s.job.clone()).collect();
        assert_eq!(jobs, ["a", "b"]);
    }

    #[test]
    fn failed_delivery_is_a_chef_job_fail() {
        let mut h = H::with("", 3, &chef_job("drift"));
        h.tick(at(9, 0));
        h.procs.finish(h.last().run_id, Exit::Code(1), "");
        h.tick(at(9, 1));
        let s = h
            .ledger
            .check_state("chef", "drift", "drift!run")
            .unwrap()
            .unwrap();
        assert_eq!((s.streak, s.verdict), (1, Verdict::Fail));
    }

    #[test]
    fn script_start_failure_is_unknown() {
        let mut h = H::new(SERVER);
        h.procs.fail_next_start();
        h.tick(at(9, 0));
        let r = h.ledger.runs("t", "server", 1).unwrap().remove(0);
        assert_eq!((r.phase, r.verdict), (Phase::Done, Some(Verdict::Unknown)));
        assert_eq!(h.state("server", "server!run").unwrap().streak, 1);
    }
}
