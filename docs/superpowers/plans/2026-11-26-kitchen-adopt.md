# Adopting an existing thread as a cook: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The chef assigns a task together with an existing Claude session and a cook name. The
sous hires that cook with `kitchen spawn --resume`, which continues the old conversation in a
kitchen tab.

**Architecture:**
- The session id, cook name and cwd ride on the `assignments` row (schema v5).
- A small `adopt` module does the shared checks:
  - the cwd read from the transcript;
  - the tenant derived from that cwd;
  - no live agent or Herdr pane already holds the session.
- `assign` and `spawn` call these checks.
- `spawn --resume` reuses the existing reservation and launch path. Only the start command
  differs (`--resume <id>`), and the brief is sent as a prompt after the agent is ready.

**Tech Stack:** Rust, rusqlite, clap, the `HerdrApi` trait (`FakeHerdr` in tests).

**Spec:** `docs/superpowers/specs/2026-11-26-kitchen-adopt-design.md`

## Global Constraints

- **Chain of command:**
  - `assign` stays `require_human_or_chef`;
  - `spawn --resume` goes through the same sous gate as `spawn` (`--force` is the only human
    override, as today);
  - the chef never runs `spawn`.
- **What the sous passes:** never a session id. Session, name and cwd come only from the
  assignment row.
- **Cook name:** the same rule as `spawn --name`, i.e. `safe_token`. One lowercase word is the
  skill's convention.
- **Refusals:** exit code `spawn::DENIED` (4) for gate refusals, a plain error for bad input.
- **Live home:** never run a dev build against `C:\Users\you\kitchen-home` (it would migrate the live ledger
  to v5). Lab only: `HERDR_SESSION=kitchen-lab`.
- **Language:** code comments and docs in English.
- **UI:** no TUI changes.

## Review Focus

1. **An assigned session left open in a Herdr pane.** `spawn --resume` must refuse right before
   launch, not only at assign time. Test: `spawn_resume_refuses_when_the_session_is_open_in_a_pane`
   (Task 4).
2. **The same task assigned twice, first plain and then with a session (or the reverse).** A plain
   `spawn` must not consume the session-carrying row, and `--resume` must not consume a plain row.
   Tests: `plain_spawn_refuses_a_session_assignment` and `resume_without_a_session_assignment_is_refused`
   (Task 4).
3. **A session cwd in a worktree outside the tenant root** (`C:\projects\x-wt\branch`). It is accepted
   when its git common dir is the root's; any other cwd is refused. Test:
   `tenant_from_a_worktree_of_the_root` (Task 2).
4. **A transcript whose first lines have no `cwd`** (a summary record first). Read the first record
   that has one. Test: `session_cwd_skips_records_without_cwd` (Task 2).
5. **Autonomy `plan` / `auto`.** A session assignment must still be the one consumed, and nothing
   else is required. Test: `resume_works_in_plan_mode_with_the_session_assignment` (Task 4).

---

### Task 1: Ledger v5: session assignments and a token baseline

**Files:**
- Create: `src/ledger/schema_v5.sql` (empty or comment only; the columns are added in code)
- Modify:
  - `src/ledger/migrate.rs` (`SCHEMA_VERSION = 5`, `v4_to_v5`);
  - `src/ledger/schema.sql` (fresh files get the three columns);
  - `src/ledger/mod.rs` (assignments section, spend section).
- Test: `src/ledger/mod.rs` tests, `src/ledger/migrate.rs` tests

**Interfaces:**
- Produces:
  - `pub struct SessionAssignment { pub id: i64, pub tenant: String, pub task_id: String, pub session_id: String, pub cook_name: String, pub cwd: PathBuf }`
  - `Ledger::add_session_assignment(&self, tenant: &str, task_id: &str, session_id: &str, cook_name: &str, cwd: &Path) -> anyhow::Result<()>`.
    The source is `human`.
  - `Ledger::session_assignment(&self, tenant: &str, task_id: &str) -> anyhow::Result<Option<SessionAssignment>>`.
    Returns the oldest unconsumed row with a session.
  - `Ledger::reserve_assignment_id(&self, id: i64, agent_id: i64) -> anyhow::Result<bool>`.
    Consumes that exact row if it is still unconsumed.
  - `Ledger::live_agent_by_session(&self, session_id: &str) -> anyhow::Result<Option<Agent>>`
  - `Ledger::set_spend_baseline(&self, agent_id: i64, day: &str, cost_start: f64, tokens_start: i64) -> anyhow::Result<()>`.
    Uses `INSERT OR REPLACE` into `spend_days`.
  - The existing `has_assignment` / `reserve_assignment` ignore rows with a session
    (`AND session_id IS NULL`).

