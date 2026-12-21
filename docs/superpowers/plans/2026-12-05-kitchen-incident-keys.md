# Incident keys Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** an acked check speaks again when its script reports a key it has not seen in the
incident; scripts without keys behave as today.

**Architecture:** envelopes gain optional `keys`; `CheckResult` carries them; `react::step`
compares them with `CheckState.keys` (ledger v14) and, on an acked check with a new key,
starts a clean incident (`Fire::NewIncident`). The inspector shows the run's `new_keys`.

**Tech Stack:** Rust, rusqlite, ratatui; bash/python on the acme side.

**Spec:** `docs/superpowers/specs/2026-12-05-kitchen-incident-keys-design.md`

## Global Constraints

- A key: at most 200 characters; an envelope: at most 500 keys; past either, that envelope's
  keys are ignored and the run's reason gets `keys ignored: <check>`.
- At most 1000 keys per incident; at the cap no key is added and none lifts the ack; event
  `keys_full` once per incident.
- `keys` NULL = no keyed result yet in this incident; `[]` = a known empty set.
- A result without `keys` never changes the stored keys.
- No "recovered" notification when a new incident replaces an acked one.
- Log line: `↻ new after ack: k1, k2, k3 +N` (3 keys, then `+N`), amber.
- Event `new_incident` {tenant, job, check, run, keys (at most 20)}.
- Report question key: `<tenant>/<job>/<check> report`.
- Ledger v14 in its own step; earlier fills run only when the file passes their version.
- TDD with `FakeHerdr` + in-memory ledger; `cargo test` and `cargo clippy --all-targets` green
  before each commit. Never run the dev build against `C:\Users\you\kitchen-home`.

## Review Focus

- An acked check whose first keyed result arrives after the upgrade must stay acked (stored NULL
  → baseline). Test in Task 3.
- A key that leaves and returns while acked must stay silent. Test in Task 3.
- An old script (no `keys`) on an acked check with stored keys must not clear them. Test in
  Task 3.
- `<job>!run` UNKNOWN (no keys) during an acked keyed incident leaves the keys and the ack.
  Test in Task 4.
- Two envelopes of one check in either order give the same keys. Test in Task 1.

---

### Task 0: Canvas

**Files:** Modify `docs/design/canvas/Inspector.dc.html`; publish through the Artifact tool
(read the artifact first); copy back.

- [ ] Add `escalation` option `new after ack`: the check row leaves `acked` (status red again,
  `1 · on the pass`), the log shows `↻ new after ack: 1733412345.001, 1733412399.120` amber, the
  escalation path starts anew. Show the author; build after.

### Task 1: Envelope keys

**Files:** Modify `src/inspector/envelope.rs` (`Envelope`, `CheckResult`, `read_outcome`);
every `CheckResult { … }` literal in `src/` gains `keys: None`.

**Interfaces:**
- Produces: `CheckResult.keys: Option<Vec<String>>` (sorted, deduplicated); `pub const
  KEY_MAX_LEN: usize = 200; pub const KEYS_PER_ENVELOPE: usize = 500;`

- [ ] **Step 1: failing tests** in `envelope.rs` tests:
  - `keys_are_read_and_sorted`: `{"check":"a","verdict":"FAIL","keys":["b","a","b"]}` → `keys == Some(["a","b"])`.
  - `no_keys_field_is_none`: the existing `env()` → `keys == None`.
  - `duplicate_envelopes_union_bad_keys_in_any_order`: `FAIL[A]` + `FAIL[B]` and `FAIL[B]` +
    `FAIL[A]` → both `Some(["A","B"])`; `UNKNOWN[A]` + `FAIL[B]` → verdict FAIL, keys `["A","B"]`;
    `FAIL[A]` + `PASS[B]` → `["A"]`.
  - `accepted_envelope_keys_are_dropped`: `accept = { a = "FAIL" }`, `FAIL[A]` → `keys == None`.
  - `oversized_keys_are_ignored`: a 201-char key → `keys == None` and
    `run_failure.is_none()`, the outcome's `notes` contains `keys ignored: a`.
- [ ] **Step 2:** `cargo test --lib envelope` → FAIL (no field).
- [ ] **Step 3:** implement. `Envelope.keys: Option<Vec<String>>` (`#[serde(default)]`); add
  `Outcome.notes: Vec<String>` for the ignored-keys line (the caller appends it to the run's
  reason). Union only from FAIL/UNKNOWN/WARN, non-accepted envelopes; `Some` only if at least
  one such envelope had a `keys` field.
- [ ] **Step 4:** `cargo test` → PASS; clippy clean.
- [ ] **Step 5:** commit `feat(inspector): envelopes may carry incident keys`.

