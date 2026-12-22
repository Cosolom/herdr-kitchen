//! Briefs for scheduled cooks: a job's own run, or an investigation of its bad checks.

use std::path::Path;

use chrono::{DateTime, Local};

use super::config::Job;
use super::envelope::CheckResult;

/// The standing read-only production line (spec §7), exact.
pub const PROD_LINE: &str = "Read-only production access is approved for this scheduled run. Any change to production, ads, payments or data still needs the human's OK through a question on the pass, unless this tenant's own skill documents a standing exception for it.";

/// The line for a job without `prod`, exact.
pub const NO_PROD_LINE: &str = "No production access is approved for this run: work without it.";

/// The fix cook's line: its `done` starts a verification run.
pub const VERIFY_LINE: &str = "When you have fixed it, finish with `kitchen done --status done`: the bus then runs this job's command once more as a verification run, and its result reaches the human. Say in your summary that the verification run follows; do not report the check as green yourself.";

/// A checkup cook's line: on a bad run, its `done` starts a verification run.
pub const CHECKUP_VERIFY_LINE: &str = "If this run is bad and you fix the cause, finish with `kitchen done --status done`: the bus then runs the job's command once more as a verification run, and its result reaches the human. Say in your summary that the verification run follows.";

fn prod_line(job: &Job) -> &'static str {
    if job.prod { PROD_LINE } else { NO_PROD_LINE }
}

/// The brief of a job's own run (checkup or routine; a chef job has no run directory).
pub fn job_brief(job: &Job, run_id: i64, run_dir: Option<&Path>, envelopes: bool) -> String {
    let mut parts = vec![format!(
        "Scheduled run of job `{}` ({}), run {run_id}.",
        job.id,
        job.kind().as_str()
    )];
    parts.extend(job.prompt.clone());
    parts.extend(job.skill.as_ref().map(|s| format!("Use the `{s}` skill.")));
    if let Some(dir) = run_dir {
        parts.push(format!("Run directory: {}", dir.display()));
        if envelopes {
            parts.push(format!("Envelopes: {}", dir.join("envs.jsonl").display()));
            parts.push(CHECKUP_VERIFY_LINE.into());
        }
    }
    parts.push(prod_line(job).into());
    parts.join("\n\n")
}

/// The brief of a cook hired (`create_task`) to investigate one failing check.
pub fn check_brief(
    tenant: &str,
    job: &Job,
    r: &CheckResult,
    streak: u32,
    run_dir: &Path,
) -> String {
    [
        format!(
            "Check `{}` of job `{}` in tenant `{tenant}` is {} {streak} time(s) in a row: {}",
            r.check,
            job.id,
            r.verdict.as_str(),
            r.message
        ),
        format!("Run directory: {}", run_dir.display()),
        "Investigate and fix it within this tenant's rules.".into(),
        VERIFY_LINE.into(),
        prod_line(job).into(),
    ]
    .join("\n\n")
}

/// The brief of the one cook a job's bad run hires (`create_task`): every bad check of the
/// job with its streak. One check reads as `check_brief`.
pub fn checks_brief(tenant: &str, job: &Job, bad: &[(CheckResult, u32)], run_dir: &Path) -> String {
    if let [(r, streak)] = bad {
        return check_brief(tenant, job, r, *streak, run_dir);
    }
    [
        format!("{} checks of job `{}` in tenant `{tenant}` are bad:\n{}", bad.len(), job.id, bad_lines(crate::lang::Lang::En, bad)),
        format!("Run directory: {}", run_dir.display()),
        "Investigate them together (one cause may explain several) and fix it within this tenant's rules.".into(),
        VERIFY_LINE.into(),
        prod_line(job).into(),
    ]
    .join("\n\n")
}

