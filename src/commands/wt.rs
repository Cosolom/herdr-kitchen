//! `kitchen wt`: worktrees of the tenants' repos (spec 2026-12-05-kitchen-worktrees).
//! `add` makes one for the calling cook's task and records it.

use std::path::{Path, PathBuf};

use super::Ctx;
use crate::config::{Tenant, normalize};
use crate::ledger::{NewWorktree, Role};
use crate::worktrees::{Repo, git, tenant_repos};

/// Hold `<state_dir>/wt.lock` while `f` runs: `wt add`, `gc` and `rm` never overlap.
pub(crate) fn locked<T>(ctx: &Ctx, f: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
    use fs4::fs_std::FileExt;
    std::fs::create_dir_all(&ctx.state_dir)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(ctx.state_dir.join("wt.lock"))?;
    #[cfg(test)]
    if let Some(f) = tests::BEFORE_LOCK.take() {
        f();
    }
    file.lock_exclusive()?;
    let out = f();
    let _ = FileExt::unlock(&file);
    out
}

/// The tenant's repo named by a path or by a unique last path segment.
fn find_repo(tenant: &Tenant, name: &str) -> anyhow::Result<Repo> {
    let repos = tenant_repos(tenant);
    let want = normalize(&crate::worktrees::repos::canonical(Path::new(name)));
    if let Some(r) = repos.iter().find(|r| r.top == want) {
        return Ok(r.clone());
    }
    let by_name: Vec<&Repo> = repos
        .iter()
        .filter(|r| r.name() == name.to_lowercase())
        .collect();
    match by_name.as_slice() {
        [one] => Ok((*one).clone()),
        [] => anyhow::bail!(
            "{name} is not one of tenant {}'s repos: {}",
            tenant.id,
            repos
                .iter()
                .map(|r| r.top.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => anyhow::bail!(
            "{name} names several repos of tenant {}; pass the path",
            tenant.id
        ),
    }
}

/// Add `/.claude/worktrees/` to the repo's `info/exclude` unless git already ignores it there.
pub(crate) fn ensure_excluded(repo: &Repo) -> anyhow::Result<()> {
    if git(
        &repo.dir(),
        &["check-ignore", "-q", ".claude/worktrees/x"],
        None,
    )
    .is_ok()
    {
        return Ok(());
    }
    use std::io::Write;
    let info = PathBuf::from(&repo.common).join("info");
    std::fs::create_dir_all(&info)?;
    let path = info.join("exclude");
    // Bytes, not text: the user's rules may be in any encoding; only a missing file is empty.
    let old = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(anyhow::anyhow!("{}: {e}", path.display())),
    };
    let sep = if old.is_empty() || old.ends_with(b"\n") {
        ""
    } else {
        "\n"
    };
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    f.write_all(format!("{sep}/.claude/worktrees/\n").as_bytes())?;
    Ok(())
}

/// `<slug(task)>[-suffix]`: a worktree's folder, and its branch under `kitchen/`.
fn worktree_name(task: &str, suffix: Option<&str>) -> String {
    let name = super::spawn::slug(task);
    match suffix.filter(|s| !s.is_empty()) {
        Some(s) => format!("{name}-{}", super::spawn::slug(s)),
        None => name,
    }
}

fn worktree_path(repo: &Repo, name: &str) -> PathBuf {
    repo.dir().join(".claude").join("worktrees").join(name)
}

/// `<repo>/.claude/worktrees/<slug(task)>[-suffix]` on branch `kitchen/<same>`, from `base`
/// (None: the repo's current HEAD), recorded for the task. An existing path is reused only
/// when it is this task's recorded worktree of this repo.
#[allow(clippy::too_many_arguments)]
pub(crate) fn make_worktree(
    ctx: &Ctx,
    tenant: &Tenant,
    repo: &Repo,
    task: &str,
    suffix: Option<&str>,
    base: Option<&str>,
    agent_id: i64,
    is_cwd: bool,
) -> anyhow::Result<PathBuf> {
    let name = worktree_name(task, suffix);
    let path = worktree_path(repo, &name);
    if path.exists() {
        let own = ctx.ledger.worktree_at(&path.to_string_lossy())?;
        let registered = crate::worktrees::scan::index(std::slice::from_ref(repo))
            .iter()
            .any(|r| normalize(&r.path) == normalize(&path));
        return match own {
            Some(w) if w.tenant == tenant.id && w.task_id == task && registered => {
                // A re-hired cook on the same task: the worktree is its now.
                if (w.agent_id, w.is_cwd) != (agent_id, is_cwd) {
                    ctx.ledger.worktree_owner(w.id, agent_id, is_cwd)?;
                }
                Ok(path)
            }
            _ => anyhow::bail!("{} exists and is not this task's worktree", path.display()),
        };
    }
    ensure_excluded(repo)?;
    let branch = format!("kitchen/{name}");
    let p = path.to_string_lossy().into_owned();
    let mut args = vec!["worktree", "add", "-q", p.as_str(), "-b", branch.as_str()];
    if let Some(b) = base {
        // The base does not become the branch's upstream: a bare push must not aim at it.
        args.extend(["--no-track", b]);
    }
    git(&repo.dir(), &args, None)?;
    // Claude Code's local settings (kitchen's hooks) serve a Claude cook only.
    if ctx
        .ledger
        .agent(agent_id)?
        .is_none_or(|a| a.kind == "claude")
    {
        super::hooks::copy_local_settings(&tenant.root, &path)?;
    }
    let oid = git(&path, &["rev-parse", "HEAD"], None)?;
    ctx.ledger.add_worktree(&NewWorktree {
        tenant: tenant.id.clone(),
        task_id: task.to_string(),
        agent_id,
        repo: repo.common.clone(),
        path: p,
        branch,
        created_oid: oid,
        is_cwd,
        base: base.and_then(|b| scan::branch_of(&repo.dir(), b)),
    })?;
    Ok(path)
}

/// Where a new worktree of `repo` starts: `origin/<default>`, fetched now, or the local main
/// branch of a repo with no `origin` (None: neither is known), and what the caller should be warned of. Takes up to 20 s: call it outside
/// `locked`.
fn fresh_base(repo: &Repo) -> (Option<String>, Option<String>) {
    let facts = scan::fetch(repo);
    let base = facts.base();
    let warning = facts.fetched.err().map(|e| match &base {
        Some(b) => format!(
            "{}: {e}; starting from the {b} known here, it may be stale",
            repo.top
        ),
        None => format!("{}: {e}", repo.top),
    });
    (base, warning)
}

/// `spawn --worktree`: the worktree of the tenant's root repo a new cook starts in, from a
/// fresh `origin/<default>` or a local main branch; with neither known, from the local HEAD.
pub(crate) fn make_cwd_worktree(
    ctx: &Ctx,
    tenant: &Tenant,
    repo: &Repo,
    task: &str,
    agent_id: i64,
) -> anyhow::Result<PathBuf> {
    let path = worktree_path(repo, &worktree_name(task, None));
    locked_with_base(
        ctx,
        None,
        // An existing one is reused as it is, or refused.
        || Ok(!path.exists()),
        || {
            let (base, warning) = fresh_base(repo);
            if let Some(w) = warning {
                let from = if base.is_none() {
                    "; starting from the local HEAD"
                } else {
                    ""
                };
                eprintln!("warning: {w}{from}");
            }
            Ok(base)
        },
        |base| make_worktree(ctx, tenant, repo, task, None, base, agent_id, true),
    )
}

/// Run `make` under `wt.lock` with the base a new worktree starts from. `fetch` finds the base
/// and runs outside the lock (it may take its whole timeout), only when none is `given` and
/// `needed` says so. `needed` is asked again under the lock: a `gc` or `rm` may have removed the
/// worktree meanwhile; then the lock is let go for the fetch. `make` gets None when no base was
/// needed or `fetch` found none.
fn locked_with_base<T>(
    ctx: &Ctx,
    given: Option<String>,
    needed: impl Fn() -> anyhow::Result<bool>,
    fetch: impl Fn() -> anyhow::Result<Option<String>>,
    make: impl Fn(Option<&str>) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    // The outer None: not looked for yet.
    let mut base = given.map(Some);
    if base.is_none() && needed()? {
        base = Some(fetch()?);
    }
    loop {
        let made = locked(ctx, || {
            if base.is_none() && needed()? {
                return Ok(None);
            }
            make(base.as_ref().and_then(|b| b.as_deref())).map(Some)
        })?;
        if let Some(made) = made {
            return Ok(made);
        }
        base = Some(fetch()?);
    }
}

/// A task id may come back for new work while the worktree of its earlier run is still there:
/// refuse to hand it to another cook when it holds commits that are not on `base` or
/// uncommitted changes. An unknown worktree is `make_worktree`'s to refuse.
fn refuse_earlier_work(
    ctx: &Ctx,
    tenant: &Tenant,
    repo: &Repo,
    task: &str,
    suffix: Option<&str>,
    base: &str,
    agent_id: i64,
) -> anyhow::Result<()> {
    let path = worktree_path(repo, &worktree_name(task, suffix));
    let Some(w) = ctx.ledger.worktree_at(&path.to_string_lossy())? else {
        return Ok(());
    };
    if w.agent_id == agent_id || !path.exists() {
        return Ok(());
    }
    // What it started from, not what a new one would.
    let recorded = w.base.as_deref().filter(|b| {
        let b = format!("{b}^{{commit}}");
        git(&path, &["rev-parse", "-q", "--verify", &b], None).is_ok()
    });
    let base = recorded.unwrap_or(base);
    let commits = git(
        &path,
        &["log", "--format=%h %s", &format!("{base}..HEAD")],
        None,
    )?;
    let src = tenant.root.join(".claude").join("settings.local.json");
    let dirty = scan::dirty(&path, Some(&src))?;
    if commits.is_empty() && !dirty {
        return Ok(());
    }
    let mut what = Vec::new();
    if !commits.is_empty() {
        let n = commits.lines().count();
        let mut shown: Vec<&str> = commits.lines().take(5).collect();
        if n > shown.len() {
            shown.push("...");
        }
        what.push(format!("{n} commits not on {base} ({})", shown.join("; ")));
    }
    if dirty {
        what.push("uncommitted changes".to_string());
    }
    anyhow::bail!(
        "{} holds work of an earlier cook of {task}: {}. New work: `--suffix <S>` makes a fresh \
         worktree. Continuing that work: `--reuse`",
        path.display(),
        what.join(" and ")
    )
}

/// `kitchen wt add <repo> [--suffix S] [--base B] [--reuse]`: a worktree of one of the
/// tenant's repos for the calling cook's open task, from a freshly fetched `origin/<default>`
/// unless `--base` is given. `reuse`: take over an earlier cook's worktree of this task with the work in it.
pub fn add(
    ctx: &Ctx,
    repo: &str,
    suffix: Option<&str>,
    base: Option<&str>,
    reuse: bool,
) -> anyhow::Result<String> {
    let me = ctx
        .caller()?
        .filter(|a| a.role == Role::Cook)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "only a cook makes worktrees with `kitchen wt add` (run it in the cook's pane)"
            )
        })?;
    let task = me
        .task_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("you have no task"))?;
    if ctx
        .ledger
        .task_of(me.id)?
        .is_some_and(|t| t.ended_at.is_some())
    {
        anyhow::bail!("your task {task} is finished");
    }
    let tenant = ctx.cfg.tenant(me.tenant.as_deref().unwrap_or_default())?;
    crate::worktrees::repo_owners(ctx.cfg)?; // one repo in two tenants: refuse
    let repo = find_repo(tenant, repo)?;
    let path = worktree_path(&repo, &worktree_name(&task, suffix));
    locked_with_base(
        ctx,
        base.map(str::to_string),
        // For a new worktree, and for `refuse_earlier_work` to compare another cook's with.
        || {
            if !path.exists() {
                return Ok(true);
            }
            let own = ctx.ledger.worktree_at(&path.to_string_lossy())?;
            Ok(!reuse && own.is_some_and(|w| w.agent_id != me.id))
        },
        || {
            let (base, warning) = fresh_base(&repo);
            if base.is_none() {
                anyhow::bail!("{}; pass --base", warning.unwrap_or_default());
            }
            // Not on stdout: that is the path alone.
            if let Some(w) = warning {
                eprintln!("warning: {w}");
            }
            Ok(base)
        },
        |base| {
            // Without a base there is no earlier cook's work to refuse (above).
            if let Some(b) = base.filter(|_| !reuse) {
                refuse_earlier_work(ctx, tenant, &repo, &task, suffix, b, me.id)?;
            }
            let path = make_worktree(ctx, tenant, &repo, &task, suffix, base, me.id, false)?;
            Ok(path.display().to_string())
        },
    )
}

