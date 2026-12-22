//! Git worktrees of the tenants' repos: discovery, states and cleanup
//! (spec `docs/private/specs/2026-12-05-kitchen-worktrees-design.md`).

pub mod repos;
pub mod scan;

pub use repos::{Repo, git, repo_owners, tenant_repos};

#[cfg(test)]
pub(crate) mod testgit {
    use std::path::{Path, PathBuf};

    /// Run git in `dir`; panics with stderr on failure. Returns trimmed stdout.
    pub fn run(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} in {}: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A fresh repo at `dir` with one commit on `main`.
    pub fn init(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        run(dir, &["init", "-q", "-b", "main"]);
        run(dir, &["config", "user.email", "t@t"]);
        run(dir, &["config", "user.name", "t"]);
        run(dir, &["config", "core.autocrlf", "false"]);
        // Hermetic: the developer's global excludes file must not hide test files.
        run(
            dir,
            &[
                "config",
                "core.excludesFile",
                &dir.join(".no-excludes").to_string_lossy(),
            ],
        );
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        run(dir, &["add", "a.txt"]);
        run(dir, &["commit", "-q", "-m", "init"]);
        dir.to_path_buf()
    }

    /// A bare `origin` seeded with one commit on `main` and a clone of it at `<dir>/clone`
    /// (its `origin/HEAD` set). Returns the clone.
    pub fn clone_with_origin(dir: &Path) -> PathBuf {
        let seed = init(&dir.join("seed"));
        let bare = dir.join("origin.git");
        run(
            dir,
            &[
                "clone",
                "-q",
                "--bare",
                &seed.to_string_lossy(),
                &bare.to_string_lossy(),
            ],
        );
        let clone = dir.join("clone");
        // autocrlf off at checkout time too, or a global `true` leaves CRLF files "modified".
        run(
            dir,
            &[
                "clone",
                "-q",
                "-c",
                "core.autocrlf=false",
                &bare.to_string_lossy(),
                &clone.to_string_lossy(),
            ],
        );
        run(&clone, &["config", "user.email", "t@t"]);
        run(&clone, &["config", "user.name", "t"]);
        run(&clone, &["config", "core.autocrlf", "false"]);
        run(
            &clone,
            &[
                "config",
                "core.excludesFile",
                &clone.join(".no-excludes").to_string_lossy(),
            ],
        );
        clone
    }

    /// Commit a new file in `dir`; returns the new HEAD.
    pub fn commit(dir: &Path, file: &str) -> String {
        std::fs::write(dir.join(file), file).unwrap();
        run(dir, &["add", file]);
        run(dir, &["commit", "-q", "-m", file]);
        run(dir, &["rev-parse", "HEAD"])
    }

    /// `git worktree add <repo>/.claude/worktrees/<name> -b <name>`; returns its path.
    pub fn add_wt(repo: &Path, name: &str) -> PathBuf {
        let p = repo.join(".claude").join("worktrees").join(name);
        run(
            repo,
            &["worktree", "add", "-q", &p.to_string_lossy(), "-b", name],
        );
        p
    }
}
