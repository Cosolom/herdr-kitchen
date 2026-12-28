//! Non-blocking process runner: the bus starts scripts as child processes and polls them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Local};

use super::envelope::Exit;
use crate::ledger::Purpose;
use crate::proctree::Tree;

#[derive(Clone, Debug)]
pub struct RunSpec {
    pub run_id: i64,
    pub purpose: Purpose,
    pub tenant: String,
    pub job: String,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub out_dir: PathBuf,
    pub prod: bool,
    pub timeout: Duration,
    pub env: RunEnv,
}

/// Which `KITCHEN_*` variables a run sees.
#[derive(Clone, Debug, PartialEq)]
pub enum RunEnv {
    /// A job: `KITCHEN_TENANT`, `KITCHEN_JOB`, `KITCHEN_RUN`, `KITCHEN_OUT` (and
    /// `KITCHEN_PROD` when `prod`).
    Job,
    /// A subtasks script: `KITCHEN_TENANT` and `KITCHEN_TASK` only.
    Subtasks { task: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub run_id: i64,
    pub purpose: Purpose,
    pub exit: Exit,
    pub stdout: String,
    pub truncated: bool,
}

pub trait Procs {
    fn start(&mut self, spec: RunSpec) -> anyhow::Result<()>;
    fn poll(&mut self) -> Vec<Finished>;
    fn running(&self, run_id: i64) -> bool;
}

/// How much of stdout a run's result carries (the file keeps everything).
pub const STDOUT_LIMIT: u64 = 1 << 20;

struct Proc {
    spec: RunSpec,
    tree: Tree,
    deadline: std::time::Instant,
    killed: bool,
}

/// Real child processes. A child past its deadline has its whole tree killed; it stays
/// tracked until `try_wait` reaps it.
#[derive(Default)]
pub struct OsProcs {
    procs: Vec<Proc>,
}

#[cfg_attr(not(windows), allow(dead_code))]
/// WSL's `bash.exe` launchers (System32, WindowsApps): they run Linux bash, which sees
/// neither the job's KITCHEN_* variables nor Windows paths. A job never means them.
fn is_wsl_launcher(p: &Path) -> bool {
    let name = |x: Option<&std::ffi::OsStr>| x.map(|s| s.to_string_lossy().to_ascii_lowercase());
    name(p.file_name()).as_deref() == Some("bash.exe")
        && matches!(
            name(p.parent().and_then(Path::file_name)).as_deref(),
            Some("system32" | "windowsapps")
        )
}

#[cfg_attr(not(windows), allow(dead_code))]
/// Find a bare program name on `path` in PATH order, as a shell would, trying `pathext`
/// extensions when the name has none. Windows' own search looks in System32 before PATH, so
/// `bash` would start WSL instead of Git bash. `None`: a name with a directory part, or not
/// found; the caller then passes the name through unchanged.
fn resolve_program(
    program: &str,
    path: Option<&std::ffi::OsStr>,
    pathext: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    if program.contains(['/', '\\']) {
        return None;
    }
    let mut exts: Vec<String> = vec![String::new()];
    if Path::new(program).extension().is_none() {
        let pathext = pathext
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
        exts = pathext
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase())
            .collect();
    }
    std::env::split_paths(path?)
        .flat_map(|dir| exts.iter().map(move |e| dir.join(format!("{program}{e}"))))
        .find(|c| c.is_file() && !is_wsl_launcher(c))
}

#[cfg_attr(not(windows), allow(dead_code))]
/// The program to start for a bare name on Windows: the PATH match, or `None` to pass the name
/// through. A bare `bash` with no Git bash on PATH is an error: passing it through would start
/// WSL's launcher after all.
fn program_path(
    program: &str,
    path: Option<&std::ffi::OsStr>,
    pathext: Option<&std::ffi::OsStr>,
) -> anyhow::Result<Option<PathBuf>> {
    let found = resolve_program(program, path, pathext);
    if found.is_none() && program.eq_ignore_ascii_case("bash") {
        anyhow::bail!("bash not found on PATH (Git bash)");
    }
    Ok(found)
}

