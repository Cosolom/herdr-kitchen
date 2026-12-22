//! The bus side of subtasks: run each tenant's `subtasks_cmd` for every open cook task, on its
//! own runner (never the inspector's: `check_runs` is not involved), and store the result.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Local, Utc};

use crate::config::Config;
use crate::inspector::runner::{Finished, Procs, RunEnv, RunSpec};
use crate::ledger::{Ledger, Purpose, Role};

/// How long one script may run.
pub const TIMEOUT: Duration = Duration::from_secs(60);

type Key = (String, String);

struct KeyState {
    generation: u64,
    due: DateTime<Local>,
    running: Option<i64>,
    /// What the script is asked for (`KITCHEN_TASK`): the ref, else the task id.
    arg: String,
}

/// A list nobody polls and nobody tried for this long is dropped from the ledger.
const KEEP_LISTS: chrono::Duration = chrono::Duration::days(30);
/// How often the ledger is pruned.
const PRUNE_EVERY: chrono::Duration = chrono::Duration::hours(1);

pub struct Poller {
    state_dir: PathBuf,
    procs: Box<dyn Procs>,
    last_prune: Option<DateTime<Local>>,
    keys: HashMap<Key, KeyState>,
    /// Generation per key; it outlives `keys`, so a key that leaves and comes back gets a new one.
    gens: HashMap<Key, u64>,
    /// Running scripts: key, the generation they started under, their run directory.
    runs: HashMap<i64, (Key, u64, PathBuf)>,
    next_run: i64,
}

fn log(msg: String) {
    crate::logline::emit(
        crate::logline::Out::Stderr,
        &format!(
            "{} subtasks: {msg}",
            chrono::Local::now().format("%H:%M:%S")
        ),
    );
}

impl Poller {
    /// Run directories left by a previous bus (killed mid-run) are removed: no run of this
    /// poller exists yet.
    pub fn new(state_dir: PathBuf, procs: Box<dyn Procs>) -> Poller {
        let _ = std::fs::remove_dir_all(state_dir.join("subtasks"));
        Poller {
            state_dir,
            procs,
            last_prune: None,
            keys: HashMap::new(),
            gens: HashMap::new(),
            runs: HashMap::new(),
            next_run: 0,
        }
    }

    /// One pass with the bus's current config. Never fails: errors are logged.
    pub fn tick(&mut self, ledger: &Ledger, cfg: &Config, now: DateTime<Local>) {
        for f in self.procs.poll() {
            self.finished(ledger, &f, now);
        }
        match active_keys(ledger, cfg) {
            Ok(active) => self.sync_keys(active, now),
            Err(e) => log(format!("reading cooks: {e:#}")),
        }
        self.start_due(ledger, cfg, now);
        if self.last_prune.is_none_or(|t| now - t >= PRUNE_EVERY) {
            self.last_prune = Some(now);
            let keep: Vec<Key> = self.keys.keys().cloned().collect();
            if let Err(e) = ledger.prune_subtasks((now - KEEP_LISTS).with_timezone(&Utc), &keep) {
                log(format!("pruning lists: {e:#}"));
            }
        }
    }

