//! The tenants' repos: `root` when it is a git repo, plus `repos` (a trailing `/*` expands to
//! direct subdirectories that are repos). Identity is the canonical common git dir.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::config::{Config, Tenant, normalize};

/// One git repo: its work tree top and its common git dir, both normalized
/// (`config::normalize`: forward slashes, no trailing slash, lower case where the file system
/// ignores case).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub top: String,
    pub common: String,
}

impl Repo {
    /// The repo's top as a path to run git in.
    pub fn dir(&self) -> PathBuf {
        PathBuf::from(&self.top)
    }

    /// The last path segment (`marketplace-webapp`, `acme-store.com`).
    pub fn name(&self) -> &str {
        self.top.rsplit('/').next().unwrap_or(&self.top)
    }
}

/// Run `git -C dir args`, no prompts (`GIT_TERMINAL_PROMPT=0`, `GH_PROMPT_DISABLED=1`).
/// Returns trimmed stdout; a non-zero exit is an error with stderr; past `timeout` the process
/// tree is killed and the call is an error saying "timed out".
pub fn git(dir: &Path, args: &[&str], timeout: Option<Duration>) -> anyhow::Result<String> {
    let mut full = vec!["-C", dir.to_str().unwrap_or_default()];
    full.extend_from_slice(args);
    run("git", dir, &full, timeout)
}

/// Run `program args` in `dir` under the rules of [`git`].
pub fn run(
    program: &str,
    dir: &Path,
    args: &[&str],
    timeout: Option<Duration>,
) -> anyhow::Result<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(program);
    cmd.current_dir(dir).args(args);
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    // Read both pipes on threads: a full pipe would block git while we wait.
    let mut out = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let ro = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let re = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    // Most calls take tens of milliseconds: look often at first, then less.
    let mut nap = Duration::from_millis(1);
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if timeout.is_some_and(|t| start.elapsed() >= t) {
            crate::inspector::runner::kill_tree(&mut child);
            let _ = child.wait();
            anyhow::bail!(
                "{program} {} timed out after {:?}",
                args.join(" "),
                timeout.unwrap_or_default()
            );
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(20));
    };
    let stdout = ro.join().unwrap_or_default();
    let stderr = re.join().unwrap_or_default();
    if !status.success() {
        anyhow::bail!("{program} {}: {}", args.join(" "), stderr.trim());
    }
    Ok(stdout.trim().to_string())
}

/// How many git (or `gh`) processes one kitchen command runs at once: the machine runs many
/// agents' work beside it.
const AT_ONCE: usize = 4;

/// `f` over `items` on at most [`AT_ONCE`] threads; the results in the items' order.
pub(crate) fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let work = || {
        let mut mine = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else {
                return mine;
            };
            mine.push((i, f(item)));
        }
    };
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..AT_ONCE.min(items.len()))
            .map(|_| s.spawn(work))
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    });
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

/// The git config has a `worktree` key, or may have one in a file it includes.
fn sets_work_tree(config: &[u8]) -> bool {
    String::from_utf8_lossy(config).lines().any(|l| {
        let l = l.trim_start().to_lowercase();
        // A key may follow its section on one line: `[core] worktree = x`.
        let key = l.rsplit(']').next().unwrap_or(&l).trim_start();
        let named = key.strip_prefix("worktree");
        l.starts_with("[include")
            || named.is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
    })
}

/// The repo at `dir` read without git (a start of it costs about 0.2 s on Windows): only a plain
/// checkout, its `.git` a directory of its own that sets no other work tree.
fn plain_repo(dir: &Path) -> Option<Repo> {
    let git_dir = dir.join(".git");
    if !git_dir.is_dir() || !git_dir.join("HEAD").is_file() || git_dir.join("commondir").exists() {
        return None;
    }
    if sets_work_tree(&std::fs::read(git_dir.join("config")).ok()?)
        || std::fs::read(git_dir.join("config.worktree")).is_ok_and(|c| sets_work_tree(&c))
    {
        return None;
    }
    Some(Repo {
        top: normalize(&canonical(dir)),
        common: normalize(&canonical(&git_dir)),
    })
}

/// The repo whose top is exactly `dir`, or None (not a repo, or a plain subdirectory of one).
pub(crate) fn repo_at(dir: &Path) -> Option<Repo> {
    // A work tree's top has a `.git`, a directory or a file.
    if !dir.is_dir() || !dir.join(".git").exists() {
        return None;
    }
    plain_repo(dir).or_else(|| asked_repo(dir))
}