// --- list / gc / rm ---

use crate::ledger::WorktreeRow;
use crate::worktrees::repos::par_map;
use crate::worktrees::scan::{self, Facts, Gh, Pr, Registered, State};

/// The tenants a caller may scan: a cook none, a sous its own, the human and the chef any
/// (all when `tenant` is None).
fn scope<'c>(ctx: &'c Ctx, tenant: Option<&str>) -> anyhow::Result<Vec<&'c Tenant>> {
    let me = ctx.caller()?;
    if me.as_ref().is_some_and(|a| a.role == Role::Cook) {
        anyhow::bail!(
            "a cook only makes worktrees (`kitchen wt add`); the sous, the chef or the human lists them"
        );
    }
    let own = me
        .filter(|a| a.role != Role::Chef)
        .map(|a| a.tenant.unwrap_or_default());
    if let (Some(own), Some(t)) = (&own, tenant)
        && own != t
    {
        anyhow::bail!("tenant {t} is not yours; you see {own}");
    }
    match tenant.map(str::to_string).or(own) {
        Some(t) => Ok(vec![ctx.cfg.tenant(&t)?]),
        None => Ok(ctx.cfg.tenants.iter().collect()),
    }
}

/// A leftover folder: tenant, path, empty.
type Leftover = (String, PathBuf, bool);

/// One worktree as listed.
struct Row {
    tenant: String,
    reg: Registered,
    owned: Option<WorktreeRow>,
    state: State,
    settings_src: PathBuf,
    local: bool,
    /// What it was compared with, when not `origin`'s default branch.
    against: Option<String>,
    age_days: Option<i64>,
    /// Ignored entries in it.
    ignored: usize,
}

/// An owned worktree is in use while its task is open, or, when the cook's pane starts in it,
/// while the cook is not closed.
fn in_use(ctx: &Ctx, w: &WorktreeRow) -> anyhow::Result<bool> {
    let Some(agent) = ctx.ledger.agent(w.agent_id)? else {
        return Ok(false);
    };
    if w.is_cwd && agent.closed_at.is_none() {
        return Ok(true);
    }
    Ok(ctx
        .ledger
        .task_of(w.agent_id)?
        .is_some_and(|t| t.task_id == w.task_id && t.ended_at.is_none()))
}

/// The branch an owned worktree started from, from local refs.
fn recorded_base(repo: &Repo, owned: Option<&WorktreeRow>) -> Option<scan::Base> {
    let b = owned?.base.as_deref()?;
    Some(scan::base(repo, b, false))
}

/// PR lookups when offline: unknown.
struct Offline;
impl Gh for Offline {
    fn pr(&self, _: &Path, _: &str) -> anyhow::Result<Option<(Pr, String)>> {
        anyhow::bail!("offline")
    }
}

/// The ledger row of a registered worktree, only while it is still kitchen's: same repo, and
/// still on the branch kitchen made (a re-made folder or a switched branch is not kitchen's).
fn owner(ctx: &Ctx, r: &Registered) -> anyhow::Result<Option<WorktreeRow>> {
    Ok(ctx
        .ledger
        .worktree_at(&r.path.to_string_lossy())?
        .filter(|w| {
            normalize(Path::new(&w.repo)) == r.repo.common
                && r.branch.as_deref() == Some(w.branch.as_str())
        }))
}