fn read_head(path: &Path) -> (String, bool) {
    use std::io::Read;
    let mut buf = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(STDOUT_LIMIT + 1).read_to_end(&mut buf);
    }
    let truncated = buf.len() as u64 > STDOUT_LIMIT;
    buf.truncate(STDOUT_LIMIT as usize);
    (String::from_utf8_lossy(&buf).into_owned(), truncated)
}

impl Procs for OsProcs {
    fn start(&mut self, spec: RunSpec) -> anyhow::Result<()> {
        use anyhow::Context;
        let (program, args) = spec.argv.split_first().context("empty command")?;
        std::fs::create_dir_all(&spec.out_dir)
            .with_context(|| format!("creating {}", spec.out_dir.display()))?;
        let stdout = std::fs::File::create(spec.out_dir.join("stdout.txt"))?;
        let stderr = std::fs::File::create(spec.out_dir.join("stderr.txt"))?;
        #[cfg(windows)]
        let resolved = program_path(
            program,
            std::env::var_os("PATH").as_deref(),
            std::env::var_os("PATHEXT").as_deref(),
        )?;
        #[cfg(not(windows))]
        let resolved: Option<PathBuf> = None;
        let mut cmd = std::process::Command::new(resolved.as_deref().unwrap_or(Path::new(program)));
        cmd.args(args)
            .current_dir(&spec.cwd)
            .env("KITCHEN_TENANT", &spec.tenant)
            .stdin(std::process::Stdio::null())
            .stdout(stdout)
            .stderr(stderr);
        match &spec.env {
            RunEnv::Job => {
                cmd.env("KITCHEN_JOB", &spec.job)
                    .env("KITCHEN_RUN", spec.run_id.to_string())
                    .env("KITCHEN_OUT", &spec.out_dir)
                    .env_remove("KITCHEN_TASK");
                if spec.prod {
                    cmd.env("KITCHEN_PROD", "read");
                } else {
                    cmd.env_remove("KITCHEN_PROD");
                }
            }
            RunEnv::Subtasks { task } => {
                cmd.env("KITCHEN_TASK", task);
                for v in ["KITCHEN_JOB", "KITCHEN_RUN", "KITCHEN_OUT", "KITCHEN_PROD"] {
                    cmd.env_remove(v);
                }
            }
        }
        let tree = Tree::spawn(&mut cmd).with_context(|| format!("starting {program}"))?;
        let deadline = std::time::Instant::now() + spec.timeout;
        self.procs.push(Proc {
            spec,
            tree,
            deadline,
            killed: false,
        });
        Ok(())
    }

    fn poll(&mut self) -> Vec<Finished> {
        let now = std::time::Instant::now();
        let mut done = Vec::new();
        let mut i = 0;
        while i < self.procs.len() {
            let p = &mut self.procs[i];
            let exit = match p.tree.child.try_wait() {
                Ok(Some(_)) if p.killed => Some(Exit::Timeout),
                Ok(Some(status)) => Some(Exit::Code(status.code().unwrap_or(-1))),
                Ok(None) => {
                    if !p.killed && now >= p.deadline {
                        p.tree.kill();
                        p.killed = true;
                    }
                    None
                }
                Err(e) => Some(Exit::Failed(format!("waiting for the process: {e}"))),
            };
            match exit {
                Some(exit) => {
                    let p = self.procs.remove(i);
                    let (stdout, truncated) = read_head(&p.spec.out_dir.join("stdout.txt"));
                    done.push(Finished {
                        run_id: p.spec.run_id,
                        purpose: p.spec.purpose,
                        exit,
                        stdout,
                        truncated,
                    });
                }
                None => i += 1,
            }
        }
        done
    }

    fn running(&self, run_id: i64) -> bool {
        self.procs.iter().any(|p| p.spec.run_id == run_id)
    }
}

/// Scripted processes for tests: `start` records the spec, `finish` queues a result for the
/// next `poll`. Clones share state, so a test keeps a handle after boxing one.
#[cfg(test)]
#[derive(Clone, Default)]
pub struct FakeProcs {
    inner: std::rc::Rc<std::cell::RefCell<FakeInner>>,
}

#[cfg(test)]
#[derive(Default)]
struct FakeInner {
    started: Vec<RunSpec>,
    running: Vec<(i64, Purpose)>,
    finished: Vec<Finished>,
    fail_start: bool,
    polls: usize,
}

