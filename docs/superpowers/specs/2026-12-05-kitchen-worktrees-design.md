# Kitchen worktrees: one place, cleaned up — design

Date: 2026-12-05. Status: draft v2 for the author's approval (v1 reviewed by Codex; its 15
findings were checked against the code and folded in, see "Review" at the end).

## Why

A sweep of every tenant on 2026-12-05 found 30+ worktrees and ~15 empty leftover folders in
five different places: `<repo>/.claude/worktrees`, worktrees of `marketplace-*` inside the docs
repo `market-docs/.claude/worktrees`, `market-docs/tmp/wt`, `acme-docs/tmp/wt-*`,
`~/projects/herdr-kitchen-wt`, `~/projects/acme-shop-wt`. Most were merged months ago; nobody removed them.

Causes:
- `spawn --worktree` only makes a worktree in the tenant `root`. For acme and market `root` is a
  docs repo; the code lives in other repos (`acme-shop`, 32 nested site repos
  `acme-shop/code/web/sites/<site>`, `market/marketplace-*`). Cooks make those worktrees themselves,
  wherever they like. One task often needs several repos (MRK-19: drupal and webapp).
- Nothing removes a worktree: not `done`, not `stop`.
- Rule 2 of the cook preamble ("do not touch other repositories") contradicts that work.
- A lean cook does not load the author's global `CLAUDE.md`, so a rule there does not reach it.

## Goals

- Every worktree of a tenant's code lives in `<repo>/.claude/worktrees/<name>`, where `<repo>`
  is the git repo the code belongs to.
- Kitchen knows exactly which worktrees a task made, and removes them once their work is
  merged and nobody uses them, without the author's attention.
- Nothing with unsaved work is ever removed automatically: uncommitted or untracked files,
  commits not on the remote's default branch, a worktree a live agent sits in. (Ignored files
  do not block removal: see "Changes after implementation".)

Non-goals: moving misplaced worktrees (reported only); remote branches; CLOSED (not merged) PRs
(the author decides).

Anti-goals: a `done` that refuses or hangs because of worktrees; a cleanup that loses a commit
or a file; guessing a worktree's task from its name and deleting on that guess.

## Approaches

- **A. Kitchen makes worktrees in code repos at hire time** (`spawn --worktree --repo X`).
  Exact ownership, but repos must be known up front.
- **B. Convention + cleanup (chosen by the author).** The tenant lists its code repos, the brief
  says where worktrees go, kitchen cleans up. v2 keeps B and borrows A's exactness: the cook
  makes a worktree through kitchen (`kitchen wt add`) whenever it needs one, mid-task, so kitchen
  records the owner. Name-based guessing is used only for reports.
- **C. Only a `wt gc` command and a scheduled job.** Cheapest; garbage lives up to a week and
  cooks still put worktrees anywhere.

## Design

### 1. Config: `repos`

A line in an existing `[[tenant]]`:

```toml
repos = ["~/projects/acme-shop", "~/projects/acme-shop/code/web/sites/*"]
```

- Optional git repos with the tenant's code, besides `root`. A trailing `/*` expands to direct
  subdirectories. Expansion happens on use.
- A candidate counts only when `git rev-parse --show-toplevel` equals its canonical path (a plain
  subdirectory of `acme-shop` is not a repo; a `.git` file counts like a `.git` dir).
- Repo identity is the canonical `--git-common-dir`: duplicates inside a tenant collapse; the
  same repo in two tenants is a config error for the `wt` commands (they refuse, naming both).
- "The tenant's repos" = `root` when it is a git repo (harbor is not) + expanded `repos`.
- `adopt::tenant_of` also matches a session cwd whose common git dir is one of the tenant's
  repos (today only `root`), so a thread in `marketplace-webapp/.claude/worktrees/...` adopts as market.

### 2. Ledger v13: `worktrees`

One row per worktree kitchen made: `id, tenant, task_id, agent_id, repo (common dir), path,
branch, created_oid, is_cwd (the cook's pane starts in it), created_at, removed_at,
removed_reason`. Written by `spawn --worktree` (`is_cwd = 1`) and `kitchen wt add` (`is_cwd = 0`).
Migration: an empty table; existing worktrees stay unowned.

### 3. Making a worktree: `kitchen wt add`

```
kitchen wt add <repo> [--suffix S]      # a cook, from its pane
```

- `<repo>`: a path, or a unique last path segment among the tenant's repos (`marketplace-webapp`,
  `acme-store.com`). Not one of the tenant's repos → refused.
- Path `<repo>/.claude/worktrees/<task-slug>[-S]`, branch `kitchen/<task-slug>[-S]`, from the
  repo's default branch (`origin/HEAD`; missing → refused with a hint to pass `--base`).
