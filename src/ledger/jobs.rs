//! Scheduled jobs in the ledger (schema v3): job rows, job files, runs, per-check results and
//! state, and the pass questions that escalate a check.

use chrono::{DateTime, Utc};

use crate::inspector::envelope::Verdict;

/// Where a run is. A run in `Queued`, `Script` or `Agent` keeps its job busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Queued,
    Script,
    Agent,
    Done,
    Skipped,
}

/// What a run (or a process of it) is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// The job's own script (check or checkup).
    Script,
    /// A cook hired by `create_task` to investigate the bad checks of a job.
    Investigate,
    /// A routine's cook.
    Agent,
    /// A chef job: `kitchen jobs deliver` as a child process.
    Deliver,
    /// A runbook command: output only, never a verdict.
    Runbook,
    /// A tenant's subtasks script, run by the subtasks poller's own runner. Never stored.
    Subtasks,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobRow {
    pub tenant: String,
    pub id: String,
    pub kind: String,
    pub schedule: String,
    pub paused: bool,
    pub run_requested: bool,
    pub next_due: Option<DateTime<Utc>>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_verdict: Option<Verdict>,
    /// The pending run request checks a fix (its run is a verification run).
    pub verify_requested: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobFile {
    pub tenant: String,
    pub path: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: i64,
    pub tenant: String,
    pub job: String,
    pub purpose: Purpose,
    pub phase: Phase,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub script_verdict: Option<Verdict>,
    pub verdict: Option<Verdict>,
    pub reason: Option<String>,
    pub path: Option<String>,
    pub agent_id: Option<i64>,
    /// The check an investigation run is about.
    pub check: Option<String>,
    /// A verification run: it checks a fix (`kitchen done` of the job's cook, or
    /// `kitchen jobs verify`).
    pub verify: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheckState {
    pub tenant: String,
    pub job: String,
    pub check: String,
    pub verdict: Verdict,
    pub streak: u32,
    pub warned: bool,
    pub question_id: Option<i64>,
    pub escalated_at: Option<DateTime<Utc>>,
    pub cook_id: Option<i64>,
    pub paged_at: Option<DateTime<Utc>>,
    pub acked_at: Option<DateTime<Utc>>,
    /// When the current streak started.
    pub since: Option<DateTime<Utc>>,
    /// The sous's finding (`kitchen jobs report`): the note, then `\nFix: <fix>` if given.
    pub note: Option<String>,
    pub noted_at: Option<DateTime<Utc>>,
    /// The pass question the report opened.
    pub report_qid: Option<i64>,
    /// When the author handed the escalation to the sous.
    pub handed_at: Option<DateTime<Utc>>,
    /// When the sous got the ladder's hand-off (`sous` step); unset while the prompt has not
    /// reached it, and the bus retries (spec 2026-12-05-kitchen-sous-reaction).
    pub told_at: Option<DateTime<Utc>>,
    /// A WARN waiting for, or carrying, its decision (spec 2026-12-02-kitchen-warn-triage).
    pub triage: Option<Triage>,
    /// The keys seen in this incident (spec 2026-12-05-kitchen-incident-keys), sorted. `None`:
    /// no keyed result yet in this incident; `Some([])`: a known empty set.
    pub keys: Option<Vec<String>>,
}

/// A WARN being triaged: who decides, the pass question after an hour, the decision.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Triage {
    /// The WARN run.
    pub run: i64,
    /// When the WARN came.
    pub since: DateTime<Utc>,
    /// `cook` or `sous`.
    pub to: String,
    #[serde(default)]
    pub qid: Option<i64>,
    #[serde(default)]
    pub decision: Option<TriageDecision>,
    /// The WARN run's keys: a `fail` decision applies them as a FAIL's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TriageDecision {
    /// ok (the run counts as PASS), else fail (the ladder starts).
    pub ok: bool,
    /// `sous`, `cook #15`, `you`, `chef`.
    pub by: String,
    pub why: String,
    pub at: DateTime<Utc>,
    /// The bus applied it to the ladder.
    #[serde(default)]
    pub applied: bool,
}

impl Triage {
    /// Waiting for a decision.
    pub fn waiting(&self) -> bool {
        self.decision.is_none()
    }
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Queued => "queued",
            Phase::Script => "script",
            Phase::Agent => "agent",
            Phase::Done => "done",
            Phase::Skipped => "skipped",
        }
    }

    fn parse(s: &str) -> Phase {
        match s {
            "queued" => Phase::Queued,
            "script" => Phase::Script,
            "agent" => Phase::Agent,
            "skipped" => Phase::Skipped,
            _ => Phase::Done,
        }
    }
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Purpose::Script => "script",
            Purpose::Investigate => "investigate",
            Purpose::Agent => "agent",
            Purpose::Deliver => "deliver",
            Purpose::Runbook => "runbook",
            Purpose::Subtasks => "subtasks",
        }
    }

    fn parse(s: &str) -> Purpose {
        match s {
            "investigate" => Purpose::Investigate,
            "agent" => Purpose::Agent,
            "deliver" => Purpose::Deliver,
            "runbook" => Purpose::Runbook,
            _ => Purpose::Script,
        }
    }
}

impl CheckState {
    /// A check never seen before: green, no streak.
    pub fn new(tenant: &str, job: &str, check: &str) -> CheckState {
        CheckState {
            tenant: tenant.into(),
            job: job.into(),
            check: check.into(),
            verdict: Verdict::Pass,
            streak: 0,
            warned: false,
            question_id: None,
            escalated_at: None,
            cook_id: None,
            paged_at: None,
            acked_at: None,
            since: None,
            note: None,
            noted_at: None,
            report_qid: None,
            handed_at: None,
            told_at: None,
            triage: None,
            keys: None,
        }
    }
}

fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339()
}

fn parse_ts(s: Option<String>) -> Option<DateTime<Utc>> {
    s.and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
        .map(|t| t.with_timezone(&Utc))
}

fn verdict(s: Option<String>) -> Option<Verdict> {
    s.as_deref().and_then(Verdict::parse)
}

const RUN_COLS: &str = "id, tenant, job, purpose, phase, started_at, ended_at, script_verdict, verdict, \
                        reason, path, agent_id, check_id, verify";

fn run_row(r: &rusqlite::Row) -> rusqlite::Result<RunRow> {
    let purpose: String = r.get(3)?;
    let phase: String = r.get(4)?;
    Ok(RunRow {
        id: r.get(0)?,
        tenant: r.get(1)?,
        job: r.get(2)?,
        purpose: Purpose::parse(&purpose),
        phase: Phase::parse(&phase),
        started_at: parse_ts(r.get(5)?).unwrap_or_default(),
        ended_at: parse_ts(r.get(6)?),
        script_verdict: verdict(r.get(7)?),
        verdict: verdict(r.get(8)?),
        reason: r.get(9)?,
        path: r.get(10)?,
        agent_id: r.get(11)?,
        check: r.get(12)?,
        verify: r.get(13)?,
    })
}

const STATE_COLS: &str = "tenant, job, check_id, verdict, streak, warned, question_id, escalated_at, \
                          cook_id, paged_at, acked_at, since, note, noted_at, report_qid, handed_at, triage, told_at, keys";

fn state_row(r: &rusqlite::Row) -> rusqlite::Result<CheckState> {
    Ok(CheckState {
        tenant: r.get(0)?,
        job: r.get(1)?,
        check: r.get(2)?,
        verdict: verdict(r.get(3)?).unwrap_or(Verdict::Pass),
        streak: r.get(4)?,
        warned: r.get(5)?,
        question_id: r.get(6)?,
        escalated_at: parse_ts(r.get(7)?),
        cook_id: r.get(8)?,
        paged_at: parse_ts(r.get(9)?),
        acked_at: parse_ts(r.get(10)?),
        since: parse_ts(r.get(11)?),
        note: r.get(12)?,
        noted_at: parse_ts(r.get(13)?),
        report_qid: r.get(14)?,
        handed_at: parse_ts(r.get(15)?),
        triage: r
            .get::<_, Option<String>>(16)?
            .and_then(|j| serde_json::from_str(&j).ok()),
        told_at: parse_ts(r.get(17)?),
        keys: r
            .get::<_, Option<String>>(18)?
            .and_then(|j| serde_json::from_str(&j).ok()),
    })
}

fn job_row(r: &rusqlite::Row) -> rusqlite::Result<JobRow> {
    Ok(JobRow {
        tenant: r.get(0)?,
        id: r.get(1)?,
        kind: r.get(2)?,
        schedule: r.get(3)?,
        paused: r.get(4)?,
        run_requested: r.get(5)?,
        next_due: parse_ts(r.get(6)?),
        last_run_at: parse_ts(r.get(7)?),
        last_verdict: verdict(r.get(8)?),
        verify_requested: r.get(9)?,
    })
}