    /// Store a finished run's result if its key is still polled under the same generation.
    fn finished(&mut self, ledger: &Ledger, f: &Finished, now: DateTime<Local>) {
        let Some((key, generation, dir)) = self.runs.remove(&f.run_id) else {
            return;
        };
        let current = self
            .keys
            .get_mut(&key)
            .filter(|k| k.generation == generation);
        if let Some(k) = current {
            k.running = None;
            let (tenant, task) = (&key.0, &key.1);
            let stderr = std::fs::read_to_string(dir.join("stderr.txt")).ok();
            let first = stderr
                .as_deref()
                .and_then(|s| s.lines().map(str::trim).find(|l| !l.is_empty()));
            let first = first.map(|l| l.chars().take(200).collect::<String>());
            let at = now.with_timezone(&Utc);
            let res = match super::run_error(&f.exit, first.as_deref()) {
                Some(err) => ledger.subtasks_failed(tenant, task, &err, at),
                None => match super::parse_output(&f.stdout, f.truncated, task) {
                    Ok(p) => ledger.subtasks_ok(tenant, task, &p.source, &p.items, at),
                    Err(err) => ledger.subtasks_failed(tenant, task, &err, at),
                },
            };
            if let Err(e) = res {
                log(format!("{tenant}/{task}: storing the list: {e:#}"));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Track the keys now active: a new key is due at once; a key that left gets a new
    /// generation, so a run it still has going is discarded when it ends.
    fn sync_keys(&mut self, active: HashMap<Key, String>, now: DateTime<Local>) {
        let gone: Vec<Key> = self
            .keys
            .keys()
            .filter(|k| !active.contains_key(*k))
            .cloned()
            .collect();
        for k in gone {
            self.keys.remove(&k);
            *self.gens.entry(k).or_default() += 1;
        }
        for (k, arg) in active {
            let generation = self.gens.get(&k).copied().unwrap_or_default();
            let s = self.keys.entry(k).or_insert(KeyState {
                generation,
                due: now,
                running: None,
                arg: arg.clone(),
            });
            // A ref learned later (`kitchen rename`) is asked for from the next run.
            s.arg = arg;
        }
    }

    fn start_due(&mut self, ledger: &Ledger, cfg: &Config, now: DateTime<Local>) {
        let due: Vec<Key> = self
            .keys
            .iter()
            .filter(|(_, s)| s.running.is_none() && s.due <= now)
            .map(|(k, _)| k.clone())
            .collect();
        for key in due {
            let Ok(t) = cfg.tenant(&key.0) else { continue };
            let Some(argv) = t.subtasks_cmd.clone() else {
                continue;
            };
            self.next_run += 1;
            let run_id = self.next_run;
            let dir = self.state_dir.join("subtasks").join(run_id.to_string());
            let spec = RunSpec {
                run_id,
                purpose: Purpose::Subtasks,
                tenant: key.0.clone(),
                job: String::new(),
                argv,
                cwd: t.root.clone(),
                out_dir: dir.clone(),
                prod: false,
                timeout: TIMEOUT,
                env: RunEnv::Subtasks {
                    task: self.keys[&key].arg.clone(),
                },
            };
            let every = chrono::Duration::from_std(t.subtasks_every())
                .unwrap_or(chrono::Duration::minutes(5));
            let state = self.keys.get_mut(&key).expect("due key exists");
            state.due = now + every;
            match self.procs.start(spec) {
                Ok(()) => {
                    state.running = Some(run_id);
                    self.runs.insert(run_id, (key, state.generation, dir));
                }
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&dir);
                    if let Err(e2) = ledger.subtasks_failed(
                        &key.0,
                        &key.1,
                        &format!("{e:#}"),
                        now.with_timezone(&Utc),
                    ) {
                        log(format!("{}/{}: {e2:#}", key.0, key.1));
                    }
                }
            }
        }
    }
}

/// (tenant, task) of every open, pane-bound cook that tracks a tracker task in a tenant with
/// `subtasks_cmd`. Scheduled cooks (`job` set) carry an inspector run id, not a tracker id.
/// Open cook tasks to poll, keyed by (tenant, task id), each with what the script is asked
/// for: the task's tracker number when it has one, else its id (spec
/// 2026-12-10-kitchen-names-and-steps §6).
fn active_keys(ledger: &Ledger, cfg: &Config) -> anyhow::Result<HashMap<Key, String>> {
    let with_cmd: HashSet<&str> = cfg
        .tenants
        .iter()
        .filter(|t| t.subtasks_cmd.is_some())
        .map(|t| t.id.as_str())
        .collect();
    let mut out = HashMap::new();
    for a in ledger
        .pane_agents()?
        .into_iter()
        .filter(|a| a.role == Role::Cook && a.job.is_none())
    {
        let (Some(tenant), Some(task)) = (a.tenant, a.task_id) else {
            continue;
        };
        let task = task.trim().to_string();
        if task.is_empty() || !with_cmd.contains(tenant.as_str()) {
            continue;
        }
        // The cook's newest task row, open or done: a done cook's list keeps polling and must
        // still ask for the tracker number, not the kitchen id (`intake-N`).
        let r#ref = ledger
            .task_of(a.id)?
            .filter(|t| t.task_id.trim() == task)
            .and_then(|t| t.r#ref);
        // An intake with no tracker task yet has nothing to ask the tracker for.
        if r#ref.is_none() && crate::intake::is_intake(&task) {
            continue;
        }
        out.insert((tenant, task.clone()), r#ref.unwrap_or(task));
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::envelope::Exit;
    use crate::inspector::runner::FakeProcs;
    use crate::ledger::{NewAgent, Phase};

    const SPEC: &str = r#"{"source":"youtrack","items":[
        {"id":"HRB-707","parent":"HRB-705","title":"a","state":"done"},
        {"id":"HRB-731","parent":"HRB-707","title":"b","state":"open"}]}"#;

    struct H {
        _dir: tempfile::TempDir,
        root: PathBuf,
        state: PathBuf,
        cfg: Config,
        l: Ledger,
        fake: FakeProcs,
        p: Poller,
        t0: DateTime<Local>,
    }

    fn harness() -> H {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("nova");
        let state = dir.path().join("state");
        std::fs::create_dir_all(&root).unwrap();
        let toml = format!(
            "[[tenant]]\nid = \"nova\"\nworkspace = \"nova\"\nroot = {:?}\nsubtasks_cmd = [\"bash\", \"s.sh\"]\n\n\
             [[tenant]]\nid = \"acme\"\nworkspace = \"acme\"\nroot = {:?}\n",
            root.display().to_string(),
            root.display().to_string()
        );
        std::fs::write(dir.path().join("kitchen.toml"), toml).unwrap();
        let cfg = crate::config::load(dir.path()).unwrap();
        let fake = FakeProcs::default();
        let p = Poller::new(state.clone(), Box::new(fake.clone()));
        let t0 = "2026-11-26T10:00:00+03:00"
            .parse::<DateTime<chrono::FixedOffset>>()
            .unwrap()
            .with_timezone(&Local);
        H {
            _dir: dir,
            root,
            state,
            cfg,
            l: Ledger::open_memory().unwrap(),
            fake,
            p,
            t0,
        }
    }

    impl H {
        fn cook(&self, tenant: Option<&str>, task: Option<&str>) -> i64 {
            let n = self.l.live_agents().unwrap().len();
            self.l
                .register_agent(NewAgent {
                    tenant: tenant.map(String::from),
                    role: Some(Role::Cook),
                    pane_id: format!("p{n}"),
                    name: format!("cook{n}"),
                    task_id: task.map(String::from),
                    ..Default::default()
                })
                .unwrap()
        }

        fn tick(&mut self, min: i64) {
            let at = self.t0 + chrono::Duration::minutes(min);
            self.p.tick(&self.l, &self.cfg, at);
        }

        fn started(&self) -> Vec<RunSpec> {
            self.fake.started()
        }

        fn list(&self, task: &str) -> Option<crate::ledger::SubtaskList> {
            self.l.subtask_list("nova", task).unwrap()
        }
    }

    #[test]
    fn polls_each_open_cook_task_once() {
        let mut h = harness();
        h.cook(Some("nova"), Some("HRB-705"));
        h.cook(Some("nova"), Some("HRB-705"));
        h.cook(Some("nova"), Some("HRB-712"));
        h.tick(0);
        let s = h.started();
        assert_eq!(s.len(), 2, "{s:?}");
        let tasks: Vec<_> = s.iter().map(|r| r.env.clone()).collect();
        assert!(tasks.contains(&RunEnv::Subtasks {
            task: "HRB-705".into()
        }));
        assert!(tasks.contains(&RunEnv::Subtasks {
            task: "HRB-712".into()
        }));
        for r in &s {
            assert_eq!(
                (r.purpose, &r.tenant, &r.cwd, r.timeout),
                (Purpose::Subtasks, &"nova".to_string(), &h.root, TIMEOUT)
            );
            assert_eq!(r.argv, vec!["bash".to_string(), "s.sh".to_string()]);
            assert!(
                r.out_dir.starts_with(h.state.join("subtasks")),
                "{:?}",
                r.out_dir
            );
        }
    }

    #[test]
    fn skips_scheduled_blank_and_tenantless_cooks() {
        let mut h = harness();
        let sched = h.cook(Some("nova"), Some("server-1126-1000"));
        h.l.set_agent_job(sched, "server").unwrap();
        h.cook(Some("nova"), Some("  "));
        h.cook(Some("nova"), None);
        h.cook(None, Some("HRB-1"));
        h.tick(0);
        assert!(h.started().is_empty(), "{:?}", h.started());
    }

    #[test]
    fn script_gets_the_ref() {
        let mut h = harness();
        let c = h.cook(Some("nova"), Some("fix-x"));
        h.l.create_task("nova", "fix-x", "x", c).unwrap();
        let row = h.l.open_task_row(c).unwrap().unwrap();
        h.l.set_task_names(row, Some("HRB-705"), "seo").unwrap();
        h.tick(0);
        let run = h.started()[0].clone();
        assert_eq!(
            run.env,
            RunEnv::Subtasks {
                task: "HRB-705".into()
            }
        );
        h.fake.finish(run.run_id, Exit::Code(0), SPEC);
        h.tick(1);
        assert!(
            h.list("fix-x").is_some(),
            "the list is keyed by the task id"
        );
    }

    #[test]
    fn a_done_task_keeps_its_ref() {
        // Found live: acme's cook on `intake-10` (ref ACME-3780) said done, and the next run
        // asked YouTrack for `intake-10` (HTTP 404).
        let mut h = harness();
        let c = h.cook(Some("nova"), Some("intake-10"));
        h.l.create_task("nova", "intake-10", "x", c).unwrap();
        let row = h.l.open_task_row(c).unwrap().unwrap();
        h.l.set_task_names(row, Some("HRB-705"), "seo").unwrap();
        h.l.finish_task(c, "done", None, None, "").unwrap();
        h.tick(0);
        assert_eq!(
            h.started()[0].env,
            RunEnv::Subtasks {
                task: "HRB-705".into()
            }
        );
    }

    #[test]
    fn an_intake_without_a_ref_is_not_polled() {
        let mut h = harness();
        let c = h.cook(Some("nova"), Some("intake-3"));
        h.l.create_task("nova", "intake-3", "x", c).unwrap();
        h.tick(0);
        assert!(h.started().is_empty(), "{:?}", h.started());
    }

    #[test]
    fn skips_tenants_without_cmd() {
        let mut h = harness();
        h.cook(Some("acme"), Some("ACME-1"));
        h.tick(0);
        assert!(h.started().is_empty());
    }

    #[test]
    fn success_writes_the_list_and_deletes_the_run_dir() {
        let mut h = harness();
        h.cook(Some("nova"), Some("HRB-705"));
        h.tick(0);
        let run = h.started()[0].clone();
        assert!(run.out_dir.is_dir());
        h.fake.finish(run.run_id, Exit::Code(0), SPEC);
        h.tick(1);
        let s = h.list("HRB-705").unwrap();
        assert_eq!(
            (s.items.len(), s.source.as_str(), s.error.as_deref()),
            (2, "youtrack", None)
        );
        assert!(!run.out_dir.exists(), "the run dir is removed");
    }

    #[test]
    fn failure_writes_error_and_next_run_waits_the_interval() {
        let mut h = harness();
        h.cook(Some("nova"), Some("HRB-705"));
        h.tick(0);
        let run = h.started()[0].clone();
        std::fs::write(run.out_dir.join("stderr.txt"), "\n401 Unauthorized\nmore\n").unwrap();
        h.fake.finish(run.run_id, Exit::Code(1), "");
        h.tick(1);
        assert_eq!(
            h.list("HRB-705").unwrap().error.as_deref(),
            Some("exit 1: 401 Unauthorized")
        );
        h.tick(4);
        assert_eq!(
            h.started().len(),
            1,
            "not due before 5 minutes from the last attempt"
        );
        h.tick(5);
        assert_eq!(h.started().len(), 2);
    }

    #[test]
    fn bad_output_keeps_the_last_good_list() {
        let mut h = harness();
        h.cook(Some("nova"), Some("HRB-705"));
        h.tick(0);
        h.fake.finish(h.started()[0].run_id, Exit::Code(0), SPEC);
        h.tick(1);
        h.tick(5);
        let bad = r#"{"items":[{"id":"X","parent":"HRB-705","title":"t","state":"wip"}]}"#;
        h.fake.finish(h.started()[1].run_id, Exit::Code(0), bad);
        h.tick(6);
        let s = h.list("HRB-705").unwrap();
        assert_eq!(s.items.len(), 2);
        assert_eq!(s.error.as_deref(), Some(r#"item X: unknown state "wip""#));
    }

    #[test]
    fn one_run_per_key_at_a_time() {
        let mut h = harness();
        h.cook(Some("nova"), Some("HRB-705"));
        h.tick(0);
        h.tick(6);
        h.tick(12);
        assert_eq!(h.started().len(), 1);
    }

    #[test]
    fn closing_one_of_two_cooks_keeps_polling() {
        let mut h = harness();
        let a = h.cook(Some("nova"), Some("HRB-705"));
        h.cook(Some("nova"), Some("HRB-705"));
        h.tick(0);
        h.l.close_agent(a, "done").unwrap();
        h.fake.finish(h.started()[0].run_id, Exit::Code(0), SPEC);
        h.tick(1);
        assert_eq!(
            h.list("HRB-705").unwrap().items.len(),
            2,
            "the key stayed: the result counts"
        );
        h.tick(5);
        assert_eq!(h.started().len(), 2);
    }

    #[test]
    fn late_result_after_key_left_and_came_back_is_discarded() {
        let mut h = harness();
        let a = h.cook(Some("nova"), Some("HRB-705"));
        h.tick(0);
        let old = h.started()[0].clone();
        h.l.close_agent(a, "done").unwrap();
        h.tick(1);
        h.cook(Some("nova"), Some("HRB-705"));
        h.tick(2);
        assert_eq!(
            h.started().len(),
            2,
            "a key that comes back starts a fresh run"
        );
        h.fake.finish(old.run_id, Exit::Code(0), SPEC);
        h.tick(3);
        assert_eq!(
            h.list("HRB-705"),
            None,
            "the old generation's result is dropped"
        );
        assert!(!old.out_dir.exists());
    }

    #[test]
    fn start_failure_is_recorded() {
        let mut h = harness();
        h.cook(Some("nova"), Some("HRB-705"));
        h.fake.fail_next_start();
        h.tick(0);
        let e = h.list("HRB-705").unwrap().error.unwrap();
        assert!(e.contains("not found"), "{e}");
    }

    #[test]
    fn inspector_runs_are_untouched() {
        let mut h = harness();
        let rid =
            h.l.begin_run(
                "nova",
                "server",
                Purpose::Script,
                Phase::Script,
                None,
                false,
            )
            .unwrap();
        let before = format!("{:?}", h.l.run(rid).unwrap());
        h.cook(Some("nova"), Some("HRB-705"));
        h.tick(0);
        let run = h.started()[0].clone();
        assert_eq!(run.run_id, rid, "same numeric id as the inspector's run");
        h.fake.finish(run.run_id, Exit::Code(0), SPEC);
        h.tick(1);
        assert_eq!(format!("{:?}", h.l.run(rid).unwrap()), before);
        assert!(h.list("HRB-705").is_some());
    }

    #[test]
    fn stale_run_dirs_are_cleared_at_start() {
        let h = harness();
        let stale = h.state.join("subtasks").join("3");
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join("stdout.txt"), "old").unwrap();
        let _p = Poller::new(h.state.clone(), Box::new(FakeProcs::default()));
        assert!(
            !stale.exists(),
            "a killed bus's run dirs go when the next one starts"
        );
    }

    #[test]
    fn lists_of_long_gone_tasks_are_pruned() {
        let mut h = harness();
        let old = h.t0.with_timezone(&Utc) - chrono::Duration::days(31);
        h.l.subtasks_failed("nova", "HRB-1", "boom", old).unwrap();
        let a = h.cook(Some("nova"), Some("HRB-2"));
        h.l.subtasks_failed("nova", "HRB-2", "boom", old).unwrap();
        h.tick(0);
        assert_eq!(
            h.list("HRB-1"),
            None,
            "no cook and untouched for 30 days: pruned"
        );
        assert!(
            h.list("HRB-2").is_some(),
            "an open cook's list stays however old"
        );
        let _ = a;
    }

    #[test]
    fn utc_now_is_written() {
        let mut h = harness();
        h.cook(Some("nova"), Some("HRB-705"));
        h.tick(0);
        h.fake.finish(h.started()[0].run_id, Exit::Code(0), SPEC);
        h.tick(1);
        let want: DateTime<Utc> = (h.t0 + chrono::Duration::minutes(1)).with_timezone(&Utc);
        assert_eq!(h.list("HRB-705").unwrap().ok_at, Some(want));
    }
}
