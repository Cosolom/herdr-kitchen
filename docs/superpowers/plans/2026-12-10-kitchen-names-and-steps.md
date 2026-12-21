# Agent names, task steps, dialog questions: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every cook is named `<ref> <short>` and carries a list of task steps from config templates. Required steps gate `kitchen done`. The board draws one progress column (tracker subtasks, else steps) and a steps panel. Sous and chef ask only through `AskUserQuestion`.

**Architecture:** A small `names` module composes and matches names. Ledger v15 adds `tasks.ref/short/steps_template/steps_why` and a `steps` table keyed by the task row. Config gains `step_templates` (defaults + tenant) and a job's `steps`. Spawn, hire, assign, plan and handoff compose the name from `--ref` / `--short` and copy the template's steps. A new `kitchen steps` command lets the cook edit its list; `done` checks it. The TUI model loads steps next to subtasks; the table's `TASK` column becomes `PROGRESS`.

**Tech Stack:** Rust, rusqlite, clap, serde/toml, ratatui; `FakeHerdr` + in-memory ledger tests.

**Spec:** `docs/superpowers/specs/2026-12-10-kitchen-names-and-steps-design.md`. Canvas: `Main` and `Subtasks` (`docs/design/canvas/`, approved 2026-12-10).

## Global Constraints

- Name = `<ref or task id> <short>`, one space: `ACME-3609 crowdsec-bans`.
- `ref`: `[A-Za-z0-9_.-]+`.
- `short`: slugged lower-case kebab (`spawn::slug`), runs of `-` collapsed, trimmed. 1–4 words, ≤ 32 chars. The skill asks for 2–4 words; kitchen refuses only 0 words or more than 4.
- Scheduled cook name: `<job> <kind>`, where kind is `check | checkup | routine`.
- Tab: `<name>@<tenant>` (`commands::agent_tab`, unchanged).
- Template `none` is built in and means no steps. Config rejects a template with no steps, one named `none`, or an empty step title.
- `--steps` is required on `spawn` (new hire, `--to`, `--resume`) only when the tenant sees at least one template.
- `kitchen done --status done` refuses while a required step is `open`. `failed` and `canceled` are never gated.
- Ledger `SCHEMA_VERSION = 15`. Every migration step must be idempotent (see `migrate.rs`).
- Code comments and docs in English. Never run a dev build against `C:\Users\you\kitchen-home`.
- Run `cargo test` and `cargo clippy --all-targets` green before each commit.

## Review Focus

1. **A handoff to a cook named by an old free-form name.** `spawn --to checkout` must still find a live cook that predates v15. Name matching accepts the full stored name.
2. **A ref that matches two live cooks of a tenant.** For example `--to MRK-524` when two cooks share the ref after a re-hire. This must be an error naming both, never a silent pick.
3. **A template switch that renames steps.** Done and skipped marks must carry over by exact title only. The cook's own steps are always kept. Required steps that are not in the new template are dropped.
4. **`done` from a cook whose task predates v15** (no steps rows). It must pass, not fail on a missing row.
5. **The `tui.toml` written before this change** holds `cols.task`. It must load, with `progress` taking the old `task` value.

Each line has a test in the owning task, marked **(RF n)**.

---

### Task 1: `names` module

**Files:**
- Create: `src/names.rs`
- Modify: `src/lib.rs` (add `pub mod names;`)

**Interfaces:**
- Produces:
  - `pub fn short(s: &str) -> anyhow::Result<String>`: slug it, collapse `-`, trim `-`; error on 0 words, more than 4 words, or more than 32 chars.
  - `pub fn check_ref(r: &str) -> anyhow::Result<()>`.
  - `pub fn compose(lead: &str, short: &str) -> String`: returns `format!("{lead} {short}")`.
  - `pub fn matches(name: &str, query: &str) -> bool`: true when `name == query`, or when `name` starts with `query + " "`.