#[cfg(test)]
impl FakeProcs {
    pub fn started(&self) -> Vec<RunSpec> {
        self.inner.borrow().started.clone()
    }

    /// How many times `poll` ran.
    pub fn polls(&self) -> usize {
        self.inner.borrow().polls
    }

    /// The next `start` fails (a missing program).
    pub fn fail_next_start(&self) {
        self.inner.borrow_mut().fail_start = true;
    }

    /// End a started process with `exit` and `stdout`.
    pub fn finish(&self, run_id: i64, exit: Exit, stdout: &str) {
        let mut s = self.inner.borrow_mut();
        let pos = s
            .running
            .iter()
            .position(|(id, _)| *id == run_id)
            .expect("finish: no such running process");
        let (_, purpose) = s.running.remove(pos);
        s.finished.push(Finished {
            run_id,
            purpose,
            exit,
            stdout: stdout.into(),
            truncated: false,
        });
    }
}

#[cfg(test)]
impl Procs for FakeProcs {
    fn start(&mut self, spec: RunSpec) -> anyhow::Result<()> {
        let mut s = self.inner.borrow_mut();
        if std::mem::take(&mut s.fail_start) {
            anyhow::bail!(
                "starting {}: not found",
                spec.argv.first().cloned().unwrap_or_default()
            );
        }
        std::fs::create_dir_all(&spec.out_dir)?;
        s.running.push((spec.run_id, spec.purpose));
        s.started.push(spec);
        Ok(())
    }

    fn poll(&mut self) -> Vec<Finished> {
        let mut s = self.inner.borrow_mut();
        s.polls += 1;
        std::mem::take(&mut s.finished)
    }

    fn running(&self, run_id: i64) -> bool {
        self.inner
            .borrow()
            .running
            .iter()
            .any(|(id, _)| *id == run_id)
    }
}

const RUN_TIME: &str = "%Y%m%d-%H%M%S";

/// `<root>/.kitchen/runs/<job>/<YYYYMMDD-HHMMSS>-<run_id>`.
pub fn run_dir(root: &Path, job: &str, run_id: i64, at: DateTime<Local>) -> PathBuf {
    root.join(".kitchen")
        .join("runs")
        .join(job)
        .join(format!("{}-{run_id}", at.format(RUN_TIME)))
}

/// When a run directory's name says it was made (`YYYYMMDD-HHMMSS-<n>`).
fn run_time(name: &str) -> Option<DateTime<Local>> {
    let (stamp, id) = name.rsplit_once('-')?;
    id.parse::<u64>().ok()?;
    let t = chrono::NaiveDateTime::parse_from_str(stamp, RUN_TIME).ok()?;
    super::schedule::pick(t.and_local_timezone(Local))
}

fn is_real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir())
}

