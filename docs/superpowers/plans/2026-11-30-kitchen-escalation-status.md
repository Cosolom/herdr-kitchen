# Escalation status, the sous's report, the inspector per the canvas — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** an escalated check shows where it is (pass, sous, report, ack); the sous brings its
finding back with `kitchen jobs report`, which puts the author's decisions on the pass and
carries them out. The inspector tab is redrawn to match `Inspector.dc.html`.

**Architecture:**
- **Ledger:** schema v7 adds four `check_state` columns.
- **New command:** `commands::jobs::report` records the note and opens a check question.
- **Answers:** `inspector::answer` tells an escalation from a report by
  `check_state.report_qid` and executes the report's options (ack, assign via
  `commands::assign::assign`).
- **The board:** the TUI model derives the escalation path from `check_state` plus the
  questions it names; the view draws the canvas layout.

**Tech Stack:** Rust, rusqlite, clap, ratatui; tests with `FakeHerdr` / `Kit` and an in-memory
ledger.

**Spec:** `docs/superpowers/specs/2026-11-30-kitchen-escalation-status-design.md` (extends
`2026-11-23-kitchen-inspector-design.md` §8). Canvas: `docs/design/canvas/Inspector.dc.html`.

## Global Constraints

- Work on `main` in this checkout. After every task, `cargo test` and
  `cargo clippy --all-targets` are green.
- Never run a dev build against `KITCHEN_HOME=C:\Users\you\kitchen-home`: v7 would migrate the live ledger.
  Live runs only in `kitchen-lab`.
- Code comments and docs in English.
- **Option texts,** verbatim:
  - `Ack: stop paging, keep watching`;
  - `Ack and assign the fix to sous`;
  - `Assign the fix, keep watching`.
- **Report question text:** `sous <tenant> on <job>/<check>: <note>`, plus `\nFix: <fix>`
  when given.
- **Assignment id** `fix-<job>`, its note = the `--fix` text.
- **Close reasons:** `reported` when a report replaces an open escalation; `recovered` on
  recovery.
- **REACTION stage words:** `on the pass`, `→ sous`, `sous asks`, `acked`.

## Review Focus

- **A report on a check that has never been escalated** (the sous noticed it). Record the
  note; if the check is bad and not acked, open the report question. Test in Task 3.
- **A second report while the first report question is still open.** Replace it: close the
  old one as `reported`, open the new one, and point `report_qid` at it. Test in Task 3.
- **Answering a report after the check recovered.** Recovery closed the question, so the
  answer is refused as "already closed" (the existing `mark_answered` guard). Test in Task 4.
- **Assign the fix when no sous runs.** `assign` still records the assignment and says
  "no sous running"; the answer succeeds. Test in Task 4.
- **A tenant whose `checks.toml` is broken.** The tenant line shows the file error, not
  "0 jobs"; the detail keeps working. Test in Task 6.

---

### Task 1: Ledger v7 and the state fields

**Files:**
- Create: `src/ledger/schema_v7.sql` (empty, or comment only; the columns go through `add_column`)
- Modify: `src/ledger/migrate.rs` (`SCHEMA_VERSION = 7`, `v6_to_v7`)
- Modify: `src/ledger/jobs.rs` (`CheckState`, `STATE_COLS`, `state_row`, `put_check_state`, new fns)
- Test: `src/ledger/migrate.rs`, `src/ledger/jobs.rs` tests

**Interfaces:**
- **Produces:**
  - `CheckState` gains `note: Option<String>`, `noted_at: Option<DateTime<Utc>>`,
    `report_qid: Option<i64>`, `handed_at: Option<DateTime<Utc>>`, all `None` in
    `CheckState::new`;
  - `Ledger::report_state(&self, qid: i64) -> anyhow::Result<Option<CheckState>>`: the state
    whose `report_qid = qid`.

- [ ] **Step 1: Failing tests.**
  - `migrate::tests::v6_file_gains_the_v7_columns`: build a v6 file the way the existing v5→v6
    test does, open it, assert `user_version = 7` and that `pragma_table_info('check_state')`
    has `note`, `noted_at`, `report_qid` and `handed_at`.
  - `jobs::tests::state_round_trips_the_report_fields`: put a state with all four set, read it
    back equal.
  - `report_state(qid)` finds it; `report_state(999)` is `None`.
- [ ] **Step 2:** `cargo test ledger::` fails (fields missing).
- [ ] **Step 3: Implement.**
  - `v6_to_v7` adds the four columns with `add_column`.
  - Bump `SCHEMA_VERSION`.
  - Extend `STATE_COLS` and `state_row`, and use 16 placeholders in `put_check_state`.
  - Fix every `CheckState { .. }` literal the compiler flags: they use `..CheckState::new(..)`
    or get the four `None`s.
