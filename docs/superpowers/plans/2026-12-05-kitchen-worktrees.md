# Kitchen worktrees Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tenant code repos in config, worktrees made and owned through kitchen (`wt add`,
`spawn --worktree`), listed by `done` and to the sous, and removed by `wt gc` only when owned,
merged, clean and unused.

**Architecture:** A new `src/worktrees/` module (repo discovery, git scanning, states) with no
Herdr dependency; a ledger v13 table `worktrees` for ownership; a CLI `kitchen wt add|list|gc|rm`
in `src/commands/wt.rs`; small hooks into `spawn`, `done`, `adopt`, the bus's finished-cooks
prompt and the cook preamble.

**Tech Stack:** Rust 2024, clap derive, rusqlite, real `git` in temp repos for tests, a fake for
`gh`.

**Spec:** `docs/superpowers/specs/2026-12-05-kitchen-worktrees-design.md` (v2).

## Global Constraints

- Worktree path `<repo>/.claude/worktrees/<slug(task)>[-<suffix>]`, branch `kitchen/<slug(task)>[-<suffix>]` (existing `slug()` in `src/commands/spawn.rs`).
- Ledger `SCHEMA_VERSION` 12 → 13; table `worktrees(id, tenant, task_id, agent_id, repo, path, branch, created_oid, is_cwd, created_at, removed_at, removed_reason)`.
- Timeouts: 20 s per `git` call that touches the network, 10 s per `gh` call; env `GIT_TERMINAL_PROMPT=0`, `GH_PROMPT_DISABLED=1`.
- Fetch only `git fetch origin <default>`; never `--prune`, never `git worktree prune`.
- `gc --apply` removes only owned + `merged`; never unowned or misplaced. `git worktree remove` without `--force`; branch via `git update-ref -d refs/heads/<b> <oid>`.
- Dirty = `git status --porcelain --ignored` non-empty, except `.claude/settings.local.json` byte-identical to the copy source (`<root>/.claude/settings.local.json` of the tenant).
- A CLOSED PR is never merged. A PR is merged evidence only with `state == MERGED` and `headRefOid == local HEAD`.
- Scope: human/chef any tenant (all by default); sous own tenant only; cook only `wt add`.
- `done` does no network and no removal; a worktree error never fails `done`.
- Lock file `<state_dir>/wt.lock` (fs4 exclusive) around `wt add` and `wt gc`/`rm`.
- TDD: `cargo test` and `cargo clippy --all-targets` green after every task. Work on `main`, commit per task; do not push.

## Review Focus

1. A branch that got a new local commit after its PR was squash-merged → `unmerged`, not removed (test in Task 3).
2. A recorded `is_cwd` worktree whose cook is still open (task ended, pane alive, may get a hand-off) → `in-use`, not removed (Task 5).
3. Fetch fails / no `origin/HEAD` → `unknown`, not removed (Task 3).
4. A worktree registered in repo X sitting under repo Y's `.claude/worktrees` → listed as X's worktree, `misplaced`, not a leftover of Y (Task 3).
5. `wt add` on an existing unregistered folder (e.g. an empty leftover with the same name) → refused, not reused (Task 4).

---

### Task 1: `repos` in config and repo discovery

**Files:**
- Modify: `src/config.rs` (`Tenant`: `#[serde(default)] pub repos: Vec<String>`), every `Tenant { .. }` literal (testkit in `src/commands/mod.rs`, others found by `cargo build`)
- Create: `src/worktrees/mod.rs`, `src/worktrees/repos.rs`; `pub mod worktrees;` in `src/lib.rs`
- Modify: `src/commands/adopt.rs` (`tenant_of`)

**Interfaces:**
- Produces: `pub struct Repo { pub top: PathBuf, pub common: PathBuf }` (both canonical, `/`-normalized like `config::normalize`); `pub fn tenant_repos(t: &Tenant) -> Vec<Repo>` (root if a repo, then `repos` with `/*` expanded to direct subdirs; a candidate kept only when `git rev-parse --show-toplevel` equals it; dedup by `common`; missing paths skipped); `pub fn repo_owners(cfg: &Config) -> anyhow::Result<Vec<(String, Repo)>>` (errors naming both tenants when one `common` belongs to two); `pub fn git(dir: &Path, args: &[&str], timeout: Option<Duration>) -> anyhow::Result<String>` (stdout trimmed, error with stderr; timeout kills the process; sets the two no-prompt env vars).