- If the path exists: reused only when it is a registered worktree of that repo recorded for this
  task; anything else → refused (today `spawn` reuses any existing path, even an empty folder;
  it gets the same check).
- Adds `/.claude/worktrees/` to the repo's `.git/info/exclude` when it is not ignored (today it
  is not in `herdr-kitchen` and `marketplace-*`: `git add -A` would stage a nested worktree).
- Copies kitchen's `settings.local.json` as `spawn` does; prints the path.

### 4. Brief and sous skill

- Preamble rule 2 (scope): the cook works in its directory and in the tenant's repos (listed).
- New rule: "Need a worktree of a repo? `kitchen wt add <repo>` and work there. Never make one
  with `git worktree add`, in `tmp/`, a `*-wt` folder or another repo. Do not remove worktrees;
  kitchen does."
- Sous skill: `spawn --worktree` only when the task changes the `root` repo itself; for code
  repos the cook runs `kitchen wt add`.

### 5. `kitchen done`

No removal and no network. It lists the task's recorded worktrees from the ledger (path, branch,
local state: clean or dirty) in its output and on the task row. The bus's existing prompt to the
sous ("Cooks finished their tasks in T") gets one line per task with them ("worktrees: ...; kitchen
removes them after merge"). A failure here only prints a warning.

### 6. `kitchen wt list | gc | rm`

```
kitchen wt list [--tenant T] [--fetch]
kitchen wt gc   [--tenant T] [--apply]
kitchen wt rm   <path> [--branch]          # human or chef
```

**Who:** human and chef: any tenant, all by default. A sous: its own tenant only (no argument =
its own; another tenant → refused). A cook: only `wt add`.

**Index first.** Collect every registered worktree of every repo in scope
(`git worktree list --porcelain`), keyed by canonical path, before anything else. Leftovers are
entries of `<repo>/.claude/worktrees/` not in that index (so `wt-market-19`, registered in
`marketplace-drupal` but sitting in `market-docs`, is a worktree, not a leftover).

**States per worktree** (main checkouts skipped):

| State | Meaning |
|---|---|
| `in-use` | recorded, and its agent is not closed while `is_cwd`, or its task is not ended |
| `dirty` | `git status --porcelain -uall` shows anything (tracked changes beyond CR-at-eol noise, untracked files; ignored files do not count, their number is shown), except kitchen's own `settings.local.json` copy still identical to its source |
| `busy` | locked, or a merge / rebase / cherry-pick in progress |
| `merged` | not the above, and its HEAD is reachable from `origin/<default>` as just fetched; or `gh` finds a MERGED PR in this repo whose `headRefOid` equals the local HEAD |
| `unmerged` | clean, not merged: ahead count, upstream (`gone` / none), PR state (OPEN / CLOSED / none / unknown) |
| `unknown` | the merge check could not be made (fetch failed or timed out, no default branch) |
| `missing` | registered, the dir is gone (report only; no automatic `git worktree prune`, which acts on the whole repo, e.g. a disconnected drive) |

Flags: `owned` (recorded in the ledger, with task and cook) or `unowned`; `misplaced` (not
under `<repo>/.claude/worktrees/`); `age` (last commit date; created_at for owned ones).

**Network.** `list` is local by default (merge verdicts from local refs, marked `local`);
`--fetch` and `gc` fetch only `origin <default>` of repos that have candidates, no prune, with
`GIT_TERMINAL_PROMPT=0`, a timeout (20 s per git call, 10 s per `gh` call), and at most one
fetch per repo per run. `gh` missing or failing → PR state `unknown`, the reachability rule
still works.

**`gc --apply` removes only owned + `merged`** (never unowned, never `misplaced`). Right before
removing it re-reads the state and HEAD; any change → skip. Then `git worktree remove` (no
`--force`), then the branch with `git update-ref -d refs/heads/<b> <checked OID>`, skipped when
the branch is checked out elsewhere. Directory and branch results are reported separately.
Empty leftover directories are removed; other leftovers are reported. Each removal → ledger
event `worktree_removed` and `removed_at` on the row.

**`wt rm <path>`** removes one worktree on a human's or chef's word, for unowned ones the
weekly job lists: refused when `dirty`, `busy` or `in-use`. It removes the directory; the local
branch stays (its commits are safe) unless `--branch` is given and the HEAD is reachable from
`origin/<default>` or from another remote ref.

**Output:** one line per worktree `tenant  repo  name  branch  state  flags  detail`, leftovers,
then a summary. A shared lock (`.state/wt.lock`) keeps two `gc` runs (or `gc` and `wt add`)
apart.

### 7. Weekly cleanup (chef job)

```toml
[[job]]
id = "worktrees"
schedule = "0 10 * * 1"
prompt = "Run `kitchen wt gc --apply`. Report what was removed in one line. If any rows are unowned, misplaced, or owned but unmerged/unknown for over 14 days, put one question on the pass listing them (tenant, repo, path, branch, state, age, PR) with options: keep all / remove the merged-looking unowned ones (`kitchen wt rm`) / I'll go through them. Re-check each path's state right before acting."
```

### 8. Docs

- README: `repos`, `kitchen wt`, `done` output, the sous prompt line.
- `skills/kitchen-sous/SKILL.md` and the cook preamble as in §4.
- `AGENTS.md` here: worktrees of this repo go in `.claude/worktrees/<branch>`, not
  `C:\projects\herdr-kitchen-wt` (and `/.claude/worktrees/` in `.gitignore`).
- Live `kitchen.toml` after the author's OK: `repos` for acme (`acme-shop`,
  `acme-shop/code/web/sites/*`) and market (`market/marketplace-drupal`, `-nodejs`, `-webapp`, listed one
  by one), and the chef job.