/// Every worktree and leftover of the tenants in scope. `fetch`: fetch `origin <default>` of
/// each repo with worktrees, and the branches they started from; otherwise local refs only.
fn collect(
    ctx: &Ctx,
    tenants: &[&Tenant],
    fetch: bool,
    gh: &dyn Gh,
) -> anyhow::Result<(Vec<Row>, Vec<Leftover>)> {
    // One repo in two tenants: refuse.
    let owners = crate::worktrees::repo_owners(ctx.cfg)?;
    // The ledger is read here, on one thread; git below, on a few.
    let mut found: Vec<Found> = Vec::new();
    let mut left = Vec::new();
    for t in tenants {
        let repos: Vec<Repo> = owners
            .iter()
            .filter(|(id, _)| *id == t.id)
            .map(|(_, r)| r.clone())
            .collect();
        let idx = scan::index(&repos);
        for (p, empty) in scan::leftovers(&repos, &idx) {
            left.push((t.id.clone(), p, empty));
        }
        let settings_src = t.root.join(".claude").join("settings.local.json");
        for repo in repos {
            let mut trees = Vec::new();
            for reg in idx.iter().filter(|r| r.repo == repo) {
                let owned = owner(ctx, reg)?;
                let busy = match &owned {
                    Some(w) => in_use(ctx, w)?,
                    None => false,
                };
                trees.push((reg.clone(), owned, busy));
            }
            if !trees.is_empty() {
                found.push(Found {
                    tenant: t.id.clone(),
                    settings_src: settings_src.clone(),
                    repo,
                    trees,
                });
            }
        }
    }
    // What to compare with, repo by repo: the fetches of one repo do not overlap.
    let refs = par_map(&found, |f| {
        let facts: Facts = if fetch && f.trees.iter().any(|(r, ..)| !r.missing) {
            scan::fetch(&f.repo)
        } else {
            scan::local_facts(&f.repo)
        };
        // Each base once: worktrees share them. The default branch is in `facts` already.
        let mut bases: std::collections::HashMap<String, scan::Base> = Default::default();
        for b in f
            .trees
            .iter()
            .filter_map(|(_, w, _)| w.as_ref()?.base.as_ref())
        {
            if facts.base().as_ref() != Some(b) && !bases.contains_key(b) {
                bases.insert(b.clone(), scan::base(&f.repo, b, fetch));
            }
        }
        (facts, bases)
    });
    let trees: Vec<_> = found
        .iter()
        .zip(&refs)
        .flat_map(|(f, refs)| f.trees.iter().map(move |tree| (f, refs, tree)))
        .collect();
    // Without --fetch: no network, so no PR lookup either.
    let gh: &dyn Gh = if fetch { gh } else { &Offline };
    let rows = par_map(&trees, |(f, (facts, bases), (reg, owned, busy))| {
        let base = owned.as_ref().and_then(|w| bases.get(w.base.as_ref()?));
        Row {
            tenant: f.tenant.clone(),
            reg: reg.clone(),
            owned: owned.clone(),
            state: scan::classify(reg, facts, base, gh, *busy, Some(&f.settings_src)),
            settings_src: f.settings_src.clone(),
            local: !fetch,
            against: scan::against(reg, facts, base),
            age_days: (!reg.missing)
                .then(|| age_days(reg, owned.as_ref()))
                .flatten(),
            ignored: if reg.missing {
                0
            } else {
                scan::ignored_count(&reg.path)
            },
        }
    });
    Ok((rows, left))
}

/// A repo of a tenant with its worktrees: each with its ledger row and whether it is in use.
struct Found {
    tenant: String,
    settings_src: PathBuf,
    repo: Repo,
    trees: Vec<(Registered, Option<WorktreeRow>, bool)>,
}

fn state_word(s: &State) -> &'static str {
    match s {
        State::InUse => "in-use",
        State::Dirty => "dirty",
        State::Busy => "busy",
        State::Merged => "merged",
        State::Unmerged { .. } => "unmerged",
        State::Unknown(_) => "unknown",
        State::Missing => "missing",
    }
}

fn pr_word(p: Pr) -> &'static str {
    match p {
        Pr::Open => "PR open",
        Pr::Closed => "PR closed",
        Pr::Merged => "PR merged (older head)",
        Pr::None => "no PR",
        Pr::Unknown => "PR unknown",
    }
}

fn age_days(reg: &Registered, owned: Option<&WorktreeRow>) -> Option<i64> {
    let at = match owned {
        Some(w) => w.created_at,
        None => {
            let ct: i64 = git(&reg.path, &["log", "-1", "--format=%ct"], None)
                .ok()?
                .parse()
                .ok()?;
            chrono::DateTime::from_timestamp(ct, 0)?
        }
    };
    Some((chrono::Utc::now() - at).num_days())
}

fn line(ctx: &Ctx, r: &Row) -> String {
    let mut flags = vec![match &r.owned {
        Some(w) => {
            let cook = ctx
                .ledger
                .agent(w.agent_id)
                .ok()
                .flatten()
                .map_or(format!("#{}", w.agent_id), |a| a.name);
            format!("owned:{}/{cook}", w.task_id)
        }
        None => "unowned".to_string(),
    }];
    if !r.reg.missing && scan::misplaced(&r.reg) {
        flags.push("misplaced".into());
    }
    if let Some(d) = r.age_days {
        flags.push(format!("age {d}d"));
    }
    let detail = match &r.state {
        State::Unmerged {
            ahead,
            upstream,
            pr,
        } => {
            format!(
                "ahead {ahead}, upstream {}, {}",
                upstream.as_deref().unwrap_or("none"),
                pr_word(*pr)
            )
        }
        State::Unknown(why) => why.clone(),
        State::Missing => "dir gone (`git worktree prune` or `repair` by hand)".into(),
        _ => String::new(),
    };
    let mut detail = detail;
    let n = r.ignored;
    if n > 0 {
        detail = if detail.is_empty() {
            format!("ignored {n}")
        } else {
            format!("{detail}; ignored {n}")
        };
    }
    let compared = matches!(r.state, State::Merged | State::Unmerged { .. });
    if let Some(b) = r.against.as_ref().filter(|_| compared) {
        detail = if detail.is_empty() {
            format!("against {b}")
        } else {
            format!("{detail}; against {b}")
        };
    }
    if r.local && compared {
        detail = if detail.is_empty() {
            "local refs".into()
        } else {
            format!("{detail}; local refs")
        };
    }
    format!(
        "{}  {}  {}  {}  {}  {}  {}",
        r.tenant,
        r.reg.repo.name(),
        r.reg
            .path
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned()),
        r.reg.branch.as_deref().unwrap_or("(detached)"),
        state_word(&r.state),
        flags.join(" "),
        detail
    )
    .trim_end()
    .to_string()
}

fn report(ctx: &Ctx, rows: &[Row], left: &[Leftover], tail: &str) -> String {
    let mut out: Vec<String> = rows.iter().map(|r| line(ctx, r)).collect();
    for (t, p, empty) in left {
        out.push(format!(
            "{t}  leftover {} ({})",
            p.display(),
            if *empty { "empty" } else { "not empty" }
        ));
    }
    let count = |w: &str| rows.iter().filter(|r| state_word(&r.state) == w).count();
    out.push(format!(
        "summary: {} worktrees, {} merged, {} unmerged, {} dirty, {} in-use, {} unknown, {} leftovers{tail}",
        rows.len(),
        count("merged"),
        count("unmerged"),
        count("dirty"),
        count("in-use"),
        count("unknown"),
        left.len()
    ));
    out.join("\n")
}

/// `kitchen wt list [--tenant T] [--fetch]`.
pub fn list(ctx: &Ctx, tenant: Option<&str>, fetch: bool, gh: &dyn Gh) -> anyhow::Result<String> {
    let tenants = scope(ctx, tenant)?;
    let (rows, left) = collect(ctx, &tenants, fetch, gh)?;
    Ok(report(ctx, &rows, &left, ""))
}

/// Remove kitchen's settings copy while it equals its source (else `git worktree remove`
/// refuses on the untracked file): only an untracked plain file under a real `.claude` dir.
/// Returns the removed bytes, to put back if the removal fails.
fn drop_settings_copy(path: &Path, src: Option<&Path>) -> Option<Vec<u8>> {
    let dir = path.join(".claude");
    let copy = dir.join("settings.local.json");
    let real = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink());
    if !real(&dir)
        || !real(&copy)
        || git(
            path,
            &["ls-files", "--error-unmatch", ".claude/settings.local.json"],
            None,
        )
        .is_ok()
    {
        return None;
    }
    let body = std::fs::read(&copy).ok()?;
    if std::fs::read(src?).ok()? != body {
        return None;
    }
    std::fs::remove_file(&copy).ok()?;
    let _ = std::fs::remove_dir(&dir);
    Some(body)
}