- [ ] **Step 1: Failing tests** in `src/worktrees/repos.rs` with real temp repos (`git init`):
  - `glob_expands_only_real_repos`: `parent/` repo with subdirs `a/` (own `git init`) and `b/` (plain dir) → `repos = ["<parent>/*"]` yields exactly `a`.
  - `root_that_is_not_a_repo_is_skipped`: root plain dir, `repos = []` → empty.
  - `same_repo_twice_collapses`: `repos = [p, p + "/"]` → one.
  - `repo_in_two_tenants_is_an_error`: error text contains both tenant ids.
  - in `adopt.rs`: `a_session_in_a_code_repo_worktree_belongs_to_its_tenant`: tenant root R, `repos=[C]`, cwd = a `git worktree add` of C under `C/.claude/worktrees/x` → `tenant_of` returns the tenant.
- [ ] **Step 2:** `cargo test worktrees::repos adopt` → FAIL (missing items).
- [ ] **Step 3:** Implement; `tenant_of` falls back to matching the cwd's `--git-common-dir` against `tenant_repos` of each tenant.
- [ ] **Step 4:** `cargo test` → PASS; `cargo clippy --all-targets` clean.
- [ ] **Step 5:** Commit `feat(worktrees): tenant repos in config, repo discovery, adopt from code repos`.

### Task 2: Ledger v13 `worktrees`

**Files:**
- Create: `src/ledger/schema_v13.sql`
- Modify: `src/ledger/migrate.rs` (`SCHEMA_VERSION = 13`, `conn.execute_batch(include_str!("schema_v13.sql"))` after `v11_to_v12`), `src/ledger/mod.rs`

**Interfaces:**
- Produces: `pub struct NewWorktree { tenant, task_id: String, agent_id: i64, repo: String, path: String, branch: String, created_oid: String, is_cwd: bool }`; `pub struct WorktreeRow { id, tenant, task_id, agent_id, repo, path, branch, created_oid, is_cwd, created_at: DateTime<Utc>, removed_at: Option<DateTime<Utc>> }`; `Ledger::add_worktree(&NewWorktree) -> Result<i64>`; `Ledger::worktree_at(path: &str) -> Result<Option<WorktreeRow>>` (live rows only, path compared normalized); `Ledger::task_worktrees(tenant, task_id) -> Result<Vec<WorktreeRow>>` (live); `Ledger::live_worktrees(tenant: Option<&str>) -> Result<Vec<WorktreeRow>>`; `Ledger::worktree_removed(id, reason: &str) -> Result<()>` (sets `removed_at`, `removed_reason`, logs event `worktree_removed`).

- [ ] **Step 1: Failing tests** in `src/ledger/mod.rs` tests: `worktrees_round_trip` (add, `task_worktrees`, `worktree_at` case/slash-insensitive, `worktree_removed` hides it from all three); in migrate tests: `v12_file_migrates_to_v13_with_an_empty_worktrees_table` (follow the existing per-version test pattern).
- [ ] **Step 2:** `cargo test ledger` → FAIL.
- [ ] **Step 3:** Implement (`CREATE TABLE IF NOT EXISTS`, index on `(tenant, task_id)`).
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** Commit `feat(ledger): v13 worktrees table`.

### Task 3: Scanning and states

**Files:**
- Create: `src/worktrees/scan.rs`
- Modify: `src/inspector/runner.rs` (make `kill_tree` `pub(crate)` if `git()` reuses it)