/// Delete run directories older than `older_than` by the time in their name. Only
/// `runs/<valid job id>/<YYYYMMDD-HHMMSS>-<n>` directories are touched (no links), never
/// one named in `keep` (runs an open escalation still points at).
pub fn prune_runs(root: &Path, older_than: Duration, keep: &HashSet<PathBuf>) -> usize {
    let runs = root.join(".kitchen").join("runs");
    let Ok(jobs) = std::fs::read_dir(&runs) else {
        return 0;
    };
    let cutoff = Local::now() - chrono::Duration::from_std(older_than).unwrap_or_default();
    let kept = |p: &Path| {
        keep.iter().any(|k| {
            k.file_name() == p.file_name()
                && k.parent().and_then(Path::file_name) == p.parent().and_then(Path::file_name)
        })
    };
    let mut n = 0;
    for job in jobs.flatten() {
        let name = job.file_name();
        if !name.to_str().is_some_and(super::config::valid_id) || !is_real_dir(&job.path()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(job.path()) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let old = e
                .file_name()
                .to_str()
                .and_then(run_time)
                .is_some_and(|t| t < cutoff);
            if old && is_real_dir(&p) && !kept(&p) && std::fs::remove_dir_all(&p).is_ok() {
                n += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn shell(script: &str) -> Vec<String> {
        if cfg!(windows) {
            vec!["cmd".into(), "/C".into(), script.into()]
        } else {
            vec!["sh".into(), "-c".into(), script.into()]
        }
    }

    fn spec(dir: &Path, argv: Vec<String>, prod: bool, timeout: Duration) -> RunSpec {
        RunSpec {
            run_id: 7,
            purpose: Purpose::Script,
            tenant: "t".into(),
            job: "server".into(),
            argv,
            cwd: dir.to_path_buf(),
            out_dir: dir.join("out"),
            prod,
            timeout,
            env: RunEnv::Job,
        }
    }

    fn wait(p: &mut OsProcs, within: Duration) -> Finished {
        let end = Instant::now() + within;
        loop {
            if let Some(f) = p.poll().pop() {
                return f;
            }
            assert!(Instant::now() < end, "no result within {within:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn runs_with_env_and_captures_stdout() {
        let d = tempfile::tempdir().unwrap();
        let script = if cfg!(windows) {
            "echo %KITCHEN_TENANT% %KITCHEN_JOB% %KITCHEN_RUN% %KITCHEN_OUT%"
        } else {
            "echo $KITCHEN_TENANT $KITCHEN_JOB $KITCHEN_RUN $KITCHEN_OUT"
        };
        let mut p = OsProcs::default();
        p.start(spec(
            d.path(),
            shell(script),
            false,
            Duration::from_secs(30),
        ))
        .unwrap();
        assert!(p.running(7));
        let f = wait(&mut p, Duration::from_secs(10));
        assert_eq!(
            (f.run_id, f.purpose, &f.exit, f.truncated),
            (7, Purpose::Script, &Exit::Code(0), false)
        );
        assert!(f.stdout.contains("t server 7"), "{}", f.stdout);
        assert!(f.stdout.contains("out"), "{}", f.stdout);
        assert!(d.path().join("out").join("stdout.txt").is_file());
        assert!(d.path().join("out").join("stderr.txt").is_file());
        assert!(!p.running(7));
    }

    #[test]
    fn subtasks_env_sets_task_and_hides_job_vars() {
        let d = tempfile::tempdir().unwrap();
        let script = if cfg!(windows) {
            "echo [%KITCHEN_TENANT%][%KITCHEN_TASK%][%KITCHEN_JOB%][%KITCHEN_OUT%]"
        } else {
            "echo [$KITCHEN_TENANT][$KITCHEN_TASK][$KITCHEN_JOB][$KITCHEN_OUT]"
        };
        let mut s = spec(d.path(), shell(script), false, Duration::from_secs(30));
        s.env = RunEnv::Subtasks {
            task: "HRB-705".into(),
        };
        s.purpose = Purpose::Subtasks;
        let mut p = OsProcs::default();
        p.start(s).unwrap();
        let f = wait(&mut p, Duration::from_secs(10));
        assert_eq!(f.purpose, Purpose::Subtasks);
        // cmd echoes an unset %VAR% literally; sh echoes it empty.
        let unset = |v: &str| {
            if cfg!(windows) {
                format!("[%{v}%]")
            } else {
                "[]".to_string()
            }
        };
        let want = format!(
            "[t][HRB-705]{}{}",
            unset("KITCHEN_JOB"),
            unset("KITCHEN_OUT")
        );
        assert!(f.stdout.contains(&want), "{} vs {want}", f.stdout);
    }

    #[test]
    fn bare_bash_without_git_bash_fails_clearly() {
        let tmp = tempfile::tempdir().unwrap();
        let sys = tmp.path().join("System32");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(sys.join("bash.exe"), "").unwrap();
        let path = path_of(&[&sys]);
        let err = format!("{:#}", program_path("bash", Some(&path), None).unwrap_err());
        assert!(err.contains("bash not found on PATH (Git bash)"), "{err}");
        assert_eq!(
            program_path("cmd", Some(&path_of(&[])), None).unwrap(),
            None
        );
    }

    #[test]
    fn exit_code_is_reported() {
        let d = tempfile::tempdir().unwrap();
        let mut p = OsProcs::default();
        p.start(spec(
            d.path(),
            shell("exit 3"),
            false,
            Duration::from_secs(30),
        ))
        .unwrap();
        assert_eq!(wait(&mut p, Duration::from_secs(10)).exit, Exit::Code(3));
    }

    #[test]
    fn prod_env_only_when_approved() {
        // The bus may itself run with KITCHEN_PROD set; a job without `prod` must not inherit it.
        unsafe { std::env::set_var("KITCHEN_PROD", "read") };
        let script = if cfg!(windows) {
            "echo [%KITCHEN_PROD%]"
        } else {
            "echo [$KITCHEN_PROD]"
        };
        for prod in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut p = OsProcs::default();
            p.start(spec(d.path(), shell(script), prod, Duration::from_secs(30)))
                .unwrap();
            let out = wait(&mut p, Duration::from_secs(10)).stdout;
            assert_eq!(out.contains("[read]"), prod, "prod={prod}: {out}");
        }
    }

    /// A background grandchild writes `marker` after 3 s; the script itself sleeps 30 s.
    const GRANDCHILD: (&str, &str) = (
        "start /B cmd /C ping -n 4 127.0.0.1 ^>nul ^& echo x ^> marker & ping -n 31 127.0.0.1 >nul",
        "(sleep 3; echo x > marker) & sleep 30",
    );

    fn grandchild() -> &'static str {
        if cfg!(windows) {
            GRANDCHILD.0
        } else {
            GRANDCHILD.1
        }
    }

    #[test]
    fn grandchild_writes_its_marker_when_left_alone() {
        // Control for `timeout_kills_the_whole_tree`: the grandchild really exists and writes.
        let d = tempfile::tempdir().unwrap();
        let mut p = OsProcs::default();
        p.start(spec(
            d.path(),
            shell(grandchild()),
            false,
            Duration::from_secs(6),
        ))
        .unwrap();
        assert_eq!(wait(&mut p, Duration::from_secs(10)).exit, Exit::Timeout);
        assert!(
            d.path().join("marker").exists(),
            "the control script wrote no marker"
        );
    }

    #[test]
    fn timeout_kills_the_whole_tree() {
        let d = tempfile::tempdir().unwrap();
        let script = grandchild();
        let mut p = OsProcs::default();
        let t0 = Instant::now();
        p.start(spec(d.path(), shell(script), false, Duration::from_secs(1)))
            .unwrap();
        let f = wait(&mut p, Duration::from_secs(5));
        assert_eq!(f.exit, Exit::Timeout);
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert!(!p.running(7));
        std::thread::sleep(Duration::from_secs(5));
        assert!(
            !d.path().join("marker").exists(),
            "the grandchild survived the timeout"
        );
    }

    /// Runs `script` past a 1 s timeout; whether it or anything it started wrote `marker`.
    fn marker_after_a_timeout(argv: Vec<String>) -> bool {
        let d = tempfile::tempdir().unwrap();
        let mut p = OsProcs::default();
        p.start(spec(d.path(), argv, false, Duration::from_secs(1)))
            .unwrap();
        assert_eq!(wait(&mut p, Duration::from_secs(10)).exit, Exit::Timeout);
        std::thread::sleep(Duration::from_secs(5));
        d.path().join("marker").exists()
    }

    #[test]
    fn timeout_kills_a_process_whose_parent_has_exited() {
        // The subshell between ends at once; nothing links the sleeper to the script any more.
        let script = "( (sleep 4; echo x > marker) & ); sleep 30";
        let sh = if cfg!(windows) { "bash" } else { "sh" };
        assert!(!marker_after_a_timeout(vec![
            sh.into(),
            "-c".into(),
            script.into()
        ]));
    }

    #[test]
    fn a_timed_out_script_does_not_reach_its_next_command() {
        // Killed one by one from the leaves, `ping` ends first and the script goes on.
        let script = if cfg!(windows) {
            "cmd /C ping -n 31 127.0.0.1 ^>nul ^& echo x ^> marker"
        } else {
            "sleep 30; echo x > marker"
        };
        assert!(!marker_after_a_timeout(shell(script)));
    }

    #[test]
    fn missing_program_fails_cleanly() {
        let d = tempfile::tempdir().unwrap();
        let mut p = OsProcs::default();
        match p.start(spec(
            d.path(),
            vec!["no-such-program-kitchen".into()],
            false,
            Duration::from_secs(5),
        )) {
            Err(_) => {}
            Ok(()) => assert!(matches!(
                wait(&mut p, Duration::from_secs(5)).exit,
                Exit::Failed(_)
            )),
        }
    }

    #[test]
    fn run_dir_names_the_job_time_and_run() {
        let at = Local.with_ymd_and_hms(2026, 11, 23, 9, 0, 5).unwrap();
        assert_eq!(
            run_dir(Path::new("/r"), "server", 42, at),
            Path::new("/r")
                .join(".kitchen")
                .join("runs")
                .join("server")
                .join("20261123-090005-42")
        );
    }

    #[test]
    fn prune_removes_old_finished_run_dirs_only() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let now = Local::now();
        let old = run_dir(root, "server", 1, now - chrono::Duration::days(20));
        let kept = run_dir(root, "server", 2, now - chrono::Duration::days(20));
        let fresh = run_dir(root, "server", 3, now - chrono::Duration::days(1));
        let foreign = root
            .join(".kitchen")
            .join("runs")
            .join("server")
            .join("notes");
        let odd_job = root
            .join(".kitchen")
            .join("runs")
            .join("..x")
            .join("20200101-000000-9");
        for p in [&old, &kept, &fresh, &foreign, &odd_job] {
            std::fs::create_dir_all(p).unwrap();
        }
        let keep = HashSet::from([kept.clone()]);
        assert_eq!(prune_runs(root, Duration::from_secs(14 * 86400), &keep), 1);
        assert!(!old.exists());
        assert!(kept.exists() && fresh.exists() && foreign.exists() && odd_job.exists());
    }

    fn path_of(dirs: &[&Path]) -> std::ffi::OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[test]
    fn resolve_program_skips_the_wsl_bash_launcher() {
        let tmp = tempfile::tempdir().unwrap();
        let sys = tmp.path().join("Windows").join("System32");
        let apps = tmp.path().join("WindowsApps");
        let git = tmp.path().join("Git").join("usr").join("bin");
        for d in [&sys, &apps, &git] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("bash.exe"), "").unwrap();
        }
        let path = path_of(&[&sys, &apps, &git]);
        assert_eq!(
            resolve_program("bash", Some(&path), None),
            Some(git.join("bash.exe"))
        );
    }

    #[test]
    fn resolve_program_follows_path_order_and_pathext() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("tool.cmd"), "").unwrap();
        std::fs::write(b.join("tool.exe"), "").unwrap();
        let path = path_of(&[&a, &b]);
        let ext = std::ffi::OsString::from(".COM;.EXE;.BAT;.CMD");
        assert_eq!(
            resolve_program("tool", Some(&path), Some(&ext)),
            Some(a.join("tool.cmd"))
        );
        assert_eq!(
            resolve_program("tool.exe", Some(&path), Some(&ext)),
            Some(b.join("tool.exe"))
        );
        assert_eq!(resolve_program("missing", Some(&path), Some(&ext)), None);
    }

    #[test]
    fn resolve_program_leaves_paths_alone() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("scripts")).unwrap();
        std::fs::write(tmp.path().join("scripts").join("x.exe"), "").unwrap();
        let path = path_of(&[tmp.path()]);
        assert_eq!(resolve_program("scripts/x.exe", Some(&path), None), None);
        assert_eq!(resolve_program("scripts\\x.exe", Some(&path), None), None);
    }

    /// The live bug: `bash` from the bus started WSL's launcher (System32 comes before PATH
    /// in Windows' own search), which saw neither KITCHEN_OUT nor the Windows paths.
    #[cfg(windows)]
    #[test]
    fn bash_jobs_run_git_bash_with_kitchen_out() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = OsProcs::default();
        let argv = vec![
            "bash".into(),
            "-c".into(),
            "echo ok > \"$KITCHEN_OUT/f.txt\"".into(),
        ];
        p.start(spec(tmp.path(), argv, false, Duration::from_secs(20)))
            .unwrap();
        assert_eq!(wait(&mut p, Duration::from_secs(20)).exit, Exit::Code(0));
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("out").join("f.txt"))
                .unwrap()
                .trim(),
            "ok"
        );
    }

    use chrono::TimeZone;
}
