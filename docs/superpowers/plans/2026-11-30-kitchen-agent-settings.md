# Agent settings out of the box — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** every agent kitchen launches gets kitchen's agent settings (default
`outputStyle = "Concise"`) through `--settings <file>`, filling only the top-level keys the
settings sources it loads left unset.

**Architecture:** `Config` gains `agent_settings` (defaults + per-tenant overlay) and the Claude
config dir. A new `commands/agent_settings.rs` turns a launch argv and the agent's directory into
the command line to type: it drops taken keys, writes `<state>/agent-settings/<hash>.json` and
appends the flag. The four launch sites call it before they open a tab or touch the ledger.
`shell_quote` learns PowerShell's typographic quotes.

**Tech Stack:** Rust, serde_json, toml 0.8, `FakeHerdr` + in-memory ledger tests.

**Spec:** `docs/superpowers/specs/2026-11-30-kitchen-agent-settings-design.md` (reviewed by
Codex 2026-11-30; findings folded in).

## Global Constraints

- Default when `agent_settings` is absent from `[defaults]` (or there is no `[defaults]`):
  `{ outputStyle = "Concise" }`. `[defaults] agent_settings = {}` → off. Tenant non-empty table
  → laid over the defaults key by key; tenant `{}` → off for that tenant. Chef: defaults.
- Taken keys: top-level keys of the active sources: `user` = `<claude dir>/settings.json`
  (`CLAUDE_CONFIG_DIR`, else `~/.claude`), `project` = `<dir>/.claude/settings.json`, `local` =
  `<dir>/.claude/settings.local.json`; `--setting-sources a,b` (or `=a,b`) in the argv limits
  them. Unreadable / non-object files take nothing.
- `<dir>`: home (chef), tenant root (sous), the cwd `prepare` returns (cook), the pane's `cwd`
  from the snapshot else tenant root / home (wake).
- File: `<abs state>/agent-settings/<16 hex of a hash of the JSON>.json`, written via a temp
  file + rename when absent. Flag: ` --settings <shell_quote(path)>` appended to `argv.join(" ")`.
- An argv that already has `--settings` or `--settings=…` → returned unchanged.
- Prepare the line before `tab_create` / ledger writes.
- Code comments and docs in English. `cargo test` and `cargo clippy --all-targets` clean.
- Lab only in `kitchen-lab`, throwaway `KITCHEN_HOME` **and** `KITCHEN_STATE_DIR`, inherited
  `HERDR_*` pane env removed. Never a dev build against `C:\Users\you\kitchen-home`.

## Review Focus

1. A state path with a space or `’` typed into PowerShell: `shell_quote` keeps it whole.
2. Invalid JSON in a project or user settings file: ignored, the launch goes on.
3. The lean cook profile (`--settings X`, `--setting-sources project,local`): command unchanged.
4. `agent_settings = {}`: the typed command is byte-for-byte what it was before.
5. A failure writing the settings file: no tab opened, no agent left in `starting`/`unknown`.

---

### Task 1: Config — `agent_settings` and the Claude dir

**Files:** `src/config.rs`; struct literals in `src/commands/mod.rs` (Kit), `src/gates.rs`,
`src/ledger/mod.rs`.

**Interfaces — produces:**
- `Defaults.agent_settings: toml::Table` (no field attribute; the struct's `#[serde(default)]`
  fills it from `Defaults::default()`)
- `Tenant.agent_settings: Option<toml::Table>` (`#[serde(default)]`)
- `Config.claude_dir: Option<PathBuf>` (`load` sets it; test configs `None`)
- `Config::agent_settings(&self, tenant: Option<&Tenant>) -> serde_json::Map<String, serde_json::Value>`

- [ ] **Step 1: Failing tests** in `config::tests`:
  - `agent_settings_default_to_concise`: `""`, `"[defaults]\nagent_cmd = [\"claude\"]\n"` →
    `{"outputStyle":"Concise"}` both.
  - `empty_agent_settings_turn_it_off`: `[defaults]\nagent_settings = {}` → empty.
  - `a_tenant_lays_its_agent_settings_over_the_defaults`: defaults `{ outputStyle = "Concise",
    a = 1 }`, tenant `{ outputStyle = "Explanatory" }` → tenant
    `{"outputStyle":"Explanatory","a":1}`, `None` → defaults; a tenant with `{}` → empty.
- [ ] **Step 2:** `cargo test --lib config::tests` — Expected: compile FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `cargo test` — Expected: pass.
- [ ] **Step 5: Commit** `feat(config): agent_settings, Concise by default`.

### Task 2: `with_settings` and the quoting fix

**Files:** create `src/commands/agent_settings.rs` (+ `mod` line); modify `shell_quote` in
`src/commands/mod.rs`.

**Interfaces — produces:**
`pub(crate) fn with_settings(ctx: &Ctx, argv: &[String], tenant: Option<&Tenant>, dir: &Path) -> anyhow::Result<String>`

