//! Registered worktrees of the tenants' repos, leftovers beside them, and each worktree's
//! state (spec 2026-12-05-kitchen-worktrees §6).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::repos::{Repo, git, run};
use crate::config::normalize;

/// Network calls: a fetch, a `gh` call.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(20);
pub const GH_TIMEOUT: Duration = Duration::from_secs(10);

/// A linked worktree registered in `repo` (main checkouts are not listed).
#[derive(Debug, Clone, PartialEq)]
pub struct Registered {
    pub repo: Repo,
    pub path: PathBuf,
    /// None when detached.
    pub branch: Option<String>,
    pub head: String,
    pub locked: bool,
    pub missing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pr {
    Open,
    Closed,
    Merged,
    None,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    InUse,
    Dirty,
    Busy,
    Merged,
    Unmerged {
        ahead: u32,
        upstream: Option<String>,
        pr: Pr,
    },
    Unknown(String),
    Missing,
}

/// A repo's pull request lookup: the newest PR whose head is `branch`, with its head OID.
pub trait Gh {
    fn pr(&self, repo_top: &Path, branch: &str) -> anyhow::Result<Option<(Pr, String)>>;
}

/// `gh pr list` in the repo (10 s, no prompts).
pub struct RealGh;

impl Gh for RealGh {
    fn pr(&self, repo_top: &Path, branch: &str) -> anyhow::Result<Option<(Pr, String)>> {
        let out = run(
            "gh",
            repo_top,
            &[
                "pr",
                "list",
                "--state",
                "all",
                "--head",
                branch,
                "--json",
                "state,headRefOid",
                "--limit",
                "1",
            ],
            Some(GH_TIMEOUT),
        )?;
        let v: serde_json::Value = serde_json::from_str(&out)?;
        let Some(p) = v.as_array().and_then(|a| a.first()) else {
            return Ok(None);
        };
        let state = match p.get("state").and_then(|s| s.as_str()).unwrap_or_default() {
            "MERGED" => Pr::Merged,
            "CLOSED" => Pr::Closed,
            "OPEN" => Pr::Open,
            _ => Pr::Unknown,
        };
        Ok(Some((
            state,
            p.get("headRefOid")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string(),
        )))
    }
}

/// What the merge check needs of a repo: whether its default branch is fresh, and its name.
#[derive(Debug, Clone)]
pub struct Facts {
    pub fetched: Result<(), String>,
    /// `main`, `master`, ... (the branch name on `origin`).
    pub default: Option<String>,
}

/// The branch `origin/HEAD` names; no guessing (`main`/`master`) when it is unset.
fn default_branch(top: &Path) -> Option<String> {
    git(
        top,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        None,
    )
    .ok()?
    .strip_prefix("origin/")
    .map(str::to_string)
}

/// Why a repo has no default branch, with the fix.
pub const NO_DEFAULT: &str = "no origin/HEAD (`git remote set-head origin -a`)";

/// Facts from local refs only (no network).
pub fn local_facts(repo: &Repo) -> Facts {
    Facts {
        fetched: Ok(()),
        default: default_branch(&repo.dir()),
    }
}

/// `git fetch origin <default>` into `refs/remotes/origin/<default>` whatever the configured
/// refspec (20 s, no prune), then the facts.
pub fn fetch(repo: &Repo) -> Facts {
    let top = repo.dir();
    let Some(default) = default_branch(&top) else {
        return Facts {
            fetched: Err(NO_DEFAULT.into()),
            default: None,
        };
    };
    let spec = format!("+refs/heads/{default}:refs/remotes/origin/{default}");
    let fetched = git(
        &top,
        &["fetch", "-q", "--no-prune", "origin", &spec],
        Some(FETCH_TIMEOUT),
    )
    .map(|_| ())
    .map_err(|e| format!("fetch failed: {e}"));
    Facts {
        fetched,
        default: Some(default),
    }
}

/// Every linked worktree of `repos`, keyed by repo (`git worktree list --porcelain`).
pub fn index(repos: &[Repo]) -> Vec<Registered> {
    let mut out = Vec::new();
    for r in repos {
        let Ok(text) = git(&r.dir(), &["worktree", "list", "--porcelain"], None) else {
            continue;
        };
        for (i, block) in text.split("\n\n").enumerate() {
            if i == 0 {
                continue; // the main checkout
            }
            let mut w = Registered {
                repo: r.clone(),
                path: PathBuf::new(),
                branch: None,
                head: String::new(),
                locked: false,
                missing: false,
            };
            for line in block.lines() {
                if let Some(p) = line.strip_prefix("worktree ") {
                    w.path = PathBuf::from(p);
                } else if let Some(h) = line.strip_prefix("HEAD ") {
                    w.head = h.to_string();
                } else if let Some(b) = line.strip_prefix("branch ") {
                    w.branch = Some(b.trim_start_matches("refs/heads/").to_string());
                } else if line == "locked" || line.starts_with("locked ") {
                    w.locked = true;
                }
            }
            if w.path.as_os_str().is_empty() {
                continue;
            }
            w.missing = !w.path.is_dir();
            out.push(w);
        }
    }
    out
}

/// Directories in `<repo>/.claude/worktrees/` that are no registered worktree of any repo in
/// scope, with whether each is empty. Plain files (`.gitkeep`) are not leftovers.
pub fn leftovers(repos: &[Repo], index: &[Registered]) -> Vec<(PathBuf, bool)> {
    let known: Vec<String> = index.iter().map(|r| normalize(&r.path)).collect();
    let mut out = Vec::new();
    for r in repos {
        let Ok(rd) = std::fs::read_dir(r.dir().join(".claude").join("worktrees")) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            let p = e.path();
            if !p.is_dir() || known.contains(&normalize(&p)) {
                continue;
            }
            let empty = std::fs::read_dir(&p).is_ok_and(|mut d| d.next().is_none());
            out.push((p, empty));
        }
    }
    out
}