- [ ] **Step 1: Failing tests**
  - `session_assignment_roundtrip`: add, read back all fields, reserve by id, then
    `session_assignment` returns `None`.
  - `plain_assignment_queries_ignore_session_rows`: only a session row exists, so
    `has_assignment("t","T-1","human")` is `false` and `reserve_assignment` returns `false`.
  - `live_agent_by_session_skips_closed_agents`.
  - `adopted_tokens_count_from_the_baseline`:
    - a cook created today;
    - `set_spend_baseline(id, day, 0.0, 50_000)`, then `set_usage(id, 52_000, ..)`;
    - expect `tokens_today == Some(2_000)`.
  - `migrates_v4_to_v5_adding_session_columns` (`migrate.rs`): open a v4 file, check the
    columns exist and `user_version` is 5.
- [ ] **Step 2: Run** `cargo test ledger::`. Expected: the new tests fail to compile or fail.
- [ ] **Step 3: Implement.**
  - `v4_to_v5` calls `add_column` for `assignments.session_id TEXT`, `assignments.cook_name TEXT`
    and `assignments.cwd TEXT`. Idempotent, like `v2_to_v3`.
  - `step` gains `v4_to_v5(conn)?`.
  - `schema.sql` declares the columns.
- [ ] **Step 4: Run** `cargo test ledger::`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(ledger): v5 session assignments and spend baseline setter`.

### Task 2: `adopt` module: transcript cwd, tenant, liveness

**Files:**
- Create: `src/commands/adopt.rs` (register in `src/commands/mod.rs`)
- Test: `src/commands/adopt.rs` tests

**Interfaces:**
- Consumes: `transcript::find`, `Config::tenant_for_dir`, `Ledger::live_agent_by_session`
  (Task 1), `HerdrApi::snapshot`.
- Produces:
  - `pub struct Session { pub id: String, pub transcript: PathBuf, pub cwd: PathBuf }`
  - `pub fn locate(ctx: &Ctx, session_id: &str) -> anyhow::Result<Session>`.
    Errors:
    - "no transcript for session <id> under <projects_dir>";
    - "transcript <path> has no cwd".
  - `pub fn session_cwd(transcript: &Path) -> Option<PathBuf>`.
    Returns the first JSONL record with a string `cwd`.
  - `pub fn tenant_of<'c>(cfg: &'c Config, cwd: &Path) -> anyhow::Result<&'c Tenant>`.
    Tries `tenant_for_dir(cwd)` first. Otherwise it runs
    `git -C <cwd> rev-parse --path-format=absolute --git-common-dir` and calls
    `tenant_for_dir(<that dir's parent>)`. Error: "session cwd <cwd> is not inside any tenant".
  - `pub fn ensure_free(ctx: &Ctx, session_id: &str) -> anyhow::Result<()>`. Errors:
    - "session <id> is already cook <name> (#<id>)";
    - "session <id> is open in Herdr pane <pane>; close it first". Covers any snapshot pane
      with `agent_session.kind == "id"` and `value == id`.

- [ ] **Step 1: Failing tests.** Fake transcripts go in `Kit`'s `projects_dir/<proj>/<id>.jsonl`.
  - `locate_reads_the_cwd`;
  - `locate_unknown_session_is_an_error`;
  - `session_cwd_skips_records_without_cwd`: first line `{"type":"summary"}`, second has `cwd`;
  - `tenant_from_root_subdir`;
  - `tenant_from_a_worktree_of_the_root`:
    - `git init` the tenant root and make one commit;
    - `git worktree add <tempdir>/elsewhere-wt`;
    - `tenant_of` returns `t`;
  - `cwd_outside_every_tenant_is_refused`;
  - `ensure_free_refuses_a_live_agent_session` (a cook with `set_session`);
  - `ensure_free_refuses_a_pane_with_the_session`. Fake pane with `agent_session` set; add
    `FakeHerdr::set_session(pane, kind, value)` if missing.