## Left to the builder

- Module layout (suggested: `src/worktrees.rs` for discovery and states, `src/commands/wt.rs`),
  a runner seam for `git`/`gh` (real temp git repos for git in tests, a fake for `gh`).
- Reusing the caller/tenant resolution of `jobs list` / `jobs verify` for the scope rules.

## Calls made by Claude (check these)

- Cooks make worktrees through `kitchen wt add` (exact ownership) instead of following a naming
  convention that kitchen later guesses from.
- `done` removes nothing; `gc` removes owned, merged, unused worktrees only.
- Untracked files count as dirty, except kitchen's unchanged settings copy; ignored files do
  not (changed after implementation, below).
- A CLOSED PR never counts as merged.
- The weekly job is a chef prompt (chef jobs cannot run commands).
- Unowned and misplaced worktrees are only reported; removing them takes `wt rm` on a human's or
  chef's word.

## Review (Codex, 2026-12-05) → where it went

1 stale PR by name → §6 `merged` needs `headRefOid` = HEAD. 2 removal under a live cook → §5,
`in-use`. 3 slug matching → §2/§3 ownership in the ledger. 4 ignored files → `dirty` uses
`--ignored`. 5 stale refs → `unknown`, fetch per run. 6 repo-wide prune → `missing` report only.
7 races → re-check, `update-ref` with OID, lock. 8 sous scope → §6 "Who". 9 double
classification, misplaced removal → index first, owned only. 10 repo detection → §1. 11 fetch in
`done` → §5 no network, §6 targeted fetch with timeouts. 12 sous never sees kept worktrees → §5
prompt line. 13 adopt and `--worktree` rule → §1, §4. 14 not ignored → §3 `info/exclude`. 15
example config → §1 shows the line only.

## Changes after implementation (2026-12-05)

- **Ignored files do not make a worktree dirty** (was: `--ignored`). Real code worktrees carry
  composer/npm output (`docroot/core/`, `contrib/`, `vendor/`), so the original rule kept every
  one forever. The ignored count is shown instead. Cost: a hand-made ignored file (`.env`,
  `settings.local.php`) in a merged, owned worktree goes with it.
- **Line-ending noise is not dirty** (2026-12-07): tracked changes count only when
  `git diff HEAD --ignore-cr-at-eol` sees them. marketplace-drupal's `e2e/*` show modified in
  every checkout (committed CRLF, later `eol=lf`), so `wt rm` refused a merged worktree. Removal
  re-checks right before `git worktree remove --force`, which git needs for such files.
- **No `main`/`master` guess:** without `origin/HEAD` the state is `unknown` with the hint
  `git remote set-head origin -a`.
- **Ownership is checked, not assumed:** the ledger row counts only while the worktree is in the
  same repo and on the recorded branch. A re-hired cook on the same task takes the row over
  (agent, `is_cwd`).
- **Removal guards:** a worktree holding another registered worktree is skipped; kitchen's
  settings copy is dropped only when untracked and a plain file, and put back if git refuses;
  `wt rm` refuses a detached HEAD that no ref holds.
- **Fetch** uses the explicit refspec `+refs/heads/<d>:refs/remotes/origin/<d>` and
  `--no-prune`; `list` without `--fetch` makes no `gh` calls.
- **`wt add` and `wt rm`** also refuse a repo listed in two tenants.

Final review (Codex) items left open: the main checkout is not counted in the "branch checked
out elsewhere" check; `adopt` may pick the wrong tenant for a repo placed under another tenant's
root; leftovers are indexed per tenant; `gh` runs without `--repo`; paths are lowercased
(Windows only); a failure right after `git worktree add` leaves an unrecorded folder; `wt add`
checks the task before taking the lock; `wt rm` records its reason as `merged`; `done` does not
show each worktree's clean/dirty state.