- [ ] **Step 4:** `cargo test` and `cargo clippy --all-targets` are green.
- [ ] **Step 5:** Commit `feat(ledger): v7 check_state note, report question, handed_at`.

### Task 2: Handing to the sous records `handed_at`; recovery closes the report question

**Files:**
- Modify: `src/inspector/answer.rs` (`answer_check`, option 1 / text branch)
- Modify: `src/inspector/react.rs` (`Fire::Recovered`)
- Modify: `src/inspector/exec.rs:181-186`
- Test: the same files' tests

**Interfaces:**
- **Consumes:** Task 1 fields.
- **Produces:** `Fire::Recovered { question_id: Option<i64>, report_qid: Option<i64> }`.

- [ ] **Step 1: Failing tests.**
  - `answer::tests::forward_prompts_the_sous_with_the_check` also asserts
    `check_state("t","server","disk").handed_at.is_some()` and that the prompt contains
    `kitchen jobs report server/disk --note`.
  - `react::tests`: a state with `question_id: Some(9), report_qid: Some(11)` then a PASS gives
    `Fire::Recovered { question_id: Some(9), report_qid: Some(11) }`.
  - `exec::tests::recovery_closes_the_report_question`: both questions end `closed` with
    reason `recovered`.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3: Implement.**
  - After `mark_answered` in the forward branch, set `handed_at = now` on the state with
    `put_check_state`.
  - Append to the sous prompt, verbatim: `When you are done, run \`kitchen jobs report
    {job}/{check} --note "..."\` (add \`--fix "..."\` if the check or the system needs a
    change). Do not leave the finding only in this chat.`
  - `exec` closes both ids on recovery.
- [ ] **Step 4:** Green.
- [ ] **Step 5:** Commit `feat(inspector): record the hand-off to the sous; recovery closes the report`.

### Task 3: `kitchen jobs report`

**Files:**
- Modify: `src/commands/jobs.rs` (new `report`; factor the target parsing out of `ack` into
  `fn resolve_check(ctx, target) -> anyhow::Result<(String, String, String)>`)
- Modify: `src/ledger/jobs.rs` (`open_check_question` gains a sibling, see below)
- Modify: `src/main.rs` (`JobsCmd::Report { target: String, #[arg(long)] note: String, #[arg(long)] fix: Option<String> }`)
- Modify: `src/inspector/answer.rs` (`pub fn report_options(fix: bool) -> Vec<String>`)
- Test: `src/commands/jobs.rs` tests

**Interfaces:**
- **Consumes:** Task 1 (`report_qid`, `note`, `noted_at`), `Ledger::open_check_question`,
  `Ledger::close_question`.
- **Produces:**
  - `commands::jobs::report(ctx: &Ctx, target: &str, note: &str, fix: Option<&str>) -> anyhow::Result<String>`;
  - `inspector::answer::report_options(fix: bool) -> Vec<String>`: `[ack]`, or with a fix
    `[ack, ack+assign, assign]`, the texts from Global Constraints.

**Target format.** The sous passes `<job>/<check>` or `<job>` (only when the job has one
check). The tenant is the caller's. `resolve_check` for `ack` keeps today's
`<tenant>/<job>/<check>` and `<tenant>/<check>` forms; `report` prefixes the caller's tenant
and reuses it.

- [ ] **Step 1: Failing tests** (`Kit`, a sous agent with a pane, a check state).
  - `report_from_the_human_is_refused`: no caller → error contains `only the tenant's sous`.
  - `report_from_another_tenants_sous_is_refused`.
  - `report_on_a_bad_check_opens_a_question`:
    - the state has `note == Some("false alarm")`, `noted_at` set, `report_qid == Some(q)`;
    - the question is `kind = check`, owner `human`, text
      `sous t on server/disk: false alarm`, options `[ack]`, `type_option = 2`;
    - the event `check_report` is logged.
  - `report_with_fix_offers_three_options`: the text ends `\nFix: clear the lock`; there are
    3 options.
  - `report_after_recovery_only_notes`: streak 0 → no question, the output says
    `noted; the check is green`.
  - `report_after_ack_only_notes`.
  - `report_replaces_an_open_escalation`: the escalation question is open → it ends `closed`
    with reason `reported`, and the new question is open.
  - `second_report_replaces_the_first` (Review Focus).
  - `report_on_a_never_escalated_check` (Review Focus): `question_id` is `None` → the question
    still opens.