**Interfaces:**
- Consumes: `Repo`, `git()` (Task 1).
- Produces:
  - `pub struct Registered { pub repo: Repo, pub path: PathBuf, pub branch: Option<String>, pub head: String, pub locked: bool, pub missing: bool }`
  - `pub fn index(repos: &[Repo]) -> Vec<Registered>` (main checkouts excluded; `git worktree list --porcelain`)
  - `pub fn leftovers(repos: &[Repo], index: &[Registered]) -> Vec<(PathBuf, bool /*empty*/)>` (entries of `<top>/.claude/worktrees/` not in `index` by normalized path)
  - `pub enum State { InUse, Dirty, Busy, Merged, Unmerged { ahead: u32, upstream: Option<String>, pr: Pr }, Unknown(String), Missing }`; `pub enum Pr { Open, Closed, Merged, None, Unknown }`
  - `pub trait Gh { fn pr(&self, repo_top: &Path, branch: &str) -> anyhow::Result<Option<(Pr, String /*headRefOid*/)>>; }` with `RealGh` (`gh pr list --state all --head <b> --json state,headRefOid --limit 1`, newest first) and `#[cfg(test)] FakeGh`
  - `pub struct Facts { pub fetched: Result<(), String>, pub default: Option<String> }`; `pub fn fetch(repo: &Repo) -> Facts` (default from `origin/HEAD`, then `origin/main`, `origin/master`; `git fetch origin <default>` 20 s)
  - `pub fn classify(r: &Registered, facts: &Facts, gh: &dyn Gh, in_use: bool, settings_src: Option<&Path>) -> State` — order: `Missing`, `InUse`, `Busy` (locked or `.git` dir of the worktree has `MERGE_HEAD`/`rebase-merge`/`rebase-apply`/`CHERRY_PICK_HEAD`), `Dirty`, then `Unknown` when `facts.fetched` is Err or no default, then `Merged` if `merge-base --is-ancestor HEAD origin/<default>` or gh `(Merged, oid == head)`, else `Unmerged`.
  - `pub fn misplaced(r: &Registered) -> bool` (path not under `<repo.top>/.claude/worktrees/`)

- [ ] **Step 1: Failing tests** (temp repo with a bare `origin`, `git clone`, worktrees via `git worktree add`):
  - `merged_when_head_is_on_origin_default`
  - `new_commit_after_squash_merged_pr_is_unmerged` (FakeGh returns `(Merged, old_oid)`, HEAD has one more commit → `Unmerged{pr: Merged…}`; asserts not `Merged`)
  - `merged_pr_with_same_head_is_merged`; `closed_pr_is_never_merged`
  - `untracked_and_ignored_files_are_dirty` and `unchanged_kitchen_settings_copy_is_not_dirty` (changed copy → Dirty)
  - `failed_fetch_is_unknown` (origin removed) ; `missing_dir_is_missing`; `locked_is_busy`
  - `worktree_of_x_under_y_is_indexed_as_x_and_not_a_leftover` + `misplaced` true
  - `empty_leftover_is_reported_empty`