fn asked_repo(dir: &Path) -> Option<Repo> {
    let top = git(dir, &["rev-parse", "--show-toplevel"], None).ok()?;
    if normalize(Path::new(&top)) != normalize(&canonical(dir)) {
        return None;
    }
    let common = git(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        None,
    )
    .ok()?;
    Some(Repo {
        top: normalize(Path::new(&top)),
        common: normalize(&canonical(Path::new(&common))),
    })
}

/// The canonical path without Windows' `\\?\` prefix (git prints plain drive paths).
pub(crate) fn canonical(p: &Path) -> PathBuf {
    let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = c.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => c,
    }
}

/// `root` when it is a repo, then each `repos` entry (`/*` expanded to direct subdirectories,
/// sorted); not-a-repo and missing paths skipped; duplicates by common dir collapse.
pub fn tenant_repos(t: &Tenant) -> Vec<Repo> {
    let mut dirs = vec![t.root.clone()];
    for r in &t.repos {
        let r = r.trim_end_matches(['/', '\\']);
        if let Some(parent) = r.strip_suffix("/*").or_else(|| r.strip_suffix("\\*")) {
            let mut subs: Vec<PathBuf> = std::fs::read_dir(parent)
                .map(|rd| {
                    rd.filter_map(Result::ok)
                        .map(|e| e.path())
                        .filter(|p| p.is_dir())
                        .collect()
                })
                .unwrap_or_default();
            subs.sort();
            dirs.extend(subs);
        } else {
            dirs.push(PathBuf::from(r));
        }
    }
    let mut out: Vec<Repo> = Vec::new();
    for d in dirs {
        if let Some(r) = repo_at(&d)
            && !out.iter().any(|o| o.common == r.common)
        {
            out.push(r);
        }
    }
    out
}

