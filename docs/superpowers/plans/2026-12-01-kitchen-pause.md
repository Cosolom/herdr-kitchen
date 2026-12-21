# Pausing checks at four levels — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development
> (recommended) or superpowers:executing-plans to implement this plan task by task. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** The author pauses all checks, a tenant, a job or a single check from the inspector
(buttons and keys) or the CLI.

**Architecture:**
- **Storage:** a new ledger table `holds` (v8) holds the all, tenant and check pauses. The job
  pause stays in `jobs.paused`.
- **Bus:** the scheduler skips held tenants. The inspector bus records a held check's result
  but runs no ladder step.
- **CLI:** `kitchen jobs pause` / `resume` takes `--all` or a target with one to three parts.
- **TUI:** the inspector draws the holds and offers clickable buttons.

**Tech stack:** Rust, rusqlite, ratatui. Tests use `FakeHerdr`, an in-memory ledger and
`FakeProcs`.

**Spec:** `docs/superpowers/specs/2026-12-01-kitchen-pause-design.md`.

## Global constraints

- Code comments and docs are in English. Do not run `cargo fmt`. Do not use in-place
  `sed`/`perl`.
- Never run a dev build against `C:\Users\you\kitchen-home`.
- Write a failing test first. Finish each task with `cargo test` and
  `cargo clippy --all-targets`.
- Copy:
  - `‖ pause all` / `▶ resume all`;
  - `‖ pause <tenant>` / `▶ resume <tenant>`;
  - `‖ pause job` / `▶ resume job`;
  - `‖ pause check` / `▶ resume check`;
  - `↻ run now`;
  - `‖ all checks paused at HH:MM · no script runs, no reaction fires · cooks at work finish`;
  - `<verdict> · silent`, `all paused`, `<tenant> paused`.

## Review focus

1. **A held check recovers (PASS) while paused.** Nothing fires. Its escalation stays open,
   and the first PASS after resume closes it (task 2).
2. **A run already running when "all" is paused.** Its results are recorded and no reaction
   fires (task 2).
3. **A job paused on its own, then "all" paused and resumed.** The job stays paused (tasks 1
   and 3).
4. **A tenant agent runs `kitchen jobs pause --all`.** It is refused (task 3).
5. **Pause and resume of the same check, clicked twice quickly.** The result is idempotent and
   no duplicate row is written (task 1).

---

### Task 1: Ledger v8 `holds`

**Files:**
- Create: `src/ledger/holds.rs`, `src/ledger/schema_v8.sql`.
- Modify: `src/ledger/migrate.rs` (`SCHEMA_VERSION = 8`; run `schema_v8.sql` after `v6_to_v7`).
- Modify: `src/ledger/mod.rs` (`mod holds; pub use holds::*`).

**Interfaces:**
- Schema:

  ```sql
  holds(tenant TEXT NOT NULL, job TEXT NOT NULL DEFAULT '', check_id TEXT NOT NULL DEFAULT '',
        at TEXT NOT NULL, PRIMARY KEY (tenant, job, check_id))
  ```

  `tenant = '*'` means all.
- Types:
  - `pub enum Hold { All, Tenant(String), Check { tenant: String, job: String, check: String } }`
  - `pub struct Holds { rows: Vec<(Hold, DateTime<Utc>)> }`
- `Holds` methods:
  - `all() -> Option<DateTime<Utc>>`
  - `tenant(&str) -> Option<DateTime<Utc>>`: the tenant row only;
  - `tenant_held(&str) -> bool`: all or tenant;
  - `check(&str, &str, &str) -> Option<DateTime<Utc>>`
  - `check_held(t, j, c) -> bool`: `tenant_held` or the check row.
- `Ledger` methods:
  - `set_hold(&Hold, on: bool) -> anyhow::Result<()>`: insert-or-ignore, or delete;
  - `holds() -> anyhow::Result<Holds>`.