- [ ] **Step 2: Run** `cargo test commands::adopt`. Expected: FAIL.
- [ ] **Step 3: Implement** as specified in Interfaces.
- [ ] **Step 4: Run** `cargo test commands::adopt`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: adopt checks (session cwd, tenant, liveness)`.

### Task 3: `kitchen assign --session --name`

**Files:**
- Modify:
  - `src/commands/assign.rs`;
  - `src/main.rs` (`Cmd::Assign`: `tenant: Option<String>`, `session: Option<String>`,
    `name: Option<String>` with `requires = "session"`; `session` `requires = "name"`).
- Test: `src/commands/assign.rs` tests

**Interfaces:**
- Consumes: Task 1 `add_session_assignment`; Task 2 `locate`, `tenant_of`, `ensure_free`.
- Produces:
  - `pub struct AssignArgs<'a> { pub tenant: Option<&'a str>, pub task: &'a str, pub note: Option<&'a str>, pub session: Option<&'a str>, pub name: Option<&'a str> }`
  - `pub fn assign(ctx: &Ctx, a: &AssignArgs) -> anyhow::Result<String>`. This replaces the
    old signature; update the callers in `main.rs` and in the TUI's `A` action (grep for
    `assign::assign`).
  - Without `--session`, `--tenant` is required ("pass --tenant").

- [ ] **Step 1: Failing tests**
  - `assign_with_session_stores_it_and_tells_the_sous`:
    - the row has the session, name and cwd;
    - the sous prompt contains `existing thread`, the session id, the name and
      `kitchen spawn --tenant t --task T-9`;
    - the output contains `close the old thread`.
  - `assign_with_session_infers_the_tenant` (`tenant: None`).
  - `assign_with_session_refuses_a_tenant_mismatch` (a second tenant `u` in the config).
  - `assign_with_session_refuses_an_open_session`.
  - `assign_with_a_bad_cook_name_is_refused` (`"Big Name"`).
  - `assign_without_session_needs_a_tenant`.
- [ ] **Step 2: Run** `cargo test commands::assign`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - The `assigned` event gains `session` and `name`.
  - The sous message (exact text):
    `The human assigned {task} to you as an existing thread: session {session}, cook name {name}. Do not fetch the task or write a full brief. Optionally write a short brief (constraints, Knowledge entry points), then run \`kitchen spawn --tenant {t} --task {task} --title "..." --resume [--prompt-file <brief>]\`.`
  - The note is appended as today.
  - The output appends `; close the old thread before the sous hires`.