/// Every tenant's repos as `(tenant id, repo)`. One repo in two tenants is an error naming both.
pub fn repo_owners(cfg: &Config) -> anyhow::Result<Vec<(String, Repo)>> {
    let mut out: Vec<(String, Repo)> = Vec::new();
    for t in &cfg.tenants {
        for r in tenant_repos(t) {
            if let Some((other, _)) = out.iter().find(|(_, o)| o.common == r.common) {
                anyhow::bail!("repo {} is in two tenants: {other} and {}", r.top, t.id);
            }
            out.push((t.id.clone(), r));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Tenant;
    use crate::worktrees::testgit::init;

    fn tenant(id: &str, root: &std::path::Path, repos: &[String]) -> Tenant {
        let mut t = crate::commands::testkit::Kit::new().cfg.tenants.remove(0);
        t.id = id.into();
        t.root = root.to_path_buf();
        t.repos = repos.to_vec();
        t
    }

    fn s(p: &std::path::Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn repo_dir_keeps_the_path_case() {
        let d = tempfile::tempdir().unwrap();
        let dir = init(&d.path().join("MyRepo"));
        let r = repo_at(&dir).expect("a repo");
        assert!(r.dir().is_dir(), "{} must exist", r.dir().display());
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn normalize_keeps_case_on_linux() {
        assert_eq!(
            normalize(std::path::Path::new("/home/u/Projects/Shop/")),
            "/home/u/Projects/Shop"
        );
    }

    #[test]
    fn glob_expands_only_real_repos() {
        let d = tempfile::tempdir().unwrap();
        let parent = init(&d.path().join("parent"));
        init(&parent.join("a"));
        std::fs::create_dir_all(parent.join("b")).unwrap();
        let plain = d.path().join("root");
        std::fs::create_dir_all(&plain).unwrap();
        let t = tenant("t", &plain, &[format!("{}/*", s(&parent))]);
        let tops: Vec<String> = tenant_repos(&t).iter().map(|r| r.top.clone()).collect();
        assert_eq!(tops, vec![normalize(&canonical(&parent.join("a")))]);
    }

    #[test]
    fn a_repo_read_without_git_is_what_git_says() {
        let d = tempfile::tempdir().unwrap();
        let main = init(&d.path().join("Main"));
        assert!(plain_repo(&main).is_some());
        assert_eq!(plain_repo(&main), asked_repo(&main));
        // A linked worktree, and a repo whose work tree is elsewhere, are git's to tell.
        let wt = crate::worktrees::testgit::add_wt(&main, "x");
        assert_eq!(plain_repo(&wt), None);
        assert_eq!(repo_at(&wt).unwrap().common, repo_at(&main).unwrap().common);
        let odd = init(&d.path().join("odd"));
        let tree = d.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        crate::worktrees::testgit::run(&odd, &["config", "core.worktree", &s(&tree)]);
        assert_eq!(repo_at(&odd), None);
        // `extensions.worktreeConfig` alone moves nothing; a work tree set in its file does.
        crate::worktrees::testgit::run(&main, &["config", "extensions.worktreeConfig", "true"]);
        assert!(plain_repo(&main).is_some());
        assert_eq!(plain_repo(&main), asked_repo(&main));
        std::fs::write(main.join(".git/config.worktree"), "[core] worktree = x\n").unwrap();
        assert_eq!(plain_repo(&main), None);
        assert!(sets_work_tree(b"[include]\n\tpath = more"));
        std::fs::create_dir_all(main.join("sub")).unwrap();
        assert_eq!(repo_at(&main.join("sub")), None);
    }

    #[test]
    fn par_map_keeps_the_order_and_the_limit() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let items: Vec<u64> = (0..20).collect();
        let out = par_map(&items, |i| {
            most.fetch_max(now.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(Duration::from_millis(20 - i));
            now.fetch_sub(1, SeqCst);
            i * 2
        });
        assert_eq!(out, (0..20).map(|i| i * 2).collect::<Vec<_>>());
        assert!(most.into_inner() <= AT_ONCE);
        assert!(par_map(&[] as &[u64], |i| *i).is_empty());
    }

    #[test]
    fn root_that_is_not_a_repo_is_skipped() {
        let d = tempfile::tempdir().unwrap();
        let t = tenant("t", d.path(), &[]);
        assert!(tenant_repos(&t).is_empty());
    }

    #[test]
    fn root_that_is_a_repo_comes_first() {
        let d = tempfile::tempdir().unwrap();
        let root = init(&d.path().join("root"));
        let code = init(&d.path().join("code"));
        let t = tenant("t", &root, &[s(&code)]);
        let tops: Vec<String> = tenant_repos(&t).iter().map(|r| r.top.clone()).collect();
        assert_eq!(
            tops,
            vec![normalize(&canonical(&root)), normalize(&canonical(&code))]
        );
    }

    #[test]
    fn same_repo_twice_collapses() {
        let d = tempfile::tempdir().unwrap();
        let code = init(&d.path().join("code"));
        let plain = d.path().join("root");
        std::fs::create_dir_all(&plain).unwrap();
        let t = tenant("t", &plain, &[s(&code), format!("{}/", s(&code))]);
        assert_eq!(tenant_repos(&t).len(), 1);
    }

    #[test]
    fn missing_path_is_skipped() {
        let d = tempfile::tempdir().unwrap();
        let t = tenant("t", d.path(), &[s(&d.path().join("nope"))]);
        assert!(tenant_repos(&t).is_empty());
    }

    #[test]
    fn repo_in_two_tenants_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let code = init(&d.path().join("code"));
        let (ra, rb) = (d.path().join("ra"), d.path().join("rb"));
        std::fs::create_dir_all(&ra).unwrap();
        std::fs::create_dir_all(&rb).unwrap();
        let mut cfg = crate::commands::testkit::Kit::new().cfg;
        cfg.tenants = vec![
            tenant("alpha", &ra, &[s(&code)]),
            tenant("beta", &rb, &[s(&code)]),
        ];
        let e = repo_owners(&cfg).unwrap_err().to_string();
        assert!(e.contains("alpha") && e.contains("beta"), "{e}");
    }

    #[test]
    fn git_kills_a_call_past_its_timeout() {
        let d = tempfile::tempdir().unwrap();
        init(d.path());
        let t0 = std::time::Instant::now();
        let e = git(
            d.path(),
            &["-c", "alias.nap=!sleep 5", "nap"],
            Some(std::time::Duration::from_millis(300)),
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("timed out"), "{e}");
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(4),
            "killed, not waited for"
        );
        assert_eq!(
            git(d.path(), &["rev-parse", "--is-inside-work-tree"], None).unwrap(),
            "true"
        );
    }

    #[test]
    fn git_error_carries_stderr() {
        let d = tempfile::tempdir().unwrap();
        let e = git(d.path(), &["rev-parse", "HEAD"], None)
            .unwrap_err()
            .to_string();
        assert!(e.to_lowercase().contains("not a git repository"), "{e}");
    }
}