/// A registered worktree of any tenant's repo inside `path` (git would delete it with it).
fn held_worktree(ctx: &Ctx, path: &Path) -> anyhow::Result<Option<PathBuf>> {
    let repos: Vec<Repo> = crate::worktrees::repo_owners(ctx.cfg)?
        .into_iter()
        .map(|(_, r)| r)
        .collect();
    let prefix = format!("{}/", normalize(&crate::worktrees::repos::canonical(path)));
    Ok(scan::index(&repos)
        .into_iter()
        .map(|r| r.path)
        .find(|p| normalize(&crate::worktrees::repos::canonical(p)).starts_with(&prefix)))
}

/// Remove the junctions and directory symlinks under `dir` (the links, never what they point
/// to): on Windows `git worktree remove` deletes through them, e.g. an ignored `vendor` linked
/// to the main checkout. Any error stops the removal.
#[cfg(windows)]
fn unlink_dir_links(dir: &Path) -> anyhow::Result<()> {
    use std::os::windows::fs::FileTypeExt;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let entries =
            std::fs::read_dir(&d).map_err(|e| anyhow::anyhow!("read {}: {e}", d.display()))?;
        for entry in entries {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_symlink_dir() {
                std::fs::remove_dir(&path)
                    .map_err(|e| anyhow::anyhow!("unlink {}: {e}", path.display()))?;
            } else if kind.is_dir() {
                todo.push(path);
            }
        }
    }
    Ok(())
}

/// Elsewhere git removes a symlink itself.
#[cfg(not(windows))]
fn unlink_dir_links(_: &Path) -> anyhow::Result<()> {
    Ok(())
}

/// Remove one worktree whose HEAD must still be `reg.head`, then its branch when no other
/// worktree has it checked out (`update-ref -d` with the checked OID). Returns what was done.
pub(crate) fn remove_one(
    ctx: &Ctx,
    reg: &Registered,
    owned: Option<&WorktreeRow>,
    settings_src: Option<&Path>,
) -> anyhow::Result<String> {
    let now = git(&reg.path, &["rev-parse", "HEAD"], None)?;
    if now != reg.head {
        anyhow::bail!(
            "{}: HEAD moved since the check ({} → {}); skipped",
            reg.path.display(),
            &reg.head[..7.min(reg.head.len())],
            &now[..7.min(now.len())]
        );
    }
    if let Some(inner) = held_worktree(ctx, &reg.path)? {
        anyhow::bail!(
            "{} holds worktree {}; skipped",
            reg.path.display(),
            inner.display()
        );
    }
    if scan::dirty(&reg.path, settings_src)? {
        anyhow::bail!("{} is dirty; not removed", reg.path.display());
    }
    unlink_dir_links(&reg.path)
        .map_err(|e| anyhow::anyhow!("{}: {e:#}; not removed", reg.path.display()))?;
    let dropped = drop_settings_copy(&reg.path, settings_src);
    let p = reg.path.to_string_lossy().into_owned();
    // `--force` only past line-ending noise: the dirty check above just passed, and git
    // itself would refuse a worktree whose files differ from HEAD by CR alone.
    if let Err(e) = git(
        &reg.repo.dir(),
        &["worktree", "remove", "--force", &p],
        None,
    ) {
        if let Some(body) = dropped {
            let dir = reg.path.join(".claude");
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("settings.local.json"), body);
        }
        return Err(e);
    }
    let mut done = format!("removed {}", reg.path.display());
    if let Some(b) = &reg.branch {
        let elsewhere = scan::index(std::slice::from_ref(&reg.repo))
            .iter()
            .any(|r| r.branch.as_deref() == Some(b));
        if elsewhere {
            done.push_str(&format!("; branch {b} kept (checked out elsewhere)"));
        } else {
            match git(
                &reg.repo.dir(),
                &["update-ref", "-d", &format!("refs/heads/{b}"), &reg.head],
                None,
            ) {
                Ok(_) => done.push_str(&format!("; branch {b} deleted")),
                Err(e) => done.push_str(&format!("; branch {b} kept ({e})")),
            }
        }
    }
    if let Some(w) = owned {
        ctx.ledger.worktree_removed(w.id, "merged")?;
    }
    Ok(done)
}

/// `kitchen wt gc [--tenant T] [--apply]`: fetch, classify, and with `--apply` remove owned
/// merged worktrees (re-checked first) and empty leftovers.
pub fn gc(ctx: &Ctx, tenant: Option<&str>, apply: bool, gh: &dyn Gh) -> anyhow::Result<String> {
    let tenants = scope(ctx, tenant)?;
    locked(ctx, || {
        let (rows, left) = collect(ctx, &tenants, true, gh)?;
        let mut text = report(ctx, &rows, &left, "");
        if !apply {
            return Ok(
                text + "\n(dry run: --apply removes owned merged worktrees and empty leftovers)"
            );
        }
        let mut removed = 0;
        let mut log = Vec::new();
        for r in rows
            .iter()
            .filter(|r| r.owned.is_some() && r.state == State::Merged && !scan::misplaced(&r.reg))
        {
            // Re-check right before removing: the state may have changed since the listing.
            let facts = scan::local_facts(&r.reg.repo);
            let busy = r
                .owned
                .as_ref()
                .map(|w| in_use(ctx, w))
                .transpose()?
                .unwrap_or(false);
            let base = recorded_base(&r.reg.repo, r.owned.as_ref());
            let src = Some(r.settings_src.as_path());
            if scan::classify(&r.reg, &facts, base.as_ref(), gh, busy, src) != State::Merged {
                log.push(format!("{}: state changed; skipped", r.reg.path.display()));
                continue;
            }
            match remove_one(ctx, &r.reg, r.owned.as_ref(), Some(&r.settings_src)) {
                Ok(s) => {
                    removed += 1;
                    log.push(s);
                }
                Err(e) => log.push(format!("{e:#}")),
            }
        }
        for (_, p, empty) in &left {
            if *empty && std::fs::remove_dir(p).is_ok() {
                log.push(format!("removed empty leftover {}", p.display()));
            }
        }
        if !log.is_empty() {
            text.push('\n');
            text.push_str(&log.join("\n"));
        }
        Ok(format!("{text}\nremoved {removed}"))
    })
}