- [ ] **Step 2:** `cargo test commands::jobs` fails.
- [ ] **Step 3: Implement.**
  - **Caller:** must be `Role::Sous`; the target's tenant is the caller's tenant.
  - **Previous questions:** close an open escalation (`question_id`) or an open previous
    report (`report_qid`) as `reported` first, so the `check_key` uniqueness lets the new one
    in.
  - **Open it:** `open_check_question(tenant, sous.id, key, text, &report_options(fix.is_some()))`.
  - **Note storage:** `note` is the note, plus `\nFix: <fix>` when given, so Task 4 can read
    the fix back.
  - **Output:** `reported {job}/{check}: pass #{q}`.
- [ ] **Step 4:** Green; `kitchen jobs report --help` shows the flags.
- [ ] **Step 5:** Commit `feat(jobs): kitchen jobs report — the sous brings a check's finding to the pass`.

### Task 4: Answering a report

**Files:**
- Modify: `src/inspector/answer.rs` (`answer_check` dispatches to `answer_report` when
  `ctx.ledger.report_state(q.id)?` is `Some`)
- Test: `src/inspector/answer.rs` tests

**Interfaces:**
- **Consumes:** `report_state` (Task 1), `report_options` (Task 3),
  `commands::assign::assign(ctx, tenant, task, note)`, `Ledger::ack_check`.
- **Produces:** `fn answer_report(ctx: &Ctx, q: &Question, s: &CheckState, reply: &Reply) -> anyhow::Result<String>`.

- [ ] **Step 1: Failing tests.** A report question is opened through `commands::jobs::report`
  from a sous pane, then answered as the human (`k.ctx(None)`).
  - **Option 1 without a fix:** `acked_at` is set, the question is `answered` with answer
    `ack`, nothing is prompted.
  - **Option 2 with a fix:**
    - `acked_at` is set;
    - `ledger.pending_assignments("t")` (or the existing reader `assign` tests use) has
      `fix-server`;
    - the sous got a prompt containing `fix-server` and `clear the lock`;
    - the answer is `ack, assigned fix-server`.
  - **Option 3:** assigned, `acked_at` stays `None`; the answer is `assigned fix-server`.
  - **Free text:** the sous is prompted with `The human says: <text>`; the answer is
    `to sous: <text>`.
  - **`report_answer_after_recovery_is_refused`** (Review Focus): the question is closed →
    the error contains `already closed`.
  - **`assign_without_a_sous_still_records`** (Review Focus).
  - **Option 4 with no fix** (out of range) is refused.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3: Implement.**
  - Mark the question answered before acting, as `answer_check` does.
  - The assign note is the `--fix` text: split `state.note` on the first `\nFix: ` (Task 3
    stores it that way).
- [ ] **Step 4:** Green.
- [ ] **Step 5:** Commit `feat(inspector): carry out the author's answer to a sous report`.

### Task 5: The sous skill and docs

**Files:**
- Modify: `skills/kitchen-sous/SKILL.md`: a new section `## Escalated checks` after
  "Scheduled jobs", and the line "Running, pausing or acking a job is for the human and the
  chef" stays.
- Modify: `README.md` (commands table: `kitchen jobs report`)
- Modify: `docs/superpowers/specs/2026-11-23-kitchen-inspector-design.md` §8 (one line
  pointing at the new spec)
- Test: `cargo test` (skills are embedded; an existing test checks the managed marker)

The section says, in this order:
1. Kitchen prompts you with "The human hands you an escalated scheduled check". Investigate
   read-only, within this tenant's rules, and cheaply: the run directory, logs, the channel.
2. Do not fix anything yourself and do not ack.
3. Finish with `kitchen jobs report <job>/<check> --note "<one line: what it is>"`.
   - Add `--fix "<what to change>"` when the check's script or the system needs a change.
   - Kitchen puts your finding on the pass with the author's options and carries out the
     answer. A `fix-<job>` assignment then reaches you as any assigned task.
4. Never leave the finding only in this chat.

- [ ] **Step 1:** Edit the skill and docs.
- [ ] **Step 2:** `cargo test` is green.
- [ ] **Step 3:** Commit `docs: the sous reports escalated checks with kitchen jobs report`.

### Task 6: TUI model — escalation path, stage, tenant line

**Files:**
- Modify: `src/tui/model.rs` (`InspData.questions: HashMap<i64, Question>`)
- Modify: `src/tui/runtime.rs` (`load_insp`: load every `question_id` / `report_qid` named by
  a state with `ledger.question(id)`)