/// The path is not under `<repo>/.claude/worktrees/`.
pub fn misplaced(r: &Registered) -> bool {
    !normalize(&r.path).starts_with(&format!("{}/.claude/worktrees/", r.repo.top))
}

fn busy(path: &Path) -> bool {
    let Ok(gd) = git(path, &["rev-parse", "--absolute-git-dir"], None) else {
        return true;
    };
    let gd = PathBuf::from(gd);
    [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
    ]
    .iter()
    .any(|f| gd.join(f).exists())
}

/// Tracked changes and untracked files (ignored files do not count), minus kitchen's own
/// `.claude/settings.local.json` copy while it equals `settings_src`. A tracked file whose
/// only difference from HEAD is CR at line ends (an `eol` attribute added after the file was
/// committed with CRLF) is not work: git shows it modified in every checkout.
pub(crate) fn dirty(path: &Path, settings_src: Option<&Path>) -> anyhow::Result<bool> {
    let out = git(path, &["status", "--porcelain", "-uall"], None)?;
    let copy = path.join(".claude").join("settings.local.json");
    let same_copy = settings_src.is_some_and(
        |s| matches!((std::fs::read(s), std::fs::read(&copy)), (Ok(a), Ok(b)) if a == b),
    );
    let lines: Vec<&str> = out
        .lines()
        .filter(|l| !(same_copy && l.trim_end().ends_with(".claude/settings.local.json")))
        .collect();
    if lines.iter().any(|l| l.starts_with("??")) {
        return Ok(true);
    }
    if lines.is_empty() {
        return Ok(false);
    }
    let mut args = vec!["diff", "HEAD", "--ignore-cr-at-eol", "--quiet", "--", "."];
    if same_copy {
        args.push(":(exclude).claude/settings.local.json");
    }
    Ok(git(path, &args, None).is_err())
}

/// The number of ignored entries in the worktree (shown, never blocking).
pub fn ignored_count(path: &Path) -> usize {
    git(path, &["status", "--porcelain", "--ignored"], None)
        .map_or(0, |s| s.lines().filter(|l| l.starts_with("!!")).count())
}