- [ ] **Step 1: Failing tests** (Kit):
  - `the_chef_gets_concise_by_default`: `with_settings(ctx, ["claude"], None, home)` ==
    `claude --settings <shell_quote(abs path)>`; the path is under `state/agent-settings`, ends
    `.json`, parses to `{"outputStyle":"Concise"}`; a second call returns the same line.
  - `a_key_a_source_sets_is_left_to_it`: dir `.claude/settings.local.json` `{"outputStyle":"E"}`
    → `"claude"`; same with `.claude/settings.json`; same with `k.cfg.claude_dir` holding it.
  - `setting_sources_limit_the_taken_keys`: user file sets `outputStyle`, argv
    `["claude","--setting-sources","project,local"]` → the flag is added; with `=project,local`
    too.
  - `invalid_settings_files_take_no_keys`: local file `not json` → flag added.
  - `an_own_settings_flag_leaves_the_command`: `["claude","--settings","lean.json"]` and
    `--settings=x` → unchanged.
  - `agent_settings_off_adds_nothing`: defaults table empty → `"claude"`, no directory created.
  - `different_settings_get_different_files`: chef vs tenant `{ outputStyle = "E" }` → two paths.
  - `shell_quote_doubles_typographic_quotes` (Windows only, `cfg!(windows)` guard):
    `shell_quote("it’s")` == `'it’’s'`.
- [ ] **Step 2:** `cargo test --lib agent_settings` — Expected: compile FAIL.
- [ ] **Step 3: Implement** (`std::hash::DefaultHasher` over the JSON text; `std::path::absolute`).
- [ ] **Step 4:** `cargo test` — Expected: pass.
- [ ] **Step 5: Commit** `feat: with_settings puts kitchen's agent settings on a launch line`.

### Task 3: Every launch path uses it

**Files:** `src/commands/setup.rs` (`start_sous_within`, `start_chef_with`),
`src/commands/spawn.rs` (`launch`: build the line between `prepare` and `tab_create`),
`src/commands/agent.rs` (`claude_cmd(ctx, a) -> anyhow::Result<String>` with the pane cwd).

- [ ] **Step 1: Failing tests** (extend existing):
  - `start_sous_opens_tab_launches_skill_and_registers`: line has `--settings` and ends
    `"/kitchen-sous"`.
  - `start_chef_opens_orcha_tab_installs_skills_and_registers`: `--settings`, ends
    `"/kitchen-chef"`; `writing_to_the_chef_starts_it…`: ends `'/kitchen-chef raise the sous for t'`
    with `--settings` before it.
  - `start_chef_resumes_an_asleep_chef_in_its_own_pane`: `--settings` and `--resume s-chef`.
  - `wake_resumes_an_asleep_agent_in_its_pane_with_its_session`: `--settings`, `--resume s-1`.
  - spawn: `claude --model haiku 'Read ` → `claude --settings '…' --model haiku 'Read `;
    `claude-t 'Read ` → `claude-t --settings '…' 'Read `; `claude --settings lean.json 'Read `
    unchanged; adopt `claude --resume 's-1' 'Read ` → with `--settings` before `--resume`.
  - new `a_cook_in_a_worktree_with_its_own_style_gets_no_flag`: the worktree's
    `.claude/settings.local.json` sets `outputStyle` → no `--settings` (uses the real cwd).
  - new `a_settings_failure_opens_no_tab_and_leaves_no_cook`: `state/agent-settings` is a file
    → spawn errors, `tab_create` count 0, no live cook; start_sous errors with no tab.
- [ ] **Step 2:** `cargo test --lib` — Expected: those FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `cargo test`, `cargo clippy --all-targets` — Expected: pass, clean.
- [ ] **Step 5: Commit** `feat: every kitchen agent starts with the agent settings`.

### Task 4: Docs and the lab check

**Files:** `README.md` (config snippet line, an "Agent settings" section: default, gaps by
top-level key and active sources, per tenant, `{}` off, own `--settings` left alone with the
lean-profile tip, next launch / board restart, Claude Code ≥ 2.1.237), `AGENTS.md` (status),
`docs/superpowers/specs/2026-11-20-kitchen-design.md` (config example line); create
`docs/acceptance/2026-11-30-agent-settings-lab.md`.

- [ ] **Step 1:** `cargo build`; lab env (throwaway `KITCHEN_HOME`, `KITCHEN_STATE_DIR`,
  `HERDR_SESSION=kitchen-lab`, `HERDR_*` pane vars removed); start the lab server; run the dev
  `kitchen start-chef` and `start-sous --tenant lab`. Expected: lines carry `--settings`,
  `/output-style` in the chef pane shows Concise. A tenant root with its own `outputStyle` →
  its sous line has no flag. Restart the lab server; note the restored chef's style.
- [ ] **Step 2:** acceptance log, docs; stop the lab server.
- [ ] **Step 3: Commit** `docs: agent settings; lab run`; push.
