//! The ladder's `sous` step: a job's bad checks go to the tenant's sous with a `fix-<job>`
//! assignment, without the author (spec `2026-12-05-kitchen-sous-reaction-design.md`).

use serde_json::json;

use super::config::Job;
use crate::commands::Ctx;
use crate::ledger::{CheckState, RunRow};

/// The task id of a job's fix: `fix-<job>`.
pub fn fix_task(job: &str) -> String {
    format!("fix-{job}")
}

/// The job a `fix-<job>` task fixes.
pub fn fix_job(task: &str) -> Option<&str> {
    task.strip_prefix("fix-").filter(|j| !j.is_empty())
}

/// Hand the job's bad checks that are not handed yet to the sous: mark them handed, add the
/// `fix-<job>` assignment the tenant's autonomy needs to hire (unless one is pending), prompt
/// the sous. Without a sous: a notification, as `escalate` does.
pub fn hand(
    ctx: &Ctx,
    tenant: &str,
    job: &Job,
    run: &RunRow,
    bad: &[CheckState],
) -> anyhow::Result<()> {
    hand_by(ctx, tenant, &job.id, run, bad, "ladder").map(|_| ())
}

/// `hand`, recording who handed the checks: `ladder`, or `you` / `chef` (`kitchen jobs hand`,
/// the inspector's `→ sous`). Returns the checks handed now.
pub fn hand_by(
    ctx: &Ctx,
    tenant: &str,
    job: &str,
    run: &RunRow,
    bad: &[CheckState],
    by: &str,
) -> anyhow::Result<Vec<String>> {
    let l = ctx.ledger;
    let fresh: Vec<CheckState> = bad
        .iter()
        .filter(|s| s.handed_at.is_none())
        .cloned()
        .collect();
    if fresh.is_empty() {
        return Ok(Vec::new());
    }
    let lang = ctx.cfg.lang(tenant);
    let results = super::exec::last_results(l, tenant, job, &fresh)?;
    let lines = super::brief::bad_lines(lang, &results);
    let checks: Vec<String> = fresh.iter().map(|s| s.check.clone()).collect();
    let Some(sous) = l.sous_of(tenant)? else {
        super::exec::notify(
            ctx,
            &format!("{tenant} › {job}"),
            &format!("{lines} {}", lang.no_sous()),
        );
        l.log_event(
            "reaction",
            &json!({"tenant": tenant, "job": job, "fire": "sous", "fallback": "no sous", "by": by}),
        )?;
        return Ok(Vec::new());
    };
    let now = chrono::Utc::now();
    let mut handed = Vec::new();
    for s in &fresh {
        // The stored row, not the caller's copy: an escalation in the same run may have set
        // `question_id` since it was read.
        let mut s = l
            .check_state(tenant, job, &s.check)?
            .unwrap_or_else(|| s.clone());
        s.handed_at = Some(now);
        l.put_check_state(&s)?;
        handed.push(s);
    }
    let task = fix_task(job);
    let t = ctx.cfg.tenant(tenant)?;
    let mode = crate::gates::effective_autonomy(ctx.cfg, l, t);
    if let Some(source) = crate::gates::assignment_source(mode)
        && !l.has_assignment(tenant, &task, source)?
    {
        l.add_assignment(tenant, &task, source)?;
        l.log_event(
            "assigned",
            &json!({"tenant": tenant, "task": task, "source": by, "as": source, "checks": checks}),
        )?;
    }
    l.log_event("reaction", &json!({"tenant": tenant, "job": job, "fire": "sous", "checks": checks, "run": run.id, "by": by}))?;
    // A sous busy with a dialog refuses the prompt: the bus tries again every tick (`untold`).
    if let Err(e) = tell(
        ctx,
        &sous,
        tenant,
        job,
        run.path.as_deref().unwrap_or(""),
        &handed,
        Some(by),
    ) {
        super::exec::log(format!(
            "sous {tenant}/{job}: not told yet ({e:#}); retrying"
        ));
    }
    Ok(checks)
}

/// Prompt the sous with handed checks of one job and mark them told.
fn tell(
    ctx: &Ctx,
    sous: &crate::ledger::Agent,
    tenant: &str,
    job: &str,
    dir: &str,
    handed: &[CheckState],
    by: Option<&str>,
) -> anyhow::Result<()> {
    let l = ctx.ledger;
    let lines = super::brief::bad_lines(
        ctx.cfg.lang(tenant),
        &super::exec::last_results(l, tenant, job, handed)?,
    );
    let task = fix_task(job);
    let who = match by {
        Some("ladder") => "the ladder hands",
        Some("chef") => "the chef hands",
        Some(_) => "the author hands",
        None => "kitchen hands",
    };
    let report = match handed {
        [s] => format!("`kitchen jobs report {job}/{} --note \"...\"`", s.check),
        _ => format!(
            "`kitchen jobs report {job} --note \"...\"` (one finding on all its bad checks), or `kitchen jobs report {job}/<check> --note \"...\"` per check when the findings differ"
        ),
    };
    let text = format!(
        "Scheduled job `{job}` in {tenant} is failing; {who} it to you:\n{lines}\nRun directory: {dir}\n\
         This is your assignment `{task}`. Handle it within this tenant's rules: a tracker task and a cook \
         (`kitchen spawn --task {task} ...`), or fix it yourself. The cook runs `kitchen done --status done` \
         only once the fix is live (deployed where the check looks) and checked; kitchen then runs the check \
         at once. If no fix is needed (a false alarm, or it needs the author), run {report} instead; \
         if the fix belongs outside this tenant, `kitchen decline --task {task} --why \"...\"`."
    );
    ctx.prompt(sous, "kitchen", &text)?;
    let now = chrono::Utc::now();
    for s in handed {
        if let Some(mut cur) = l.check_state(tenant, job, &s.check)? {
            cur.told_at = Some(now);
            l.put_check_state(&cur)?;
        }
    }
    Ok(())
}

/// Ladder hand-offs the sous has not been told of yet (a failed prompt): try again, one prompt
/// per job. Still bad checks only; a tenant without a sous waits.
pub fn retell(ctx: &Ctx) -> anyhow::Result<()> {
    let l = ctx.ledger;
    let mut by_job: std::collections::BTreeMap<(String, String), Vec<CheckState>> =
        Default::default();
    for s in l.check_states(None)? {
        if s.handed_at.is_some()
            && s.told_at.is_none()
            && s.question_id.is_none()
            && s.streak > 0
            && s.acked_at.is_none()
        {
            by_job
                .entry((s.tenant.clone(), s.job.clone()))
                .or_default()
                .push(s);
        }
    }
    for ((tenant, job), handed) in by_job {
        let Some(sous) = l.sous_of(&tenant)? else {
            continue;
        };
        let dir = l
            .runs(&tenant, &job, 1)?
            .into_iter()
            .next()
            .and_then(|r| r.path)
            .unwrap_or_default();
        match tell(ctx, &sous, &tenant, &job, &dir, &handed, None) {
            Ok(()) => l.log_event("sous_told", &json!({"tenant": tenant, "job": job}))?,
            Err(e) => super::exec::log(format!("sous {tenant}/{job}: still not told ({e:#})")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_task_round_trips() {
        assert_eq!(fix_task("server"), "fix-server");
        assert_eq!(fix_job("fix-server"), Some("server"));
        assert_eq!(fix_job("fix-"), None);
        assert_eq!(fix_job("ACME-1"), None);
    }
}
