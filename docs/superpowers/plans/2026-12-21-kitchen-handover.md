# Kitchen handover Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A repo a Linux user's coding agent can install from (guided setup in the user's language, the author's defaults), holding no personal data, with a v0.3.0 Linux binary on GitHub.

**Architecture:** Two small code fixes (path case on Linux, unknown top-level config keys), config templates proven by a test, two docs for people and agents (`SETUP.md`, `docs/GETTING-STARTED.md`), a tree-wide anonymization checked by a scan script, an authenticated release download, then a tagged release.

**Tech Stack:** Rust (serde/toml), POSIX sh, GitHub Actions, `gh`.

**Spec:** `docs/superpowers/specs/2026-12-21-kitchen-handover-design.md`

## Global Constraints

- Docs and code comments in English; the setup's questions in the user's language.
- No personal data in the final tree: old tenant ids, task ids, project, client and people names, hosts, the author's paths, captured session ids, private artifact links. Kept on purpose: the workspace label `orcha`, the repo owner in `scripts/fetch-or-build.*`, Russian in `src/lang.rs` and its tests, one Russian dialog fixture.
- The cast: main YouTrack tenant → `acme` (prefix `ACME`, docs repo `acme-docs`, code `acme-shop`, sites `acme-shop/sites/*`); ClickUp tenant → `nova` (`NOV`); second YouTrack tenant with three code repos → `market` (`MRK`); small tenants → `bot-a`, `bot-b`, `bot-c`, `lab`, `harbor` (`HRB`), `atlas`, `beacon`; groups → `Work`, `Clients`, `Personal`; paths → `~/projects/<x>` (Windows examples `C:\projects\<x>`), home `~/kitchen-home`; task ids keep their shape (`ACME-1204 login-rate-limit`).
- Defaults offered by the setup: language = user's (`ru`/`en`, else `en`); chef/sous strongest Claude model, effort medium; cooks next tier, effort medium; `autonomy = "command"`; per tenant `max_cooks = 2`, `daily_budget_usd = 50` written explicitly; the five step templates `bugfix`, `feature`, `config`, `research`, `umbrella`.
- Release version `0.3.0` (tag `v0.3.0`), only `x86_64` Linux among Linux targets.
- Never touch the author's live Herdr session or the live kitchen home from tests or dev builds (AGENTS.md).
- Every commit: `cargo test` and `cargo clippy --all-targets -- -D warnings` green.

## Review Focus

- A tenant root or repo whose path has capitals on Linux: `wt add` must work in the real directory (Task 1 test `repo_dir_keeps_the_path_case`).
- A typo'd top-level table in `kitchen.toml` (`[[tenants]]`, `[default]`): load must fail naming the key, not load zero tenants (Task 2 test).
- The shipped templates drifting from the parser (a renamed field, a step key): the example config and both step-template files must load (Task 3 test).
- A user without `gh` or with a public repo: `fetch-or-build.sh` must still download by URL, and with neither, build (Task 4 manual checks).
- Old names surviving in a file path, a fixture or a canvas mock: the final scan over contents and paths is zero (Task 9).

---

### Task 1: Keep the path's case on case-sensitive systems

**Files:**
- Modify: `src/config.rs:337-340` (`normalize`)
- Modify: `src/worktrees/repos.rs:9-10` (doc comment)
- Test: `src/worktrees/repos.rs` (tests module; create one if absent)

**Interfaces:**
- Produces: `config::normalize(p: &Path) -> String` lowercases only where the file system is case-insensitive by default (`cfg!(windows) || cfg!(target_os = "macos")`); elsewhere slashes and trailing slash only. `Repo::top` then holds a usable path on Linux.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn repo_dir_keeps_the_path_case() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("MyRepo");
    std::fs::create_dir(&dir).unwrap();
    git(&dir, &["init", "-q"], None).unwrap();
    let r = repo_at(&dir).expect("a repo");
    assert!(r.dir().is_dir(), "{} must exist", r.dir().display());
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn normalize_keeps_case_on_linux() {
    assert_eq!(crate::config::normalize(std::path::Path::new("/home/u/Projects/Shop/")), "/home/u/Projects/Shop");
}
```

- [ ] **Step 2: Run on Linux (WSL or CI) to see them fail**

Run: `cargo test repo_dir_keeps_the_path_case normalize_keeps_case_on_linux` in WSL.
Expected: FAIL (`/tmp/.../myrepo must exist`; `"/home/u/projects/shop"`). On Windows both pass already; the CI ubuntu job is the gate.

- [ ] **Step 3: Implement** the `cfg!` branch in `normalize`; update the doc comments of `normalize` and `Repo` ("lower case where the file system ignores case").

- [ ] **Step 4: Run the whole suite** (`cargo test`, `cargo clippy --all-targets -- -D warnings`) on Windows and in WSL. Expected: PASS.

- [ ] **Step 5: Commit** `fix(worktrees): keep a repo path's case on case-sensitive systems`

