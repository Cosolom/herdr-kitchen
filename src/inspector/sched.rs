//! The scheduler: reads each tenant's job file (and the chef's jobs in `kitchen.toml`) and
//! says which jobs are due. It never starts anything; the caller records each due run with
//! `Ledger::begin_run` first.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};

use super::config::Job;
use crate::config::Config;
use crate::ledger::Ledger;

/// The tenant key of the chef's jobs (no tenant may be called this).
pub const CHEF: &str = "chef";

#[derive(Clone, Debug)]
pub struct Due {
    pub tenant: String,
    pub job: Job,
    /// The run is recorded as skipped (busy, stale without catch-up, or a request on a paused job).
    pub skipped: bool,
    /// The job's next due time to store with the run (`None`: unchanged).
    pub next_due: Option<DateTime<Local>>,
    /// The run answers a "run now" request, which the run clears.
    pub took_request: bool,
}

/// A file's identity for change detection: modification time and size (`None`: missing).
type Stamp = Option<(std::time::SystemTime, u64)>;

struct Source {
    path: PathBuf,
    root: PathBuf,
    stamp: Stamp,
    /// The last jobs that parsed; kept while the file is broken.
    jobs: Vec<Job>,
}

#[derive(Default)]
pub struct Scheduler {
    sources: BTreeMap<String, Source>,
}

fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Late by more than this, a run counts as missed (`catch_up = false` skips it).
const GRACE: chrono::Duration = chrono::Duration::minutes(2);