/// The state of one worktree: Missing, InUse, Busy, Dirty, then the merge check.
pub fn classify(
    r: &Registered,
    facts: &Facts,
    gh: &dyn Gh,
    in_use: bool,
    settings_src: Option<&Path>,
) -> State {
    if r.missing {
        return State::Missing;
    }
    if in_use {
        return State::InUse;
    }
    if r.locked || busy(&r.path) {
        return State::Busy;
    }
    match dirty(&r.path, settings_src) {
        Ok(true) => return State::Dirty,
        Ok(false) => {}
        Err(e) => return State::Unknown(format!("status failed: {e}")),
    }
    if let Err(e) = &facts.fetched {
        return State::Unknown(e.clone());
    }
    let Some(default) = &facts.default else {
        return State::Unknown(NO_DEFAULT.into());
    };
    let base = format!("refs/remotes/origin/{default}");
    if git(
        &r.path,
        &["merge-base", "--is-ancestor", "HEAD", &base],
        None,
    )
    .is_ok()
    {
        return State::Merged;
    }
    let pr = match &r.branch {
        Some(b) => match gh.pr(&r.repo.dir(), b) {
            Ok(Some((Pr::Merged, oid))) if oid == r.head => return State::Merged,
            Ok(Some((p, _))) => p,
            Ok(None) => Pr::None,
            Err(_) => Pr::Unknown,
        },
        None => Pr::None,
    };
    let ahead = git(
        &r.path,
        &["rev-list", "--count", &format!("{base}..HEAD")],
        None,
    )
    .ok()
    .and_then(|s| s.parse().ok())
    .unwrap_or(0);
    let upstream = r.branch.as_ref().and_then(|b| {
        git(
            &r.path,
            &[
                "for-each-ref",
                "--format=%(upstream:short)%(upstream:track)",
                &format!("refs/heads/{b}"),
            ],
            None,
        )
        .ok()
        .filter(|s| !s.is_empty())
    });
    State::Unmerged {
        ahead,
        upstream,
        pr,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktrees::testgit::{add_wt, clone_with_origin, commit, init, run};
    use std::cell::RefCell;

    fn repo(p: &Path) -> Repo {
        crate::worktrees::repos::repo_at(p).expect("a repo")
    }

    fn only(r: &Repo) -> Registered {
        let mut v = index(std::slice::from_ref(r));
        assert_eq!(v.len(), 1, "{v:?}");
        v.remove(0)
    }

    struct NoGh;
    impl Gh for NoGh {
        fn pr(&self, _: &Path, _: &str) -> anyhow::Result<Option<(Pr, String)>> {
            Ok(None)
        }
    }

    struct FakeGh(RefCell<Option<(Pr, String)>>);
    impl Gh for FakeGh {
        fn pr(&self, _: &Path, _: &str) -> anyhow::Result<Option<(Pr, String)>> {
            Ok(self.0.borrow().clone())
        }
    }

    fn state(r: &Registered, gh: &dyn Gh) -> State {
        classify(r, &fetch(&r.repo), gh, false, None)
    }

    #[test]
    fn no_origin_head_means_no_default_branch() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        run(&c, &["remote", "set-head", "origin", "-d"]);
        assert_eq!(local_facts(&repo(&c)).default, None);
    }

    #[test]
    fn fetch_updates_origin_default_under_a_narrow_refspec() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        run(
            &c,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/none:refs/remotes/origin/none",
            ],
        );
        let other = d.path().join("other");
        run(
            d.path(),
            &[
                "clone",
                "-q",
                "-c",
                "core.autocrlf=false",
                &d.path().join("origin.git").to_string_lossy(),
                &other.to_string_lossy(),
            ],
        );
        run(&other, &["config", "user.email", "t@t"]);
        run(&other, &["config", "user.name", "t"]);
        let tip = commit(&other, "n");
        run(&other, &["push", "-q", "origin", "main"]);
        assert!(fetch(&repo(&c)).fetched.is_ok());
        assert_eq!(run(&c, &["rev-parse", "refs/remotes/origin/main"]), tip);
    }

    #[test]
    fn merged_when_head_is_on_origin_default() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        commit(&wt, "f");
        run(&wt, &["push", "-q", "origin", "x:main"]);
        assert_eq!(state(&only(&repo(&c)), &NoGh), State::Merged);
    }

    #[test]
    fn new_commit_after_squash_merged_pr_is_unmerged() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        let old = commit(&wt, "f");
        commit(&wt, "g");
        let gh = FakeGh(RefCell::new(Some((Pr::Merged, old))));
        match state(&only(&repo(&c)), &gh) {
            State::Unmerged { pr, ahead, .. } => assert_eq!((pr, ahead), (Pr::Merged, 2)),
            s => panic!("must not be merged: {s:?}"),
        }
    }

    #[test]
    fn merged_pr_with_same_head_is_merged() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        let head = commit(&wt, "f");
        let gh = FakeGh(RefCell::new(Some((Pr::Merged, head))));
        assert_eq!(state(&only(&repo(&c)), &gh), State::Merged);
    }

    #[test]
    fn closed_pr_is_never_merged() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        let head = commit(&wt, "f");
        let gh = FakeGh(RefCell::new(Some((Pr::Closed, head))));
        assert!(matches!(
            state(&only(&repo(&c)), &gh),
            State::Unmerged { pr: Pr::Closed, .. }
        ));
    }

    #[test]
    fn untracked_file_is_dirty_but_ignored_build_output_is_not() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        std::fs::write(wt.join(".gitignore"), "vendor/\n").unwrap();
        run(&wt, &["add", ".gitignore"]);
        run(&wt, &["commit", "-q", "-m", "ignore"]);
        run(&wt, &["push", "-q", "origin", "x:main"]);
        std::fs::create_dir_all(wt.join("vendor")).unwrap();
        std::fs::write(wt.join("vendor").join("lib.php"), "x").unwrap();
        assert_eq!(
            state(&only(&repo(&c)), &NoGh),
            State::Merged,
            "ignored output does not block"
        );
        std::fs::write(wt.join("note.txt"), "x").unwrap();
        assert_eq!(state(&only(&repo(&c)), &NoGh), State::Dirty);
    }

    #[test]
    fn modified_tracked_file_is_dirty() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        std::fs::write(wt.join("a.txt"), "changed").unwrap();
        assert_eq!(state(&only(&repo(&c)), &NoGh), State::Dirty);
    }

    #[test]
    fn line_ending_only_change_is_not_dirty() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        run(&wt, &["config", "core.autocrlf", "false"]);
        std::fs::write(wt.join("f.js"), "a\r\nb\r\n").unwrap();
        run(&wt, &["add", "f.js"]);
        run(&wt, &["commit", "-q", "-m", "crlf"]);
        std::fs::write(wt.join(".gitattributes"), "*.js text eol=lf\n").unwrap();
        run(&wt, &["add", ".gitattributes"]);
        run(&wt, &["commit", "-q", "-m", "eol"]);
        std::fs::write(wt.join("f.js"), "a\r\nb\r\n").unwrap();
        assert!(
            git(&wt, &["status", "--porcelain"], None)
                .unwrap()
                .contains("f.js"),
            "git sees it as modified"
        );
        assert!(
            !dirty(&wt, None).unwrap(),
            "line endings alone are not work"
        );
        std::fs::write(wt.join("f.js"), "a\r\nc\r\n").unwrap();
        assert!(dirty(&wt, None).unwrap(), "a real edit is");
    }

    #[test]
    fn unchanged_kitchen_settings_copy_is_not_dirty() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        let src = d.path().join("settings.local.json");
        std::fs::write(&src, "{\"a\":1}").unwrap();
        std::fs::create_dir_all(wt.join(".claude")).unwrap();
        std::fs::write(wt.join(".claude").join("settings.local.json"), "{\"a\":1}").unwrap();
        let r = only(&repo(&c));
        assert_eq!(
            classify(&r, &fetch(&r.repo), &NoGh, false, Some(&src)),
            State::Merged
        );
        std::fs::write(wt.join(".claude").join("settings.local.json"), "{\"a\":2}").unwrap();
        assert_eq!(
            classify(&r, &fetch(&r.repo), &NoGh, false, Some(&src)),
            State::Dirty
        );
    }

    #[test]
    fn failed_fetch_is_unknown() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        add_wt(&c, "x");
        std::fs::remove_dir_all(d.path().join("origin.git")).unwrap();
        let r = only(&repo(&c));
        assert!(fetch(&r.repo).fetched.is_err());
        assert!(
            matches!(state(&r, &NoGh), State::Unknown(_)),
            "{:?}",
            state(&r, &NoGh)
        );
    }

    #[test]
    fn no_origin_is_unknown() {
        let d = tempfile::tempdir().unwrap();
        let c = init(&d.path().join("solo"));
        add_wt(&c, "x");
        assert!(matches!(state(&only(&repo(&c)), &NoGh), State::Unknown(_)));
    }

    #[test]
    fn missing_dir_is_missing() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        std::fs::remove_dir_all(&wt).unwrap();
        let r = only(&repo(&c));
        assert!(r.missing);
        assert_eq!(state(&r, &NoGh), State::Missing);
    }

    #[test]
    fn locked_is_busy_and_in_use_wins_over_merged() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        let wt = add_wt(&c, "x");
        let r = only(&repo(&c));
        assert_eq!(
            classify(&r, &fetch(&r.repo), &NoGh, true, None),
            State::InUse
        );
        run(&c, &["worktree", "lock", &wt.to_string_lossy()]);
        assert_eq!(state(&only(&repo(&c)), &NoGh), State::Busy);
    }

    #[test]
    fn worktree_of_x_under_y_is_indexed_as_x_and_not_a_leftover() {
        let d = tempfile::tempdir().unwrap();
        let x = clone_with_origin(&d.path().join("xd"));
        let y = init(&d.path().join("y"));
        let p = y.join(".claude").join("worktrees").join("wt-x");
        run(
            &x,
            &["worktree", "add", "-q", &p.to_string_lossy(), "-b", "b"],
        );
        let repos = vec![repo(&x), repo(&y)];
        let idx = index(&repos);
        assert_eq!(idx.len(), 1);
        assert_eq!(idx[0].repo, repos[0]);
        assert!(misplaced(&idx[0]));
        assert!(
            leftovers(&repos, &idx).is_empty(),
            "{:?}",
            leftovers(&repos, &idx)
        );
    }

    #[test]
    fn leftovers_report_empty_and_non_empty() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        add_wt(&c, "real");
        let base = c.join(".claude").join("worktrees");
        std::fs::create_dir_all(base.join("empty")).unwrap();
        std::fs::create_dir_all(base.join("spec")).unwrap();
        std::fs::write(base.join("spec").join("a.txt"), "x").unwrap();
        std::fs::write(base.join(".gitkeep"), "").unwrap(); // a plain file is no leftover
        let repos = vec![repo(&c)];
        let mut l = leftovers(&repos, &index(&repos));
        l.sort();
        let names: Vec<(String, bool)> = l
            .iter()
            .map(|(p, e)| (p.file_name().unwrap().to_string_lossy().into_owned(), *e))
            .collect();
        assert_eq!(names, vec![("empty".into(), true), ("spec".into(), false)]);
    }

    #[test]
    fn a_worktree_in_its_repo_is_not_misplaced() {
        let d = tempfile::tempdir().unwrap();
        let c = clone_with_origin(d.path());
        add_wt(&c, "x");
        assert!(!misplaced(&only(&repo(&c))));
        let elsewhere = d.path().join("elsewhere");
        run(
            &c,
            &[
                "worktree",
                "add",
                "-q",
                &elsewhere.to_string_lossy(),
                "-b",
                "e",
            ],
        );
        let all = index(&[repo(&c)]);
        assert!(
            all.iter()
                .any(|r| misplaced(r) && r.branch.as_deref() == Some("e"))
        );
    }
}
