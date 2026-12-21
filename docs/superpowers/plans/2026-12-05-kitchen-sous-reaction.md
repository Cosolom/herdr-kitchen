# The `sous` reaction Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A ladder step `sous` hands a job's bad checks to the tenant's sous with a `fix-<job>`
assignment; the inspector shows it in work; the fix cook's `done` runs the check again.

**Architecture:** `react::step` gets `Fire::ToSous`; `exec::react_job` hands the job's unhanded
bad checks over once per run (new `src/inspector/sous.rs`). A new exec tick step finds finished
`fix-<job>` tasks (ledger v12 `tasks.fix_checked_at`) and requests a verification run. The TUI
derives two new escalation stages from the brigade tree and the job row.

**Tech Stack:** Rust, rusqlite, ratatui; tests with `FakeHerdr` + in-memory ledger.

**Spec:** `docs/superpowers/specs/2026-12-05-kitchen-sous-reaction-design.md`; canvas
`Inspector`, prop `escalation` = `ladder → sous` / `in work` / `verify run`.

## Global Constraints

- Config word: `"sous"` (`Reaction::Sous`), valid at any ladder step.
- The fix task id is exactly `fix-<job>`.
- The assignment's source is `gates::assignment_source(effective_autonomy)`; in `auto` none is added.
- Inspector words: `→ sous`, `◐ in work`, `◌ verify`; ladder reaction name `sous` (cream `#ead9a2`).
- Kitchen's prompts to agents are in English (as every existing sous prompt); the pass texts keep
  `src/lang.rs`. (Builder call: the spec's "in the tenant's language" for the prompt follows the
  existing hand-off prompt instead; the sous answers in the tenant's language by its skill.)
- `cargo test` and `cargo clippy --all-targets` green after every task; commit per task.

## Review Focus

1. A tenant without a live sous: `sous` falls back as `escalate` does (notification, event
   `reaction` with `fallback: "no sous"`), no assignment added. → Task 2 test.
2. A second run while the check is handed: no second prompt, no second assignment. → Task 2 test.
3. A pending `fix-<job>` assignment already exists (the author assigned it): not added twice. → Task 2 test.
4. A `fix-<job>` task of a job whose checks all recovered, or of an unknown job (`fix-foo` by
   hand): no verify request, the task is still marked checked (fires once). → Task 3 test.
5. A verification run that is still bad does not hand to the sous again. → Task 2 test.

---

### Task 1: `Reaction::Sous` and `Fire::ToSous`

**Files:**
- Modify: `src/inspector/config.rs` (enum `Reaction`), `src/inspector/react.rs` (`Fire`, `step`), `src/tui/inspector.rs:360` (`reaction_name`), `src/tui/view/inspector.rs` (ladder color for `sous`)

**Interfaces:**
- Produces: `Reaction::Sous`; `Fire::ToSous` with `name() == "sous"`.

- [ ] **Step 1: Failing tests** in `react.rs` tests:
  - `sous_fires_once_per_streak`: ladder `{1 = "sous", 2 = "escalate"}`; FAIL from no state → fires `[ToSous]`; with prev `handed_at = Some(..)`, streak 0 → FAIL fires `[]`.
  - in `config.rs` tests: `ladder = { 1 = "sous" }` parses to `Reaction::Sous`.
- [ ] **Step 2:** `cargo test sous_fires` → FAIL (unknown variant).
- [ ] **Step 3:** Add the variant; in `step`: `Some(Reaction::Sous) if s.handed_at.is_none() => fires.push(Fire::ToSous)`; `reaction_name` → `"sous"`; ladder color cream.
- [ ] **Step 4:** `cargo test` → PASS. In `exec::act` map `Fire::ToSous => jf.sous = true` (field added in Task 2; for now add the field to `JobFires` so it compiles).
- [ ] **Step 5:** Commit `feat(inspector): the ladder's sous step`.

### Task 2: The hand-off

**Files:**
- Create: `src/inspector/sous.rs` (`mod sous;` in `src/inspector/mod.rs`)
- Modify: `src/inspector/exec.rs` (`JobFires.sous`, `react_job`)

**Interfaces:**
- Consumes: `Fire::ToSous`.
- Produces: `pub fn hand(ctx: &Ctx, tenant: &str, job: &Job, run: &RunRow, bad: &[CheckState]) -> anyhow::Result<()>` in `sous.rs`; `pub fn fix_task(job: &str) -> String` (`fix-<job>`) and `pub fn fix_job(task: &str) -> Option<&str>` in `sous.rs`.

`hand`: checks = `bad` with `handed_at == None`; none → Ok. No sous → `notify` as `escalate`'s
no-sous branch + event. Else: set `handed_at = now` on each, add the `fix-<job>` assignment unless
`has_assignment(tenant, fix, source)` (source from `assignment_source`; `auto` adds none), event
`assigned` `{source: "ladder"}`, prompt the sous (`ctx.prompt(&sous, "kitchen", text)`), event
`reaction` `{fire: "sous", checks}`. Prompt text names: the checks with their last messages
(`brief::bad_lines`), the run directory, "This is your assignment `fix-<job>`", hire a cook with
`--task fix-<job>` (the tracker task in its title/brief) or handle it yourself; the cook runs
`kitchen done --status done` only once the fix is live, then kitchen runs the check; no fix
needed → `kitchen jobs report <job>/<check> --note "..."`.

In `react_job`: `if run.verify { jf.sous = false }` beside `hire`/`escalate`; then
`if jf.sous { sous::hand(ctx, tenant, job, run, &bad)? }`.

- [ ] **Step 1: Failing tests** (in `exec.rs` tests, the existing bus-tick harness):
  - `sous_step_hands_bad_checks_to_the_sous`: tenant in `command`, ladder `{1 = "sous"}`, a FAIL run → `handed_at` set on the check; `has_assignment("t","fix-server","human")`; one `agent_prompt` to the sous pane containing `fix-server` and the check id.
  - `sous_step_in_plan_mode_adds_a_plan_assignment`; `..._in_auto_adds_none`.
  - `sous_step_hands_once`: two FAIL runs → one prompt, one assignment.
  - `sous_step_keeps_an_existing_assignment`: a pending `human` `fix-server` → still one row.
  - `sous_step_without_a_sous_notifies`: no sous → `notify` called, no assignment.
  - `verify_run_does_not_hand_again`: a verify run still bad → no new prompt to the sous, the "fix did not hold" question opens.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement `sous.rs` and the `react_job` lines.
- [ ] **Step 4:** `cargo test` → PASS; `cargo clippy --all-targets` clean.
- [ ] **Step 5:** Commit `feat(inspector): hand failing checks to the sous`.

### Task 3: Verification after the fix cook (ledger v12)

**Files:**
- Modify: `src/ledger/migrate.rs` (`SCHEMA_VERSION = 12`, `v11_to_v12`), `src/ledger/mod.rs`, `src/inspector/exec.rs` (new tick step `("fix cooks", Self::fix_cooks)` after `agent runs`)

**Interfaces:**
- Produces: `Ledger::fix_tasks_ended(&self) -> anyhow::Result<Vec<FixEnded>>` with `FixEnded { row: i64, tenant: String, task_id: String, status: String, agent_id: i64 }` — tasks whose `task_id LIKE 'fix-%'`, `ended_at` set, `fix_checked_at` NULL; `Ledger::mark_fix_checked(&self, row: i64)`.

`v11_to_v12`: `add_column(tasks, fix_checked_at, TEXT)`, then
`UPDATE tasks SET fix_checked_at = ended_at WHERE ended_at IS NOT NULL AND fix_checked_at IS NULL`
(old fix tasks never fire). `fix_cooks`: for each row, if `status == "done"` and
`sous::fix_job(task_id)` names a scheduled job with a command and a check with streak > 0 and
the job is not held → `request_verify` + event `verify_requested` `{tenant, job, task: task_id, agent}`;
always `mark_fix_checked(row)`. Reuse `verify_fix`'s conditions (factor them into one
`fn wants_verify(&self, l, tenant, job) -> anyhow::Result<bool>`).