fn collect<T>(rows: impl Iterator<Item = rusqlite::Result<T>>) -> anyhow::Result<Vec<T>> {
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

impl super::Ledger {
    // ----- jobs -----

    /// Make the tenant's job rows match its file: insert new jobs, update kinds, drop removed
    /// ones. A changed schedule clears `next_due`, so the new schedule takes effect at once.
    pub fn sync_jobs(&self, tenant: &str, jobs: &[(&str, &str, &str)]) -> anyhow::Result<()> {
        self.immediate(|l| {
            for (id, kind, schedule) in jobs {
                l.conn.execute(
                    "INSERT INTO jobs(tenant, id, kind, schedule) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(tenant, id) DO UPDATE SET
                         kind = excluded.kind,
                         next_due = CASE WHEN jobs.schedule = excluded.schedule THEN jobs.next_due END,
                         schedule = excluded.schedule",
                    params![tenant, id, kind, schedule],
                )?;
            }
            let existing: Vec<String> = {
                let mut st = l.conn.prepare("SELECT id FROM jobs WHERE tenant = ?1")?;
                collect(st.query_map([tenant], |r| r.get(0))?)?
            };
            for id in existing.iter().filter(|id| !jobs.iter().any(|(j, _, _)| j == id)) {
                l.conn.execute("DELETE FROM jobs WHERE tenant = ?1 AND id = ?2", params![tenant, id])?;
            }
            Ok(())
        })
    }

    pub fn jobs(&self, tenant: Option<&str>) -> anyhow::Result<Vec<JobRow>> {
        let mut st = self.conn.prepare(
            "SELECT tenant, id, kind, schedule, paused, run_requested, next_due, last_run_at, last_verdict, verify_requested
             FROM jobs WHERE ?1 IS NULL OR tenant = ?1 ORDER BY tenant, id",
        )?;
        collect(st.query_map([tenant], job_row)?)
    }

    /// Record the tenant's job file and its parse error (`None` when it parsed).
    pub fn set_job_file(
        &self,
        tenant: &str,
        path: &str,
        error: Option<&str>,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO job_files(tenant, path, error, checked_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(tenant) DO UPDATE SET path = excluded.path, error = excluded.error,
                 checked_at = excluded.checked_at",
            params![tenant, path, error, now()],
        )?;
        Ok(())
    }

    pub fn job_files(&self) -> anyhow::Result<Vec<JobFile>> {
        let mut st = self
            .conn
            .prepare("SELECT tenant, path, error FROM job_files ORDER BY tenant")?;
        collect(st.query_map([], |r| {
            Ok(JobFile {
                tenant: r.get(0)?,
                path: r.get(1)?,
                error: r.get(2)?,
            })
        })?)
    }

    /// Drop a tenant's job file row (the tenant left the config).
    pub fn drop_job_file(&self, tenant: &str) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM job_files WHERE tenant = ?1", [tenant])?;
        Ok(())
    }

    pub fn set_next_due(&self, tenant: &str, job: &str, at: DateTime<Utc>) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE jobs SET next_due = ?3 WHERE tenant = ?1 AND id = ?2",
            params![tenant, job, ts(at)],
        )?;
        Ok(())
    }

    /// Pause or resume; false when there is no such job.
    pub fn set_paused(&self, tenant: &str, job: &str, paused: bool) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE jobs SET paused = ?3 WHERE tenant = ?1 AND id = ?2",
            params![tenant, job, paused],
        )? > 0)
    }

    /// Ask the bus to run a job now; false when there is no such job.
    pub fn request_run(&self, tenant: &str, job: &str) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE jobs SET run_requested = 1 WHERE tenant = ?1 AND id = ?2",
            params![tenant, job],
        )? > 0)
    }

    /// Ask the bus to run a job now to check a fix: the run is a verification run. False
    /// when there is no such job.
    pub fn request_verify(&self, tenant: &str, job: &str) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE jobs SET run_requested = 1, verify_requested = 1 WHERE tenant = ?1 AND id = ?2",
            params![tenant, job],
        )? > 0)
    }

    // ----- runs -----

    /// Record a run before anything starts, in one transaction with moving the job's
    /// `next_due` and taking its run request: a crash leaves either both or neither.
    pub fn begin_run(
        &self,
        tenant: &str,
        job: &str,
        purpose: Purpose,
        phase: Phase,
        next_due: Option<DateTime<Utc>>,
        took_request: bool,
    ) -> anyhow::Result<i64> {
        self.immediate(|l| {
            let at = now();
            let ended = (phase == Phase::Skipped).then(|| at.clone());
            l.conn.execute(
                "INSERT INTO check_runs(tenant, job, purpose, phase, started_at, ended_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![tenant, job, purpose.as_str(), phase.as_str(), at, ended],
            )?;
            let id = l.conn.last_insert_rowid();
            if let Some(d) = next_due {
                l.set_next_due(tenant, job, d)?;
            }
            if took_request {
                // A verify request makes this run a verification run.
                l.conn.execute(
                    "UPDATE check_runs SET verify = COALESCE((SELECT verify_requested FROM jobs WHERE tenant = ?2 AND id = ?3), 0)
                     WHERE id = ?1",
                    params![id, tenant, job],
                )?;
                l.conn.execute(
                    "UPDATE jobs SET run_requested = 0, verify_requested = 0 WHERE tenant = ?1 AND id = ?2",
                    params![tenant, job],
                )?;
            }
            Ok(id)
        })
    }

    #[cfg(test)]
    pub(crate) fn backdate_run_for_test(&self, run_id: i64, hours: i64) {
        let t = ts(Utc::now() - chrono::Duration::hours(hours));
        self.conn
            .execute(
                "UPDATE check_runs SET started_at = ?2 WHERE id = ?1",
                params![run_id, t],
            )
            .unwrap();
    }

    pub fn set_run_path(&self, run_id: i64, path: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE check_runs SET path = ?2 WHERE id = ?1",
            params![run_id, path],
        )?;
        Ok(())
    }

    /// Move a run to another phase; `reason` replaces the run's reason (why it waits).
    pub fn set_run_phase(
        &self,
        run_id: i64,
        phase: Phase,
        reason: Option<&str>,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE check_runs SET phase = ?2, reason = ?3 WHERE id = ?1",
            params![run_id, phase.as_str(), reason],
        )?;
        Ok(())
    }

    pub fn set_run_agent(&self, run_id: i64, agent_id: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE check_runs SET agent_id = ?2 WHERE id = ?1",
            params![run_id, agent_id],
        )?;
        Ok(())
    }

    pub fn set_run_check(&self, run_id: i64, check: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE check_runs SET check_id = ?2 WHERE id = ?1",
            params![run_id, check],
        )?;
        Ok(())
    }

    /// A checkup's own verdict, kept while its cook works.
    pub fn set_script_verdict(&self, run_id: i64, v: Verdict) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE check_runs SET script_verdict = ?2 WHERE id = ?1",
            params![run_id, v.as_str()],
        )?;
        Ok(())
    }

    /// End a run. The job's last run and verdict follow, except for investigation runs (a
    /// cook about one check says nothing about the job).
    pub fn finish_run(&self, run_id: i64, v: Verdict, reason: Option<&str>) -> anyhow::Result<()> {
        let at = now();
        self.conn.execute(
            "UPDATE check_runs SET phase = 'done', ended_at = ?2, verdict = ?3, reason = COALESCE(?4, reason)
             WHERE id = ?1",
            params![run_id, at, v.as_str(), reason],
        )?;
        self.conn.execute(
            "UPDATE jobs SET last_run_at = ?2, last_verdict = ?3
             WHERE (tenant, id) = (SELECT tenant, job FROM check_runs WHERE id = ?1 AND purpose != 'investigate')",
            params![run_id, at, v.as_str()],
        )?;
        Ok(())
    }

    pub fn run(&self, run_id: i64) -> anyhow::Result<Option<RunRow>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {RUN_COLS} FROM check_runs WHERE id = ?1"),
                [run_id],
                run_row,
            )
            .optional()?)
    }

    /// A job's runs, newest first.
    pub fn runs(&self, tenant: &str, job: &str, limit: u32) -> anyhow::Result<Vec<RunRow>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {RUN_COLS} FROM check_runs WHERE tenant = ?1 AND job = ?2 ORDER BY id DESC LIMIT ?3"
        ))?;
        collect(st.query_map(params![tenant, job, limit], run_row)?)
    }

    /// Every run in a phase, oldest first.
    pub fn runs_in(&self, phase: Phase) -> anyhow::Result<Vec<RunRow>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {RUN_COLS} FROM check_runs WHERE phase = ?1 ORDER BY id"
        ))?;
        collect(st.query_map([phase.as_str()], run_row)?)
    }

    /// A run of the job is queued, running its script or waiting on its cook (investigation
    /// cooks do not hold the job: it keeps checking).
    pub fn job_busy(&self, tenant: &str, job: &str) -> anyhow::Result<bool> {
        Ok(self.busy_run(tenant, job)?.is_some())
    }

    /// The run that keeps the job busy (see `job_busy`), the oldest if several.
    pub fn busy_run(&self, tenant: &str, job: &str) -> anyhow::Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM check_runs WHERE tenant = ?1 AND job = ?2
                     AND phase IN ('queued', 'script', 'agent') AND purpose != 'investigate' ORDER BY id LIMIT 1",
                params![tenant, job],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// A `create_task` cook of the job is queued or at work: the job gets no second one.
    pub fn investigating(&self, tenant: &str, job: &str) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM check_runs WHERE tenant = ?1 AND job = ?2
                 AND phase IN ('queued', 'agent') AND purpose = 'investigate')",
            params![tenant, job],
            |r| r.get(0),
        )?)
    }

    /// Runs whose process belonged to a previous bus: they end `UNKNOWN` with `reason`.
    pub fn fail_interrupted_runs(&self, reason: &str) -> anyhow::Result<Vec<RunRow>> {
        let runs = self.runs_in(Phase::Script)?;
        for r in &runs {
            self.finish_run(r.id, Verdict::Unknown, Some(reason))?;
        }
        Ok(runs)
    }

    // ----- check results and state -----

    pub fn check_state(
        &self,
        tenant: &str,
        job: &str,
        check: &str,
    ) -> anyhow::Result<Option<CheckState>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {STATE_COLS} FROM check_state WHERE tenant = ?1 AND job = ?2 AND check_id = ?3"),
                params![tenant, job, check],
                state_row,
            )
            .optional()?)
    }

    /// Forget a check (its job no longer reports it). Its past results stay.
    pub fn delete_check_state(&self, tenant: &str, job: &str, check: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "DELETE FROM check_state WHERE tenant = ?1 AND job = ?2 AND check_id = ?3",
            params![tenant, job, check],
        )?;
        Ok(())
    }

    pub fn put_check_state(&self, s: &CheckState) -> anyhow::Result<()> {
        self.conn.execute(
            &format!(
                "INSERT OR REPLACE INTO check_state({STATE_COLS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)"
            ),
            params![
                s.tenant,
                s.job,
                s.check,
                s.verdict.as_str(),
                s.streak,
                s.warned,
                s.question_id,
                s.escalated_at.map(ts),
                s.cook_id,
                s.paged_at.map(ts),
                s.acked_at.map(ts),
                s.since.map(ts),
                s.note,
                s.noted_at.map(ts),
                s.report_qid,
                s.handed_at.map(ts),
                s.triage.as_ref().map(serde_json::to_string).transpose()?,
                s.told_at.map(ts),
                s.keys.as_ref().map(serde_json::to_string).transpose()?
            ],
        )?;
        Ok(())
    }

    /// The check whose triage question is `qid` (a WARN nobody decided within an hour).
    pub fn triage_state(&self, qid: i64) -> anyhow::Result<Option<CheckState>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {STATE_COLS} FROM check_state WHERE json_extract(triage, '$.qid') = ?1"
                ),
                [qid],
                state_row,
            )
            .optional()?)
    }

    /// The checks whose sous report is question `qid` (see `kitchen jobs report`): one, or
    /// several of a job that one finding covers.
    pub fn report_states(&self, qid: i64) -> anyhow::Result<Vec<CheckState>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {STATE_COLS} FROM check_state WHERE report_qid = ?1 ORDER BY check_id"
        ))?;
        collect(st.query_map([qid], state_row)?)
    }

    pub fn check_states(&self, tenant: Option<&str>) -> anyhow::Result<Vec<CheckState>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {STATE_COLS} FROM check_state WHERE ?1 IS NULL OR tenant = ?1 ORDER BY tenant, job, check_id"
        ))?;
        collect(st.query_map([tenant], state_row)?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_result(
        &self,
        run_id: i64,
        tenant: &str,
        job: &str,
        r: &CheckResult,
        streak: u32,
        reaction: Option<&str>,
        new_keys: Option<&[String]>,
    ) -> anyhow::Result<()> {
        let new_keys = new_keys.map(serde_json::to_string).transpose()?;
        self.conn.execute(
            "INSERT INTO check_results(run_id, tenant, job, check_id, verdict, message, accepted, streak, reaction, new_keys)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![run_id, tenant, job, r.check, r.verdict.as_str(), r.message, r.accepted, streak, reaction, new_keys],
        )?;
        Ok(())
    }

    /// A triage decided later started a new incident: mark it on the WARN run's result.
    pub fn set_new_keys(&self, run_id: i64, check: &str, keys: &[String]) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE check_results SET new_keys = ?3 WHERE id =
               (SELECT id FROM check_results WHERE run_id = ?1 AND check_id = ?2 ORDER BY id DESC LIMIT 1)",
            params![run_id, check, serde_json::to_string(keys)?],
        )?;
        Ok(())
    }

    /// The checks of a run that started a new incident after an ack, with the keys that did.
    pub fn new_keys(&self, run_id: i64) -> anyhow::Result<Vec<(String, Vec<String>)>> {
        let mut st = self
            .conn
            .prepare("SELECT check_id, new_keys FROM check_results WHERE run_id = ?1 AND new_keys IS NOT NULL ORDER BY id")?;
        let rows: Vec<(String, String)> =
            collect(st.query_map([run_id], |r| Ok((r.get(0)?, r.get(1)?)))?)?;
        Ok(rows
            .into_iter()
            .map(|(c, k)| (c, serde_json::from_str(&k).unwrap_or_default()))
            .collect())
    }

    /// A run's per-check results with the streak and the reaction fired.
    pub fn results(&self, run_id: i64) -> anyhow::Result<Vec<(CheckResult, u32, Option<String>)>> {
        let mut st = self.conn.prepare(
            "SELECT check_id, verdict, message, accepted, streak, reaction FROM check_results
             WHERE run_id = ?1 ORDER BY id",
        )?;
        collect(st.query_map([run_id], |r| {
            Ok((
                CheckResult {
                    check: r.get(0)?,
                    verdict: verdict(r.get(1)?).unwrap_or(Verdict::Unknown),
                    message: r.get(2)?,
                    accepted: r.get(3)?,
                    keys: None,
                },
                r.get(4)?,
                r.get(5)?,
            ))
        })?)
    }

    /// The `(job, check)` pairs of a tenant with this check id.
    pub fn find_checks(&self, tenant: &str, check: &str) -> anyhow::Result<Vec<(String, String)>> {
        let mut st = self
            .conn
            .prepare("SELECT job, check_id FROM check_state WHERE tenant = ?1 AND check_id = ?2 ORDER BY job")?;
        collect(st.query_map(params![tenant, check], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    /// Stop paging this incident (the check keeps being watched); false when unknown. The
    /// checks sharing the check's escalation (one per bad run of a job) are acked with it.
    pub fn ack_check(&self, tenant: &str, job: &str, check: &str) -> anyhow::Result<bool> {
        let at = now();
        let n = self.conn.execute(
            "UPDATE check_state SET acked_at = ?4 WHERE tenant = ?1 AND job = ?2 AND check_id = ?3",
            params![tenant, job, check, at],
        )?;
        if n > 0 {
            self.conn.execute(
                "UPDATE check_state SET acked_at = ?4 WHERE tenant = ?1 AND job = ?2 AND question_id IS NOT NULL
                   AND question_id = (SELECT question_id FROM check_state WHERE tenant = ?1 AND job = ?2 AND check_id = ?3)",
                params![tenant, job, check, at],
            )?;
        }
        Ok(n > 0)
    }

    // ----- escalations -----

    /// Put a check's escalation on the pass, owned by the human, `agent_id` = the tenant's
    /// sous. Insert-or-get by `check_key` (`<tenant>/<job>/<check>`): one open per check.
    pub fn open_check_question(
        &self,
        tenant: &str,
        sous_id: i64,
        check_key: &str,
        text: &str,
        options: &[String],
    ) -> anyhow::Result<i64> {
        const OPEN: &str = "kind = 'check' AND status IN ('open', 'delivery_failed')";
        // The option after the listed ones takes free text (it goes to the sous).
        let type_option = options.len() as i64 + 1;
        self.conn.execute(
            &format!(
                "INSERT INTO questions(tenant, agent_id, kind, text, options_json, type_option, check_key, asked_at)
                 VALUES (?1, ?2, 'check', ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(check_key) WHERE {OPEN} DO NOTHING"
            ),
            params![tenant, sous_id, text, serde_json::to_string(options)?, type_option, check_key, now()],
        )?;
        Ok(self.conn.query_row(
            &format!("SELECT id FROM questions WHERE check_key = ?1 AND {OPEN}"),
            [check_key],
            |r| r.get(0),
        )?)
    }

    /// Rewrite an open question's text (a check joined its escalation).
    pub fn set_question_text(&self, id: i64, text: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET text = ?2 WHERE id = ?1",
            params![id, text],
        )?;
        Ok(())
    }

    /// The `<tenant>/<job>/<check>` an escalation question is about.
    pub fn check_key(&self, qid: i64) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT check_key FROM questions WHERE id = ?1",
                [qid],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// The latest result of a check, with its streak.
    pub fn last_result(
        &self,
        tenant: &str,
        job: &str,
        check: &str,
    ) -> anyhow::Result<Option<(CheckResult, u32)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT verdict, message, accepted, streak FROM check_results
                 WHERE tenant = ?1 AND job = ?2 AND check_id = ?3 ORDER BY id DESC LIMIT 1",
                params![tenant, job, check],
                |r| {
                    Ok((
                        CheckResult {
                            check: check.to_string(),
                            verdict: verdict(r.get(0)?).unwrap_or(Verdict::Unknown),
                            message: r.get(1)?,
                            accepted: r.get(2)?,
                            keys: None,
                        },
                        r.get(3)?,
                    ))
                },
            )
            .optional()?)
    }

    /// Close a question that no longer needs an answer (a recovered check).
    pub fn close_question(&self, qid: i64, reason: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE questions SET status = 'closed', closed_reason = ?2
             WHERE id = ?1 AND status IN ('open', 'delivery_failed', 'answered')",
            params![qid, reason],
        )?;
        Ok(())
    }

    pub fn set_agent_job(&self, agent_id: i64, job: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET job = ?2 WHERE id = ?1",
            params![agent_id, job],
        )?;
        Ok(())
    }
}