- [ ] **Step 1: Write the failing tests** in `src/names.rs`:
  - `short_slugs_and_limits`:
    - `short("CrowdSec bans")` gives `"crowdsec-bans"`;
    - `short("a  b--c")` gives `"a-b-c"`;
    - `short("")` is an error;
    - `short("a b c d e")` is an error;
    - a 40-char word is an error.
  - `ref_charset`: `check_ref("ACME-3609")` is ok; `check_ref("a b")` and `check_ref("")` are errors.
  - `matches_full_name_or_ref`:
    - `matches("ACME-3609 crowdsec-bans", "ACME-3609")` is true;
    - `matches("ACME-3609 crowdsec-bans", "ACME-3609 crowdsec-bans")` is true;
    - `matches("ACME-36091 x", "ACME-3609")` is false;
    - `matches("checkout", "checkout")` is true **(RF 1)**.
- [ ] **Step 2:** `cargo test names::` fails (module missing).
- [ ] **Step 3:** Implement the four functions.
- [ ] **Step 4:** `cargo test names::` passes.
- [ ] **Step 5:** Commit `feat(names): compose and match <ref> <short> cook names`.

### Task 2: Ledger v15 (task ref/short, steps)

**Files:**
- Modify: `src/ledger/migrate.rs` (`SCHEMA_VERSION = 15`, `v14_to_v15`)
- Create: `src/ledger/schema_v15.sql`, `src/ledger/steps.rs`
- Modify: `src/ledger/mod.rs` (`mod steps; pub use steps::*;`, `TaskRow` fields)

**Interfaces:**
- Produces:
  - Columns `tasks.ref TEXT`, `tasks.short TEXT`, `tasks.steps_template TEXT`, `tasks.steps_why TEXT`. Add them with `add_column`.
  - Table, created with `CREATE TABLE IF NOT EXISTS`:

    ```sql
    steps(task_row INTEGER NOT NULL, idx INTEGER NOT NULL, title TEXT NOT NULL,
          required INTEGER NOT NULL, own INTEGER NOT NULL DEFAULT 0,
          state TEXT NOT NULL DEFAULT 'open',      -- open | in progress | done | skipped
          why TEXT, at TEXT, PRIMARY KEY (task_row, idx))
    ```

  - `pub struct StepIn { pub title: String, pub required: bool }`.
  - `pub struct Step { pub idx: u32, pub title: String, pub required: bool, pub own: bool, pub state: String, pub why: Option<String> }`.
  - `pub struct StepList { pub template: Option<String>, pub why: Option<String>, pub items: Vec<Step> }`.
  - `Ledger` methods:
    - `open_task_row(agent_id: i64) -> Option<i64>`: the agent's task with `ended_at IS NULL`;
    - `set_task_names(row: i64, r#ref: Option<&str>, short: &str)`;
    - `task_names(row) -> (Option<String>, Option<String>)`;
    - `rename_agent(id: i64, name: &str)`;
    - `set_steps(row, template: &str, items: &[StepIn])`: replaces all rows, `own = 0`;
    - `steps(row) -> StepList`: an empty `items` when there are no rows;
    - `add_step(row, title: &str, after: Option<u32>) -> u32`: `own = 1`, `required = 0`, renumbers after the insertion point;
    - `mark_step(row, idx, state: &str, why: Option<&str>) -> bool`: false for an unknown idx;
    - `switch_steps(row, template: &str, why: &str, items: &[StepIn])`: see the test;
    - `steps_of_tasks(keys: &[(String, String)]) -> HashMap<(String, String), StepList>`: for the TUI, keyed by (tenant, task_id) of open tasks.
  - `TaskRow` gains `r#ref: Option<String>` and `short: Option<String>`.