### Task 2: Refuse unknown top-level keys in `kitchen.toml`

**Files:**
- Modify: `src/config.rs:260-266` (`FileConfig`)
- Test: `src/config.rs` tests module

**Interfaces:**
- Produces: `config::load` errors on any unknown top-level key; the message names the key.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn an_unknown_top_level_table_is_refused() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("kitchen.toml"), "[[tenants]]\nid = \"a\"\nworkspace = \"a\"\nroot = \"/tmp/a\"\n").unwrap();
    let err = load(home.path()).unwrap_err();
    assert!(format!("{err:#}").contains("tenants"), "{err:#}");
}
```

Also check the chef-jobs table (`[[job]]` or whatever `kitchen.toml` uses for chef jobs, see `inspector/config.rs` `parse_jobs`): if it is read from the same file by another parser, add that key to `FileConfig` as an ignored field (`#[serde(default, rename = "...")] _jobs: Option<toml::Value>`) so it stays valid. A test loads a config with a chef job and passes.

- [ ] **Step 2: Run it**: `cargo test an_unknown_top_level_table_is_refused` → FAIL (loads).
- [ ] **Step 3: Implement** `#[serde(deny_unknown_fields)]` on `FileConfig` plus any key found in Step 1.
- [ ] **Step 4: Run** `cargo test` (all config, inspector and cli tests) → PASS.
- [ ] **Step 5: Commit** `fix(config): refuse unknown top-level keys in kitchen.toml`

### Task 3: Config templates the setup fills in

**Files:**
- Create: `templates/kitchen.example.toml`, `templates/step-templates.en.toml`, `templates/step-templates.ru.toml`, `templates/portfolio.md`
- Test: `src/config.rs` tests module