- [ ] **Step 1: Failing tests:**
  - `fix_cook_done_requests_a_verify_run`: bad check on `server`; a cook with task `fix-server` runs `done` → after a tick `jobs.verify_requested`; a second tick does nothing new (one event).
  - `fix_cook_failed_does_not_verify`; `fix_task_of_unknown_job_is_marked_and_ignored`; `fix_cook_after_recovery_does_not_verify`.
  - migrate test: a v11 file with an ended `fix-x` task → v12, the task has `fix_checked_at`.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `cargo test` → PASS; clippy clean.
- [ ] **Step 5:** Commit `feat(inspector): a fix-<job> cook's done runs the check`.

### Task 4: The fix cook's brief

**Files:**
- Modify: `templates/cook-preamble.md` (placeholder `{fix_rule}` after rule 5), `src/commands/spawn.rs` (`prepare`)

**Interfaces:**
- Consumes: `sous::fix_job`.

`fix_rule` for task `fix-<job>` (empty otherwise):
"   - This task fixes the scheduled check `<job>`. Run `kitchen done --status done` only once the
fix is live (deployed where the check looks) and you checked it: kitchen then runs the check at
once. Not live yet: say what is left and do not call `done`. A fix that cannot go live:
`--status failed` with the reason."

- [ ] **Step 1: Failing test** `fix_task_brief_says_done_only_when_live` (spawn tests): spawn with task `fix-server` → brief contains "only once the fix is live" and `` `server` ``; task `T-1` → does not.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat(spawn): the fix cook's brief`.