- [ ] **Step 1: Write the failing tests** (in `steps.rs` and `migrate.rs`):
  - `migrates_v14_to_v15`: drop the new columns and table, set `PRAGMA user_version = 14`, reopen. The version is 15, the `tasks` columns exist, the `steps` table exists, and existing rows are kept.
  - `steps_roundtrip`:
    - `set_steps` with 3 items, then `mark_step(row, 2, "done", None)` and `add_step(row, "repro", Some(0))`;
    - `steps(row).items` titles are `["repro", a, b, c]`;
    - `own` is `[true, false, false, false]`;
    - b is done.
  - `switch_keeps_marks_by_title` **(RF 3)**:
    - old list: `[fix (done), deploy! (open), own "repro" (done)]`;
    - `switch_steps` to `[deploy!, close!]`;
    - result: `[repro (own, done), deploy! (open), close! (open)]`;
    - `steps_template` and `steps_why` are set.
  - `steps_of_a_task_without_rows_is_empty` **(RF 4)**.
- [ ] **Step 2:** `cargo test ledger::` fails.
- [ ] **Step 3:** Implement. Call `v14_to_v15` after `v13_to_v14` in `migrate`. In `switch_steps`, own steps come first in their old order, then the new template's items. An item takes the state and why of an old non-own step with the same title.
- [ ] **Step 4:** `cargo test ledger::` passes.
- [ ] **Step 5:** Commit `feat(ledger): v15 task ref/short and steps`.

### Task 3: Step templates in config; a job's `steps`

**Files:**
- Modify: `src/config.rs` (`Defaults`, `Tenant`, validation, `Config::templates`)
- Modify: `src/inspector/config.rs` (`Job.steps: Option<String>`, parsed from `checks.toml`)

**Interfaces:**
- Produces:
  - `pub struct StepTemplate { pub when: String, pub steps: Vec<crate::ledger::StepIn> }`.
  - TOML for a step: a string (optional step) or `{ title, required }`.
  - `Defaults.step_templates: BTreeMap<String, StepTemplate>` and `Tenant.step_templates: BTreeMap<String, StepTemplate>`.
  - `Config::templates(&self, tenant: &str) -> BTreeMap<String, StepTemplate>`: the defaults, with the tenant's entries replacing those of the same name.
  - `Job.steps: Option<String>`.

- [ ] **Step 1: Write the failing tests** in `config.rs`:
  - `step_templates_merge`: `[defaults.step_templates.bugfix]` has steps `["fix", {title="deploy", required=true}]`. Tenant `t` overrides `bugfix` and adds `docs`. `templates("t")` returns t's `bugfix` and `docs`; another tenant gets the default `bugfix`.
  - `step_template_rejects`: a template with no steps, one named `none`, and one with title `""` each fail `load` with the template's name in the error.
  - In `inspector/config.rs`, `job_steps_parse`: `steps = "bugfix"` on a job gives `Some("bugfix")`.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement, with a custom `Deserialize` for the string-or-table step.
- [ ] **Step 4:** The tests pass.
- [ ] **Step 5:** Commit `feat(config): step templates (defaults, tenant) and a job's steps`.

### Task 4: Hiring with `--ref` / `--short` / `--steps`

**Files:**
- Modify: `src/main.rs` (`Spawn`: drop `--name`, add `--ref`, `--short`, `--steps`; `Assign`: `--short` + `--ref` replace `--name`)
- Modify: `src/commands/spawn.rs` (`SpawnArgs { r#ref: Option<String>, short: Option<String>, steps: Option<String>, .. }`, `name` field removed), `src/commands/assign.rs`, `src/plan.rs` and `src/commands/plan.rs` (item `ref`, `short` replace `name`), `templates/cook-preamble.md`
- Modify: `src/inspector/exec.rs:686` (hire name)

**Interfaces:**
- Consumes: Task 1 `names::*`, Task 2 `set_task_names` / `set_steps`, Task 3 `Config::templates` and `Job.steps`.
- Produces:
  - `pub(crate) fn resolve_steps(cfg: &Config, tenant: &str, task: &str, given: Option<&str>) -> anyhow::Result<Option<(String, Vec<StepIn>)>>`, in `spawn.rs`. `given` falls back to the job's `steps` when `task` is `fix-<job>` (`inspector::sous::fix_job`). It errors when the tenant has templates and nothing was given, and on an unknown template name. `Some(("none", []))` stands for none.
  - A new hire's name is `names::compose(ref.unwrap_or(task), short)`.
  - `SessionAssignment.cook_name` now holds the composed name.
  - A plan item stores the composed name in its existing `name` column, so `item.name != cook.name` checks keep working.