use rusqlite::{OptionalExtension, params};

use super::now;
use crate::inspector::envelope::CheckResult;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::envelope::CheckResult;
    use crate::ledger::{Ledger, NewAgent, NewQuestion, QKind, QStatus, Role};
    use chrono::Duration;

    fn ledger() -> Ledger {
        Ledger::open_memory().unwrap()
    }

    fn state(job: &str, check: &str, streak: u32) -> CheckState {
        CheckState {
            streak,
            verdict: if streak > 0 {
                Verdict::Fail
            } else {
                Verdict::Pass
            },
            ..CheckState::new("t", job, check)
        }
    }

    fn sous(l: &Ledger) -> i64 {
        l.register_agent(NewAgent {
            tenant: Some("t".into()),
            role: Some(Role::Sous),
            pane_id: "ps".into(),
            name: "sous".into(),
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn sync_jobs_adds_updates_and_drops() {
        let l = ledger();
        l.sync_jobs(
            "t",
            &[("a", "check", "every 15m"), ("b", "routine", "0 9 * * *")],
        )
        .unwrap();
        assert!(l.set_paused("t", "a", true).unwrap());
        assert!(!l.set_paused("t", "nope", true).unwrap());
        l.sync_jobs("t", &[("a", "checkup", "every 15m")]).unwrap();
        let jobs = l.jobs(Some("t")).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!((jobs[0].kind.as_str(), jobs[0].paused), ("checkup", true));
        assert!(l.jobs(Some("other")).unwrap().is_empty());
        l.sync_jobs("u", &[("x", "check", "every 1h")]).unwrap();
        assert_eq!(l.jobs(None).unwrap().len(), 2);
    }

    #[test]
    fn schedule_change_clears_next_due() {
        let l = ledger();
        l.sync_jobs("t", &[("a", "check", "0 9 * * 1")]).unwrap();
        let due = Utc::now() + Duration::days(6);
        l.set_next_due("t", "a", due).unwrap();
        l.sync_jobs("t", &[("a", "check", "0 9 * * 1")]).unwrap();
        assert_eq!(l.jobs(Some("t")).unwrap()[0].next_due, Some(due));
        l.sync_jobs("t", &[("a", "check", "every 1m")]).unwrap();
        assert_eq!(l.jobs(Some("t")).unwrap()[0].next_due, None);
    }

    #[test]
    fn begin_run_takes_the_request_and_moves_next_due() {
        let l = ledger();
        l.sync_jobs("t", &[("a", "check", "every 15m")]).unwrap();
        assert!(l.request_run("t", "a").unwrap());
        assert!(!l.request_run("t", "nope").unwrap());
        let due = Utc::now() + Duration::minutes(15);
        let id = l
            .begin_run("t", "a", Purpose::Script, Phase::Script, Some(due), true)
            .unwrap();
        let j = &l.jobs(Some("t")).unwrap()[0];
        assert!(!j.run_requested);
        assert_eq!(j.next_due, Some(due));
        let r = l.run(id).unwrap().unwrap();
        assert_eq!(
            (r.purpose, r.phase, r.verdict),
            (Purpose::Script, Phase::Script, None)
        );
        l.set_run_path(id, "/r/.kitchen/runs/a/x").unwrap();
        l.set_script_verdict(id, Verdict::Fail).unwrap();
        l.finish_run(id, Verdict::Fail, Some("disk")).unwrap();
        let r = l.run(id).unwrap().unwrap();
        assert_eq!(
            (r.phase, r.verdict, r.script_verdict),
            (Phase::Done, Some(Verdict::Fail), Some(Verdict::Fail))
        );
        assert_eq!(r.path.as_deref(), Some("/r/.kitchen/runs/a/x"));
        assert!(r.ended_at.is_some());
        let j = &l.jobs(Some("t")).unwrap()[0];
        assert_eq!(j.last_verdict, Some(Verdict::Fail));
        assert!(j.last_run_at.is_some());
        assert_eq!(l.runs("t", "a", 10).unwrap().len(), 1);
    }

    #[test]
    fn busy_while_queued_script_or_agent() {
        let l = ledger();
        l.sync_jobs("t", &[("a", "routine", "every 15m")]).unwrap();
        for phase in [Phase::Queued, Phase::Script, Phase::Agent] {
            let id = l
                .begin_run("t", "a", Purpose::Agent, phase, None, false)
                .unwrap();
            assert!(l.job_busy("t", "a").unwrap(), "{phase:?}");
            assert_eq!(l.runs_in(phase).unwrap().len(), 1);
            l.finish_run(id, Verdict::Pass, None).unwrap();
            assert!(!l.job_busy("t", "a").unwrap());
        }
        l.begin_run("t", "a", Purpose::Agent, Phase::Skipped, None, false)
            .unwrap();
        assert!(!l.job_busy("t", "a").unwrap());
    }

    #[test]
    fn run_phase_agent_and_check() {
        let l = ledger();
        let id = l
            .begin_run("t", "a", Purpose::Investigate, Phase::Queued, None, false)
            .unwrap();
        l.set_run_check(id, "disk").unwrap();
        l.set_run_phase(id, Phase::Queued, Some("no free slot"))
            .unwrap();
        assert_eq!(
            l.run(id).unwrap().unwrap().reason.as_deref(),
            Some("no free slot")
        );
        l.set_run_phase(id, Phase::Agent, None).unwrap();
        l.set_run_agent(id, 42).unwrap();
        let r = l.run(id).unwrap().unwrap();
        assert_eq!(
            (r.phase, r.agent_id, r.check.as_deref()),
            (Phase::Agent, Some(42), Some("disk"))
        );
    }

    #[test]
    fn interrupted_script_runs_fail_on_restart() {
        let l = ledger();
        let script = l
            .begin_run("t", "a", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        let agent = l
            .begin_run("t", "b", Purpose::Agent, Phase::Agent, None, false)
            .unwrap();
        let queued = l
            .begin_run("t", "c", Purpose::Agent, Phase::Queued, None, false)
            .unwrap();
        let failed = l.fail_interrupted_runs("bus restarted").unwrap();
        assert_eq!(failed.iter().map(|r| r.id).collect::<Vec<_>>(), [script]);
        let r = l.run(script).unwrap().unwrap();
        assert_eq!(
            (r.phase, r.verdict, r.reason.as_deref()),
            (Phase::Done, Some(Verdict::Unknown), Some("bus restarted"))
        );
        assert_eq!(l.run(agent).unwrap().unwrap().phase, Phase::Agent);
        assert_eq!(l.run(queued).unwrap().unwrap().phase, Phase::Queued);
    }

    #[test]
    fn check_state_is_per_job() {
        let l = ledger();
        l.put_check_state(&state("a", "disk", 2)).unwrap();
        l.put_check_state(&state("b", "disk", 0)).unwrap();
        assert_eq!(l.check_state("t", "a", "disk").unwrap().unwrap().streak, 2);
        assert_eq!(l.check_state("t", "b", "disk").unwrap().unwrap().streak, 0);
        assert!(l.check_state("t", "c", "disk").unwrap().is_none());
        let mut s = state("a", "disk", 3);
        s.question_id = Some(7);
        s.escalated_at = Some(Utc::now());
        l.put_check_state(&s).unwrap();
        assert_eq!(l.check_state("t", "a", "disk").unwrap().unwrap(), s);
        assert_eq!(l.check_states(Some("t")).unwrap().len(), 2);
        assert!(l.check_states(Some("u")).unwrap().is_empty());
    }

    #[test]
    fn ack_only_existing_checks() {
        let l = ledger();
        l.put_check_state(&state("a", "disk", 3)).unwrap();
        assert!(l.ack_check("t", "a", "disk").unwrap());
        assert!(
            l.check_state("t", "a", "disk")
                .unwrap()
                .unwrap()
                .acked_at
                .is_some()
        );
        assert!(!l.ack_check("t", "a", "cpu").unwrap());
        assert!(!l.ack_check("t", "b", "disk").unwrap());
    }

    #[test]
    fn ack_covers_the_checks_sharing_its_escalation() {
        let l = ledger();
        for (c, q) in [
            ("CWT", Some(7)),
            ("HTB", Some(7)),
            ("MTB", Some(8)),
            ("SLZ", None),
        ] {
            l.put_check_state(&CheckState {
                question_id: q,
                ..state("a", c, 1)
            })
            .unwrap();
        }
        assert!(l.ack_check("t", "a", "CWT").unwrap());
        let acked = |c: &str| {
            l.check_state("t", "a", c)
                .unwrap()
                .unwrap()
                .acked_at
                .is_some()
        };
        assert!(acked("CWT") && acked("HTB"));
        assert!(!acked("MTB") && !acked("SLZ"));
        l.ack_check("t", "a", "SLZ").unwrap();
        assert!(!acked("MTB"), "no escalation shares nothing");
    }

    #[test]
    fn keys_round_trip() {
        let l = ledger();
        for keys in [None, Some(vec![]), Some(vec!["a".to_string()])] {
            let s = CheckState {
                keys: keys.clone(),
                ..state("a", "disk", 1)
            };
            l.put_check_state(&s).unwrap();
            assert_eq!(l.check_state("t", "a", "disk").unwrap().unwrap().keys, keys);
        }
    }

    #[test]
    fn triage_keys_round_trip() {
        let l = ledger();
        let t = Triage {
            run: 1,
            since: Utc::now(),
            to: "sous".into(),
            qid: None,
            decision: None,
            keys: Some(vec!["B".into()]),
        };
        l.put_check_state(&CheckState {
            triage: Some(t.clone()),
            ..state("a", "disk", 0)
        })
        .unwrap();
        assert_eq!(
            l.check_state("t", "a", "disk").unwrap().unwrap().triage,
            Some(t)
        );
        // A triage stored before v14 has no keys.
        let old: Triage =
            serde_json::from_str(r#"{"run":1,"since":"2026-12-05T10:00:00Z","to":"cook"}"#)
                .unwrap();
        assert_eq!(old.keys, None);
    }

    #[test]
    fn new_keys_recorded_with_a_result() {
        let l = ledger();
        let run = l
            .begin_run("t", "a", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        let r = CheckResult {
            check: "disk".into(),
            verdict: Verdict::Fail,
            message: "x".into(),
            accepted: false,
            keys: None,
        };
        l.record_result(
            run,
            "t",
            "a",
            &r,
            1,
            Some("escalate"),
            Some(&["B".to_string()]),
        )
        .unwrap();
        let r2 = CheckResult {
            check: "cpu".into(),
            ..r
        };
        l.record_result(run, "t", "a", &r2, 1, None, None).unwrap();
        assert_eq!(
            l.new_keys(run).unwrap(),
            vec![("disk".to_string(), vec!["B".to_string()])]
        );
    }

    #[test]
    fn results_round_trip_and_find_checks() {
        let l = ledger();
        let run = l
            .begin_run("t", "a", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        let r = CheckResult {
            check: "disk".into(),
            verdict: Verdict::Fail,
            message: "93%".into(),
            accepted: false,
            keys: None,
        };
        l.record_result(run, "t", "a", &r, 2, Some("escalate"), None)
            .unwrap();
        assert_eq!(
            l.results(run).unwrap(),
            vec![(r, 2, Some("escalate".to_string()))]
        );
        l.put_check_state(&state("a", "disk", 2)).unwrap();
        l.put_check_state(&state("b", "disk", 0)).unwrap();
        l.put_check_state(&state("b", "cpu", 0)).unwrap();
        assert_eq!(l.find_checks("t", "disk").unwrap().len(), 2);
        assert_eq!(
            l.find_checks("t", "cpu").unwrap(),
            vec![("b".to_string(), "cpu".to_string())]
        );
    }

    #[test]
    fn check_question_coexists_with_a_dialog() {
        let l = ledger();
        let s = sous(&l);
        let dialog = l
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id: s,
                kind: QKind::Dialog,
                text: "Which?".into(),
                options: vec!["a".into(), "b".into()],
                type_option: None,
                raw: None,
            })
            .unwrap();
        let opts = ["Ask sous t to handle it".to_string(), "Ack".to_string()];
        let q1 = l
            .open_check_question("t", s, "t/a/disk", "disk FAIL", &opts)
            .unwrap();
        assert_ne!(q1, dialog);
        assert_eq!(
            l.open_check_question("t", s, "t/a/disk", "disk FAIL again", &opts)
                .unwrap(),
            q1
        );
        let q2 = l
            .open_check_question("t", s, "t/a/cpu", "cpu FAIL", &opts)
            .unwrap();
        assert!(q2 != q1 && q2 != dialog);
        let q = l.question(q1).unwrap().unwrap();
        assert_eq!(
            (q.kind, q.owner.as_str(), q.options.len()),
            (QKind::Check, "human", 2)
        );
        assert_eq!(l.question(dialog).unwrap().unwrap().status, QStatus::Open);
        assert_eq!(l.open_questions().unwrap().len(), 3);
        // the dialog's own insert-or-get still finds the dialog
        assert!(l.has_open_question(s).unwrap());
        l.close_question(q1, "recovered").unwrap();
        assert_eq!(l.question(q1).unwrap().unwrap().status, QStatus::Closed);
        assert_ne!(
            l.open_check_question("t", s, "t/a/disk", "disk FAIL", &opts)
                .unwrap(),
            q1
        );
    }

    #[test]
    fn answered_check_question_is_not_revived() {
        let l = ledger();
        let s = sous(&l);
        let q = l
            .open_check_question("t", s, "t/a/disk", "disk FAIL", &["x".to_string()])
            .unwrap();
        l.mark_answered(q, "ack").unwrap();
        l.backdate_answer_for_test(q, 600);
        assert_eq!(l.revive_stale_answers(s, 60).unwrap(), 0);
        assert!(!l.has_open_question(s).unwrap());
        assert_eq!(l.question(q).unwrap().unwrap().status, QStatus::Answered);
    }

    #[test]
    fn file_error_without_jobs() {
        let l = ledger();
        l.set_job_file("t", "/r/.kitchen/checks.toml", Some("line 3: expected `]`"))
            .unwrap();
        let f = l.job_files().unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].error.as_deref(), Some("line 3: expected `]`"));
        assert!(l.jobs(Some("t")).unwrap().is_empty());
        l.set_job_file("t", "/r/.kitchen/checks.toml", None)
            .unwrap();
        assert_eq!(l.job_files().unwrap()[0].error, None);
    }

    #[test]
    fn state_round_trips_the_report_fields() {
        let l = ledger();
        let at = parse_ts(Some("2026-11-30T13:45:00+00:00".into())).unwrap();
        let s = CheckState {
            note: Some("false alarm\nFix: clear the lock".into()),
            noted_at: Some(at),
            report_qid: Some(7),
            handed_at: Some(at),
            ..CheckState::new("t", "a", "disk")
        };
        l.put_check_state(&s).unwrap();
        assert_eq!(l.check_state("t", "a", "disk").unwrap().unwrap(), s);
        assert_eq!(l.report_states(7).unwrap(), vec![s]);
        assert!(l.report_states(999).unwrap().is_empty());
    }

    #[test]
    fn state_round_trips_the_triage() {
        let l = ledger();
        let at = parse_ts(Some("2026-12-02T09:00:00+00:00".into())).unwrap();
        let waiting = Triage {
            run: 182,
            since: at,
            to: "cook".into(),
            qid: None,
            decision: None,
            keys: None,
        };
        let s = CheckState {
            verdict: Verdict::Warn,
            triage: Some(waiting.clone()),
            ..CheckState::new("t", "a", "disk")
        };
        l.put_check_state(&s).unwrap();
        assert_eq!(l.check_state("t", "a", "disk").unwrap().unwrap(), s);
        let decided = Triage {
            qid: Some(6),
            decision: Some(TriageDecision {
                ok: true,
                by: "cook #15".into(),
                why: "stage noise".into(),
                at,
                applied: false,
            }),
            ..waiting
        };
        let s = CheckState {
            triage: Some(decided),
            ..s
        };
        l.put_check_state(&s).unwrap();
        assert_eq!(l.check_state("t", "a", "disk").unwrap().unwrap(), s);
        assert_eq!(l.triage_state(6).unwrap(), Some(s));
        assert_eq!(l.triage_state(7).unwrap(), None);
    }

    #[test]
    fn agent_job_round_trip() {
        let l = ledger();
        let id = sous(&l);
        assert_eq!(l.agent(id).unwrap().unwrap().job, None);
        l.set_agent_job(id, "daily-wrap").unwrap();
        assert_eq!(
            l.agent(id).unwrap().unwrap().job.as_deref(),
            Some("daily-wrap")
        );
    }
}
