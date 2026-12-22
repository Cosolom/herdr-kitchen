//! Job files: a tenant's `.kitchen/checks.toml` (or its `checks` path) and the chef's
//! `[[job]]` tables in the home `kitchen.toml`.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;

use super::envelope::Verdict;
use super::schedule::Schedule;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reaction {
    Notify,
    CreateTask,
    RunRunbook,
    Escalate,
    PageMe,
    /// Hand the job's bad checks to the tenant's sous with a `fix-<job>` assignment.
    Sous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Check,
    Checkup,
    Routine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wake {
    OnFail,
    Always,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: String,
    pub command: Option<Vec<String>>,
    pub schedule: Schedule,
    pub timeout: Duration,
    pub severity: Option<String>,
    pub ladder: BTreeMap<u32, Reaction>,
    pub page_after: Option<Duration>,
    pub skill: Option<String>,
    pub prompt: Option<String>,
    pub wake: Wake,
    pub prod: bool,
    pub catch_up: bool,
    pub enabled: bool,
    pub expects: Vec<String>,
    pub accept: HashMap<String, Verdict>,
    pub runbook: Option<Vec<String>>,
    /// The step template of this job's `fix-<job>` cook (`spawn` uses it when the sous gives
    /// no `--steps`).
    pub steps: Option<String>,
}

impl Job {
    /// `command` → check; `command` with a `skill` or `prompt` → checkup; neither → routine.
    pub fn kind(&self) -> Kind {
        match (&self.command, self.skill.is_some() || self.prompt.is_some()) {
            (Some(_), true) => Kind::Checkup,
            (Some(_), false) => Kind::Check,
            (None, _) => Kind::Routine,
        }
    }
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Check => "check",
            Kind::Checkup => "checkup",
            Kind::Routine => "routine",
        }
    }
}

/// `30s`, `5m`, `2h`, `1d`; positive.
pub fn parse_duration(s: &str) -> anyhow::Result<Duration> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: u64 = num
        .parse()
        .map_err(|_| anyhow::anyhow!("duration {s:?}: expected <n>s|m|h|d"))?;
    let mult = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => anyhow::bail!("duration {s:?}: the unit is s, m, h or d"),
    };
    if n == 0 {
        anyhow::bail!("duration {s:?} must be positive");
    }
    Ok(Duration::from_secs(n * mult))
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    defaults: RawDefaults,
    #[serde(default)]
    job: Vec<RawJob>,
}

