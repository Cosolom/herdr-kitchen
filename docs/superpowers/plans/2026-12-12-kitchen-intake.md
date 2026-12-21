# Intake Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `kitchen assign` turns a link or phrase into an `intake-N` task the sous resolves, and a bare number into `<task_prefix>-N`.

**Architecture:** One classifier in `src/intake.rs`; `assign_with` applies it (board and CLI share it); `spawn::names_of` refuses an `intake-*` task without `--ref`; skills and the board's box title follow.

**Tech Stack:** Rust, `FakeHerdr` + in-memory ledger tests (`commands::testkit::Kit`).

**Spec:** `docs/superpowers/specs/2026-12-12-kitchen-intake-design.md`

## Global Constraints

- Task id: ASCII letters, digits, `_` `.` `-`, a `-` not at either end. Bare number: ASCII digits only.
- Intake id: `intake-<N>`, N = 1 + the tenant's highest `intake-<digits>` in `assignments.task_id` and `tasks.id` (or 1).
- No ledger migration.

## Review Focus

- Text with surrounding spaces or a trailing note after a link: the whole text (task word + note) is the description.
- A number with `task_prefix` + `--session`: expands; a URL + `--session`: refused with a message naming a slug.
- Two intakes in a row get `intake-1`, `intake-2` (not both 1).
- `spawn --to` with an intake task and no `--ref`: refused like a hire.
- Existing slugs (`logs-cleanup`, `fix-sentry-sweep`, `T-5`) keep working unchanged.

---

### Task 1: Classifier and assign

**Files:**
- Create: `src/intake.rs` (+ `mod intake;` in `src/main.rs`/`lib.rs`)
- Modify: `src/config.rs` (Tenant: `pub task_prefix: Option<String>`), `src/commands/assign.rs`, `src/ledger/mod.rs`
- Test: in-file `#[cfg(test)]`

**Interfaces:**
- Produces: `pub enum Word { Id(String), Number(String), Other }`, `pub fn classify(word: &str) -> Word`, `pub fn is_intake(task: &str) -> bool`; `Ledger::next_intake(&self, tenant: &str) -> anyhow::Result<String>`.

- [ ] Tests: `classify("ACME-123")`, `classify("logs-cleanup")` → Id; `classify("123")` → Number; `classify("https://x/y")`, `classify("fix")`, `classify("-a")` → Other. Assign tests: URL + note → assignment `intake-1`, sous prompt contains the full text, `--ref`, "not a task id"; second → `intake-2`; `123` with `task_prefix="ACME"` → `ACME-123`; `123` without prefix → intake; URL with `--session` → error.
- [ ] Run, see them fail; implement; run `cargo test`, see pass.
- [ ] Commit.

### Task 2: Spawn refuses intake without --ref

**Files:** Modify `src/commands/spawn.rs` (`names_of`).
- [ ] Test: spawn with task `intake-1`, no ref → error mentioning `--ref`; with `--ref NOV-1` → cook named `NOV-1 <short>`. Same for `--to` (handoff uses `names_of`).
- [ ] Fail, implement, pass, commit.

### Task 3: Board, skills, docs

**Files:** `src/tui/view/input_box.rs:90` title `assign to {tenant} (TASK, number, link or text)`; `skills/kitchen-sous/SKILL.md` "Intake" paragraph; `skills/kitchen-chef/SKILL.md` free-form line; `README.md` `task_prefix`; `AGENTS.md` status line.
- [ ] Update view test expectations if any; `cargo test`, `cargo clippy --all-targets`; commit.