impl Scheduler {
    /// Re-read every job file whose mtime or size changed: each tenant's and the chef's
    /// (`kitchen.toml`). A file that does not parse keeps the last good jobs and records the
    /// error; a missing file means no jobs; a tenant gone from the config drops its jobs.
    pub fn reload(&mut self, cfg: &Config, ledger: &Ledger) -> anyhow::Result<()> {
        let mut wanted: Vec<(String, PathBuf, PathBuf)> = cfg
            .tenants
            .iter()
            .map(|t| (t.id.clone(), super::config::jobs_path(t), t.root.clone()))
            .collect();
        wanted.push((CHEF.into(), cfg.home.join("kitchen.toml"), cfg.home.clone()));

        let gone: Vec<String> = self
            .sources
            .keys()
            .filter(|k| !wanted.iter().any(|(id, _, _)| id == *k))
            .cloned()
            .collect();
        for id in gone {
            self.sources.remove(&id);
            ledger.sync_jobs(&id, &[])?;
            ledger.drop_job_file(&id)?;
        }

        for (id, path, root) in wanted {
            let now = stamp(&path);
            let known = self
                .sources
                .get(&id)
                .is_some_and(|s| s.stamp == now && s.path == path);
            if known {
                continue;
            }
            let src = self.sources.entry(id.clone()).or_insert_with(|| Source {
                path: path.clone(),
                root: root.clone(),
                stamp: None,
                jobs: Vec::new(),
            });
            src.path = path.clone();
            src.root = root;
            src.stamp = now;
            let shown = path.display().to_string();
            if now.is_none() {
                src.jobs.clear();
                ledger.drop_job_file(&id)?;
            } else {
                let parsed = std::fs::read_to_string(&path)
                    .map_err(anyhow::Error::from)
                    .and_then(|text| {
                        if id == CHEF {
                            super::config::parse_home_jobs(&text)
                        } else {
                            super::config::parse_jobs(&text)
                        }
                    });
                match parsed {
                    Ok(jobs) => {
                        src.jobs = jobs;
                        ledger.set_job_file(&id, &shown, None)?;
                    }
                    Err(e) => ledger.set_job_file(&id, &shown, Some(&format!("{e:#}")))?,
                }
            }
            let rows: Vec<(String, &'static str, String)> = src
                .jobs
                .iter()
                .map(|j| (j.id.clone(), j.kind().as_str(), j.schedule.to_string()))
                .collect();
            let rows: Vec<(&str, &str, &str)> = rows
                .iter()
                .map(|(a, b, c)| (a.as_str(), *b, c.as_str()))
                .collect();
            ledger.sync_jobs(&id, &rows)?;
        }
        Ok(())
    }

    pub fn jobs(&self, tenant: &str) -> &[Job] {
        self.sources
            .get(tenant)
            .map(|s| s.jobs.as_slice())
            .unwrap_or_default()
    }

    pub fn job(&self, tenant: &str, id: &str) -> Option<&Job> {
        self.jobs(tenant).iter().find(|j| j.id == id)
    }

    /// Where a tenant's jobs run (the chef's: the kitchen home).
    pub fn root(&self, tenant: &str) -> Option<&Path> {
        self.sources.get(tenant).map(|s| s.root.as_path())
    }

    /// Every known tenant (and the chef) with its root.
    pub fn roots(&self) -> Vec<(String, PathBuf)> {
        self.sources
            .iter()
            .map(|(id, s)| (id.clone(), s.root.clone()))
            .collect()
    }

    /// The jobs due at `now`. The only write is a cron job's first `next_due`.
    pub fn due(&self, ledger: &Ledger, now: DateTime<Local>) -> anyhow::Result<Vec<Due>> {
        let rows = ledger.jobs(None)?;
        let holds = ledger.holds()?;
        let mut out = Vec::new();
        for (tenant, src) in &self.sources {
            for job in &src.jobs {
                let Some(row) = rows.iter().find(|r| &r.tenant == tenant && r.id == job.id) else {
                    continue;
                };
                let due = |skipped, next_due, took_request| Due {
                    tenant: tenant.clone(),
                    job: job.clone(),
                    skipped,
                    next_due,
                    took_request,
                };
                // A held tenant (or all) is paused like a job: nothing starts.
                if !job.enabled || row.paused || holds.tenant_held(tenant) {
                    if row.run_requested {
                        out.push(due(true, None, true));
                    }
                    continue;
                }
                let busy = ledger.job_busy(tenant, &job.id)?;
                if row.run_requested && !busy {
                    out.push(due(false, None, true));
                    continue;
                }
                let next = job.schedule.next_after(now);
                match row.next_due.map(|t| t.with_timezone(&Local)) {
                    None if job.schedule.is_every() && !busy => {
                        out.push(due(false, Some(next), false))
                    }
                    None => {
                        ledger.set_next_due(tenant, &job.id, next.with_timezone(&chrono::Utc))?
                    }
                    Some(d) if now >= d => {
                        let stale = now - d > GRACE && !job.catch_up;
                        out.push(due(busy || stale, Some(next), false));
                    }
                    Some(_) => {}
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{Phase, Purpose};
    use chrono::{Duration, TimeZone, Utc};

    struct Env {
        dir: tempfile::TempDir,
        ledger: Ledger,
        sched: Scheduler,
    }

    impl Env {
        /// A home with tenant `t` (root `<dir>/t`) and an optional extra `kitchen.toml` part.
        fn new(home_extra: &str) -> Env {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("t");
            std::fs::create_dir_all(root.join(".kitchen")).unwrap();
            let e = Env {
                dir,
                ledger: Ledger::open_memory().unwrap(),
                sched: Scheduler::default(),
            };
            e.write_home(&format!(
                "{home_extra}\n[[tenant]]\nid = \"t\"\nworkspace = \"t\"\nroot = \"{}\"\n",
                root.display().to_string().replace('\\', "/")
            ));
            e
        }

        fn write_home(&self, text: &str) {
            std::fs::write(self.dir.path().join("kitchen.toml"), text).unwrap();
        }

        fn write_checks(&self, text: &str) {
            std::fs::write(
                self.dir
                    .path()
                    .join("t")
                    .join(".kitchen")
                    .join("checks.toml"),
                text,
            )
            .unwrap();
        }

        fn reload(&mut self) {
            let cfg = crate::config::load(self.dir.path()).unwrap();
            self.sched.reload(&cfg, &self.ledger).unwrap();
        }

        fn due(&self, now: DateTime<Local>) -> Vec<Due> {
            self.sched.due(&self.ledger, now).unwrap()
        }

        /// Record a due run the way the bus does, then finish it.
        fn run(&self, d: &Due) {
            let phase = if d.skipped {
                Phase::Skipped
            } else {
                Phase::Script
            };
            let id = self
                .ledger
                .begin_run(
                    &d.tenant,
                    &d.job.id,
                    Purpose::Script,
                    phase,
                    d.next_due.map(|t| t.with_timezone(&Utc)),
                    d.took_request,
                )
                .unwrap();
            if !d.skipped {
                self.ledger
                    .finish_run(id, crate::inspector::envelope::Verdict::Pass, None)
                    .unwrap();
            }
        }

        fn next_due(&self, job: &str) -> Option<DateTime<Local>> {
            let j = self
                .ledger
                .jobs(Some("t"))
                .unwrap()
                .into_iter()
                .find(|j| j.id == job)
                .unwrap();
            j.next_due.map(|t| t.with_timezone(&Local))
        }
    }

    fn job(id: &str, schedule: &str, extra: &str) -> String {
        format!(
            "[[job]]\nid = \"{id}\"\ncommand = [\"sh\", \"x.sh\"]\nschedule = \"{schedule}\"\n{extra}\n"
        )
    }

    fn at(h: u32, m: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 11, 23, h, m, 0).unwrap()
    }

    #[test]
    fn every_job_runs_at_once_then_on_interval() {
        let mut e = Env::new("");
        e.write_checks(&job("server", "every 15m", ""));
        e.reload();
        let d = e.due(at(10, 0));
        assert_eq!(d.len(), 1);
        assert!(!d[0].skipped);
        assert_eq!(d[0].next_due, Some(at(10, 15)));
        e.run(&d[0]);
        assert!(e.due(at(10, 1)).is_empty());
        let d = e.due(at(10, 15));
        assert_eq!((d.len(), d[0].next_due), (1, Some(at(10, 30))));
    }

    #[test]
    fn cron_job_waits_for_its_time() {
        let mut e = Env::new("");
        e.write_checks(&job("daily", "0 9 * * *", ""));
        e.reload();
        assert!(e.due(at(8, 0)).is_empty());
        assert_eq!(e.next_due("daily"), Some(at(9, 0)));
        assert!(e.due(at(8, 59)).is_empty());
        let d = e.due(at(9, 0));
        assert_eq!(d.len(), 1);
        assert!(!d[0].skipped);
    }

    #[test]
    fn long_gap_catches_up_once() {
        let mut e = Env::new("");
        e.write_checks(&job("server", "every 15m", ""));
        e.reload();
        e.ledger
            .set_next_due(
                "t",
                "server",
                (at(20, 0) - Duration::hours(10)).with_timezone(&Utc),
            )
            .unwrap();
        let d = e.due(at(20, 0));
        assert_eq!(d.len(), 1);
        assert!(!d[0].skipped);
        assert_eq!(d[0].next_due, Some(at(20, 15)));
        e.run(&d[0]);
        assert!(e.due(at(20, 0)).is_empty(), "one catch-up run only");
    }

    #[test]
    fn no_catch_up_skips_stale_runs() {
        let mut e = Env::new("");
        e.write_checks(&job("server", "every 15m", "catch_up = false"));
        e.reload();
        e.ledger
            .set_next_due(
                "t",
                "server",
                (at(20, 0) - Duration::hours(10)).with_timezone(&Utc),
            )
            .unwrap();
        let d = e.due(at(20, 0));
        assert!(d.len() == 1 && d[0].skipped);
        e.run(&d[0]);
        e.ledger
            .set_next_due("t", "server", (at(20, 29)).with_timezone(&Utc))
            .unwrap();
        let d = e.due(at(20, 30));
        assert!(d.len() == 1 && !d[0].skipped, "a minute late is on time");
    }

    #[test]
    fn busy_job_is_skipped_not_doubled() {
        let mut e = Env::new("");
        e.write_checks(&job("server", "every 15m", ""));
        e.reload();
        e.ledger
            .set_next_due("t", "server", at(10, 0).with_timezone(&Utc))
            .unwrap();
        e.ledger
            .begin_run("t", "server", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        let d = e.due(at(10, 0));
        assert!(d.len() == 1 && d[0].skipped);
        assert_eq!(d[0].next_due, Some(at(10, 15)));
    }

    #[test]
    fn request_runs_now_but_waits_while_busy() {
        let mut e = Env::new("");
        e.write_checks(&job("daily", "0 9 * * *", ""));
        e.reload();
        e.due(at(8, 0));
        e.ledger.request_run("t", "daily").unwrap();
        let busy = e
            .ledger
            .begin_run("t", "daily", Purpose::Script, Phase::Script, None, false)
            .unwrap();
        assert!(
            e.due(at(8, 1)).is_empty(),
            "a request waits for the running run"
        );
        e.ledger
            .finish_run(busy, crate::inspector::envelope::Verdict::Pass, None)
            .unwrap();
        let d = e.due(at(8, 2));
        assert_eq!(d.len(), 1);
        assert!(d[0].took_request && !d[0].skipped);
        assert_eq!(d[0].next_due, None, "a request leaves the schedule alone");
        e.run(&d[0]);
        assert!(e.due(at(8, 3)).is_empty());
    }

    #[test]
    fn paused_job_clears_run_requests() {
        let mut e = Env::new("");
        e.write_checks(&job("server", "every 15m", ""));
        e.reload();
        e.ledger.set_paused("t", "server", true).unwrap();
        assert!(e.due(at(10, 0)).is_empty());
        e.ledger.request_run("t", "server").unwrap();
        let d = e.due(at(10, 0));
        assert!(d.len() == 1 && d[0].skipped && d[0].took_request);
        e.run(&d[0]);
        assert!(e.due(at(10, 0)).is_empty());
        assert!(!e.ledger.jobs(Some("t")).unwrap()[0].run_requested);
    }

    #[test]
    fn disabled_job_never_runs() {
        let mut e = Env::new("");
        e.write_checks(&job("server", "every 15m", "enabled = false"));
        e.reload();
        assert!(e.due(at(10, 0)).is_empty());
        assert_eq!(e.ledger.jobs(Some("t")).unwrap().len(), 1, "still listed");
    }

    #[test]
    fn bad_file_keeps_last_good_jobs() {
        let mut e = Env::new("");
        e.write_checks(&format!(
            "{}{}",
            job("a", "every 15m", ""),
            job("b", "every 1h", "")
        ));
        e.reload();
        e.write_checks("[[job");
        e.reload();
        assert_eq!(e.sched.jobs("t").len(), 2);
        assert_eq!(e.ledger.jobs(Some("t")).unwrap().len(), 2);
        let f = e.ledger.job_files().unwrap();
        assert!(
            f.iter().any(|f| f.tenant == "t" && f.error.is_some()),
            "{f:?}"
        );
        assert_eq!(e.due(at(10, 0)).len(), 2, "the last good jobs still run");
        e.write_checks(&job("a", "every 15m", ""));
        e.reload();
        assert_eq!(e.sched.jobs("t").len(), 1);
        assert!(
            e.ledger
                .job_files()
                .unwrap()
                .iter()
                .all(|f| f.error.is_none())
        );
    }

    #[test]
    fn first_load_error_is_shown() {
        let mut e = Env::new("");
        e.write_checks("[[job]]\nid = \"a\"\n");
        e.reload();
        assert!(e.sched.jobs("t").is_empty());
        assert!(e.ledger.jobs(Some("t")).unwrap().is_empty());
        let f = e.ledger.job_files().unwrap();
        let err = f
            .iter()
            .find(|f| f.tenant == "t")
            .unwrap()
            .error
            .clone()
            .unwrap();
        assert!(err.contains("schedule"), "{err}");
    }

    #[test]
    fn removed_job_and_tenant_leave_the_ledger() {
        let mut e = Env::new("");
        e.write_checks(&format!(
            "{}{}",
            job("a", "every 15m", ""),
            job("b", "every 1h", "")
        ));
        e.reload();
        e.write_checks(&job("a", "every 15m", "timeout = \"1m\""));
        e.reload();
        assert_eq!(e.ledger.jobs(Some("t")).unwrap().len(), 1);
        e.write_home("");
        e.reload();
        assert!(e.ledger.jobs(Some("t")).unwrap().is_empty());
        assert!(e.sched.jobs("t").is_empty());
        assert!(
            !e.ledger
                .job_files()
                .unwrap()
                .iter()
                .any(|f| f.tenant == "t")
        );
    }

    #[test]
    fn missing_file_means_no_jobs() {
        let mut e = Env::new("");
        e.reload();
        assert!(e.sched.jobs("t").is_empty());
        assert!(e.sched.root("t").is_some());
    }

    #[test]
    fn chef_jobs_come_from_kitchen_toml() {
        let mut e = Env::new(
            "[[job]]\nid = \"drift\"\nprompt = \"Weekly drift.\"\nschedule = \"0 9 * * 1\"\n",
        );
        e.reload();
        assert_eq!(e.sched.jobs(CHEF).len(), 1);
        assert_eq!(e.ledger.jobs(Some(CHEF)).unwrap().len(), 1);
        assert_eq!(e.sched.root(CHEF), Some(e.dir.path()));
    }

    #[test]
    fn chef_job_with_command_is_an_error() {
        let mut e = Env::new("[[job]]\nid = \"x\"\ncommand = [\"sh\"]\nschedule = \"every 1h\"\n");
        e.reload();
        assert!(e.sched.jobs(CHEF).is_empty());
        let f = e.ledger.job_files().unwrap();
        assert!(
            f.iter()
                .find(|f| f.tenant == CHEF)
                .unwrap()
                .error
                .as_deref()
                .unwrap()
                .contains("not allowed")
        );
    }
}