### Task 2: Ledger v14

**Files:** Modify `src/ledger/migrate.rs`, `src/ledger/jobs.rs` (`CheckState`, `Triage`,
`STATE_COLS`, `state_row`, `put_check_state`, `record_result`, `results`).

**Interfaces:**
- Produces: `CheckState.keys: Option<Vec<String>>` (column `check_state.keys` TEXT JSON);
  `CheckState.keys_full: bool` is NOT stored: derive from `keys.len() >= 1000`;
  `Triage.keys: Option<Vec<String>>` (`#[serde(default)]`, inside the triage JSON);
  `record_result(run_id, tenant, job, r, streak, reaction, new_keys: Option<&[String]>)`;
  `results(run_id)` rows gain `new_keys: Option<Vec<String>>` (the TUI tuple grows a 4th field
  or the row becomes a struct: builder's call, one place).
- `SCHEMA_VERSION = 14`; `fn v13_to_v14(conn)` adds `check_state.keys TEXT`,
  `check_results.new_keys TEXT` via `add_column`.

- [ ] **Step 1: failing tests**:
  - `migrate.rs`: `v13_file_gains_keys_and_keeps_pending_verify`: build a v13 file (current
    schema, `user_version = 13`) with an acked `check_state` row and a finished `fix-server`
    task with `fix_checked_at` NULL; open; version 14, row still acked, `keys` NULL,
    `fix_checked_at` still NULL.
  - `jobs.rs`: `keys_round_trip` (NULL, `[]`, `["a"]`), `triage_keys_round_trip`,
    `new_keys_recorded_with_a_result`.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement; `step()` calls `v13_to_v14` after `schema_v13.sql`.
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** commit `feat(ledger): v14 incident keys`.

### Task 3: The rules in `react::step`

**Files:** Modify `src/inspector/react.rs`.

**Interfaces:**
- Consumes: `CheckResult.keys`, `CheckState.keys`.
- Produces: `Fire::NewIncident { report_qid: Option<i64>, keys: Vec<String> }` (`name()` =
  `"new_incident"`), emitted before the new incident's ladder fire; `Fire::KeysFull`
  (`"keys_full"`); `pub const KEYS_PER_INCIDENT: usize = 1000;`

- [ ] **Step 1: failing tests** in `react.rs` (`ladder = { 1 = "escalate", 3 = "page_me" }`):
  - `first_keys_are_a_baseline`: acked state, keys NULL, FAIL[A,B] → still acked, keys
    `[A,B]`, no `NewIncident`.
  - `a_new_key_on_an_acked_check_starts_a_new_incident`: acked, keys `[A]`, streak 4,
    `question_id = Some(7)`, `report_qid = Some(8)`, `cook_id`, `handed_at`, `paged_at` set;
    FAIL[A,B] → fires `[NewIncident{report_qid: Some(8), keys: ["B"]}, Escalate]`; state
    streak 1, `acked_at/question_id/cook_id/handed_at/paged_at/triage` None, `since` = now,
    keys `[A,B]`.
  - `a_key_that_returns_is_not_new`: acked, keys `[A,B]`; FAIL[B] then FAIL[A,B] → no
    `NewIncident`, still acked.
  - `not_acked_keys_grow_and_the_ladder_runs_as_today`.
  - `a_result_without_keys_keeps_them`: acked, keys `[A]`; FAIL (keys None) → keys `[A]`.
  - `pass_clears_the_keys`.
  - `keys_full_stops_growth_and_new_incidents`: keys of 1000, acked; FAIL[new] → no
    `NewIncident`, keys unchanged, fires `KeysFull` once (a second run: no fire).
  - `warn_keys_wait_in_the_triage`: acked, keys `[A]`; WARN[B] → still acked, triage
    `keys == Some([B])`, stored keys `[A]`.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement in `step` for FAIL/UNKNOWN with `Some(keys)`: compute `new` before
  growing; NULL → baseline; acked && new non-empty && not full → rebuild with
  `CheckState::new`, carry the union, then fall through to the usual FAIL branch from streak 0.
  `KeysFull` fires when growth hits the cap and `prev` was below it.
- [ ] **Step 4:** `cargo test --lib react` → PASS.
- [ ] **Step 5:** commit `feat(inspector): a new key starts a new incident on an acked check`.

### Task 4: Carrying it out in `exec.rs`

**Files:** Modify `src/inspector/exec.rs` (`act`, `apply`, `react_job`, `triage`,
`finished` for `Outcome.notes`), `src/inspector/answer.rs` if needed.

**Interfaces:**
- Consumes: `Fire::NewIncident`, `Fire::KeysFull`, `record_result(…, new_keys)`,
  `Triage.keys`.

- [ ] **Step 1: failing tests** (harness `H`, acme-like ladder `1 = "escalate", 2 =
  "escalate", 3 = "page_me"`):
  - `an_acked_check_with_a_new_key_goes_back_on_the_pass`: FAIL[A] → question Q1; ack;
    FAIL[A] → nothing; FAIL[A,B] → a new open question Q2 ≠ Q1, no `recovered`
    notification, event `new_incident` with `["B"]`, `results(run)` has `new_keys = ["B"]`.
  - `run_failure_during_a_keyed_incident_keeps_keys_and_ack`: acked keys `[A]`; a run exiting 2
    → `<job>!run` UNKNOWN; disk state keys `[A]`, still acked.
  - `a_new_incident_closes_the_old_report_question`: open report question → closed
    `new incident`.
  - `a_new_key_on_a_verify_run_gets_its_ladder`: verify run with FAIL[A,B] on an acked A →
    the check escalates; it is not in the `fix did not hold` question.
  - `a_triaged_fail_applies_the_warn_keys`: acked keys `[A]`; WARN[B]; triage fail → new
    incident, Q2.
  - `ignored_keys_reach_the_run_reason`.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement: `act` handles `NewIncident` (close `report_qid` with
  `new incident`, log event, remember keys for `record_result`) and `KeysFull` (event);
  `apply` passes `new_keys`; `react_job` on a verify run keeps `jf.escalate` / `jf.hire` /
  `jf.sous` for checks that fired `NewIncident` and leaves them out of `fix_did_not_hold`
  (carry the set in `JobFires.renewed: Vec<String>`); `triage` builds the FAIL with
  `t.keys`.
- [ ] **Step 4:** `cargo test` → PASS; clippy clean.
- [ ] **Step 5:** commit `feat(inspector): carry out new incidents`.

### Task 5: Questions

**Files:** Modify `src/commands/jobs.rs` (`report`), `src/inspector/exec.rs` (`escalate`),
`src/ledger/jobs.rs` (`set_question_text`), `src/lang.rs`.

**Interfaces:**
- Produces: `Ledger::set_question_text(id: i64, text: &str)`; report key
  `format!("{tenant}/{job}/{check} report")`.

- [ ] **Step 1: failing tests**:
  - `jobs.rs`: `a_report_question_has_its_own_key`: open report question for disk; a new
    escalation of disk opens a different question.
  - `exec.rs`: `a_check_joining_an_open_escalation_rewrites_its_text`: Q1 for disk open; cpu
    reaches `escalate` → Q1's text names disk and cpu with their newest messages; a
    notification is sent.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement; the rewritten text uses the same builder as a new multi-check
  escalation (`lang.bad_checks` + `brief::bad_lines`).
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** commit `fix(inspector): one question per escalation, reports apart`.

### Task 6: The board

**Files:** Modify `src/tui/runtime.rs` (load results for the listed runs that have
`new_keys`, or load `new_keys` per run), `src/tui/inspector.rs` (`log_lines`),
`src/tui/view/tests.rs`.

- [ ] **Step 1: failing test** `a_new_incident_shows_in_the_log`: a run with
  `new_keys = ["k1","k2","k3","k4"]` → a log line `↻ new after ack: k1, k2, k3 +1` in AMBER,
  still shown when a newer run exists.
- [ ] **Step 2:** run → FAIL.
- [ ] **Step 3:** implement (`LogColor::Warn`).
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** commit `feat(tui): the log shows a new incident after ack`.

### Task 7: Docs and acme

**Files:** `README.md` (envelope fields), `templates/` sous skill's envelope contract,
`AGENTS.md` status line, the inspector spec's ack paragraph;
`C:\projects\acme-docs\scripts\checks\slack_alerts.py` (`emit` gains `keys`; mode
`emergency` passes `[m["ts"] for m in open_]`).

- [ ] **Step 1:** edit docs; run `python slack_alerts.py emergency --hours 2` by hand in
  acme (needs its `.env`) and check a line carries `"keys":[…]` with every open alert.
- [ ] **Step 2:** commit in each repo (acme: its own conventions; ask before pushing there).

### Acceptance (lab)

- [ ] In `kitchen-lab` with a stub script: FAIL[A] → question; ack; FAIL[A] silent; FAIL[A,B]
  → a new question; the inspector shows `↻ new after ack: B`. Log in
  `docs/acceptance/2026-12-05-incident-keys-lab.md`. Live reload (v14): the author's call.