- Modify: `src/tui/inspector.rs` (`InspRow`, `InspDetail`, `rows`, `detail`, new `tenant_line`)
- Test: `src/tui/inspector.rs` tests or `src/tui/view/tests.rs` model-level tests

**Interfaces:**
- **Consumes:** Task 1 fields.
- **Produces:**
  - `pub enum EscStage { OnPass, ToSous, SousAsks, Acked }` with
    `fn word(self) -> &'static str` returning the Global Constraints words;
  - `InspRow.stage: Option<EscStage>`, which replaces `InspRow.question`;
  - `pub struct EscStep { pub at: DateTime<Utc>, pub text: String, pub open: bool }`;
  - `InspDetail` gains:
    - `escalation: Option<(i64, Vec<EscStep>)>` (the escalation's id and its path), replacing
      `question`;
    - `sub: String`;
    - `kind_line: String` (`check · job <job>`);
    - `ladder: Vec<LadderStep>` with
      `pub struct LadderStep { pub when: String, pub reaction: String, pub fired: bool, pub now: bool }`;
    - `log: Vec<LogLine>` with
      `pub struct LogLine { pub at: String, pub status: String, pub color: LogColor, pub text: String }`
      and `pub enum LogColor { Fail, Ok, Reaction, Dim }`;
    - `linked: Vec<(String, String, bool)>` (ref, text, open);
  - `pub fn tenant_line(m: &Model, tenant: &str) -> String`.

**Rules.**
- **Path:**
  - `on the pass` at `escalated_at`;
  - `→ sous <tenant>` at `handed_at`;
  - `sous: <note first line>` at `noted_at`;
  - `asks you: #<report_qid>` at `noted_at` while it is open, else `asked #<id>`;
  - `ack` at `acked_at`.
- **Open:** a step is `open` when its question is `open` or `delivery_failed`. A snoozed one
  shows `snoozed till HH:MM`.
- **Stage:**
  - `Acked` if `acked_at` is set;
  - else `SousAsks` if the report question is open;
  - else `OnPass` if the escalation question is open;
  - else `ToSous` if `handed_at` is set;
  - else `None`.
- **Ladder `when`:**
  - `1st FAIL`, `2nd FAIL`, `3rd FAIL`, `Nth FAIL`;
  - the step equal to the page step, when `page_after` is set, gets `Nth or <page_after>`
    (`3rd or 30m`);
  - `fired` = step < streak; `now` = step == streak.
- **Sub line:**
  - check: `[severity <s> · ]<command joined by spaces> · run HH:MM · <secs>s`, from the
    newest run's start and end;
  - checkup: `skill <skill> · <command>`;
  - routine: `<schedule>`.
- **Tenant line:**
  - `.kitchen/checks.toml · <n> jobs · <m> checks`, plus ` · prod: read (<job ids>)` when any
    job has `prod`;
  - with a file error: `.kitchen/checks.toml: <error>`;
  - for `chef`: `kitchen.toml · ...`.

- [ ] **Step 1: Failing tests.** Extend `insp_inputs()`: the acme/server/disk state has
  `escalated_at`, `handed_at`, `note`, `noted_at` and `report_qid: Some(2)`, and
  `insp.questions` holds #1 answered and #2 open.
  - `escalation_path_lists_each_step`: 4 steps, texts `on the pass`, `→ sous acme`,
    `sous: <note>`, `asks you: #2`; only the last is open.
  - `stage_follows_the_newest_open_step`: covers the four cases.
  - `ladder_marks_fired_and_now`.
  - `tenant_line_counts_jobs_and_checks`.
  - `tenant_line_shows_a_file_error` (Review Focus).
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement; `load_insp` fills `questions`.
- [ ] **Step 4:** Green (the view still compiles: adapt `draw_detail` minimally here, Task 8
  redraws it).
- [ ] **Step 5:** Commit `feat(tui): inspector model knows the escalation path and stage`.

### Task 7: TUI view — tenant list, tenant line, table

**Files:**
- Modify: `src/tui/view/inspector.rs` (`tenant_spans`, `draw_tenants`, `draw`, `draw_table`)
- Modify: `src/tui/theme.rs` only if a `BAR` glyph constant is missing (`▌`, cream `SOUS`)
- Test: `src/tui/view/tests.rs` (render at 160×40 and at 90×30)

**Rules (spec "The inspector tab matches the canvas").**
- **Tenant row:** `▌` (selected, cream) or space, verdict glyph (colored), chip, name filling
  the room, counts `a·b·c·d` dim. The header is `TENANT · ✓ ▲ ✕ ?`. The strip under 100
  columns uses the same spans.
- **Above the header:** the tenant line from Task 6: chip, bold name, dim text.
- **Name column:** `min(40, max(longest name incl. tree prefix) + 2)`, at least 12; the other
  columns follow in `W` order.
- **Rows:** job rows bold cream, check rows `TEXT`. The selected row gets `▌` in cream and
  the background.
- **Reaction column:**
  - `<streak> · <stage word>` when `stage` is set, else `<streak> · <ladder reaction>`;
  - colors: `on the pass` and `sous asks` red, `→ sous` amber, `acked` dim.

- [ ] **Step 1: Failing tests.**
  - `inspector_tenant_rows_follow_the_canvas`: the line containing `acme` reads glyph before
    `ACM`, contains `·` counts and not `✓0 ▲`; `bot-b` is not cut at 160 columns.
  - `inspector_shows_the_tenant_line`: `.kitchen/checks.toml · 2 jobs`.
  - `inspector_name_column_is_capped`: at 200 columns, `KIND` starts at or before column
    `28 + 1 + 40 + 1`.
  - `inspector_reaction_shows_the_stage`: the disk row contains `2 · sous asks`.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Green, including the narrow-layout tests.
- [ ] **Step 5:** Commit `feat(tui): inspector tenants and table per the canvas`.

### Task 8: TUI view — the detail panel per the canvas

**Files:**
- Modify: `src/tui/view/inspector.rs` (`draw_detail`)
- Test: `src/tui/view/tests.rs`

**Order and look, from the canvas.**
1. **Title:** glyph, bold cream name, dim `kind_line`.
2. **Sub:** dim, wrapped.
3. **Message:** word-wrapped, at most 4 lines, then `…`.
4. **`LAST RUNS`:** one glyph per run, each in its verdict color (`·` dim for none).
5. **`REACTION LADDER`:**
   - rows `when` (dim, 11 wide), the reaction in its color (`notify` dim, `create_task`
     blue, `run_runbook` text, `escalate` amber, `page_me` red), then `fired` dim or `◀ now`
     cream;
   - the `now` row on `SELECTED_BG`.
6. **`ESCALATION #N`:** `HH:MM` dim, then the text; an open step red, others dim except the
   sous note in `TEXT`; the note wraps.
7. **`LOG`:**
   - `HH:MM`, then the status colored by `LogColor` (`FAIL` red, `ok` green, `→` amber), then
     the text;
   - or the cook thread as today (`cook #N` header kept).
8. **`LINKED`:** `●` blue for a cook, red for an open question, then the ref (dim) and the
   text.
9. **`⏎ <run path>`** dim, last.

Section titles are uppercase dim. Lines wrap with the existing `fit`-style helper; add
`fn wrap(s: &str, w: usize, max: usize) -> Vec<String>` in `theme.rs` if none exists.

- [ ] **Step 1: Failing tests** (160×40, the disk row selected).
  - `detail_follows_the_canvas_order`: the y of `LAST RUNS` < `REACTION LADDER` <
    `ESCALATION #1` < `LOG`.
  - `detail_wraps_the_message`: a 200-character message appears whole over several lines.
  - `detail_ladder_marks_now_and_fired`.
  - `detail_strip_is_colored`: the cell of a `✕` has fg `RED`.
  - `detail_lists_linked_question`: `pass #2` present.
  - The old `on the pass: #` assertion is replaced.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Green; clippy clean.
- [ ] **Step 5:** Commit `feat(tui): inspector detail per the canvas, with the escalation path`.

### Task 9: Lab run and status

**Files:**
- Create: `docs/acceptance/2026-11-30-escalation-status-lab.md`
- Modify: `AGENTS.md` (Status: a bullet for this work), `docs/design/README.md` (Inspector row
  mentions the `escalation` prop)

- [ ] **Step 1: Lab run in `kitchen-lab`** (throwaway `KITCHEN_HOME`, inherited `HERDR_*`
  env removed, per AGENTS.md):
  1. A tenant with a stub check that FAILs, ladder `{1 = "escalate"}`.
  2. Answer "to sous"; the sous runs `kitchen jobs report <job> --note ... --fix ...`.
  3. Answer option 2.
  4. Check in `kitchen tui` that the inspector shows the four steps and `acked`, that the
     sous got `fix-<job>`, and that the stub turning PASS gives `recovered`.
- [ ] **Step 2:** Record the commands and what was seen in the acceptance file; update the docs.
- [ ] **Step 3:** Commit `docs: escalation status lab run`.

Reloading the live install (`scripts\reload.ps1`; migrates the live ledger to v7) is the
author's call: ask after Task 9.
