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
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = ro.join().unwrap_or_default();
    let stderr = re.join().unwrap_or_default();
    if !status.success() {
        anyhow::bail!("{program} {}: {}", args.join(" "), stderr.trim());
    }
    Ok(stdout.trim().to_string())
}

/// The repo whose top is exactly `dir`, or None (not a repo, or a plain subdirectory of one).
pub(crate) fn repo_at(dir: &Path) -> Option<Repo> {
    if !dir.is_dir() {
        return None;
    }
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
        assert_eq!(tops, vec![crate::config::normalize(&parent.join("a"))]);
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
            vec![
                crate::config::normalize(&root),
                crate::config::normalize(&code)
            ]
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