### Task 5: Inspector stages `in work` and `verify`

**Files:**
- Modify: `src/tui/inspector.rs` (`EscStage`, `stage`, `esc_path`), `src/tui/view/inspector.rs` (colors), tests in `src/tui/view/tests.rs`

**Interfaces:**
- Produces: `EscStage::InWork { cook: String }`, `EscStage::Verify`; `fn fix_cook(m: &Model, tenant: &str, job: &str) -> Option<&Node>` (a live cook node of the tenant with `task_id == fix-<job>`).

`stage` order: Acked > SousAsks > OnPass > Verify (job `verify_requested`, check handed) >
InWork (handed, a live `fix-<job>` cook not done) > ToSous. Words: `◌ verify`, `◐ in work`
(column), blue; `→ sous` stays amber. `esc_path` (title `with the sous` when the hand-off was the
ladder's, i.e. `handed_at` set and no `question_id`): `→ sous <tenant> (ladder) · assigned fix-<job>`,
`cook <name> at work` / `cook <name> done`, `◌ verify run · next tick`. Urgency: InWork and
Verify as ToSous (1).

- [ ] **Step 1: Failing tests:** `ladder_hand_off_reads_to_sous` (`1 · → sous`), `fix_cook_at_work_reads_in_work` (`1 · ◐ in work`, path line `cook fix-server at work`), `verify_requested_reads_verify` (`◌ verify`), `ladder_shows_sous_step` (`1st FAIL  sous`).
- [ ] **Step 2:** FAIL. **Step 3:** implement per the canvas. **Step 4:** PASS, clippy.
- [ ] **Step 5:** Commit `feat(tui): in work and verify on the inspector`.

### Task 6: Docs and a lab run

**Files:**
- Modify: `skills/kitchen-sous/SKILL.md` (a ladder hand-off: what to do with `fix-<job>`), `README.md` (ladder reactions list), `docs/superpowers/specs/2026-11-23-kitchen-inspector-design.md` §8 table (row `sous`), `AGENTS.md` Status (one bullet: "Not yet run live; reload migrates the live ledger to v12: author's call").
- Create: `docs/acceptance/2026-12-05-sous-reaction-lab.md`

- [ ] **Step 1:** Edit the docs.
- [ ] **Step 2:** Lab: throwaway home with a tenant whose job script FAILs, ladder `{1 = "sous", 2 = "escalate"}`, a sous running; see the prompt and the assignment; spawn `fix-<job>` cook stub, `kitchen done --status done`, flip the script to PASS → verify run recovers. Record in the acceptance log.
- [ ] **Step 3:** `cargo test`, clippy, lab suite green. Commit `docs: the sous reaction`; push.