- [ ] **Step 1: Write the failing tests** in `spawn.rs` (testkit `Kit`):
  - `spawn_composes_the_name`:
    - `--ref ACME-3609 --short "CrowdSec bans" --task fix-emergency-channel`;
    - the agent name is `ACME-3609 crowdsec-bans`;
    - the tab is `ACME-3609 crowdsec-bans@t`;
    - the task row has ref `ACME-3609` and short `crowdsec-bans`.
  - `spawn_without_ref_uses_the_task_id`: the name is `T-1 fix-thing`.
  - `spawn_requires_short`: no `--short` is refused, and the message names `--short`.
  - `spawn_requires_steps_when_templates_exist`: a tenant with a `bugfix` template, no `--steps`, is refused. `--steps bugfix` copies the template's steps. `--steps none` gives an empty list with template `none`. `--steps nope` is refused, and the message lists the known templates.
  - `spawn_steps_optional_without_templates`: no `--steps` works and there are no rows.
  - `fix_task_takes_the_jobs_template`: the job has `steps = "bugfix"`, the task is `fix-<job>`, no `--steps` is given, and the bugfix steps are copied.
  - `brief_lists_steps`: the brief contains the template name, its `when`, each step with `(required)` on required ones, and `kitchen steps done N`.
  - In `inspector/exec.rs`, `scheduled_cook_is_job_and_kind`: the hired name is `sentry-sweep checkup`.
  - In `assign.rs`, `assign_session_composes_the_name`: `--ref X-1 --short umbrella` gives `cook_name` `X-1 umbrella`.
  - In `plan.rs`, `plan_item_ref_short`: an item with `ref`/`short` parses to the composed name. An item with `name` is refused, and the message says `use ref and short`.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement:
  - Call `resolve_steps` before the reservation, then `set_task_names` and `set_steps` inside the `immediate` that calls `create_task`.
  - Add a `{steps}` placeholder after rule 5 in the preamble. Without steps, the brief still names the commands under `kitchen steps`: an optional plan.
  - Keep `safe_token` checks on `ref`; drop them on the name, which now has a space.
- [ ] **Step 4:** `cargo test` passes. Update the existing spawn, assign and plan tests that pass `name`.
- [ ] **Step 5:** Commit `feat(spawn): cooks are named <ref> <short>; --steps copies a template`.

### Task 5: Renaming: handoffs and `kitchen rename`

**Files:**
- Modify: `src/commands/handoff.rs` (`--to` matching, rename on deliver), `src/main.rs` (`Rename { ref, short, cook }`)
- Create: `src/commands/rename.rs`