- [ ] **Test** `holds_round_trip_and_cover_levels` in `holds.rs`:
  - set All, `Tenant("nova")` and `Check{nova, server, disk}`; `set_hold` twice is idempotent;
  - `check_held("nova", "server", "disk")` and `tenant_held("acme")` are true while All is set;
  - after clearing All, `tenant_held("acme")` is false and `check_held("nova", "x", "y")` is true
    (via the tenant);
  - after clearing the tenant, only the check row is held.
- [ ] **Test** `v7_file_gains_holds` in `migrate.rs`, modeled on `v6_file_gains_the_v7_columns`.
- [ ] Implement. Run `cargo test --lib ledger`. Commit.

### Task 2: The bus honours holds

**Files:**
- Modify: `src/inspector/sched.rs` (`due`).
- Modify: `src/inspector/exec.rs` (`apply`, `queued`, `repage`, `react_job`). Tests go in the
  same files.

**Interfaces:**
- Consumes: `Ledger::holds`, `Holds::{tenant_held, check_held}`.

**Behavior:**
- `due`: a held tenant is treated as a paused job. A requested run is pushed as skipped, and
  nothing else happens.
- `apply`: when `check_held`, run `record_result(run, tenant, job, r, prev streak or 0, None)`,
  then return. The state stays untouched and nothing goes into `jf`.
- `queued`: a held tenant drops a non-investigate run as `NA` with "paused". An investigate run
  is skipped (it waits).
- `repage`: skip `check_held` states.

Tests (`exec.rs`):
- [ ] `held_check_records_but_climbs_nothing`:
  - ladder `{1 = "escalate"}`, a sous, `disk` held;
  - a FAIL run: no question, no notification, the state streak stays 0, and the result row
    exists;
  - unhold, then FAIL: a question opens (streak 1).
- [ ] `held_check_with_open_escalation_recovers_after_resume`:
  - escalate at FAIL ×1, then hold, then PASS: the question is still open;
  - unhold, then PASS: the question is closed.
- [ ] `tenant_hold_starts_nothing_and_resume_does_not_unpause_jobs`:
  - hold the tenant: `tick` starts no process; a `request_run` is recorded as a skipped run;
  - pause the job on its own as well, then unhold the tenant: still nothing starts.
- [ ] `all_hold_silences_a_run_already_running`: start a run, `set_hold(All)`, finish with
  FAIL under ladder `{1 = "create_task"}`: no cook; results are recorded.
- [ ] `held_tenant_stops_repaging`: `page_me` paged once, then hold the tenant; at +11 min
  there is no second page.
- [ ] Implement. Run `cargo test --lib inspector`. Commit.

### Task 3: CLI

**Files:**
- Modify: `src/commands/jobs.rs` (`pause`, `list`).
- Modify: `src/main.rs` (`JobsCmd::Pause/Resume { target: Option<String>, #[arg(long)] all: bool }`;
  exactly one of the two is required).

**Interfaces:**
- `pub fn pause(ctx: &Ctx, target: &str, paused: bool) -> anyhow::Result<String>` takes:
  - `"*"`: all;
  - `t`: the tenant; it must be in the config or the chef, else exit 1;
  - `t/j`: the job, as today;
  - `t/j/c`: the check; the job must exist, the check need not have run yet.
- Output: `all checks paused`, `nova paused`, `nova/server/disk paused`; with resume,
  `… resumed`.
- Events: `pause` / `resume` with `{"scope": ...}`.
- `list` starts with `paused: all since HH:MM` and `paused: nova since HH:MM` lines, then
  ` (paused)` after a held check.
- The TUI passes the same strings, so `--all` maps to `"*"`.

- [ ] **Tests** (`jobs.rs`):
  - `pause_levels_by_target`: each form sets the right hold, and resume clears it;
  - `unknown_tenant_or_job_exits_1`;
  - `agents_cannot_pause_all` (from the sous pane, `pause("*")` is an error);
  - `list_shows_holds`.
- [ ] Implement and wire `main.rs`. Commit.

### Task 4: TUI — data, keys, actions