/// Only the job keys of `[defaults]`; `kitchen.toml` keeps its own keys there too.
#[derive(Deserialize, Default)]
struct RawDefaults {
    timeout: Option<String>,
    ladder: Option<BTreeMap<String, Reaction>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawJob {
    id: String,
    command: Option<Vec<String>>,
    schedule: String,
    timeout: Option<String>,
    severity: Option<String>,
    ladder: Option<BTreeMap<String, Reaction>>,
    page_after: Option<String>,
    skill: Option<String>,
    prompt: Option<String>,
    wake: Option<Wake>,
    prod: Option<String>,
    catch_up: Option<bool>,
    enabled: Option<bool>,
    expects: Option<Vec<String>>,
    accept: Option<HashMap<String, Verdict>>,
    runbook: Option<Vec<String>>,
    steps: Option<String>,
}

/// `{1 = "notify"}`: TOML table keys are strings; steps are numbers from 1.
fn ladder(raw: &BTreeMap<String, Reaction>) -> anyhow::Result<BTreeMap<u32, Reaction>> {
    raw.iter()
        .map(|(k, v)| match k.parse::<u32>() {
            Ok(n) if n >= 1 => Ok((n, *v)),
            _ => anyhow::bail!("ladder step {k:?}: steps are numbers from 1"),
        })
        .collect()
}

/// A job id: one portable path component, `[a-z0-9]` then `[a-z0-9._-]`.
pub fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// Read `[defaults]` (`timeout`, `ladder`) and every `[[job]]`; other top-level keys are ignored.
pub fn parse_jobs(text: &str) -> anyhow::Result<Vec<Job>> {
    use anyhow::Context;
    let file: RawFile = toml::from_str(text)?;
    let timeout = file
        .defaults
        .timeout
        .as_deref()
        .map(parse_duration)
        .transpose()?
        .unwrap_or(Duration::from_secs(300));
    let default_ladder = match &file.defaults.ladder {
        Some(l) => ladder(l)?,
        // The first FAIL goes to the sous (a tenant without one gets a notification instead).
        None => BTreeMap::from([
            (1, Reaction::Sous),
            (2, Reaction::Escalate),
            (3, Reaction::PageMe),
        ]),
    };
    let mut out: Vec<Job> = Vec::new();
    for r in file.job {
        let id = r.id.clone();
        let job = (|| -> anyhow::Result<Job> {
            if !valid_id(&r.id) {
                anyhow::bail!("bad id: use [a-z0-9] then [a-z0-9._-]");
            }
            if r.command.as_ref().is_some_and(|c| c.is_empty()) {
                anyhow::bail!("command is empty");
            }
            if r.command.is_none() && r.skill.is_none() && r.prompt.is_none() {
                anyhow::bail!("needs a command, a skill or a prompt");
            }
            let prod = match r.prod.as_deref() {
                None => false,
                Some("read") => true,
                Some(p) => anyhow::bail!("prod = {p:?}: only \"read\" is allowed"),
            };
            let ladder = match &r.ladder {
                Some(l) => ladder(l)?,
                None => default_ladder.clone(),
            };
            if r.runbook.is_none() && ladder.values().any(|v| *v == Reaction::RunRunbook) {
                anyhow::bail!("the ladder runs a runbook but the job has no `runbook`");
            }
            Ok(Job {
                id: r.id,
                command: r.command,
                schedule: Schedule::parse(&r.schedule)?,
                timeout: r
                    .timeout
                    .as_deref()
                    .map(parse_duration)
                    .transpose()?
                    .unwrap_or(timeout),
                severity: r.severity,
                ladder,
                page_after: r.page_after.as_deref().map(parse_duration).transpose()?,
                skill: r.skill,
                prompt: r.prompt,
                wake: r.wake.unwrap_or(Wake::OnFail),
                prod,
                catch_up: r.catch_up.unwrap_or(true),
                enabled: r.enabled.unwrap_or(true),
                expects: r.expects.unwrap_or_default(),
                accept: r.accept.unwrap_or_default(),
                runbook: r.runbook,
                steps: r.steps,
            })
        })()
        .with_context(|| format!("job {id:?}"))?;
        if out.iter().any(|j| j.id == job.id) {
            anyhow::bail!("job {id:?} is defined twice");
        }
        out.push(job);
    }
    Ok(out)
}

/// The chef's jobs in the home `kitchen.toml`: prompts only, no `command` or `runbook`.
pub fn parse_home_jobs(text: &str) -> anyhow::Result<Vec<Job>> {
    let jobs = parse_jobs(text)?;
    if let Some(j) = jobs
        .iter()
        .find(|j| j.command.is_some() || j.runbook.is_some())
    {
        anyhow::bail!(
            "job {:?}: chef jobs in kitchen.toml are prompts; `command` and `runbook` are not allowed",
            j.id
        );
    }
    Ok(jobs)
}

/// The tenant's `checks` path (relative to its root), else `<root>/.kitchen/checks.toml`.
pub fn jobs_path(t: &crate::config::Tenant) -> PathBuf {
    match &t.checks {
        Some(p) => t.root.join(p),
        None => t.root.join(".kitchen").join("checks.toml"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_parse() {
        assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
        assert_eq!(parse_duration("5m").unwrap(), Duration::from_secs(300));
        assert_eq!(parse_duration("2h").unwrap(), Duration::from_secs(7200));
        assert_eq!(parse_duration("1d").unwrap(), Duration::from_secs(86400));
        for bad in ["", "5", "0m", "m", "5w", "-1m"] {
            assert!(parse_duration(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn job_steps_parse() {
        let j = parse_jobs(
            "[[job]]\nid = \"s\"\ncommand = [\"x\"]\nschedule = \"every 1h\"\nsteps = \"bugfix\"\n",
        )
        .unwrap();
        assert_eq!(j[0].steps.as_deref(), Some("bugfix"));
        let j = parse_jobs("[[job]]\nid = \"s\"\ncommand = [\"x\"]\nschedule = \"every 1h\"\n")
            .unwrap();
        assert_eq!(j[0].steps, None);
    }

    #[test]
    fn sous_is_a_ladder_word() {
        let j = parse_jobs("[[job]]\nid = \"s\"\ncommand = [\"x\"]\nschedule = \"every 1h\"\nladder = { 1 = \"sous\", 2 = \"escalate\" }\n").unwrap();
        assert_eq!(
            j[0].ladder,
            BTreeMap::from([(1, Reaction::Sous), (2, Reaction::Escalate)])
        );
    }

    #[test]
    fn kind_follows_fields_and_defaults_apply() {
        let jobs = parse_jobs(
            r#"
            [defaults]
            timeout = "2m"
            ladder = { 1 = "notify", 2 = "create_task" }
            [[job]]
            id = "server"
            command = ["bash", "s.sh"]
            schedule = "every 15m"
            ladder = { 1 = "notify", 2 = "escalate", 3 = "page_me" }
            [[job]]
            id = "daily-checkup"
            command = ["bash", "c.sh"]
            skill = "daily-checkup"
            schedule = "0 9 * * *"
            prod = "read"
            accept = { "awin.activity" = "UNKNOWN" }
            [[job]]
            id = "daily-wrap"
            skill = "daily-wrap"
            schedule = "0 19 * * 1-5"
            "#,
        )
        .unwrap();
        assert_eq!(
            jobs.iter().map(|j| j.kind()).collect::<Vec<_>>(),
            [Kind::Check, Kind::Checkup, Kind::Routine]
        );
        assert_eq!(jobs[0].timeout, Duration::from_secs(120));
        assert_eq!(jobs[0].ladder[&3], Reaction::PageMe); // a job ladder replaces the defaults
        assert_eq!(jobs[1].ladder[&2], Reaction::CreateTask); // defaults.ladder
        assert!(
            jobs[1].prod && jobs[1].wake == Wake::OnFail && jobs[1].catch_up && jobs[1].enabled
        );
        assert!(!jobs[0].prod);
        assert_eq!(jobs[1].accept["awin.activity"], Verdict::Unknown);
    }

    #[test]
    fn builtin_defaults_without_defaults_table() {
        let jobs =
            parse_jobs("[[job]]\nid = \"a\"\nprompt = \"p\"\nschedule = \"every 1h\"\n").unwrap();
        assert_eq!(jobs[0].timeout, Duration::from_secs(300));
        // The first FAIL goes to the sous, not only to the log (2026-12-06).
        assert_eq!(
            jobs[0].ladder,
            BTreeMap::from([
                (1, Reaction::Sous),
                (2, Reaction::Escalate),
                (3, Reaction::PageMe)
            ])
        );
    }

    #[test]
    fn invalid_jobs_are_refused() {
        let job = |extra: &str| format!("[[job]]\nid = \"a\"\nschedule = \"every 1h\"\n{extra}\n");
        let id =
            |id: &str| format!("[[job]]\nid = \"{id}\"\nschedule = \"every 1h\"\nprompt = \"p\"\n");
        let cases = [
            (
                format!("{}{}", job("prompt = \"p\""), job("prompt = \"q\"")),
                "defined twice",
            ),
            (job(""), "a command, a skill or a prompt"),
            (job("prompt = \"p\"\nprod = \"write\""), "only \"read\""),
            (id(".."), "bad id"),
            (id(".x"), "bad id"),
            (id("A"), "bad id"),
            (
                job("prompt = \"p\"\nladder = { 0 = \"notify\" }"),
                "steps are numbers",
            ),
            (
                job("prompt = \"p\"\nladder = { x = \"notify\" }"),
                "steps are numbers",
            ),
            (
                job("command = [\"x\"]\nladder = { 1 = \"run_runbook\" }"),
                "no `runbook`",
            ),
            (job("command = []"), "command is empty"),
            (job("prompt = \"p\"\nschedul = \"typo\""), "schedul"),
        ];
        for (bad, why) in cases {
            let e = format!("{:#}", parse_jobs(&bad).unwrap_err());
            assert!(e.contains(why), "{bad}\n→ {e}");
        }
    }

    #[test]
    fn home_jobs_may_not_run_commands() {
        let home = "[defaults]\nagent_cmd = [\"claude\"]\n[[job]]\nid = \"drift\"\nprompt = \"Weekly drift.\"\nschedule = \"0 9 * * 1\"\n";
        assert_eq!(parse_home_jobs(home).unwrap().len(), 1);
        let bad = "[[job]]\nid = \"x\"\ncommand = [\"sh\"]\nschedule = \"every 1h\"\n";
        assert!(parse_home_jobs(bad).is_err());
    }

    #[test]
    fn example_checks_file_parses() {
        let jobs = parse_jobs(include_str!("../../docs/examples/checks.toml")).unwrap();
        let kinds: Vec<Kind> = jobs.iter().map(Job::kind).collect();
        assert!(
            kinds.contains(&Kind::Check)
                && kinds.contains(&Kind::Checkup)
                && kinds.contains(&Kind::Routine),
            "{kinds:?}"
        );
        let checkup = jobs.iter().find(|j| j.id == "daily-checkup").unwrap();
        assert!(checkup.prod);
        assert_eq!(checkup.accept["awin.activity"], Verdict::Unknown);
        let cmd = checkup.command.as_ref().unwrap().join(" ");
        assert!(
            cmd.contains("CHECKUP_HOME=\"$KITCHEN_OUT\"") && cmd.contains("CHECKUP_NO_PROD=1"),
            "{cmd}"
        );
    }

    #[test]
    fn jobs_path_defaults_and_relative_checks() {
        let mut t: crate::config::Tenant =
            toml::from_str("id = \"t\"\nworkspace = \"w\"\nroot = \"/r\"").unwrap();
        assert_eq!(
            jobs_path(&t),
            PathBuf::from("/r").join(".kitchen").join("checks.toml")
        );
        t.checks = Some("ops/checks.toml".into());
        assert_eq!(jobs_path(&t), PathBuf::from("/r").join("ops/checks.toml"));
    }
}