- [ ] **Step 2:** `cargo test worktrees::scan` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test` → PASS; clippy clean.
- [ ] **Step 5:** Commit `feat(worktrees): scan registered worktrees and classify them`.

### Task 4: `kitchen wt add`, `spawn --worktree` ownership, the brief

**Files:**
- Create: `src/commands/wt.rs` (`add`); `pub mod wt;` in `src/commands/mod.rs`
- Modify: `src/main.rs` (`Cmd::Wt { cmd: WtCmd }`, `WtCmd::Add { repo: String, #[arg(long)] suffix: Option<String>, #[arg(long)] base: Option<String> }`), `src/commands/spawn.rs` (`worktree()` and `prepare()`), `templates/cook-preamble.md`, `skills/kitchen-sous/SKILL.md`

**Interfaces:**
- Consumes: `tenant_repos`, `git` (Task 1); `Ledger::add_worktree`, `worktree_at` (Task 2).
- Produces: `pub fn add(ctx: &Ctx, repo: &str, suffix: Option<&str>, base: Option<&str>) -> anyhow::Result<String>` (prints the path); `pub(crate) fn make_worktree(ctx: &Ctx, tenant: &Tenant, repo: &Repo, task: &str, suffix: Option<&str>, base: Option<&str>, agent_id: i64, is_cwd: bool) -> anyhow::Result<PathBuf>` shared with `spawn`; `pub(crate) fn ensure_excluded(repo: &Repo) -> anyhow::Result<()>`.
- Rules: caller must be a cook with an open task (else error); `repo` = path or unique last segment among `tenant_repos`; base = `--base` or `origin/HEAD` target (missing → error "no origin/HEAD; pass --base"); existing path reused only when `worktree_at(path)` is this tenant+task and it is registered in that repo, else error "<path> exists and is not this task's worktree"; `ensure_excluded` appends `/.claude/worktrees/` to `<common>/info/exclude` when `git check-ignore -q .claude/worktrees/x` fails; copies settings via `hooks::copy_local_settings(&tenant.root, &path)`; records the row. `spawn --worktree` calls `make_worktree` with the root repo and `is_cwd = true` (its existing reuse now goes through the same check).
- Preamble: rule 2 lists the tenant's repos (`{repos}` placeholder: root plus each `Repo.top`, one per line); a new rule after it, text from spec §4. Sous skill: replace "Use `--worktree` for any task that changes code on a branch." with the spec §4 line.

- [ ] **Step 1: Failing tests** in `wt.rs`: `add_makes_and_records_a_worktree_in_a_code_repo` (path, branch `kitchen/t-1`, ledger row `is_cwd=false`, `info/exclude` has the line); `add_by_last_segment`; `add_refuses_a_repo_outside_the_tenant`; `add_refuses_an_existing_unregistered_folder`; `add_reuses_its_own_worktree`; `add_from_a_sous_is_refused`. In `spawn.rs`: `spawn_worktree_is_recorded_as_cwd`; `a_brief_lists_the_tenant_repos_and_the_worktree_rule`. Update `a_cook_in_a_worktree_keeps_its_own_style` (it pre-creates a bare folder, which is now refused: make it a real recorded worktree).
- [ ] **Step 2:** `cargo test wt spawn` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test` → PASS; clippy clean.
- [ ] **Step 5:** Commit `feat(wt): kitchen wt add; spawn --worktree records ownership; brief rule`.

### Task 5: `kitchen wt list | gc | rm`

**Files:**
- Modify: `src/commands/wt.rs`, `src/main.rs` (`WtCmd::List { tenant, #[arg(long)] fetch: bool }`, `Gc { tenant, #[arg(long)] apply: bool }`, `Rm { path: PathBuf, #[arg(long)] branch: bool }`), `README.md` (config `repos`, `kitchen wt`, commands table rows)

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces: `pub fn list(ctx, tenant: Option<&str>, fetch: bool, gh: &dyn Gh) -> Result<String>`, `pub fn gc(ctx, tenant: Option<&str>, apply: bool, gh: &dyn Gh) -> Result<String>`, `pub fn rm(ctx, path: &Path, branch: bool, gh: &dyn Gh) -> Result<String>`.
- Scope via the `jobs::list` pattern: caller cook → error; sous → own tenant, other → error "tenant X is not yours"; human/chef → given or all.
- `in_use` for owned rows: task not ended, or (`is_cwd` and agent not closed). Unowned rows are never `InUse`.
- `list` without `--fetch`: `Facts` from local refs (`fetched = Ok`, merge verdict marked `local` in the detail column).
- Line format: `{tenant}  {repo-name}  {wt-name}  {branch|(detached)}  {state}  {flags}  {detail}` with flags among `owned:<task>/<cook>` | `unowned`, `misplaced`, `age <days>d`; then `leftover <path> (empty|not empty)`; then `summary: N worktrees, M merged, …` (and `removed K` for gc --apply).
- `gc --apply`: take `wt.lock`; for owned + Merged: re-classify, re-read HEAD, skip on change; `git worktree remove <path>`; if the branch is not checked out in another worktree, `git update-ref -d refs/heads/<b> <head>`; `worktree_removed(id, "merged")`; remove empty leftovers (`std::fs::remove_dir`).
- `rm`: human/chef only; refuse `Dirty`/`Busy`/`InUse` (owned rows) or Missing; remove the dir; branch only with `--branch` and HEAD reachable from `origin/<default>` or `git branch -r --contains HEAD` non-empty; mark the row removed if owned.

- [ ] **Step 1: Failing tests:** `gc_removes_owned_merged_and_its_branch`; `gc_keeps_unowned_merged` (reported `unowned`, dir stays); `gc_keeps_misplaced`; `gc_keeps_cwd_worktree_of_an_open_cook_after_done` (task ended, agent open, `is_cwd` → `in-use`); `gc_removes_an_extra_worktree_once_its_task_ended` (`is_cwd=false`); `gc_skips_when_head_moved_after_classify` (inject a commit between classify and remove through a test hook or by calling the inner remove fn with a stale OID → branch kept, row not removed); `gc_does_not_delete_a_branch_checked_out_elsewhere`; `gc_removes_empty_leftovers_only`; `sous_sees_only_its_tenant` and `cook_cannot_list`; `rm_refuses_dirty`; `rm_keeps_branch_without_flag`.
- [ ] **Step 2:** `cargo test wt` → FAIL.
- [ ] **Step 3:** Implement; `main.rs` passes `&RealGh`.
- [ ] **Step 4:** `cargo test` → PASS; clippy clean. Manual: `target/debug/kitchen wt list` against the live home (read-only, no `--fetch`) prints the remaining market worktrees as `unowned`, `wt-market-443` as a non-empty leftover.
- [ ] **Step 5:** Commit `feat(wt): kitchen wt list, gc and rm`.

### Task 6: `done` and the sous prompt

**Files:**
- Modify: `src/commands/done.rs`, `src/ledger/mod.rs` (`Finished` gets `worktrees: Vec<String>` filled from `task_worktrees`), `src/bus/mod.rs` (`report_finished` line), `skills/kitchen-sous/SKILL.md` (one line: kept worktrees are removed by kitchen after merge; `kitchen wt list`), `README.md` (done)

**Interfaces:**
- Consumes: `Ledger::task_worktrees` (Task 2).
- Produces: `done` output gains `\nworktrees (kitchen removes them after merge): <path> [<branch>], ...` when any; the sous prompt line becomes `- {name}: {task}{title} ({status}), pane {pane}; worktrees: {paths}` when any.

- [ ] **Step 1: Failing tests:** `done_lists_the_task_worktrees` (no git calls needed: rows only); `done_without_worktrees_is_unchanged`; bus: `finished_prompt_names_the_task_worktrees`.
- [ ] **Step 2:** `cargo test done bus` → FAIL.
- [ ] **Step 3:** Implement (a ledger error only adds `warning: worktrees: …` to the output).
- [ ] **Step 4:** `cargo test` → PASS; clippy clean.
- [ ] **Step 5:** Commit `feat(done): list the task's worktrees; the sous hears of them`.

### Task 7: Repo housekeeping and rollout notes

**Files:**
- Modify: `.gitignore` (`/.claude/worktrees/`), `AGENTS.md` (branches rule: `.claude/worktrees/<branch>` instead of `C:\projects\herdr-kitchen-wt\<branch>`; a status bullet for this feature: "Not yet run live (reload migrates the live ledger to v13: author's call)").

- [ ] **Step 1:** Edit both files.
- [ ] **Step 2:** `cargo test` and `cargo clippy --all-targets` → green.
- [ ] **Step 3:** Commit `docs: worktrees live in .claude/worktrees; status`.
- [ ] **Step 4 (author's OK required, not part of the commit):** propose to the author the live `~/kitchen-home/kitchen.toml` lines — acme `repos = ["~/projects/acme-shop", "~/projects/acme-shop/code/web/sites/*"]`, market `repos = ["~/projects/market/marketplace-drupal", "~/projects/market/marketplace-nodejs", "~/projects/market/marketplace-webapp"]`, and the chef job from spec §7 — and the reload (`scripts\reload.ps1`).