- [ ] **Step 4: Run** `cargo test commands::assign` and `cargo test`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: kitchen assign --session --name`.

### Task 4: `kitchen spawn --resume`

**Files:**
- Modify:
  - `src/commands/spawn.rs`;
  - `src/main.rs` (`Cmd::Spawn`: `prompt_file: Option<PathBuf>`, `name: Option<String>`,
    `resume: bool` `conflicts_with = "worktree"`);
  - `src/gates.rs`;
  - `templates/cook-preamble.md`.
- Test: `src/commands/spawn.rs` tests, `src/gates.rs` tests

**Interfaces:**
- Consumes: Task 1 `session_assignment`, `reserve_assignment_id`, `set_spend_baseline`;
  Task 2 `ensure_free`, `locate`; `transcript::usage_of_file`; `herdr::wait_agent_ready`;
  `agent::WAKE_WAIT`.
- Produces:
  - `SpawnArgs` changes:
    - `name: Option<String>`;
    - `prompt_file: Option<PathBuf>`;
    - `resume: bool`.
    - `hire` passes `Some(name)`, `None`, `false`.
  - `gates::check_spawn` gains `adopted: bool`. When `true`, the assignment check is skipped;
    spawn consumes the session row itself.
  - Preamble template variable `{adopted}`:
    - empty for normal hires;
    - for `--resume`, exactly:
      `You are continuing your own earlier conversation. From now on you work as a kitchen cook under the rules below. Keep the work you already did; do not restart the task.\n\n`
    - placed before the "You are **cook**" line.

- [ ] **Step 1: Failing tests**
  - `spawn_resume_continues_the_session_in_a_kitchen_tab`:
    - setup: a sous; a session assignment for `T-9` (name `umbrella`, cwd = the tenant root); a
      transcript with 50 000 tokens in `projects_dir`;
    - `spawn --resume` with no name and no prompt file;
    - expected calls, in order:
      1. `tab_create w1 umbrella`;
      2. `send_text <pane> claude --resume <id>`;
      3. `agent_prompt <pane> Read …`.
    - the agent has `session_id` and `name == "umbrella"`; the assignment is consumed;
    - the brief starts with the adopted line;
    - `spend_days.tokens_start == 50_000` (via `tokens_today` after `set_usage`);
    - the `cook_hired` event has `resumed`.
  - `spawn_resume_refuses_when_the_session_is_open_in_a_pane`: exit 4; the reservation is
    released (no agent row, assignment unconsumed).
  - `spawn_resume_refuses_a_different_name`.
  - `resume_without_a_session_assignment_is_refused`: exit 4.
  - `plain_spawn_refuses_a_session_assignment`: the message contains `use --resume`.
  - `resume_works_in_plan_mode_with_the_session_assignment` (autonomy override `plan`).
  - `spawn_without_resume_still_needs_name_and_prompt_file`.
  - `spawn_resume_with_a_brief_appends_it`.
  - The existing `spawn` and `hire` tests stay green.
- [ ] **Step 2: Run** `cargo test commands::spawn gates::`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - **Before the reservation:**
    1. With `resume`, load `session_assignment` (none → exit 4
       "no session assignment for <task>; the chef assigns it with --session").
    2. Check the name.
    3. Run `ensure_free` (exit 4 on refusal).
    4. Without `resume`, a pending session assignment for the task gives exit 4: "<task>
       carries session <id>; use --resume".
  - **Inside the reservation transaction:** register the agent with `session_id: Some(..)`, then
    `reserve_assignment_id`.
  - **After registration:** `set_spend_baseline(id, local_day(), 0.0, usage.total_tokens)`.
  - **Launch, resume branch:**
    1. `tab_create` in the assignment's cwd;
    2. `send_text "<cook_cmd> [--model m] --resume <id>"` + enter;
    3. `wait_agent_ready(.., WAKE_WAIT, 500ms)`;
    4. `agent_prompt(pane, "Read <brief> and follow it.")`;
    5. `log_prompt` signed by `ctx.sender()`.
  - The failure cleanup is the same as today.
  - The brief body: the sous file if given; else the assignment note from the latest `assigned`
    event for the task, if any; else `Task {task}.`
- [ ] **Step 4: Run** `cargo test` and `cargo clippy --all-targets`. Expected: PASS, no warnings.
- [ ] **Step 5: Commit** `feat: kitchen spawn --resume (adopt an existing thread)`.

### Task 5: Skills, README, status

**Files:**
- Modify:
  - `skills/kitchen-chef/SKILL.md`: a section "Handing over an existing thread" with the
    `assign` line from spec §4 and the instruction to tell the author to close the old thread.
    In "Never", the line about hiring cooks yourself stays as is.
  - `skills/kitchen-sous/SKILL.md`: a section "Adopted threads" per spec §4, and a row note in the
    autonomy table: "an assignment with a session is hired in any mode".
  - `README.md`: the `assign --session` and `spawn --resume` lines in the commands section.
  - `AGENTS.md`: a status bullet with the spec and plan paths.

- [ ] **Step 1: Edit** the files above.
- [ ] **Step 2: Run** `cargo test` (the skill files are installed by `ensure`; check that no test
  pins their text: `rg -n "kitchen-chef|kitchen-sous" src`).
- [ ] **Step 3: Commit** `docs: adopting a thread (skills, README, status)`.

### Task 6: Lab run

- [ ] **Step 1:** In `kitchen-lab`:
  1. start a plain `claude` in the lab tenant's root, chat two turns, exit;
  2. `kitchen assign --task LAB-ADOPT --session <id> --name umbrella`;
  3. the sous runs `spawn --resume`.
  - Expect: the history is visible in the cook tab, the adopted preamble is the first new turn,
    and the cook appears on the board.
  - Then: `kitchen ask` works from the cook, and `kitchen done` closes it.
- [ ] **Step 2:** Negative check: keep the session open in a lab pane; `assign` refuses.
- [ ] **Step 3:** Write `docs/acceptance/2026-11-26-adopt-lab.md` and commit.