/// One line per bad check: "- `disk` FAIL 2 time(s) in a row: 93% used".
/// Briefs are English (for the model); pass texts take the tenant's language.
pub fn bad_lines(lang: crate::lang::Lang, bad: &[(CheckResult, u32)]) -> String {
    bad.iter()
        .map(|(r, streak)| {
            format!(
                "- {}",
                lang.bad_check(&r.check, r.verdict.as_str(), *streak, &r.message)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `<job>-<MMDD-HHMM>`: the task id of a scheduled cook.
pub fn task_id(job: &str, at: DateTime<Local>) -> String {
    format!("{job}-{}", at.format("%m%d-%H%M"))
}

/// The cook's task title for a scheduled run: `scheduled checkup`. The cook is named after the
/// job and its task id starts with it, so the title says what kind of run it is. No `⏲`:
/// terminals draw it two columns wide while it counts as one.
pub fn title(job: &Job) -> String {
    format!("scheduled {}", job.kind().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::config::parse_jobs;
    use crate::inspector::envelope::Verdict;
    use chrono::TimeZone;

    fn job(extra: &str) -> Job {
        parse_jobs(&format!(
            "[[job]]\nid = \"daily-checkup\"\nschedule = \"0 9 * * *\"\n{extra}\n"
        ))
        .unwrap()
        .remove(0)
    }

    #[test]
    fn job_brief_has_prod_line_only_when_approved() {
        let dir = Path::new("/r/.kitchen/runs/daily-checkup/20261123-090000-5");
        let j = job(
            "command = [\"c.sh\"]\nskill = \"daily-checkup\"\nprompt = \"Morning checkup.\"\nprod = \"read\"",
        );
        let b = job_brief(&j, 5, Some(dir), true);
        assert_eq!(
            b,
            [
                "Scheduled run of job `daily-checkup` (checkup), run 5.".to_string(),
                "Morning checkup.".into(),
                "Use the `daily-checkup` skill.".into(),
                format!("Run directory: {}", dir.display()),
                format!("Envelopes: {}", dir.join("envs.jsonl").display()),
                CHECKUP_VERIFY_LINE.into(),
                PROD_LINE.into(),
            ]
            .join("\n\n")
        );
        let j = job("skill = \"daily-wrap\"");
        let b = job_brief(&j, 6, None, false);
        assert_eq!(
            b,
            [
                "Scheduled run of job `daily-checkup` (routine), run 6.",
                "Use the `daily-wrap` skill.",
                NO_PROD_LINE
            ]
            .join("\n\n")
        );
    }

    #[test]
    fn check_brief_names_the_check_and_the_streak() {
        let j = job("command = [\"s.sh\"]");
        let r = CheckResult {
            check: "disk".into(),
            verdict: Verdict::Fail,
            message: "93% used".into(),
            accepted: false,
            keys: None,
        };
        let dir = Path::new("/r/run");
        assert_eq!(
            check_brief("nova", &j, &r, 2, dir),
            [
                "Check `disk` of job `daily-checkup` in tenant `nova` is FAIL 2 time(s) in a row: 93% used".to_string(),
                format!("Run directory: {}", dir.display()),
                "Investigate and fix it within this tenant's rules.".into(),
                VERIFY_LINE.into(),
                NO_PROD_LINE.into(),
            ]
            .join("\n\n")
        );
    }

    #[test]
    fn checks_brief_lists_every_bad_check() {
        let j = job("command = [\"s.sh\"]");
        let r = |c: &str, m: &str| CheckResult {
            check: c.into(),
            verdict: Verdict::Fail,
            message: m.into(),
            accepted: false,
            keys: None,
        };
        let dir = Path::new("/r/run");
        let one = [(r("disk", "93% used"), 2)];
        assert_eq!(
            checks_brief("nova", &j, &one, dir),
            check_brief("nova", &j, &one[0].0, 2, dir)
        );
        let b = checks_brief(
            "nova",
            &j,
            &[(r("CWT", "no banner"), 1), (r("HTB", "no banner"), 3)],
            dir,
        );
        assert!(
            b.starts_with(
                "2 checks of job `daily-checkup` in tenant `nova` are bad:\n- `CWT` FAIL 1 time(s) in a row: no banner\n- `HTB` FAIL 3 time(s) in a row: no banner\n\n"
            ),
            "{b}"
        );
        assert!(
            b.ends_with(&format!("{VERIFY_LINE}\n\n{NO_PROD_LINE}")),
            "{b}"
        );
    }

    #[test]
    fn task_id_and_title() {
        let at = Local.with_ymd_and_hms(2026, 11, 23, 9, 5, 0).unwrap();
        assert_eq!(task_id("daily-wrap", at), "daily-wrap-1123-0905");
        assert_eq!(title(&job("skill = \"daily-wrap\"")), "scheduled routine");
        assert_eq!(
            title(&job("command = [\"c.sh\"]\nprompt = \"Look.\"")),
            "scheduled checkup"
        );
    }
}
