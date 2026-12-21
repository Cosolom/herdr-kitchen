# Kitchen inspector (scheduled jobs) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each tenant's recurring work (script checks, checkups, agent routines) runs on its own schedule from the bus, reacts by a ladder, and shows on the board's inspector tab.

**Architecture:** A new `src/inspector/` module: job config and schedule parsing, envelope reading, a non-blocking process runner, a pure scheduler and a pure reaction stepper, and one glue type `Inspector` the bus calls on every tick. The ledger is the truth for what runs (a run row exists before any process or cook starts). Agent work goes through a typed internal hire path shared with `kitchen spawn` ("scheduled cook": child of the tenant's sous, no assignment, no retro). The board reads the new ledger tables and the job files; keys write requests the bus picks up.

**Tech Stack:** Rust 2024, rusqlite (ledger v3), chrono (local time), serde/toml, ratatui 0.30; no new dependencies (the cron parser is hand-written; process trees are killed with `taskkill` / `kill`).

**Spec:** `docs/superpowers/specs/2026-11-23-kitchen-inspector-design.md` (replaces §5.7 of `2026-11-20-kitchen-design.md`). Visual: canvas artboard `docs/design/canvas/Inspector.dc.html`. Revised after the Codex review of 2026-11-23 (author's calls at the end of the spec).

## Global Constraints

- Verdicts come only from scripts: `PASS`, `WARN`, `FAIL`, `UNKNOWN`, `N/A`. `UNKNOWN` is never OK.
- Job file: tenant `checks` path, else `<root>/.kitchen/checks.toml`; chef jobs: `[[job]]` in the home `kitchen.toml`, no `command` allowed there. `chef` is not a valid tenant id.
- Job id: first char `[a-z0-9]`, then `[a-z0-9._-]`. Run failures use the job-level check `<job>!run`.
- Schedule: `every <n>m|h|d` or five-field cron, local time. `catch_up` default `true`; missed runs run once, never replayed. Impossible crons are refused. Changing a schedule recomputes `next_due`.
- Script env: `KITCHEN_TENANT`, `KITCHEN_JOB`, `KITCHEN_RUN`, `KITCHEN_OUT`, `KITCHEN_PROD` (`read`, else removed from the inherited env). Cwd = tenant root. Default `timeout = "5m"`. Timeout kills the process tree.
- Envelopes, first found wins: `$KITCHEN_OUT/envs.jsonl`; stdout line `envelopes: <path>` (file inside the tenant root or the run dir); stdout JSON lines. What was read is copied to `$KITCHEN_OUT/envs.jsonl`. Fields `check`, `verdict`, `collected_at`, `metrics`, `evidence`, optional `message`.
- Run directory: `<root>/.kitchen/runs/<job>/<YYYYMMDD-HHMMSS>-<run_id>/`, runbook output in `runbook/` inside it; finished runs pruned after 14 days unless an open escalation points at them. Ledger keeps metadata only.
- Check state is keyed by `(tenant, job, check)`.
- Default ladder `{1 = "notify", 2 = "escalate", 3 = "page_me"}`; `page_me` repeats every 10 minutes until ack or recovery.
- Prod line (exact): "Read-only production access is approved for this scheduled run. Any change to production, ads, payments or data still needs an AskUserQuestion, unless this tenant's own skill documents a standing exception for it."
- No-prod line (exact): "No production access is approved for this run: work without it."
- The bus never blocks on a job: no waiting on a child process, no resume waits in the bus thread, at most 2 hires per tick.
- Isolation: a tenant's run output stays in its repo and reaches only that tenant's cooks; the chef sees escalations on the pass like any question; `kitchen report` (phase 3, not here) gets counts only.
- Code comments and docs in English. TDD with `FakeHerdr` + in-memory ledger; `cargo test` and `cargo clippy --all-targets -- -D warnings` green on every commit (CI runs Windows, Linux, macOS). `cargo test` takes one name filter: run several filters as separate commands.

## Review Focus

1. A script that hangs past its timeout, with a grandchild process → the whole tree is killed, the run is `UNKNOWN` "timeout" on `<job>!run`, the next run starts on schedule, and the next clean run turns `<job>!run` PASS (Task 4 `timeout_kills_the_whole_tree`, Task 8 `timeout_then_clean_run_recovers`).
2. `checks.toml` saved with a syntax error → last good jobs keep running; a file broken from the start shows its error with no jobs (Task 5 `bad_file_keeps_last_good_jobs`, `first_load_error_is_shown`).
3. Laptop asleep 10 hours with an `every 15m` job → exactly one catch-up run, and the next tick starts nothing more (Task 5 `long_gap_catches_up_once`).
4. The same check failing again while its escalation is open or its cook still works → one question and one cook in the ledger, and a sous dialog open at the same time is untouched (Task 8 `no_duplicate_escalation_or_cook`).
5. A tenant with no live sous and no workspace when a cook is due → the workspace is created, the cook is hired without a parent, an escalation falls back to a notification (Task 8 `escalate_without_sous_notifies`, Task 7 `hire_creates_a_missing_workspace`).

---

### Task 1: Job config and schedules

**Files:**
- Create: `src/inspector/mod.rs`, `src/inspector/config.rs`, `src/inspector/schedule.rs`, `src/inspector/envelope.rs` (the `Verdict` enum only)
- Modify: `src/lib.rs` (add `pub mod inspector;`)

**Interfaces:**
- Produces:
  - `schedule::Schedule::parse(&str) -> anyhow::Result<Schedule>`; `Schedule::next_after(&self, after: DateTime<Local>) -> DateTime<Local>`; `Schedule::is_every(&self) -> bool`; `Display` gives the label (`every 15m`, `0 9 * * *`).
  - `schedule::next_after_with<Tz: TimeZone>(s: &Schedule, after: DateTime<Tz>, tz: &Tz) -> DateTime<Tz>` (what `next_after` calls; tests drive DST resolution through `schedule::pick`).
  - `schedule::pick<T>(r: chrono::LocalResult<T>) -> Option<T>`: `Single` → it, `Ambiguous(a, _)` → `a` (earliest), `None` → `None` (the walker then tries the next minute).
  - `config::parse_duration(&str) -> anyhow::Result<Duration>` (`30s`, `5m`, `2h`, `1d`).
  - `config::Reaction { Notify, CreateTask, RunRunbook, Escalate, PageMe }` (serde snake_case).
  - `config::Kind { Check, Checkup, Routine }`, `config::Wake { OnFail, Always }`.
  - `config::Job { id, command: Option<Vec<String>>, schedule: Schedule, timeout: Duration, severity: Option<String>, ladder: BTreeMap<u32, Reaction>, page_after: Option<Duration>, skill: Option<String>, prompt: Option<String>, wake: Wake, prod: bool, catch_up: bool, enabled: bool, expects: Vec<String>, accept: HashMap<String, Verdict>, runbook: Option<Vec<String>> }` and `Job::kind(&self) -> Kind`.
  - `config::parse_jobs(text: &str) -> anyhow::Result<Vec<Job>>` (reads `[defaults]` `timeout`/`ladder` and `[[job]]`, ignores other keys); `config::parse_home_jobs(text) -> anyhow::Result<Vec<Job>>` (same, refuses `command` and `runbook`).
  - `config::jobs_path(t: &crate::config::Tenant) -> PathBuf`.
  - `envelope::Verdict { NA, Pass, Warn, Unknown, Fail }`, derive `Ord` in that order, serde from `"N/A" | "PASS" | "WARN" | "UNKNOWN" | "FAIL"`.

- [ ] **Step 1: Write the failing tests** in `schedule.rs` and `config.rs`:

```rust
#[test] fn every_parses_and_steps() {
    let s = Schedule::parse("every 15m").unwrap();
    assert_eq!(s.next_after(local(2026, 11, 23, 13, 45)), local(2026, 11, 23, 14, 0));
    assert!(s.is_every());
}
#[test] fn cron_next_weekday_evening() {
    let s = Schedule::parse("0 19 * * 1-5").unwrap();
    assert_eq!(s.next_after(local(2026, 11, 27, 19, 0)), local(2026, 11, 30, 19, 0)); // Fri → Mon
}
#[test] fn cron_lists_steps_and_sunday_seven() {
    let s = Schedule::parse("*/20 9,17 * * 7").unwrap();
    assert_eq!(s.next_after(local(2026, 11, 29, 9, 5)), local(2026, 11, 29, 9, 20));
}
#[test] fn cron_leap_day_finds_the_next_leap_year() {
    let s = Schedule::parse("0 0 29 2 *").unwrap();
    assert_eq!(s.next_after(local(2026, 3, 1, 0, 0)), local(2028, 2, 29, 0, 0));
}
#[test] fn bad_schedules_are_refused() {
    for bad in ["every", "every 0m", "61 * * * *", "* * *", "0 9 * * mon", "0 0 31 4 *", "0 0 30 2 *"] {
        assert!(Schedule::parse(bad).is_err(), "{bad}");
    }
}
#[test] fn pick_takes_single_or_earliest_and_skips_gaps() { /* LocalResult::{Single, Ambiguous, None} */ }
#[test] fn kind_follows_fields_and_defaults_apply() {
    let jobs = parse_jobs(r#"
        [defaults]
        timeout = "2m"
        ladder = { 1 = "notify", 2 = "create_task" }
        [[job]]
        id = "server"
        command = ["bash", "s.sh"]
        schedule = "every 15m"
        ladder = { 1 = "notify", 2 = "escalate", 3 = "page_me" }
        [[job]]
        id = "daily-checkup"
        command = ["bash", "c.sh"]
        skill = "daily-checkup"
        schedule = "0 9 * * *"
        prod = "read"
        accept = { "awin.activity" = "UNKNOWN" }
        [[job]]
        id = "daily-wrap"
        skill = "daily-wrap"
        schedule = "0 19 * * 1-5"
    "#).unwrap();
    assert_eq!(jobs.iter().map(|j| j.kind()).collect::<Vec<_>>(), [Kind::Check, Kind::Checkup, Kind::Routine]);
    assert_eq!(jobs[0].timeout, Duration::from_secs(120));
    assert_eq!(jobs[0].ladder[&3], Reaction::PageMe);       // job ladder replaces defaults
    assert_eq!(jobs[1].ladder[&2], Reaction::CreateTask);   // defaults.ladder
    assert!(jobs[1].prod && jobs[1].wake == Wake::OnFail && jobs[1].catch_up);
    assert_eq!(jobs[1].accept["awin.activity"], Verdict::Unknown);
}
#[test] fn invalid_jobs_are_refused() {
    // duplicate id; neither command nor skill/prompt; unknown prod value; id "..", ".x", "A";
    // ladder key "0" or "x"; run_runbook in the ladder without `runbook`
}
#[test] fn home_jobs_may_not_run_commands() { /* parse_home_jobs with command → Err */ }
```

`local(y, m, d, h, min)` is a test helper building `DateTime<Local>`.

- [ ] **Step 2: Run** `cargo test inspector::` → FAIL (module missing).
- [ ] **Step 3: Implement.**
  - Cron: five fields (minute 0-59, hour 0-23, day 1-31, month 1-12, weekday 0-7 with 7 = Sunday), each `*`, `n`, `a-b`, lists, `/step`; no names. Day-of-month and weekday combine as in classic cron (either matches when both are restricted).
  - `parse` refuses a cron with no possible date: weekday unrestricted and no listed day exists in any listed month (Feb has 29).
  - `next_after` walks naive local minutes from `after + 1 min` truncated, jumping to the next day's 00:00 when the date does not match. Each candidate goes through `pick(tz.from_local_datetime(..))`; `None` (a skipped hour) moves on a minute, so a skipped time runs at the first minute after the gap. The horizon is 8 years, enough for any possible cron.
  - `every N` → `after + N` in absolute time.
  - Ladder keys are read as strings and parsed to `u32 >= 1` (toml gives string keys).
  - `prod` accepts only `"read"`.
- [ ] **Step 4: Run** `cargo test inspector::` → PASS; `cargo clippy --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit** `feat(inspector): job config and schedules`.

### Task 2: Envelopes and verdicts

**Files:** Modify `src/inspector/envelope.rs`.

**Interfaces:**
- Consumes: `Job` (Task 1).
- Produces:
  - `Exit { Code(i32), Timeout, Failed(String) }`.
  - `CheckResult { check: String, verdict: Verdict, message: String, accepted: bool }`.
  - `Outcome { checks: Vec<CheckResult>, run_failure: Option<CheckResult> /* check "<job>!run" */, verdict: Verdict }`.
  - `read_outcome(job: &Job, exit: &Exit, root: &Path, out_dir: &Path, stdout: &str, truncated: bool) -> Outcome`; it writes `out_dir/envs.jsonl` when envelopes came from elsewhere.
  - `run_check(job_id: &str) -> String` (`"<job>!run"`).
  - `Verdict::glyph(self) -> &'static str` (`✓ ▲ ✕ ? ·`) and `Verdict::as_str`.

- [ ] **Step 1: Failing tests:**

```rust
#[test] fn job_verdict_is_worst_of_its_checks() { /* PASS, WARN, FAIL → Fail */ }
#[test] fn all_na_is_na() { /* two N/A lines → Verdict::NA */ }
#[test] fn duplicate_check_counts_once_worst() { /* disk PASS, disk FAIL → one disk FAIL */ }
#[test] fn file_wins_over_stdout() { /* envs.jsonl with PASS, stdout FAIL line → Pass */ }
#[test] fn envelopes_line_points_to_the_file() {
    // stdout "== host ==\n…\nenvelopes: <root>/x/envs.jsonl" → read that file; out_dir/envs.jsonl now exists
}
#[test] fn envelopes_line_outside_root_and_run_dir_is_unknown() { /* path in another temp dir → run_failure "envelopes outside the tenant" */ }
#[test] fn nonzero_exit_is_a_run_failure() {
    let o = read_outcome(&job("server"), &Exit::Code(2), root, dir, "", false);
    let f = o.run_failure.unwrap();
    assert_eq!((f.check.as_str(), f.verdict), ("server!run", Verdict::Unknown));
    assert!(f.message.contains("exit 2"));
    assert_eq!(o.verdict, Verdict::Unknown);
}
#[test] fn timeout_no_envelopes_and_truncation_are_run_failures() { /* "timeout"; Code(0)+nothing → "no envelopes"; truncated → "output cut at 1 MiB" */ }
#[test] fn garbage_line_is_a_run_failure_with_line_number() { /* "line 2: not an envelope" */ }
#[test] fn missing_expected_check_is_unknown_and_never_accepted() {
    // expects ["a", "b"], accept b = UNKNOWN, only a sent → b UNKNOWN "missing", accepted == false
}
#[test] fn accepted_verdict_does_not_count() {
    // accept awin.activity = UNKNOWN; awin.activity UNKNOWN + ads PASS → Pass, accepted == true;
    // awin.activity FAIL still counts
}
#[test] fn message_is_one_line() { /* multi-line → first line, max 200 chars */ }
```

- [ ] **Step 2: Run** `cargo test inspector::envelope` → FAIL.
- [ ] **Step 3: Implement.** Envelope sources in the Global Constraints order; `envelopes:` path is canonicalized and must start with the canonical root or out_dir. Parse with `serde_json::from_str::<Envelope>` per non-empty line; in stdout mode, non-JSON lines before the first `{` line are ignored only in the `envelopes:` case, otherwise a non-JSON line is a run failure. `accept` applies only to verdicts that came from an envelope. Job verdict = max over non-accepted checks and the run failure; no checks left (all accepted) → `Pass`.
- [ ] **Step 4: Run** → PASS, clippy clean.
- [ ] **Step 5: Commit** `feat(inspector): envelopes and verdicts`.

### Task 3: Ledger v3

**Files:** Modify `src/ledger/schema.sql`, `src/ledger/migrate.rs`, `src/ledger/mod.rs`, `src/tui/view/pass.rs`, `src/tui/view/thread.rs`; create `src/ledger/jobs.rs` (an `impl Ledger` block, `mod jobs;` in `mod.rs`).

**Interfaces:**
- Produces:
  - `SCHEMA_VERSION = 3`; `v2_to_v3` (idempotent): tables below, `agents.job TEXT`, `questions.check_key TEXT`, index `checks_one_open ON questions(check_key) WHERE kind = 'check' AND status IN ('open', 'delivery_failed')`.
  - `QKind::Check` (`"check"`); `question_row` reads it (today an unknown kind reads as `Raw`).
  - `Phase { Queued, Script, Agent, Done, Skipped }`, `Purpose { Script, Investigate, Agent, Deliver }` (text columns).
  - Rows: `JobRow { tenant, id, kind, schedule, paused, run_requested, next_due: Option<DateTime<Utc>>, last_run_at, last_verdict: Option<String> }`; `JobFile { tenant, path, error: Option<String> }`; `RunRow { id, tenant, job, purpose, phase, started_at, ended_at, script_verdict, verdict, reason, path, agent_id, check: Option<String> /* investigate runs */ }`; `CheckState { tenant, job, check, verdict, streak: u32, warned: bool, question_id: Option<i64>, escalated_at, cook_id: Option<i64>, paged_at, acked_at, since }`.
  - Job methods: `sync_jobs(tenant, &[(&str id, &str kind, &str schedule)])` (insert new, update kind; a changed schedule clears `next_due`; delete rows of removed jobs), `jobs(Option<&str>) -> Vec<JobRow>`, `set_job_file(tenant, path, error: Option<&str>)`, `job_files() -> Vec<JobFile>`, `set_next_due(tenant, job, DateTime<Utc>)`, `set_paused(tenant, job, bool) -> bool`, `request_run(tenant, job) -> bool`.
  - Run methods: `begin_run(tenant, job, purpose, phase, next_due: Option<DateTime<Utc>>, took_request: bool) -> i64` (one transaction: insert the run, set `next_due` if given, clear `run_requested` if taken), `set_run_path(run_id, path)`, `set_run_phase(run_id, phase, reason: Option<&str>)`, `set_run_agent(run_id, agent_id)`, `set_script_verdict(run_id, verdict)`, `finish_run(run_id, verdict, reason)` (phase `done`, `ended_at`, updates `jobs.last_*`), `run(run_id) -> Option<RunRow>`, `runs(tenant, job, limit) -> Vec<RunRow>`, `runs_in(phase) -> Vec<RunRow>`, `job_busy(tenant, job) -> bool` (a run in `queued`, `script` or `agent`), `fail_interrupted_runs(reason) -> Vec<RunRow>` (phase `script` → `done` `UNKNOWN`).
  - Check methods: `check_state(tenant, job, check) -> Option<CheckState>`, `put_check_state(&CheckState)`, `check_states(Option<&str>) -> Vec<CheckState>`, `record_result(run_id, tenant, job, &CheckResult, streak, reaction: Option<&str>)`, `results(run_id) -> Vec<(CheckResult, u32, Option<String>)>`, `find_checks(tenant, check) -> Vec<(String job, String check)>`, `ack_check(tenant, job, check) -> bool`.
  - Question methods: `open_check_question(tenant, sous_id: i64, check_key, text, options) -> i64` (insert-or-get by `check_key`), `close_question(qid, reason)`. `insert_question` keeps dialog semantics; `revive_stale_answers` and `has_open_question` are limited to `dialog`/`raw`.
  - `set_agent_job(agent_id, job)`; `Agent.job: Option<String>` (read in every agent query).

- [ ] **Step 1: Failing tests** in `migrate.rs`: `v2_file_with_data_migrates_to_v3` (a v2 file with an agent, an open dialog, a plan; after open: version 3, rows intact, new tables present), `v1_file_migrates_through_to_v3`, `v3_rerun_is_harmless` (re-stamp 2, reopen, no error); existing asserts compare to `SCHEMA_VERSION`, `newer_version_is_refused` stamps 4. In `jobs.rs`: `sync_jobs_adds_updates_and_drops`, `schedule_change_clears_next_due`, `begin_run_takes_the_request_and_moves_next_due`, `busy_while_queued_script_or_agent`, `interrupted_script_runs_fail_on_restart`, `check_state_is_per_job`, `ack_only_existing_checks`, `check_question_coexists_with_a_dialog` (sous has an open dialog; `open_check_question` twice for one key → same new id, dialog id differs; another key → a third id), `answered_check_question_is_not_revived`, `file_error_without_jobs`.
- [ ] **Step 2: Run** `cargo test ledger::` → FAIL.
- [ ] **Step 3: Implement.** Times as RFC 3339 UTC text like the rest of the ledger. TUI: `pass.rs` and `thread.rs` render `Check` like `Dialog` (text and numbered options); key handling comes in Task 8.
- [ ] **Step 4: Run** `cargo test` → PASS (all old tests too), clippy clean.
- [ ] **Step 5: Commit** `feat(ledger): v3, jobs, runs, check state, check questions`.

### Task 4: Process runner

**Files:** Create `src/inspector/runner.rs`.

**Interfaces:**
- Consumes: `Exit` (Task 2), `Purpose` (Task 3).
- Produces:
  - `RunSpec { run_id: i64, purpose: Purpose, tenant: String, job: String, argv: Vec<String>, cwd: PathBuf, out_dir: PathBuf, prod: bool, timeout: Duration }`.
  - `Finished { run_id: i64, purpose: Purpose, exit: Exit, stdout: String, truncated: bool }`.
  - `trait Procs { fn start(&mut self, spec: RunSpec) -> anyhow::Result<()>; fn poll(&mut self) -> Vec<Finished>; fn running(&self, run_id: i64) -> bool; }`.
  - `OsProcs::default()`: env per Global Constraints (`env_remove("KITCHEN_PROD")` unless prod), stdout/stderr to `out_dir/stdout.txt` / `stderr.txt`, `try_wait` on poll. Past the deadline: kill the tree (Windows `taskkill /T /F /PID <pid>`; Unix the child is started with `process_group(0)` and killed with `kill -KILL -<pid>`), keep the `Child` until `try_wait` returns, then `Exit::Timeout`. `stdout` is the file's first 1 MiB, `truncated` if longer.
  - `run_dir(root: &Path, job: &str, run_id: i64, at: DateTime<Local>) -> PathBuf`.
  - `prune_runs(root: &Path, older_than: Duration, keep: &HashSet<PathBuf>) -> usize`: only `runs/<valid job id>/<YYYYMMDD-HHMMSS>-<n>` dirs, by the name's timestamp, never a path in `keep`; `remove_dir_all` (it does not follow links).
  - `FakeProcs` (cfg(test)) with scripted results: `finish(run_id, Exit, stdout)`, and `started() -> Vec<RunSpec>`.

- [ ] **Step 1: Failing tests** (real processes; `cmd /C` on Windows, `sh -c` elsewhere, via a test helper `shell(script) -> Vec<String>`):
  - `runs_with_env_and_captures_stdout`;
  - `prod_env_only_when_approved` (set `KITCHEN_PROD=read` in the test process, spec with `prod: false` → the child does not see it);
  - `timeout_kills_the_whole_tree`: the script starts a background grandchild that writes a marker after 3 s, then sleeps 30 s; `timeout = 1s` → `Exit::Timeout` within 5 s, no marker after 5 s more, `running()` false;
  - `missing_program_fails_cleanly`;
  - `prune_removes_old_finished_run_dirs_only` (20-day-old dir goes; 1-day-old, foreign names and a `keep` path stay).
- [ ] **Step 2: Run** `cargo test inspector::runner` → FAIL.
- [ ] **Step 3: Implement.** On Windows set `CREATE_NO_WINDOW` (`creation_flags(0x0800_0000)`) for the script and for `taskkill`.
- [ ] **Step 4: Run** → PASS, clippy clean.
- [ ] **Step 5: Commit** `feat(inspector): non-blocking process runner`.

### Task 5: Scheduler

**Files:** Create `src/inspector/sched.rs`; modify `src/config.rs` (refuse tenant id `chef`).

**Interfaces:**
- Consumes: `parse_jobs`, `parse_home_jobs`, `jobs_path`, `Schedule`, ledger job/run methods (Tasks 1, 3).
- Produces:
  - `pub const CHEF: &str = "chef";`
  - `Scheduler::default()`; `Scheduler::reload(&mut self, cfg: &Config, ledger: &Ledger)`: per tenant (and `CHEF` from `<home>/kitchen.toml` via `parse_home_jobs`) re-parse when the file's mtime or size changed; a parse error keeps the previous jobs in memory (none on first load) and calls `set_job_file(tenant, path, Some(err))`; success clears it; a missing file means no jobs; a tenant gone from the config drops its jobs; then `sync_jobs`.
  - `Scheduler::jobs(&self, tenant: &str) -> &[Job]`, `Scheduler::job(&self, tenant, id) -> Option<&Job>`, `Scheduler::root(&self, tenant) -> Option<&Path>`.
  - `Scheduler::due(&self, ledger: &Ledger, now: DateTime<Local>) -> Vec<Due>` with `Due { tenant: String, job: Job, skipped: bool, next_due: Option<DateTime<Local>>, took_request: bool }`. It writes nothing; the caller commits each with `begin_run`.

Rules for `due` (all in the tests):
- disabled or paused → never (a request on a paused job is returned with `skipped` and `took_request`, so it is cleared);
- `job_busy` → no new run; a due time passing meanwhile yields `Due { skipped: true }` once per due time (with the new `next_due`), a request waits;
- a run request → due now (`took_request`), `next_due` unchanged;
- no `next_due` yet: `every` → due now; cron → not due, and `due` records `next_due = next_after(now)` with `set_next_due` (its only write: no run is involved);
- `now >= next_due`: due; `now - next_due > 2 min` and `catch_up = false` → skipped. Either way `next_due = schedule.next_after(now)`, so a long gap yields one run.

- [ ] **Step 1: Failing tests:** `every_job_runs_at_once_then_on_interval`, `cron_job_waits_for_its_time`, `long_gap_catches_up_once` (every 15m, `next_due` 10 h ago → one `Due` with `next_due = now + 15m`; commit it, finish it, `due` again at the same `now` → nothing), `no_catch_up_skips_stale_runs`, `busy_job_is_skipped_not_doubled`, `request_on_busy_job_waits`, `paused_job_clears_run_requests`, `bad_file_keeps_last_good_jobs`, `first_load_error_is_shown` (`job_files()` has the error, `jobs()` empty), `removed_job_and_tenant_leave_the_ledger`, `chef_jobs_come_from_kitchen_toml`, `chef_job_with_command_is_an_error`, `tenant_named_chef_is_refused` (in `config.rs`).
- [ ] **Step 2: Run** `cargo test inspector::sched` → FAIL; `cargo test config::` → FAIL.
- [ ] **Step 3: Implement.** `Config` is re-read by the caller (Task 8); the scheduler only reads job files.
- [ ] **Step 4: Run** `cargo test` → PASS, clippy clean.
- [ ] **Step 5: Commit** `feat(inspector): scheduler`.

### Task 6: Reactions

**Files:** Create `src/inspector/react.rs`.

**Interfaces:**
- Consumes: `CheckResult`, `Verdict`, `Job`, `CheckState` (Tasks 2, 3).
- Produces:
  - `Fire { Notify, WarnNotify, HireCook, Runbook, Escalate, Page, Recovered { question_id: Option<i64> } }`.
  - `step(prev: Option<&CheckState>, tenant: &str, job: &Job, r: &CheckResult, now: DateTime<Utc>) -> (CheckState, Vec<Fire>)`.
  - `repage(s: &CheckState, job: &Job, now: DateTime<Utc>) -> bool`; the caller sets `paged_at = now` after paging.
  - `pub const PAGE_EVERY: Duration = 10 min`.

Rules:
- `FAIL` or `UNKNOWN`, not accepted → `streak += 1`; the reaction at exactly `ladder[streak]` fires (`notify` → `Notify`; `create_task` → `HireCook` unless `cook_id` is set; `run_runbook` → `Runbook`; `escalate` → `Escalate` unless `question_id` is set; `page_me` → `Page` and `paged_at = now`, unless `acked_at` is set).
- `WARN` → `WarnNotify` once (`warned`), streak unchanged.
- `PASS` after `streak > 0` → `Recovered { question_id: prev.question_id }`; streak, warned, cook_id, question_id, escalated_at, paged_at, acked_at reset. `PASS` with `warned` → warned reset, no fire.
- `N/A` or accepted → state unchanged, nothing fires.
- `repage`: `acked_at` set → false; `paged_at` set and `now - paged_at >= PAGE_EVERY` → true; `question_id` set, `page_after` set, no page yet and `now - escalated_at >= page_after` → true.

- [ ] **Step 1: Failing tests:** `ladder_climbs_one_step_per_fail`, `unknown_climbs_like_fail`, `warn_notifies_once`, `pass_recovers_resets_and_carries_the_question`, `accepted_changes_nothing`, `no_second_escalate_or_cook_in_one_streak`, `page_repeats_every_ten_minutes_until_ack` (after a page at t, `repage` false at t+5m, true at t+10m; after the caller sets `paged_at = t+10m`, false at t+10m10s), `acked_incident_does_not_page_on_the_next_step`, `page_after_counts_from_the_escalation`.
- [ ] **Step 2: Run** `cargo test inspector::react` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS, clippy clean.
- [ ] **Step 5: Commit** `feat(inspector): reaction ladder`.

### Task 7: Scheduled cooks

**Files:** Modify `src/commands/spawn.rs`, `src/gates.rs`, `src/commands/done.rs`, `src/commands/setup.rs` (workspace helper), `templates/cook-preamble.md`; create `src/inspector/brief.rs`.

**Interfaces:**
- Consumes: `set_agent_job` (Task 3), `Job`, `Kind` (Task 1).
- Produces:
  - `spawn::Hire { tenant, task, title, name, brief: String, job: String, model: Option<String> }`; `spawn::hire(ctx: &Ctx, h: &Hire) -> Result<i64, HireError>`; `HireError { Denied(String), Failed(anyhow::Error) }`. `hire` registers the cook with `parent_id` = the tenant's live sous (`sous_of`) or `None`, runs `gates::check_spawn(.., force: false, scheduled: true)` before and inside the reservation transaction, never calls `reserve_assignment`, writes `set_agent_job` in the same transaction, logs the launch prompt from `kitchen`, and creates the tenant workspace when missing (`setup::ensure_workspace(ctx, tenant) -> anyhow::Result<String>`, shared with `start_sous`).
  - `spawn::spawn` (the CLI path) keeps its behavior; it and `hire` share `launch`/`prepare`, which take the brief text instead of a file.
  - `gates::check_spawn(..., force: bool, scheduled: bool)`: `scheduled` skips the caller and assignment checks; `max_cooks` and the daily budget still apply.
  - `done`: an agent with `job` set skips the retro gate (retro column `skipped (scheduled)`) and sends no notification.
  - Preamble rule 6 gains: "A scheduled run (task title starting with ⏲) skips the retro."
  - `brief::job_brief(job: &Job, run_id: i64, run_dir: Option<&Path>, envelopes: bool) -> String`; `brief::check_brief(tenant: &str, job: &Job, r: &CheckResult, streak: u32, run_dir: &Path) -> String`; `brief::task_id(job: &str, at: DateTime<Local>) -> String` (`<job>-<MMDD-HHMM>`); title `⏲ <job>`, name = job id.

Brief text (exact lines, joined with blank lines, empty parts omitted):
- job: `Scheduled run of job \`{job}\` ({kind}), run {run_id}.` · `{prompt}` · ``Use the `{skill}` skill.`` · `Run directory: {dir}` · `Envelopes: {dir}/envs.jsonl` (checkup only) · the prod or no-prod line.
- check: ``Check `{check}` of job `{job}` in tenant `{tenant}` is {verdict} {streak} time(s) in a row: {message}`` · `Run directory: {dir}` · `Investigate and fix it within this tenant's rules.` · the prod or no-prod line.

- [ ] **Step 1: Failing tests** (FakeHerdr): `hire_needs_no_assignment_and_parents_the_sous`, `hire_consumes_no_human_assignment` (an unconsumed human assignment with the same task id stays unconsumed), `hire_respects_max_cooks_and_budget` (`HireError::Denied`), `hire_creates_a_missing_workspace`, `hired_cook_has_its_job`, `scheduled_launch_prompt_is_from_kitchen`, `scheduled_cook_skips_retro_and_notification_in_done`, `job_brief_has_prod_line_only_when_approved`, existing spawn tests unchanged.
- [ ] **Step 2: Run** `cargo test commands::spawn`, `cargo test commands::done`, `cargo test inspector::brief` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` → PASS, clippy clean.
- [ ] **Step 5: Commit** `feat: scheduled cooks (no assignment, no retro, parent sous)`.

### Task 8: The bus runs the inspector

**Files:** Create `src/inspector/exec.rs`, `src/inspector/answer.rs`; modify `src/bus/mod.rs`, `src/main.rs` (`bus()` passes the home), `src/commands/answer.rs`, `src/commands/mod.rs` (`Ctx::for_bus(api, ledger, cfg, state_dir)` with `pane_id: None`), `src/tui/app.rs` (pass keys for `Check`).

**Interfaces:**
- Consumes: everything above.
- Produces:
  - `exec::Inspector::new(home: PathBuf, state_dir: PathBuf, procs: Box<dyn Procs>, exe: PathBuf, ledger: &Ledger)` (calls `fail_interrupted_runs("bus restarted")` and feeds each through the reactions as a `<job>!run` `UNKNOWN`); `Inspector::tick(&mut self, api: &dyn HerdrApi, ledger: &Ledger, now: DateTime<Local>)` (never returns an error: each step logs its own).
  - `BusOpts.home: Option<PathBuf>` (`None` in tests that do not need jobs); `run` calls `tick` after `tick_with` on every bus tick.
  - `answer::answer_check(ctx: &Ctx, q: &Question, reply: &Reply) -> anyhow::Result<String>`: option 1 "Ask sous {tenant} to handle it" (and any text reply) → `ctx.prompt(sous, "you", …)` with the check, message, run directory and the human's text, question answered; option 2 "Ack: stop paging, keep watching" → `ack_check`, question answered. `commands::answer::answer` dispatches `QKind::Check` here. Pass keys: digits, `i` and `s` work on `Check` as on `Dialog`.

`Inspector::tick` order (each step in a test):
1. `procs.poll()` (first, so deadlines hold even when config is broken). Per `Finished` by purpose:
   - `Script`: `read_outcome`; per check (and the run failure, or a `<job>!run` PASS when a `<job>!run` state with streak > 0 exists and the run was clean) `react::step` → `put_check_state`, `record_result`, then act on fires (below). A checkup whose verdict is not `Pass`/`NA` (or `wake = Always`) → `set_script_verdict`, phase `agent`, hire (below); else `finish_run`.
   - `Runbook` output only: `stdout`/`stderr` in `runbook/`, no verdict, a `reaction` event.
   - `Deliver`: exit 0 → `finish_run(Pass)`; else `<job>!run` `FAIL` with stderr's first line.
2. `config::load(home)` (fresh, picks up `kitchen.toml` edits); on error log and skip to step 6. `sched.reload`; prune run dirs once a day, keeping paths of runs with an open escalation.
3. Agent runs (`runs_in(Agent)`): the cook's task ended → `done` → `finish_run(script_verdict or Pass)`; `failed`/`canceled` → `<job>!run` `FAIL` "cook {status}", `finish_run(Fail)`; the cook closed without ending its task → same with "cook closed without done".
4. Queued runs (`runs_in(Queued)`): paused or removed job → `finish_run` `NA` "job paused/removed"; older than 24 h → `<job>!run` `FAIL` "no slot for 24 h"; else retry the hire (at most 2 hires per tick in total).
5. `sched.due` → per `Due`: `begin_run` first (skipped → phase `skipped` + `job_skipped` event), then `set_run_path`, then: script/checkup → `procs.start`, a start error → `<job>!run` `UNKNOWN`; routine → hire; chef job → `procs.start` of `[exe, "jobs", "deliver", "--run", id]` purpose `Deliver`.
6. Every `CheckState` with `repage(...)` → `Page`, `paged_at = now`.

Acting on fires: `Notify`/`WarnNotify`/`Recovered`/`Page` → `api.notify("<tenant> › <job>/<check>", text)` (`Page` title prefixed `‼`); `HireCook` → `begin_run(purpose Investigate, phase Queued)` then hire with `check_brief` (denied → stays queued with the reason; hired → phase `agent`, `cook_id` stored); `Runbook` → `procs.start` purpose `Runbook`, out dir `<run>/runbook`; `Escalate` → `open_check_question(tenant, sous, "<tenant>/<job>/<check>", …)`, `question_id` and `escalated_at` stored; no live sous → `Notify` and a `reaction` event `{"fallback": "no sous"}`; `Recovered { question_id }` → also `close_question(qid, "recovered")`.

A hire (routine, checkup cook, investigation): denied → phase `queued`, reason = the denial text; failed → `<job>!run` `UNKNOWN` with the error. Events (`log_event`): `job_run` (start, finish with verdict), `job_skipped`, `reaction` (job, check, step, fire); Task 9 logs `ack`, `pause`, `resume`.

- [ ] **Step 1: Failing tests** (FakeHerdr, in-memory ledger, `FakeProcs`, a temp tenant root): `due_script_job_starts_once`, `finished_run_records_results_and_notifies_fail`, `second_fail_escalates_to_the_pass` (a `Check` question, owner human, agent = sous), `no_duplicate_escalation_or_cook` (sous has an open dialog; FAIL ×4 with `{2 = "create_task", 3 = "escalate"}` → one investigate cook in the ledger, one check question, the dialog still open), `escalate_without_sous_notifies`, `recovery_closes_escalation_and_notifies`, `timeout_then_clean_run_recovers`, `checkup_keeps_the_script_verdict_after_its_cook_is_done` (script FAIL → cook `done`, tab still open → run `done`, verdict `FAIL`), `checkup_hires_cook_only_on_fail_by_default`, `routine_without_slot_is_queued_then_started`, `create_task_without_slot_is_queued_not_dropped`, `queued_run_fails_after_a_day`, `failed_scheduled_cook_counts_as_job_fail`, `restart_fails_interrupted_runs`, `hires_per_tick_are_capped`, `broken_home_config_still_enforces_timeouts`, `answer_check_forwards_to_sous_or_acks`, `pass_digits_answer_a_check_question` (in `tui::app`), `inspector_error_does_not_stop_the_bus`.
- [ ] **Step 2: Run** `cargo test inspector::exec`, `cargo test bus::` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` → PASS, clippy clean.
- [ ] **Step 5: Commit** `feat(bus): run scheduled jobs and their reactions`.

### Task 9: `kitchen jobs` CLI

**Files:** Create `src/commands/jobs.rs`; modify `src/commands/mod.rs`, `src/main.rs`.

**Interfaces:**
- Consumes: ledger job methods, `parse_jobs`, `jobs_path`, `Schedule::next_after`.
- Produces: `Cmd::Jobs { cmd: JobsCmd }` with `List { tenant: Option<String> }`, `Run { target: String }`, `Pause { target }`, `Resume { target }`, `Ack { target }`, `Validate { tenant: String }`, hidden `Deliver { run: i64 }` (Task 10). `target` is `<tenant>/<job>`; for `ack` `<tenant>/<job>/<check>`, or `<tenant>/<check>` when `find_checks` gives exactly one job (several → refused, listing them). Functions `jobs::list/run/pause/resume/ack/validate(ctx, …) -> anyhow::Result<String>`.

Output: `list` prints one line per job `tenant job kind schedule last next verdict streak` and indented check lines for non-PASS checks; a tenant with a file error prints it. An agent sees only its own tenant (as `kitchen status`). `validate` prints each job's kind and next five run times, or the parse error with exit code 1. `run`/`pause`/`resume`/`ack` refuse unknown targets with exit code 1 and are `require_human_or_chef`.

- [ ] **Step 1: Failing tests:** `list_shows_jobs_and_failing_checks`, `list_from_a_tenant_agent_shows_only_its_tenant`, `run_sets_a_request_the_scheduler_takes`, `pause_and_resume_flip_the_flag`, `ack_short_form_needs_one_job`, `ack_unknown_check_is_refused`, `validate_prints_next_runs_or_the_error`, `agents_cannot_pause_jobs`.
- [ ] **Step 2: Run** `cargo test commands::jobs` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS, clippy clean.
- [ ] **Step 5: Commit** `feat: kitchen jobs list/run/pause/resume/ack/validate`.

### Task 10: Chef jobs

**Files:** Modify `src/commands/jobs.rs` (`deliver`), `src/commands/setup.rs` (`chef_say` sender), `src/inspector/exec.rs`.

**Interfaces:**
- Consumes: `Ctx::prompt`, `setup::chef_say` (phase 2).
- Produces:
  - `setup::chef_say_as(ctx, text, sender: &str) -> anyhow::Result<String>`; `chef_say` calls it with `ctx.sender()?`. Every path (running, resumed, fresh start) logs the prompt with `sender`.
  - `jobs::deliver(ctx, run_id) -> anyhow::Result<String>`: refuses unless the run is tenant `CHEF`, purpose `Deliver`, phase `script`, and not yet delivered (a `delivered` event for the run); builds `job_brief(job, run_id, None, false)` from the home `kitchen.toml`; `chef_say_as(ctx, text, "kitchen")`; logs `delivered`.
  - Exec starts at most one `Deliver` at a time (any chef run busy → wait).

- [ ] **Step 1: Failing tests:** `deliver_prompts_the_running_chef_from_kitchen`, `deliver_wakes_an_asleep_chef`, `deliver_starts_a_fresh_chef_and_logs_the_prompt`, `deliver_refuses_tenant_runs_and_repeats`, `chef_job_is_started_as_a_child_process` (exec with `FakeProcs`: argv `[exe, "jobs", "deliver", "--run", id]`), `two_due_chef_jobs_deliver_one_at_a_time`.
- [ ] **Step 2: Run** `cargo test commands::jobs`, `cargo test commands::setup`, `cargo test inspector::exec` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` → PASS, clippy clean.
- [ ] **Step 5: Commit** `feat: chef jobs delivered from the bus without blocking it`.

### Task 11: The inspector tab

**Files:** Create `src/tui/inspector.rs` (model: `InspectorView`); rewrite `src/tui/view/inspector.rs`; modify `src/tui/runtime.rs` (load jobs, job files, run results; acts), `src/tui/app.rs` (selection, keys, targets, `thread_agent` on the inspector tab), `src/tui/view/chrome.rs`, `src/tui/model.rs`, `src/tui/view/cards.rs`, `src/tui/view/table.rs`, `src/tui/view/help.rs`, `src/tui/view/tests.rs`.

**Interfaces:**
- Consumes: ledger job/run/state/result methods, `parse_jobs`, `jobs_path`, `Verdict::glyph`, `Badge` (phase 2).
- Produces:
  - `Inputs.jobs: Vec<JobRow>`, `Inputs.job_files: Vec<JobFile>`, `Inputs.job_defs: HashMap<String, Vec<Job>>` (parsed from each tenant's file on load: file order, kind, ladder, accept; a parse error leaves it empty), `Inputs.states: Vec<CheckState>`, `Inputs.runs: HashMap<(String, String), Vec<RunRow>>` (last 24 per job), `Inputs.results: HashMap<i64, Vec<(CheckResult, u32, Option<String>)>>` (last run of each job), `Inputs.job_events` (ack/pause/resume/reaction events of the last 7 days).
  - `InspectorView { tenants: Vec<InspTenant>, rows: Vec<InspRow>, detail: Option<InspDetail> }` built by `inspector::view(inputs, model, sel)`; `InspRow` is a job row or one of its check rows (all checks of a job with more than one check; rows in job file order).
  - `Act::RunJob { tenant, job }`, `Act::PauseJob { tenant, job, pause: bool }`, `Act::AckCheck { tenant, job, check }`, `Act::OpenRun(PathBuf)`.
  - `Target::InspTenant(String)`, `Target::InspRow(usize)`.
  - `thread_agent` on the inspector tab: the selected row's latest run `agent_id`.

Layout as the canvas: left tenants (badge, worst glyph, `✓·▲·✕·?` counts, `!` with the file error), middle job table (`JOB / CHECK`, `KIND`, `SCHEDULE`, `LAST`, `NEXT`, `STATUS`, `STREAK · REACTION`; paused `‖`, running `●`, queued `◌`, accepted checks dimmed), right detail (message, metrics and evidence read from the run's `envs.jsonl`, last-runs strip, ladder with the reached step lit, log from runs, results and events, linked cook / pass question; for an agent job its cook's thread). Under 100 columns the detail moves below the table. Header tab count = checks not `PASS`/`N/A`/accepted. Keys: `↑↓` rows, `←→` tenants, `r` run now, `p` pause / resume, `a` ack, `⏎` open run dir, `Esc` up; mouse on rows and tenants. Brigade: sous rows and cards show `✓n ▲n ✕n ?n` of their tenant; scheduled cooks show `⏲ <job>`.

- [ ] **Step 1: Failing tests** (`TestBackend`, 160×40 and 90×30): `inspector_lists_tenants_with_counts_and_badges`, `job_with_many_checks_expands`, `selected_fail_shows_ladder_step_and_message`, `accepted_check_is_dim_and_not_counted`, `header_count_is_non_green_checks`, `keys_r_p_a_send_acts`, `click_selects_row_and_tenant`, `narrow_terminal_moves_detail_below`, `agent_job_detail_shows_cook_thread`, `brigade_sous_shows_check_counts_and_scheduled_mark`, and one end-to-end `load_inputs_to_screen_two_tenants` (ledger rows + temp job files → `load_inputs` → keys → `TestBackend`; tenant B's messages never in tenant A's detail). Update the phase-2 tests that expect "checks arrive in phase 3".
- [ ] **Step 2: Run** `cargo test tui::` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` → PASS, clippy clean; `cargo build --release`.
- [ ] **Step 5: Commit** `feat(tui): inspector tab`.

### Task 12: Docs and the nova example

**Files:** Modify `README.md` (job file reference, `kitchen jobs`, the inspector tab keys), `docs/history/2026-11-origin-and-decisions.md` (§4 decisions of 2026-11-23, §6 what exists, §8 next), `docs/superpowers/specs/2026-11-20-kitchen-design.md` (§5.7 → pointer to the new spec), `AGENTS.md` (status line); create `docs/examples/checks.toml` (the three job kinds; nova's daily checkup with the `CHECKUP_HOME`/`CHECKUP_NO_PROD` command of spec §5, `prod = "read"` and `accept`).

- [ ] **Step 1:** Write the docs; add `example_checks_file_parses` in `inspector::config` (`include_str!`).
- [ ] **Step 2: Run** `cargo test` → PASS.
- [ ] **Step 3: Commit** `docs: inspector, kitchen jobs, example checks.toml`.

## After the plan

Live check in `kitchen-lab` only, with a temp `KITCHEN_HOME` and `KITCHEN_STATE_DIR` (the lab socket alone does not isolate the ledger): a tenant root with a `checks.toml` of one passing and one failing script job (`every 1m`), the bus running, the board open; watch notify → escalate → ack → recovery. Then the author decides on nova's real `checks.toml` (in the nova repo, by its rules) and on merging, pushing and releasing.

## Known risks (accepted)

- A bus crash between recording a check state and sending its notification loses that one notification; between a hire and storing `cook_id`, the next streak step may hire again. The ledger records the run first, which bounds both to one event.
- A tenant script runs as the author's shell: if it calls `kitchen`, it acts as the human, like any shell. Scripts are written by the author.
- Without Herdr the bus does not tick, so timeouts wait until Herdr is back.