**Files:**
- Modify: `src/tui/model.rs` (`InspData.holds: Holds`, `Default`).
- Modify: `src/tui/runtime.rs` (`load_insp` fills `holds`).
- Modify: `src/tui/inspector.rs` (`InspRow.held: Option<HeldBy>`; `InspTenant.held: bool`;
  detail message).
- Modify: `src/tui/app.rs` (`Act::Pause { target: String, pause: bool }` replaces `PauseJob`;
  keys).
- Tests: `src/tui/view/tests.rs`.

**Interfaces:**
- `pub enum HeldBy { Job, Check, Tenant, All }`. On a row the most specific wins:
  - for a check row: Check, then Job, then Tenant, then All;
  - for a job row: Job, then Tenant, then All.
- Keys:
  - `p` on a job row gives `Act::Pause { target: "t/j", pause: !row.paused }`;
  - `p` on a check row gives `Act::Pause { target: "t/j/c", pause: held != Some(Check) }`;
  - `P` gives `Act::Pause { target: "t", pause: holds.tenant(t).is_none() }`.
- `runtime` maps `Act::Pause` to `commands::jobs::pause`.
- `InspDetail.message`, when held, is the canvas text:
  - check: `Paused by you at HH:MM. Job <job> still runs it and its verdict shows here, but it climbs nothing: no notify, no cook, no pass question, no page. On resume its streak goes on where it stopped.`
  - job: `Job <job> paused: its script does not run; its checks keep their last verdicts.`
    For a check row the ending is `this check keeps its last verdict.`
  - tenant or all: `<Tenant t | All checks> paused at HH:MM: nothing runs. Resume with the button above; this job's own pause, if any, stays.`

- [ ] **Tests:** rewrite the existing `p` assertion in `tests.rs:1176-1183` to `Act::Pause`, and
  add:
  - `p_on_a_check_row_pauses_the_check`;
  - `shift_p_pauses_the_tenant`;
  - `held_rows_and_detail_say_why` (model only: rows and detail for each `HeldBy`).
- [ ] Implement. Commit.

### Task 5: TUI — drawing and buttons

**Files:**
- Modify: `src/tui/view/inspector.rs`.
- Modify: `src/tui/app.rs` (`Target::InspPause(String, bool)` and `Target::InspRun`, handled in
  `mouse` like their keys).
- Modify: `src/tui/view/help.rs` and the inspector footer.
- Tests: `src/tui/view/tests.rs` (TestBackend).

**Drawing:**
- **Tenant line:** right-aligned `[‖ pause nova P] [‖ pause all]`; amber `▶ resume …` when held.
  It adds `‖ paused at HH:MM` when the tenant is held.
- **All held:** one amber line above the tenant line (spec copy) ending `[▶ resume all]`.
- **Tenant list and strip:** a held tenant's glyph is `‖` in AMBER.
- **Table:**
  - a job held by Job, Tenant or All shows `‖ paused` (AMBER) in STATUS;
  - for Tenant or All, STREAK · REACTION shows `nova paused` / `all paused` (DIM);
  - a check held by Check shows `‖ paused` with `<VERDICT> · silent` (DIM);
  - a check under a held job, tenant or all shows its verdict in DIM.
- **Detail:** a line under the sub:
  - job: `[↻ run now r] [‖ pause job p]`;
  - check: `[‖ pause check p] [ack a]`.

  Each bracket is a hit target. The resume forms are amber.

- [ ] **Tests:**
  - `pause_buttons_are_drawn_and_clickable`: render; find `‖ pause all` in the buffer; a click
    there gives `Act::Pause { target: "*", pause: true }`; the same for the tenant and detail
    buttons;
  - `all_hold_banner_and_rows`;
  - `held_check_row_reads_silent`.
- [ ] Implement. Update help and footer. Commit.

### Task 6: Docs

- [ ] README inspector section: the four levels, the keys, the buttons and the CLI forms.
- [ ] AGENTS.md status line: what was run and what has not been run live yet.
- [ ] Run the full `cargo test --no-fail-fast` and clippy. Commit and push.