**Interfaces:**
- Consumes: Task 1 `names::matches` and `compose`, Task 2 `rename_agent`, `set_task_names`, `set_steps`, Task 4 `resolve_steps`.
- Produces:
  - `pub fn rename(ctx: &Ctx, r#ref: Option<&str>, short: &str, cook: Option<&str>) -> anyhow::Result<String>`. The caller is the cook itself, or its tenant's sous with `cook`. It renames the agent and its tab (`tab_rename`, `report_metadata` title), sets the task names, and logs event `cook_renamed`.
  - `Handoff` gains `r#ref`, `short` and `steps` (the template name). They are stored in new columns `handoffs.ref`, `handoffs.short`, `handoffs.steps`, added in `v14_to_v15` (Task 2's migration; add them there and to its test).

- [ ] **Step 1: Write the failing tests:**
  - `to_matches_ref_or_full_name` **(RF 1, 2)**:
    - `--to ACME-3609` finds `ACME-3609 crowdsec-bans`;
    - `--to checkout` finds an old-named cook;
    - two live cooks `X-1 a` and `X-1 b` with `--to X-1` give an error naming both.
  - `deliver_renames_the_cook`:
    - after `deliver`, the agent name is `MRK-530 new-thing`;
    - FakeHerdr calls include `tab_rename <tab> MRK-530 new-thing@t`;
    - the new task row has its steps.
  - `rename_by_cook_and_by_sous`: the cook renames itself. The sous renames `--cook checkout` of its tenant. Another tenant's sous is refused.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement. `hand` requires `--short` and resolves `--steps` like spawn. `deliver` calls `rename_agent`, `tab_rename`, `set_task_names` and `set_steps` inside its transaction, after `start_next_task`.
- [ ] **Step 4:** The tests pass.
- [ ] **Step 5:** Commit `feat(names): handoffs rename the cook; kitchen rename`.

### Task 6: `kitchen steps` and the `done` gate

**Files:**
- Create: `src/commands/steps.rs`
- Modify: `src/main.rs` (`Steps { action }`: `show` (default) | `add TITLE [--after N]` | `done N` | `skip N --why` | `template NAME --why`), `src/commands/done.rs`

**Interfaces:**
- Consumes: Task 2 ledger step methods, Task 4 `resolve_steps`.
- Produces:
  - `pub fn steps(ctx: &Ctx, a: StepsCmd) -> anyhow::Result<String>`. The caller must be a cook with an open task. Events: `step_added`, `step_done`, `step_skipped`, `steps_template_changed`.
  - `pub const STEPS_OPEN: i32 = 5`: the `done` exit code while required steps are open.

- [ ] **Step 1: Write the failing tests:**
  - `show_lists_steps`: the output has one line per step, `[x] 2 fix`, `!` on required ones, and the template on top.
  - `skip_needs_why`: `skip 3` without `--why` is refused. With `--why` the state is `skipped` and why is stored.
  - `skip_only_required`: skipping an optional step is refused ("just leave it or mark it done").
  - `template_switch_needs_why_and_known_name`.
  - In `done.rs`:
    - `done_waits_for_required_steps`: an open required step gives exit `STEPS_OPEN`, and the message lists `4 deploy`;
    - after `done 4`, `done` passes;
    - `--status failed` passes with open steps.
  - `done_without_steps_rows_passes` **(RF 4)**.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement. The gate runs before the retro gate. A scheduled cook (`job` set) skips it.
- [ ] **Step 4:** The tests pass.
- [ ] **Step 5:** Commit `feat(steps): kitchen steps; done waits for required steps`.

### Task 7: The subtasks script gets the ref

**Files:**
- Modify: `src/subtasks/poller.rs` (`active_keys`, run env), `src/ledger/mod.rs` if `pane_agents` lacks a join

**Interfaces:**
- Produces: the poller keys a list by (tenant, task_id), as today. It runs the script with `KITCHEN_TASK = tasks.ref` when the open task has one, else the task id.

- [ ] **Step 1: Write the failing test** `script_gets_the_ref`: a cook with task `fix-x` and ref `HRB-705`. After `tick`, `started()[0].env["KITCHEN_TASK"] == "HRB-705"`, and the stored list key is `("nova", "fix-x")`.
- [ ] **Step 2:** The test fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** The test passes.
- [ ] **Step 5:** Commit `feat(subtasks): the script gets the tracker number`.

### Task 8: Board: name, progress column, cards, steps panel

**Files:**
- Modify:
  - `src/tui/model.rs`: `Node.r#ref: Option<String>`; `Inputs.steps` and `Model.steps: HashMap<(String, String), StepList>`; `Model::steps_of(&Node)`; `Model::progress_of(&Node) -> Option<Progress>`;
  - `src/tui/runtime.rs`: load the steps with `steps_of_tasks`;
  - `src/tui/app.rs`: `Col::Task` → `Col::Progress`; `Columns.task` → `progress` with `#[serde(alias = "task")]`;
  - `src/tui/view/chrome.rs`: segment `progress`;
  - `src/tui/view/table.rs`: drop the task column and `TASK_MIN/MAX`; one progress column from `progress_of`, replacing `sub_*`;
  - `src/tui/view/cards.rs`: the line uses `progress_of`;
  - `src/tui/view/thread.rs`: a `steps` side tab;
  - `src/tui/view/tests.rs`.

**Interfaces:**
- Consumes: Task 2 `StepList`.
- Produces:
  - `pub struct Progress { pub done: usize, pub skipped: usize, pub total: usize }`. It is built from tracker subtasks when the list is non-empty (`skipped = 0`), else from steps (done + skipped of all).
  - `sub_progress` becomes `progress_spans(n, m) -> Option<Vec<Span>>`, drawing `▰▰▰▱▱▱ 5/7` and then `·1 skip` in `theme::WORKING`.

- [ ] **Step 1: Write the failing tests** (`view/tests.rs`, `runtime.rs`):
  - `cook_name_ref_in_state_color`:
    - a working cook `ACME-2786 brute-force-logs` with ref `ACME-2786`;
    - the ref span has `theme::WORKING`;
    - the rest has the cook blue;
    - a done cook's ref is `DIM`.
  - `progress_from_steps`: steps 4 done + 1 skipped of 7, the row shows `5/7` and `·1 skip`.
  - `tracker_list_wins_over_steps`: both exist, and the row shows the tracker count.
  - `no_task_column`: the header has `PROGRESS` and no `TASK`.
  - `old_tui_toml_task_maps_to_progress` **(RF 5)**: a `tui.toml` with `[cols] task = false` loads with `progress == false`.
  - `steps_panel`:
    - selecting a cook with steps and pressing `s` shows the `steps` tab;
    - rows `[x] 1 repro · own`, `[-] 5 Sentry and alerts !` with `why: …`;
    - the switch line `↻ bugfix → listing`.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement, following the canvas `Main` and `Subtasks`.
- [ ] **Step 4:** `cargo test`, then `cargo clippy --all-targets`.
- [ ] **Step 5:** Commit `feat(tui): names lead with the task number; one progress column; the steps panel`.

### Task 9: Skills, README, status

**Files:**
- Modify:
  - `skills/kitchen-sous/SKILL.md`:
    - spawn and `--to` examples use `--ref`/`--short`/`--steps`;
    - pick a template from `kitchen status` (list them there: modify `src/commands/status.rs` to print `templates: bugfix (a bug…), …` per tenant, with a test `status_lists_templates`);
    - after the reload, rename each live cook once with `kitchen rename --cook`;
    - ask only through `AskUserQuestion`.
  - `skills/kitchen-chef/SKILL.md`: `assign --session --short --ref`; the `AskUserQuestion` rule.
  - `skills/kitchen-cook/SKILL.md`: write the plan at the start, big steps only, mark as you go, `skip`/`template` with a reason.
  - `README.md`: `step_templates` (the spec §5.1 example), the `--ref`/`--short`/`--steps` flags, `kitchen steps`, `kitchen rename`, the script contract `KITCHEN_TASK` = ref.
  - `AGENTS.md`: Status bullet.
  - The spec: status line `implemented`.

- [ ] **Step 1:** Write the `status_lists_templates` test, see it fail, implement it, see it pass.
- [ ] **Step 2:** Edit the skills, README, AGENTS.md and spec.
- [ ] **Step 3:** `cargo test` and `cargo clippy --all-targets` are green.
- [ ] **Step 4:** Commit `docs: names, steps and dialog questions in skills and README`.

### Task 10: Lab run

- [ ] In `kitchen-lab` (a throwaway `KITCHEN_HOME`, lab env per AGENTS.md):
  - spawn with `--ref/--short/--steps bugfix`;
  - check the tab name and the board row;
  - `kitchen steps done`, `skip --why`, `template --why`;
  - `done` is refused, then passes;
  - `spawn --to <ref>` renames the cook and its tab.
- [ ] Write the record to `docs/acceptance/2026-12-10-names-steps-lab.md` and commit.