/// `kitchen wt rm <path> [--branch]` on the human's or the chef's word: refused when dirty,
/// busy, missing or in use; the branch goes only with `--branch` and when its HEAD is on a
/// remote ref.
pub fn rm(ctx: &Ctx, path: &Path, branch: bool, gh: &dyn Gh) -> anyhow::Result<String> {
    if ctx.caller()?.is_some_and(|a| a.role != Role::Chef) {
        anyhow::bail!("`kitchen wt rm` is for the human or the chef");
    }
    let want = normalize(&crate::worktrees::repos::canonical(path));
    crate::worktrees::repo_owners(ctx.cfg)?; // one repo in two tenants: refuse
    locked(ctx, || {
        for t in &ctx.cfg.tenants {
            let repos = tenant_repos(t);
            let Some(reg) = scan::index(&repos)
                .into_iter()
                .find(|r| normalize(&crate::worktrees::repos::canonical(&r.path)) == want)
            else {
                continue;
            };
            // A detached HEAD that no ref holds would be lost with the worktree.
            if reg.branch.is_none()
                && git(
                    &reg.path,
                    &["for-each-ref", "--count=1", "--contains", &reg.head],
                    None,
                )
                .unwrap_or_default()
                .is_empty()
            {
                anyhow::bail!(
                    "{}: detached HEAD {} is on no ref; make a branch first; not removed",
                    reg.path.display(),
                    &reg.head[..7.min(reg.head.len())]
                );
            }
            let owned = owner(ctx, &reg)?;
            let busy = owned
                .as_ref()
                .map(|w| in_use(ctx, w))
                .transpose()?
                .unwrap_or(false);
            let src = t.root.join(".claude").join("settings.local.json");
            let facts = scan::local_facts(&reg.repo);
            let base = recorded_base(&reg.repo, owned.as_ref());
            let state = scan::classify(&reg, &facts, base.as_ref(), gh, busy, Some(&src));
            if matches!(
                state,
                State::Dirty | State::Busy | State::Missing | State::InUse
            ) {
                anyhow::bail!(
                    "{} is {}; not removed",
                    reg.path.display(),
                    state_word(&state)
                );
            }
            // With no `origin` the local main branch keeps the commits.
            let on_remote = (facts.local && state == State::Merged)
                || !git(&reg.path, &["branch", "-r", "--contains", "HEAD"], None)
                    .unwrap_or_default()
                    .is_empty();
            let keep_branch = Registered {
                branch: if branch && on_remote {
                    reg.branch.clone()
                } else {
                    None
                },
                ..reg.clone()
            };
            let mut out = remove_one(ctx, &keep_branch, owned.as_ref(), Some(&src))?;
            if let Some(b) = reg.branch.as_ref().filter(|_| !(branch && on_remote)) {
                out.push_str(&format!("; branch {b} kept"));
            }
            return Ok(out);
        }
        anyhow::bail!(
            "{} is no registered worktree of any tenant's repo",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::Role;
    use crate::worktrees::testgit::{clone_with_origin, run};

    thread_local! {
        /// Runs once, right before this thread's next `locked` takes the lock: what another
        /// process did to the worktrees while it held it.
        pub(super) static BEFORE_LOCK: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
            const { std::cell::Cell::new(None) };
    }

    /// The worktree at `path` and its branch go away before the next `locked` gets the lock.
    fn removed_before_the_lock(code: &Path, path: &Path) {
        let (code, path) = (code.to_path_buf(), path.to_path_buf());
        BEFORE_LOCK.set(Some(Box::new(move || {
            let branch = run(&path, &["branch", "--show-current"]);
            run(
                &code,
                &["worktree", "remove", "--force", &path.to_string_lossy()],
            );
            run(&code, &["branch", "-D", &branch]);
        })));
    }

    /// A kit whose tenant has a code repo with an origin; a cook `p1` on task T-1.
    fn kit() -> (Kit, std::path::PathBuf) {
        let mut k = Kit::new();
        let code = clone_with_origin(&k.dir.path().join("code-src"));
        k.cfg.tenants[0].repos = vec![code.to_string_lossy().into_owned()];
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "one", cook).unwrap();
        (k, code)
    }

    #[test]
    fn add_makes_and_records_a_worktree_in_a_code_repo() {
        let (k, code) = kit();
        let out = add(&k.ctx(Some("p1")), &code.to_string_lossy(), None, None).unwrap();
        let p = code.join(".claude").join("worktrees").join("t-1");
        assert!(p.join("a.txt").exists(), "{out}");
        assert!(out.contains("t-1"), "{out}");
        assert_eq!(run(&p, &["branch", "--show-current"]), "kitchen/t-1");
        let rows = k.ledger.task_worktrees("t", "T-1").unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].is_cwd);
        assert_eq!(rows[0].branch, "kitchen/t-1");
        assert_eq!(rows[0].created_oid, run(&p, &["rev-parse", "HEAD"]));
        let exclude =
            std::fs::read_to_string(code.join(".git").join("info").join("exclude")).unwrap();
        assert!(
            exclude.lines().any(|l| l.trim() == "/.claude/worktrees/"),
            "{exclude}"
        );
        let st = run(&code, &["status", "--porcelain"]);
        assert!(
            st.is_empty(),
            "the main checkout does not see the worktree: {st}"
        );
    }

    #[test]
    fn add_with_a_suffix_and_by_last_segment() {
        let (k, _code) = kit();
        let out = add(&k.ctx(Some("p1")), "clone", Some("web"), None).unwrap();
        assert!(
            out.replace('\\', "/")
                .ends_with(".claude/worktrees/t-1-web"),
            "{out}"
        );
        assert_eq!(
            k.ledger.task_worktrees("t", "T-1").unwrap()[0].branch,
            "kitchen/t-1-web"
        );
    }

    /// Push a commit to `clone`'s origin from another clone; returns it.
    fn origin_moves_on(k: &Kit, clone: &std::path::Path) -> String {
        let url = run(clone, &["remote", "get-url", "origin"]);
        let other = k.dir.path().join("colleague");
        run(
            k.dir.path(),
            &["clone", "-q", &url, &other.to_string_lossy()],
        );
        run(&other, &["config", "user.email", "t@t"]);
        run(&other, &["config", "user.name", "t"]);
        let oid = crate::worktrees::testgit::commit(&other, "merged-pr.txt");
        run(&other, &["push", "-q", "origin", "main"]);
        oid
    }

    #[test]
    fn add_starts_from_what_origin_has_now() {
        let (k, code) = kit();
        let old = run(&code, &["rev-parse", "origin/main"]);
        let new = origin_moves_on(&k, &code);
        let p = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        assert_eq!(run(std::path::Path::new(&p), &["rev-parse", "HEAD"]), new);
        // A base the cook names is taken as it is.
        let p = add(&k.ctx(Some("p1")), "clone", Some("old"), Some(&old)).unwrap();
        assert_eq!(run(std::path::Path::new(&p), &["rev-parse", "HEAD"]), old);
    }

    #[test]
    fn a_failed_fetch_warns_and_uses_the_known_origin() {
        let (k, code) = kit();
        let known = run(&code, &["rev-parse", "origin/main"]);
        let gone = k.dir.path().join("gone.git");
        run(
            &code,
            &["remote", "set-url", "origin", &gone.to_string_lossy()],
        );
        let repo = find_repo(k.cfg.tenant("t").unwrap(), "clone").unwrap();
        let (base, warning) = fresh_base(&repo);
        assert_eq!(base.as_deref(), Some("origin/main"));
        let warning = warning.unwrap();
        assert!(
            warning.contains("fetch failed") && warning.contains("may be stale"),
            "{warning}"
        );
        let p = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        assert_eq!(run(std::path::Path::new(&p), &["rev-parse", "HEAD"]), known);
    }

    #[test]
    fn a_cooks_own_worktree_starts_from_what_origin_has_now() {
        let (mut k, code) = kit();
        k.cfg.tenants[0].root = code.clone();
        // An unpushed local commit stays out of it.
        crate::worktrees::testgit::commit(&code, "local.txt");
        let new = origin_moves_on(&k, &code);
        let ctx = k.ctx(None);
        let tenant = k.cfg.tenant("t").unwrap();
        let repo = find_repo(tenant, "clone").unwrap();
        let me = k.ledger.live_agents().unwrap()[0].id;
        let p = make_cwd_worktree(&ctx, tenant, &repo, "T-1", me).unwrap();
        assert_eq!(run(&p, &["rev-parse", "HEAD"]), new);
        assert!(
            git(&p, &["rev-parse", "@{upstream}"], None).is_err(),
            "a bare push must not aim at main"
        );
    }

    #[test]
    fn a_cwd_worktree_removed_before_the_lock_is_made_from_a_fresh_origin() {
        let (mut k, code) = kit();
        k.cfg.tenants[0].root = code.clone();
        crate::worktrees::testgit::commit(&code, "local.txt");
        let new = origin_moves_on(&k, &code);
        let ctx = k.ctx(None);
        let tenant = k.cfg.tenant("t").unwrap();
        let repo = find_repo(tenant, "clone").unwrap();
        let me = k.ledger.live_agents().unwrap()[0].id;
        let p = worktree_path(&repo, "t-1");
        run(
            &code,
            &["worktree", "add", "-q", &p.to_string_lossy(), "-b", "gone"],
        );
        removed_before_the_lock(&code, &p);
        let p = make_cwd_worktree(&ctx, tenant, &repo, "T-1", me).unwrap();
        assert_eq!(run(&p, &["rev-parse", "HEAD"]), new, "not the local HEAD");
    }

    #[test]
    fn an_added_worktree_removed_before_the_lock_is_made_from_a_fresh_origin() {
        let (k, code) = kit();
        crate::worktrees::testgit::commit(&code, "local.txt");
        let new = origin_moves_on(&k, &code);
        let repo = find_repo(k.cfg.tenant("t").unwrap(), "clone").unwrap();
        let p = worktree_path(&repo, "t-1");
        run(
            &code,
            &["worktree", "add", "-q", &p.to_string_lossy(), "-b", "gone"],
        );
        removed_before_the_lock(&code, &p);
        let p = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        assert_eq!(run(Path::new(&p), &["rev-parse", "HEAD"]), new);
    }

    #[test]
    fn add_fetches_only_when_it_needs_a_base() {
        let (k, code) = kit();
        let p = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        let known = run(&code, &["rev-parse", "origin/main"]);
        let new = origin_moves_on(&k, &code);
        let origin = || run(&code, &["rev-parse", "origin/main"]);
        assert_eq!(add(&k.ctx(Some("p1")), "clone", None, None).unwrap(), p);
        assert_eq!(origin(), known, "its own worktree: no fetch");
        second_cook(&k);
        // Another cook's, no `--reuse`: its commits are compared with a fresh base.
        crate::worktrees::testgit::commit(Path::new(&p), "old-work");
        add(&k.ctx(Some("p2")), "clone", None, None).unwrap_err();
        assert_eq!(origin(), new, "an earlier cook's worktree: a fetch");
        run(&code, &["update-ref", "refs/remotes/origin/main", &known]);
        let same = super::add(&k.ctx(Some("p2")), "clone", None, None, true).unwrap();
        assert_eq!(same, p);
        assert_eq!(origin(), known, "--reuse: no fetch");
    }

    #[test]
    fn a_repo_without_origin_works_from_its_local_main() {
        let mut k = Kit::new();
        let root = crate::worktrees::testgit::init(&k.dir.path().join("solo"));
        k.cfg.tenants[0].root = root.clone();
        let main = run(&root, &["rev-parse", "HEAD"]);
        // The main checkout is elsewhere.
        run(&root, &["checkout", "-q", "-b", "side"]);
        crate::worktrees::testgit::commit(&root, "side.txt");
        let me = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "one", me).unwrap();
        let repo = find_repo(k.cfg.tenant("t").unwrap(), "solo").unwrap();
        assert_eq!(fresh_base(&repo), (Some("main".into()), None), "no warning");
        let p = add(&k.ctx(Some("p1")), "solo", None, None).unwrap();
        assert_eq!(run(Path::new(&p), &["rev-parse", "HEAD"]), main);
        let w = k.ledger.worktree_at(&p).unwrap().unwrap();
        assert_eq!(w.base.as_deref(), Some("main"));

        let oid = crate::worktrees::testgit::commit(Path::new(&p), "work");
        k.ledger.finish_task(me, "done", None, None, "—").unwrap();
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(
            out.contains("ahead 1") && out.contains("against local main"),
            "{out}"
        );
        assert!(Path::new(&p).exists(), "{out}");
        run(&root, &["branch", "-f", "main", &oid]);
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(!Path::new(&p).exists(), "{out}");
    }

    #[test]
    fn gc_goes_by_the_branch_the_worktree_started_from() {
        let (k, code) = kit();
        run(&code, &["push", "-q", "origin", "main:release"]);
        let p = add(&k.ctx(Some("p1")), "clone", None, Some("origin/release")).unwrap();
        let wt = Path::new(&p);
        let w = k.ledger.worktree_at(&p).unwrap().unwrap();
        assert_eq!(w.base.as_deref(), Some("origin/release"));
        assert!(git(wt, &["rev-parse", "@{upstream}"], None).is_err());
        crate::worktrees::testgit::commit(wt, "work");
        k.ledger
            .finish_task(w.agent_id, "done", None, None, "—")
            .unwrap();
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(
            wt.exists() && out.contains("against origin/release"),
            "{out}"
        );
        run(wt, &["push", "-q", "origin", "HEAD:release"]);
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(!wt.exists(), "{out}");
    }

    #[test]
    fn a_root_repo_with_no_clear_main_starts_from_its_head() {
        let mut k = Kit::new();
        let root = crate::worktrees::testgit::init(&k.dir.path().join("solo"));
        run(&root, &["branch", "master"]);
        k.cfg.tenants[0].root = root.clone();
        let me = k.agent(Role::Cook, "p1");
        let ctx = k.ctx(None);
        let tenant = k.cfg.tenant("t").unwrap();
        let repo = find_repo(tenant, "solo").unwrap();
        let (base, warning) = fresh_base(&repo);
        assert_eq!(base, None);
        assert!(warning.unwrap().contains("kitchen.mainBranch"));
        let p = make_cwd_worktree(&ctx, tenant, &repo, "T-1", me).unwrap();
        assert_eq!(
            run(&p, &["rev-parse", "HEAD"]),
            run(&root, &["rev-parse", "HEAD"])
        );
    }

    #[test]
    fn add_refuses_a_repo_outside_the_tenant() {
        let (k, _code) = kit();
        let other = crate::worktrees::testgit::init(&k.dir.path().join("other"));
        let e = add(&k.ctx(Some("p1")), &other.to_string_lossy(), None, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("not one of tenant t's repos"), "{e}");
    }

    #[test]
    fn add_refuses_an_existing_unregistered_folder() {
        let (k, code) = kit();
        std::fs::create_dir_all(code.join(".claude").join("worktrees").join("t-1")).unwrap();
        let e = add(&k.ctx(Some("p1")), "clone", None, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("exists and is not this task's worktree"), "{e}");
        assert!(k.ledger.task_worktrees("t", "T-1").unwrap().is_empty());
    }

    #[test]
    fn add_reuses_its_own_worktree() {
        let (k, _code) = kit();
        let a = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        let b = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        assert_eq!(a, b);
        assert_eq!(k.ledger.task_worktrees("t", "T-1").unwrap().len(), 1);
    }

    // --- list / gc / rm ---

    struct NoGh;
    impl crate::worktrees::scan::Gh for NoGh {
        fn pr(
            &self,
            _: &Path,
            _: &str,
        ) -> anyhow::Result<Option<(crate::worktrees::scan::Pr, String)>> {
            Ok(None)
        }
    }

    /// The cook's worktree of `clone`, one commit pushed to origin/main (merged), task ended.
    fn merged_owned(k: &Kit) -> std::path::PathBuf {
        let p = std::path::PathBuf::from(add(&k.ctx(Some("p1")), "clone", None, None).unwrap());
        crate::worktrees::testgit::commit(&p, "f");
        run(&p, &["push", "-q", "origin", "HEAD:main"]);
        let cook = k.ledger.agent_by_pane("p1").unwrap().unwrap().id;
        k.ledger.finish_task(cook, "done", None, None, "—").unwrap();
        p
    }

    #[test]
    fn gc_removes_owned_merged_and_its_branch() {
        let (k, code) = kit();
        let p = merged_owned(&k);
        let dry = gc(&k.ctx(None), None, false, &NoGh).unwrap();
        assert!(dry.contains("merged") && p.exists(), "{dry}");
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(!p.exists(), "{out}");
        assert!(
            run(&code, &["branch", "--list", "kitchen/t-1"]).is_empty(),
            "branch deleted: {out}"
        );
        assert!(k.ledger.task_worktrees("t", "T-1").unwrap().is_empty());
        assert!(out.contains("removed 1"), "{out}");
    }

    #[test]
    fn gc_keeps_unowned_merged() {
        let (k, code) = kit();
        let p = crate::worktrees::testgit::add_wt(&code, "manual");
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(p.exists(), "{out}");
        assert!(out.contains("unowned") && out.contains("merged"), "{out}");
    }

    #[test]
    fn gc_keeps_misplaced() {
        let (k, code) = kit();
        let elsewhere = k.dir.path().join("elsewhere-wt");
        run(
            &code,
            &[
                "worktree",
                "add",
                "-q",
                &elsewhere.to_string_lossy(),
                "-b",
                "e",
            ],
        );
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(elsewhere.exists() && out.contains("misplaced"), "{out}");
    }

    #[test]
    fn gc_keeps_cwd_worktree_of_an_open_cook_after_done() {
        let (k, code) = kit();
        let cook = k.ledger.agent_by_pane("p1").unwrap().unwrap().id;
        let repo = crate::worktrees::repos::repo_at(&code).unwrap();
        let ctx = k.ctx(Some("p1"));
        let p = make_worktree(
            &ctx,
            &k.cfg.tenants[0],
            &repo,
            "T-1",
            None,
            Some("origin/main"),
            cook,
            true,
        )
        .unwrap();
        crate::worktrees::testgit::commit(&p, "f");
        run(&p, &["push", "-q", "origin", "HEAD:main"]);
        k.ledger.finish_task(cook, "done", None, None, "—").unwrap();
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(p.exists() && out.contains("in-use"), "{out}");
        let cook = k.ledger.agent_by_pane("p1").unwrap().unwrap().id;
        k.ledger.close_agent(cook, "test").unwrap();
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(!p.exists(), "removed once the cook is closed: {out}");
    }

    #[test]
    fn gc_keeps_an_extra_worktree_while_its_task_is_open() {
        let (k, _code) = kit();
        let p = std::path::PathBuf::from(add(&k.ctx(Some("p1")), "clone", None, None).unwrap());
        run(&p, &["push", "-q", "origin", "HEAD:main"]);
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(p.exists() && out.contains("in-use"), "{out}");
    }

    #[test]
    fn gc_skips_when_head_moved_after_classify() {
        let (k, code) = kit();
        let p = merged_owned(&k);
        let row = k.ledger.task_worktrees("t", "T-1").unwrap().remove(0);
        let stale = run(&p, &["rev-parse", "HEAD"]);
        crate::worktrees::testgit::commit(&p, "g");
        let repo = crate::worktrees::repos::repo_at(&code).unwrap();
        let reg = crate::worktrees::scan::index(std::slice::from_ref(&repo)).remove(0);
        let reg = crate::worktrees::scan::Registered { head: stale, ..reg };
        let out = remove_one(&k.ctx(None), &reg, Some(&row), None);
        assert!(out.is_err(), "{out:?}");
        assert!(p.exists());
        assert_eq!(k.ledger.task_worktrees("t", "T-1").unwrap().len(), 1);
    }

    #[test]
    fn gc_does_not_delete_a_branch_checked_out_elsewhere() {
        let (k, code) = kit();
        let p = merged_owned(&k);
        let other = k.dir.path().join("other-wt");
        run(
            &code,
            &[
                "worktree",
                "add",
                "-q",
                "--force",
                &other.to_string_lossy(),
                "kitchen/t-1",
            ],
        );
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(!p.exists(), "{out}");
        assert!(
            !run(&code, &["branch", "--list", "kitchen/t-1"]).is_empty(),
            "branch kept: {out}"
        );
    }

    #[test]
    fn gc_removes_empty_leftovers_only() {
        let (k, code) = kit();
        let base = code.join(".claude").join("worktrees");
        std::fs::create_dir_all(base.join("empty")).unwrap();
        std::fs::create_dir_all(base.join("spec")).unwrap();
        std::fs::write(base.join("spec").join("a.txt"), "x").unwrap();
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(
            !base.join("empty").exists() && base.join("spec").exists(),
            "{out}"
        );
        assert!(
            out.contains("leftover") && out.contains("not empty"),
            "{out}"
        );
    }

    #[test]
    fn sous_sees_only_its_tenant_and_a_cook_cannot_list() {
        let (k, _code) = kit();
        k.agent(Role::Sous, "ps");
        assert!(list(&k.ctx(Some("ps")), None, false, &NoGh).is_ok());
        let e = list(&k.ctx(Some("ps")), Some("other"), false, &NoGh)
            .unwrap_err()
            .to_string();
        assert!(e.contains("not yours"), "{e}");
        let e = gc(&k.ctx(Some("p1")), None, false, &NoGh)
            .unwrap_err()
            .to_string();
        assert!(e.contains("a cook"), "{e}");
    }

    #[test]
    fn rm_refuses_dirty() {
        let (k, code) = kit();
        let p = crate::worktrees::testgit::add_wt(&code, "manual");
        std::fs::write(p.join("note.txt"), "x").unwrap();
        let e = rm(&k.ctx(None), &p, false, &NoGh).unwrap_err().to_string();
        assert!(e.contains("dirty"), "{e}");
        assert!(p.exists());
    }

    #[test]
    fn rm_keeps_branch_without_flag_and_drops_it_with() {
        let (k, code) = kit();
        let p = crate::worktrees::testgit::add_wt(&code, "manual");
        crate::worktrees::testgit::commit(&p, "f");
        rm(&k.ctx(None), &p, false, &NoGh).unwrap();
        assert!(!p.exists());
        assert!(
            !run(&code, &["branch", "--list", "manual"]).is_empty(),
            "kept without --branch"
        );
        let q = crate::worktrees::testgit::add_wt(&code, "pushed");
        crate::worktrees::testgit::commit(&q, "g");
        run(&q, &["push", "-q", "origin", "pushed"]);
        rm(&k.ctx(None), &q, true, &NoGh).unwrap();
        assert!(
            run(&code, &["branch", "--list", "pushed"]).is_empty(),
            "on a remote ref: dropped"
        );
        let e = rm(&k.ctx(Some("p1")), &q, false, &NoGh)
            .unwrap_err()
            .to_string();
        assert!(e.contains("human or the chef"), "{e}");
    }

    #[test]
    fn add_from_a_sous_is_refused() {
        let (k, _code) = kit();
        k.agent(Role::Sous, "ps");
        let e = add(&k.ctx(Some("ps")), "clone", None, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("only a cook"), "{e}");
        let e = add(&k.ctx(None), "clone", None, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("only a cook"), "{e}");
    }

    /// `add` without `--reuse`.
    fn add(
        ctx: &Ctx,
        repo: &str,
        suffix: Option<&str>,
        base: Option<&str>,
    ) -> anyhow::Result<String> {
        super::add(ctx, repo, suffix, base, false)
    }

    /// The first cook of T-1 is gone; `p2` is hired on the same task id.
    fn second_cook(k: &Kit) -> i64 {
        let p1 = k.ledger.agent_by_pane("p1").unwrap().unwrap().id;
        k.ledger.finish_task(p1, "done", None, None, "—").unwrap();
        k.ledger.close_agent(p1, "test").unwrap();
        let p2 = k.agent(Role::Cook, "p2");
        k.ledger.create_task("t", "T-1", "again", p2).unwrap();
        p2
    }

    #[test]
    fn add_refuses_commits_of_an_earlier_cook_unless_told_to_reuse() {
        let (k, _code) = kit();
        let p = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        crate::worktrees::testgit::commit(Path::new(&p), "old-work");
        let p1 = k.ledger.worktree_at(&p).unwrap().unwrap().agent_id;
        let p2 = second_cook(&k);
        let e = add(&k.ctx(Some("p2")), "clone", None, None)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("old-work") && e.contains("--reuse") && e.contains("--suffix"),
            "{e}"
        );
        let w = k.ledger.worktree_at(&p).unwrap().unwrap();
        assert_eq!(w.agent_id, p1, "a refusal does not take it over");
        let other = add(&k.ctx(Some("p2")), "clone", Some("new"), None).unwrap();
        assert!(!Path::new(&other).join("old-work").exists(), "{other}");
        let same = super::add(&k.ctx(Some("p2")), "clone", None, None, true).unwrap();
        assert_eq!(same, p);
        let w = k.ledger.worktree_at(&p).unwrap().unwrap();
        assert_eq!(w.agent_id, p2);
        add(&k.ctx(Some("p2")), "clone", None, None).expect("its own from now on");
    }

    #[test]
    fn add_refuses_uncommitted_work_of_an_earlier_cook() {
        let (k, _code) = kit();
        let p = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        std::fs::write(Path::new(&p).join("note.txt"), "x").unwrap();
        second_cook(&k);
        let e = add(&k.ctx(Some("p2")), "clone", None, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("uncommitted") && e.contains("--reuse"), "{e}");
    }

    #[test]
    fn add_hands_over_a_worktree_with_nothing_of_its_own() {
        let (k, _code) = kit();
        let p = add(&k.ctx(Some("p1")), "clone", None, None).unwrap();
        second_cook(&k);
        assert_eq!(add(&k.ctx(Some("p2")), "clone", None, None).unwrap(), p);
    }

    /// Junctions `vendor` and `deps/core` (both ignored) in worktree `wt`, to folders of the
    /// main checkout `code`. Returns the files behind them.
    #[cfg(windows)]
    fn junctions(code: &Path, wt: &Path) -> [PathBuf; 2] {
        let exclude = code.join(".git").join("info").join("exclude");
        let old = std::fs::read_to_string(&exclude).unwrap_or_default();
        std::fs::write(&exclude, format!("{old}\nvendor\ndeps\n")).unwrap();
        ["vendor", "deps/core"].map(|rel| {
            let target = code.join(rel);
            std::fs::create_dir_all(target.join("sub")).unwrap();
            let file = target.join("sub").join("lib.txt");
            std::fs::write(&file, "x").unwrap();
            let link = wt.join(rel);
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            let out = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(link.to_string_lossy().replace('/', "\\"))
                .arg(target.to_string_lossy().replace('/', "\\"))
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            assert!(link.join("sub").join("lib.txt").exists());
            file
        })
    }

    #[cfg(windows)]
    #[test]
    fn rm_does_not_delete_through_junctions() {
        let (k, code) = kit();
        let p = crate::worktrees::testgit::add_wt(&code, "manual");
        let files = junctions(&code, &p);
        let out = rm(&k.ctx(None), &p, false, &NoGh).unwrap();
        assert!(!p.exists(), "{out}");
        assert!(files.iter().all(|f| f.exists()), "{files:?}");
    }

    #[cfg(windows)]
    #[test]
    fn gc_does_not_delete_through_junctions() {
        let (k, code) = kit();
        let p = merged_owned(&k);
        let files = junctions(&code, &p);
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(!p.exists(), "{out}");
        assert!(files.iter().all(|f| f.exists()), "{files:?}");
    }

    // --- final review fixes ---

    #[test]
    fn a_reused_worktree_follows_the_new_cook() {
        let (k, code) = kit();
        let repo = crate::worktrees::repos::repo_at(&code).unwrap();
        let p1 = k.ledger.agent_by_pane("p1").unwrap().unwrap().id;
        let p = make_worktree(
            &k.ctx(Some("p1")),
            &k.cfg.tenants[0],
            &repo,
            "T-1",
            None,
            Some("origin/main"),
            p1,
            true,
        )
        .unwrap();
        k.ledger.finish_task(p1, "failed", None, None, "—").unwrap();
        k.ledger.close_agent(p1, "test").unwrap();
        let p2 = k.agent(Role::Cook, "p2");
        k.ledger.create_task("t", "T-1", "one", p2).unwrap();
        make_worktree(
            &k.ctx(Some("p2")),
            &k.cfg.tenants[0],
            &repo,
            "T-1",
            None,
            Some("origin/main"),
            p2,
            true,
        )
        .unwrap();
        let w = k.ledger.worktree_at(&p.to_string_lossy()).unwrap().unwrap();
        assert_eq!((w.agent_id, w.is_cwd), (p2, true));
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(p.exists() && out.contains("in-use"), "{out}");
    }

    #[test]
    fn a_worktree_on_another_branch_is_not_owned() {
        let (k, _code) = kit();
        let p = std::path::PathBuf::from(add(&k.ctx(Some("p1")), "clone", None, None).unwrap());
        run(&p, &["checkout", "-q", "-b", "other"]);
        let cook = k.ledger.agent_by_pane("p1").unwrap().unwrap().id;
        k.ledger.finish_task(cook, "done", None, None, "—").unwrap();
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(p.exists() && out.contains("unowned"), "{out}");
    }

    #[test]
    fn rm_refuses_a_detached_commit_no_ref_keeps() {
        let (k, code) = kit();
        let p = crate::worktrees::testgit::add_wt(&code, "manual");
        crate::worktrees::testgit::commit(&p, "f");
        run(&p, &["checkout", "-q", "--detach"]);
        run(&code, &["branch", "-q", "-D", "manual"]);
        let e = rm(&k.ctx(None), &p, false, &NoGh).unwrap_err().to_string();
        assert!(e.contains("no ref"), "{e}");
        assert!(p.exists());
    }

    #[test]
    fn gc_removes_a_worktree_with_a_tracked_settings_file() {
        let (k, code) = kit();
        let body = "{\"x\": 1}\n";
        std::fs::create_dir_all(code.join(".claude")).unwrap();
        std::fs::write(code.join(".claude").join("settings.local.json"), body).unwrap();
        run(&code, &["add", "-f", ".claude/settings.local.json"]);
        run(&code, &["commit", "-q", "-m", "settings"]);
        run(&code, &["push", "-q", "origin", "HEAD:main"]);
        let root = &k.cfg.tenants[0].root;
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::write(root.join(".claude").join("settings.local.json"), body).unwrap();
        let p = merged_owned(&k);
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(!p.exists(), "{out}");
    }

    #[test]
    fn gc_removes_a_worktree_with_line_ending_only_changes() {
        let (k, code) = kit();
        run(&code, &["config", "core.autocrlf", "false"]);
        std::fs::write(code.join("f.js"), "a\r\nb\r\n").unwrap();
        run(&code, &["add", "f.js"]);
        run(&code, &["commit", "-q", "-m", "crlf"]);
        std::fs::write(code.join(".gitattributes"), "*.js text eol=lf\n").unwrap();
        run(&code, &["add", ".gitattributes"]);
        run(&code, &["commit", "-q", "-m", "eol"]);
        run(&code, &["push", "-q", "origin", "HEAD:main"]);
        let p = merged_owned(&k);
        std::fs::write(p.join("f.js"), "a\r\nb\r\n").unwrap();
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(!p.exists(), "{out}");
    }

    #[test]
    fn gc_keeps_a_worktree_that_holds_another() {
        let (k, code) = kit();
        let p = merged_owned(&k);
        let inner = p.join(".claude").join("worktrees").join("inner");
        run(
            &code,
            &[
                "worktree",
                "add",
                "-q",
                &inner.to_string_lossy(),
                "-b",
                "inner",
            ],
        );
        std::fs::write(inner.join("work.txt"), "x").unwrap();
        let out = gc(&k.ctx(None), None, true, &NoGh).unwrap();
        assert!(p.exists() && inner.join("work.txt").exists(), "{out}");
        assert!(out.contains("holds"), "{out}");
    }

    struct PanicGh;
    impl crate::worktrees::scan::Gh for PanicGh {
        fn pr(
            &self,
            _: &Path,
            _: &str,
        ) -> anyhow::Result<Option<(crate::worktrees::scan::Pr, String)>> {
            panic!("no network without --fetch")
        }
    }

    #[test]
    fn list_without_fetch_asks_no_github() {
        let (k, _code) = kit();
        let p = std::path::PathBuf::from(add(&k.ctx(Some("p1")), "clone", None, None).unwrap());
        crate::worktrees::testgit::commit(&p, "f");
        let cook = k.ledger.agent_by_pane("p1").unwrap().unwrap().id;
        k.ledger.finish_task(cook, "done", None, None, "—").unwrap();
        let out = list(&k.ctx(None), None, false, &PanicGh).unwrap();
        assert!(out.contains("unmerged"), "{out}");
    }

    #[test]
    fn add_refuses_a_repo_in_two_tenants() {
        let (mut k, _code) = kit();
        let mut u = k.cfg.tenants[0].clone();
        u.id = "u".into();
        k.cfg.tenants.push(u);
        let e = add(&k.ctx(Some("p1")), "clone", None, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("two tenants"), "{e}");
    }

    #[test]
    fn ensure_excluded_keeps_rules_that_are_not_utf8() {
        let (_k, code) = kit();
        let repo = crate::worktrees::repos::repo_at(&code).unwrap();
        let path = code.join(".git").join("info").join("exclude");
        let old: &[u8] = b"# \xcf\xf0\xe0\xe2\xe8\xeb\xe0\n/keep-me/\n";
        std::fs::write(&path, old).unwrap();
        ensure_excluded(&repo).unwrap();
        let now = std::fs::read(&path).unwrap();
        assert!(now.starts_with(old), "{}", String::from_utf8_lossy(&now));
        assert!(String::from_utf8_lossy(&now).contains("/.claude/worktrees/"));
    }
}