**Interfaces:**
- Produces: `templates/kitchen.example.toml`: `[defaults]` with every `Defaults` field (set or commented), `language = "en"`, `autonomy = "command"`, `agent_cmd`/`cook_cmd` with placeholder model ids (`<chef-model>`, `<cook-model>`) and `--effort medium`; two example tenants of the cast (`acme` with tracker and repos, `lab` minimal) with `max_cooks = 2`, `daily_budget_usd = 50`; every `Tenant` field present or commented. `step-templates.*.toml`: `[defaults.step_templates.<name>]` tables for the five templates (steps from the spec; "log time if you track it", "check monitoring and alerts" instead of the author's routine), appended by the setup after `[defaults]`. `portfolio.md`: headings the chef keeps (read `skills/kitchen-chef/SKILL.md` for what it expects).

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn shipped_templates_load() {
    for steps in ["step-templates.en.toml", "step-templates.ru.toml"] {
        let base = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/templates/kitchen.example.toml")).unwrap();
        let extra = std::fs::read_to_string(format!("{}/templates/{steps}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("kitchen.toml"), format!("{base}\n{extra}")).unwrap();
        let cfg = load(home.path()).unwrap_or_else(|e| panic!("{steps}: {e:#}"));
        assert_eq!(cfg.tenants.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["acme", "lab"]);
        assert!(cfg.tenants.iter().all(|t| t.max_cooks == 2 && t.daily_budget_usd == 50.0));
        let names: Vec<_> = cfg.defaults.step_templates.keys().cloned().collect();
        for n in ["bugfix", "feature", "config", "research", "umbrella"] { assert!(names.iter().any(|k| k == n), "{steps}: {n}"); }
    }
}
```

(Adjust field paths to the real `Config`/`Defaults` names; the example's tenant roots must not need to exist for `load`.)

- [ ] **Step 2: Run** → FAIL (files missing).
- [ ] **Step 3: Write the four files.** The step-template tables must sit where TOML puts them under `[defaults]` even when appended after tenants (use full dotted headers `[defaults.step_templates.bugfix]`).
- [ ] **Step 4: Run** `cargo test shipped_templates_load` → PASS; full suite green.
- [ ] **Step 5: Commit** `feat(setup): config, step-template and portfolio templates for a new home`

### Task 4: Download a private repo's release through `gh`

**Files:**
- Modify: `scripts/fetch-or-build.sh` (after `asset=`; before the URL download)
- Modify: `scripts/fetch-or-build.ps1` (same order, for parity)

**Interfaces:**
- Consumes: `$repo`, `$version`, `$asset`, `$tmp` already in the script.
- Produces: order of attempts: `gh release download "v$version" -R "$repo" -p "$asset" -p "$asset.sha256" -D "$tmp"` when `gh auth status` succeeds; else the URL; else build. The sha256 check runs on whichever download succeeded.

- [ ] **Step 1: Implement** a `fetch_assets` function (gh first, URL second) that leaves `$tmp/$asset` and `$tmp/$asset.sha256` (rename to the names the rest of the script reads).
- [ ] **Step 2: Check by hand** in WSL against v0.2.0 (temporarily `version=0.2.0` via an env override `KITCHEN_FETCH_VERSION`, kept as a documented override): (a) `gh` logged in → "installed prebuilt" and no `cargo`; (b) `PATH` without `gh` → URL path (fails on the private repo, falls back to build: expected "building from source"); (c) `sh -n scripts/fetch-or-build.sh` clean. In PowerShell: the same (a) on Windows.
- [ ] **Step 3: Commit** `feat(build): fetch the release through gh when the repo needs auth`

### Task 5: Anonymize the user-facing layer

**Files:** `README.md`, `AGENTS.md` (status log), `CLAUDE.md`, `herdr-plugin.toml`, `skills/*/SKILL.md`, `templates/*.md`, `templates/kitchen-subtasks.example.sh`, `docs/examples/checks.toml`, `scripts/*`, `.claude/skills/retro/SKILL.md`, `docs/design/README.md`

**Interfaces:**
- Produces: `<scratchpad>/anon/scan.sh <paths…>` (not committed): greps contents and file paths for the pattern list `<scratchpad>/anon/patterns.txt`; exit 1 with hits listed. Used by Tasks 5–9.

- [ ] **Step 1: Build the pattern list.** Seed: the live tenant ids, their task prefixes and badges, repo and product names, client names, the author's drive paths and user folder, private artifact links, the author's group names (kept in the scratch scan script, not here). Extend it by reading `docs/history/2026-11-origin-and-decisions.md`, the live `kitchen.toml` (read only) and `git log --format=%s` for more tenant, client, host and people names; review `rg -o '\b[A-Z]{2,5}-[0-9]{2,5}\b'` hits for real task ids. Exclusions: `src/lang.rs`, `scripts/fetch-or-build.*` for `Cosolom`.
- [ ] **Step 2: Replace** by the cast in the files above. `AGENTS.md`: "Found live: …" keeps the finding, loses the tenant; the live-install lines (the author's home path) become "the author's kitchen home". `docs/design/README.md` and the first spec: drop the artifact link, the canvas files stay. `.claude/skills/retro`: keep if generic after cleaning, else delete.
- [ ] **Step 3: Run** `scan.sh` on the touched files → no hits; `cargo test` (skills are `include_str!`ed) → PASS.
- [ ] **Step 4: Commit** `docs: anonymize README, AGENTS, skills, templates, examples, scripts`

### Task 6: Anonymize specs and plans

**Files:** `docs/superpowers/specs/*.md`, `docs/superpowers/plans/*.md`

- [ ] **Step 1: Replace** by the cast; live-config snippets become the cast's; quoted Russian (author's messages, sample answers) becomes English.
- [ ] **Step 2: Run** `scan.sh docs/superpowers` → no hits; `rg '\p{Cyrillic}' docs/superpowers` → none.
- [ ] **Step 3: Commit** `docs: anonymize specs and plans`

### Task 7: Anonymize acceptance logs and the history

**Files:** `docs/acceptance/*.md`, `docs/history/2026-11-origin-and-decisions.md`

- [ ] **Step 1: Rewrite the history** in the third person ("the author"), keeping every decision and its reason, dropping the author's projects, clients, private context and the cost-source details that name the author's own scripts (keep that the cost comes from the pane's `tokens.cost`). Acceptance logs: the cast, captured session ids replaced by `<session>`.
- [ ] **Step 2: Run** `scan.sh docs/acceptance docs/history` → no hits; no Cyrillic.
- [ ] **Step 3: Commit** `docs: anonymize acceptance logs and the history`

### Task 8: Anonymize the design canvas

**Files:** `docs/design/canvas/*.dc.html`

- [ ] **Step 1: Replace** mock data with the cast, in English (chat turns, answers, step titles, paths). Keep layouts; open two canvases in a browser to see they still render (no broken JS strings).
- [ ] **Step 2: Run** `scan.sh docs/design` → no hits; no Cyrillic.
- [ ] **Step 3: Commit** `docs(design): anonymize the canvas mock data`

### Task 9: Anonymize code comments, tests and fixtures; final scan

**Files:** `src/**/*.rs`, `tests/*.rs`, `tests/fixtures/*`

- [ ] **Step 1: Replace** in comments, test names and test data. Keep each test's condition:
  - the badge-collision test (`src/tui/model.rs` ~1020): `tenant("acme"), tenant("acm"), tenant("a-c-m")`, the first keeps `ACM`; the default-badge table uses cast ids with their computed badges (recompute, do not guess);
  - dialog fixtures: tabs stay distinct, wraps and footer case unchanged; one fixture keeps Russian text (note why in its test);
  - `docs/examples/checks.toml`'s test (`src/inspector/config.rs` ~342): same job kinds, keys and command parts under cast names.
  Rename fixture files whose names carry old names (and their `include_str!`).
- [ ] **Step 2: Run** `cargo test`, `cargo clippy --all-targets -- -D warnings` → PASS.
- [ ] **Step 3: Final scan** over the whole tree: `git ls-files | xargs scan.sh` and the file-path check → zero hits. `rg -l '\p{Cyrillic}'` → only `src/lang.rs`, its tests and the kept fixture.
- [ ] **Step 4: Commit** `chore: anonymize code comments, tests and fixtures`

### Task 10: `SETUP.md` and the AGENTS.md fork

**Files:**
- Create: `SETUP.md`
- Modify: `AGENTS.md` (top), `README.md` (top: "Install with an agent: give it this repo and say *set up kitchen*; it follows `SETUP.md`")

- [ ] **Step 1: Write `SETUP.md`** as instructions to an agent, steps 0–10 of the spec's Part 3 exactly (checks, absolute paths, explicit values, `claude --model <id> -p ok`, `install --yes --ref v0.3.0`, `kitchen state-dir` before the ledger, what `install-skills` writes and the exclude via `git rev-parse --git-path info/exclude`, `ensure --wait 60`, the cost check, the hand-over summary). The "How to ask" rules at the top; "Run again" section (idempotent, effective autonomy, reopen the board).
- [ ] **Step 2: Add the fork** as the first lines of `AGENTS.md`: "Asked to install or set up kitchen for a user? Follow `SETUP.md`. The rest of this file is for developing kitchen."
- [ ] **Step 3: Dry run** in a throwaway home on Windows and in WSL: follow `SETUP.md` up to step 8's file writes with `KITCHEN_HOME=<scratch>`, the dev binary, no `plugin install/link`, no `ensure`; `kitchen status` shows the answered tenants and limits. Note every place the text was unclear and fix it.
- [ ] **Step 4: Commit** `docs: SETUP.md, a guided setup any coding agent can follow`

### Task 11: `docs/GETTING-STARTED.md`

**Files:**
- Create: `docs/GETTING-STARTED.md`
- Modify: `README.md` (link at the top)

- [ ] **Step 1: Write it** per the spec's Part 4: roles, a first day, the board's tabs and keys that matter, the human's CLI commands, where state lives, updating (`herdr plugin update herdr-kitchen`, or pull + rebuild; then `install-skills`, the `PATH` link, `kitchen shutdown` + `ensure`), known gaps (Linux: `alt+v` and double-click copy need Windows PowerShell, use `y`; budgets need the pane's cost; agents are Claude Code only).
- [ ] **Step 2: Check** every command and key named exists (`kitchen --help`, README key table).
- [ ] **Step 3: Commit** `docs: getting started with kitchen`

### Task 12: Release v0.3.0

**Files:** `Cargo.toml`, `Cargo.lock` (`kitchen` entry), `herdr-plugin.toml` (`version`)

- [ ] **Step 1: Bump** to `0.3.0` in all three; `cargo build` updates the lock; `cargo test` green.
- [ ] **Step 2: Commit** `release: 0.3.0`, push `main`, wait for CI green on all three OS.
- [ ] **Step 3: Tag** `v0.3.0`, push the tag; wait for `release` to publish six assets (`gh release view v0.3.0`).
- [ ] **Step 4: Verify** in WSL from a clean clone: `sh scripts/fetch-or-build.sh` prints "installed prebuilt kitchen-0.3.0-x86_64-unknown-linux-gnu"; `target/release/kitchen --version` → `0.3.0`.
- [ ] **Step 5: Tell the author** what to send the new user: the repo URL, collaborator access while private, "give the URL to your agent and say *set up kitchen*", and the note that agents are Claude Code until the any-agent project lands. The history squash before going public stays the author's step.
