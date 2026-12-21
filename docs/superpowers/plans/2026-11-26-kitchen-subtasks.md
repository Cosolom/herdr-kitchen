# Cook Subtasks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show the tracker subtasks of a cook's task on the board: a progress column on the
brigade row, and a `tasks` tab in the thread's right panel. The data comes from a tenant script
that the bus runs.

**Architecture:**
- **Pure core** (`src/subtasks/mod.rs`): types, output parsing, flattening, progress, URL check.
- **Ledger:** schema v4 with two tables.
- **Bus side:** a `Poller` (`src/subtasks/poller.rs`) with its own `OsProcs` runner. It never
  touches `check_runs`.
- **Board side:** reads the stored lists and draws them as on the canvas.

**Tech Stack:** Rust; rusqlite; ratatui; serde_json; the inspector's `Procs` runner.

**Spec:** `docs/superpowers/specs/2026-11-26-kitchen-subtasks-design.md`. Canvas:
`docs/design/canvas/Subtasks.dc.html`.

## Global Constraints

- **Language:** code comments and docs in English.
- **Process:** TDD with `FakeProcs` and an in-memory ledger. Run `cargo test` and
  `cargo clippy --all-targets` (no warnings) at each task's end.
- **Display only:** subtask data never reaches a tenant agent (sous, cook, commis). It lives
  in the ledger and on the board.
- **Script:** timeout 60 s; stdout limit 1 MB (`runner::STDOUT_LIMIT`, `1 << 20`: the runner
  already reads at most that and sets `truncated`).
- **Polling:** default every `5m`, minimum `1m`.
- **States:** `done`, `in_progress`, `review`, `blocked`, `open`. Display order:
  in_progress, blocked, review, open, done.
- **Box glyphs:** `[x]` done, `[~]` in progress, `[?]` review, `[!]` blocked, `[ ]` open.
  Colors: green, blue, amber, red, dim.
- **Ancestor chain:** cut at 16 levels.
- **Run dir:** `<state_dir>/subtasks/<run number>/`, deleted after parsing.
- **Script env:** the script gets `KITCHEN_TENANT` and `KITCHEN_TASK`, and never
  `KITCHEN_JOB`, `KITCHEN_RUN`, `KITCHEN_OUT` or `KITCHEN_PROD`.
- **Links:** only absolute `http`/`https` URLs with a host are opened, without a shell.
- **Board widths:** the side panel needs ≥ 110 columns (`SIDE_MIN_TOTAL`). The tasks tab is
  66 wide at ≥ 140 columns; between 110 and 139 it is 48 wide without the spent and closed
  columns.

## Review Focus

1. **Moving cursor.** A cook selected while its list refreshes must keep the scroll and the tab
   choice; the selection key must not jump. Test in Task 8:
   `tasks_tab_survives_a_model_refresh`.
2. **Mixed config.** A tenant whose `subtasks_cmd` was removed while the board is open stops
   showing the list on the next refresh. Test in Task 7: `list_hidden_when_tenant_drops_cmd`.
3. **Empty output.** A script that prints nothing (exit 0, empty stdout) is an error ("empty
   output"), not an empty list. Test in Task 2: `empty_stdout_is_an_error`.
4. **CRLF and BOM.** A Windows script may print a UTF-8 BOM or CRLF; both parse. Test in
   Task 2: `bom_and_crlf_parse`.
5. **Cook without tenant.** A cook with `tenant = None` is never polled and shows no column.
   Test in Task 5: `skips_scheduled_blank_and_tenantless_cooks`.

---

### Task 1: Config keys and validation

**Files:**
- Modify: `src/config.rs` (`Tenant` at ~86-120, `load` at ~181)
- Test: `src/config.rs` tests module

**Interfaces:**
- Produces:
  - `Tenant.subtasks_cmd: Option<Vec<String>>`;
  - `Tenant.subtasks_every: Option<String>`;
  - `Tenant::subtasks_every(&self) -> std::time::Duration` (default 300 s; valid after load);
  - `pub const SUBTASKS_MIN_EVERY: Duration = 60 s`.

- [ ] **Step 1: Write failing tests**
  - `subtasks_keys_parse`: `subtasks_cmd = ["bash","s.sh"]` and `subtasks_every = "10m"` →
    `t.subtasks_every() == 600s`; absent → 300s.
  - `subtasks_every_below_a_minute_is_rejected`: `"30s"` → `load` errors and the message
    contains `subtasks_every`.
  - `empty_subtasks_cmd_is_rejected`: `subtasks_cmd = []` → error containing
    `subtasks_cmd`.
  - `duplicate_tenant_ids_are_rejected`: two `[[tenant]]` with `id = "acme"` → error
    containing `duplicate tenant id "acme"`.
- [ ] **Step 2:** `cargo test config::` → the four FAIL (unknown fields / no error).
- [ ] **Step 3: Implement.** Add the fields with `#[serde(default)]`. Validate in `load`,
  next to the reserved-`chef` check. Use `crate::inspector::config::parse_duration` for
  `subtasks_every`.
- [ ] **Step 4:** `cargo test config::` → PASS; full `cargo test` green.
- [ ] **Step 5:** Commit `feat(config): subtasks_cmd, subtasks_every; reject duplicate tenant ids`.

### Task 2: Core types, output parsing, flattening

**Files:**
- Create: `src/subtasks/mod.rs`
- Modify: `src/lib.rs` (`pub mod subtasks;`)

**Interfaces:**
- Produces:
  - `pub enum SubState { InProgress, Blocked, Review, Open, Done }`, deriving
    `Copy, Eq, Ord, Debug, Clone`. The variant order is the display order.
    - `as_str()` gives `"in_progress"`, `"blocked"`, `"review"`, `"open"`, `"done"`.
    - `parse(&str) -> Option<SubState>`.
    - `glyph() -> &'static str`, for example `"[~]"`.
    - `label() -> &'static str` gives `"in progress"` and so on.
  - `pub struct SubtaskItem { pub id: String, pub parent: String, pub title: String, pub state: SubState, pub spent_min: Option<u32>, pub closed: Option<String>, pub url: Option<String> }`.
  - `pub struct Parsed { pub source: String, pub items: Vec<SubtaskItem> }`.
  - `pub fn parse_output(stdout: &str, truncated: bool, root: &str) -> Result<Parsed, String>`.
  - `pub fn run_error(exit: &crate::inspector::envelope::Exit, stderr_first: Option<&str>) -> Option<String>`.
    - `None` for `Code(0)`.
    - `"exit 1: <stderr line>"` for `Code(n)`.
    - `"timed out after 60s"` for `Timeout`.
    - The message itself for `Failed`.
  - `pub struct FlatRow { pub idx: usize, pub path: Vec<String> }` (`path` holds the ancestors
    below the root, top-down).
  - `pub fn flatten(root: &str, items: &[SubtaskItem]) -> Vec<FlatRow>`: sorted by state, then
    by tracker order.
  - `pub fn progress(items: &[SubtaskItem]) -> (usize, usize)` returns `(done, total)`.
  - `pub fn is_web_url(s: &str) -> bool`.
  - `pub const MAX_DEPTH: usize = 16`.

- [ ] **Step 1: Write failing tests** (in `mod tests`):
  - `parses_the_spec_example`: the JSON from spec §5 with root `HRB-705` gives 2 items.
    `source == "youtrack"`, `items[1].parent == "HRB-707"`, `spent_min == Some(125)`.
  - `source_defaults_to_script` and `empty_items_is_ok` (`{"items":[]}` gives `Ok`, 0 items).
  - `empty_stdout_is_an_error`: `""` and `"  \n"` give `Err` containing `"empty output"`.
  - `bom_and_crlf_parse`: `"\u{feff}{\"items\":[]}\r\n"` gives `Ok`.
  - `truncated_is_an_error`: `truncated = true` gives `Err` containing `"over 1 MB"`.
  - `unknown_state_names_the_item`: `"wip"` on `HRB-9` gives `Err` equal to
    `item HRB-9: unknown state "wip"`.
  - `duplicate_id_and_root_item_are_rejected`: two `HRB-1` items give `Err` containing
    `duplicate id HRB-1`. An item with id `HRB-705` (the root) gives `Err` containing
    `root task`.
  - `missing_field_is_rejected`: an item without `title` gives `Err`.
  - `canvas_sample_flattens_and_counts_7_of_12`: build the 12 items of the canvas `seo` list
    (parents per the canvas).
    - `progress == (7, 12)`.
    - The first rows are `HRB-710`, `HRB-734` (in_progress); then `HRB-737` (blocked), with
      path `["HRB-711","HRB-735"]`.
    - The last row's state is `Done`.
  - `orphan_gets_no_prefix`: parent `X-1` is missing, so the path is `[]`.
  - `cycle_and_deep_chain_stay_bounded`:
    - with A→B→A, `flatten` returns 2 rows;
    - with a 1000-level chain, every path is at most 16 long and `flatten` returns in under
      1 s.
  - `web_urls`: `https://yt.x/issue/1` and `http://a.b` give true. `file:///c`,
    `javascript:alert(1)`, `/rel`, `https://` and `https:// x` give false.
  - `run_errors`: `Code(0)` gives `None`. `Code(1)` with `Some("401 Unauthorized")` gives
    `"exit 1: 401 Unauthorized"`. `Timeout` gives `"timed out after 60s"`.
- [ ] **Step 2:** `cargo test subtasks::` → FAIL (module missing).
- [ ] **Step 3: Implement.**
  - Deserialize into a private serde struct, then validate. Strip a leading `\u{feff}` and
    trim before parsing.
  - The ancestor walk is iterative over a `HashMap<&str, usize>`. It stops at the root, at a
    missing id, at an id already seen, or at `MAX_DEPTH`.
  - `is_web_url`:
    - the scheme is `http://` or `https://`, case-insensitive;
    - the host part (up to the first `/`, `?` or `#`) is non-empty;
    - there is no whitespace or control character anywhere.
- [ ] **Step 4:** `cargo test subtasks::` → PASS.
- [ ] **Step 5:** Commit `feat(subtasks): parse script output, flatten, progress`.

### Task 3: Ledger schema v4

**Files:**
- Create: `src/ledger/schema_v4.sql`, `src/ledger/subtasks.rs`
- Modify:
  - `src/ledger/migrate.rs`: `SCHEMA_VERSION = 4`, `fn v3_to_v4`, called after `v2_to_v3`
    in `step`;
  - `src/ledger/mod.rs`: `mod subtasks;`, re-export `SubtaskList`.

**Interfaces:**
- Consumes: `SubtaskItem`, `SubState` (Task 2).
- Produces:
  - `pub struct SubtaskList { pub source: String, pub ok_at: Option<DateTime<Utc>>, pub tried_at: DateTime<Utc>, pub error: Option<String>, pub items: Vec<SubtaskItem> }`.
  - `Ledger::subtasks_ok(&self, tenant: &str, task: &str, source: &str, items: &[SubtaskItem], at: DateTime<Utc>) -> anyhow::Result<()>`.
  - `Ledger::subtasks_failed(&self, tenant: &str, task: &str, error: &str, at: DateTime<Utc>) -> anyhow::Result<()>`.
  - `Ledger::subtask_list(&self, tenant: &str, task: &str) -> anyhow::Result<Option<SubtaskList>>`.
    Items come back in `idx` order.

- [ ] **Step 1: Write failing tests**
  - In `migrate.rs`: `v3_ledger_upgrades_to_v4_and_keeps_rows`.
    - Build a v3 file: open with the current code minus v4. Simplest: create the v3 tables by
      opening, then `DROP TABLE subtask_lists; DROP TABLE subtasks;` and
      `user_version = 3`, after inserting an agent row.
    - Reopen: the version is 4, both tables exist, and the agent row is still there.
  - In `subtasks.rs`:
    - `ok_then_read_back`: 2 items saved, then read back. Same order; `error == None`;
      `ok_at == Some(at)`.
    - `first_failure_has_a_row_without_items`: `subtask_list` gives `error == Some(..)`,
      `ok_at == None`, empty items.
    - `failure_keeps_items_and_success_clears_error`: ok(2 items), then failed, then read:
      2 items with an error. Then ok(empty), then read: no items and `error == None`.
    - `lists_are_per_tenant`: the same task id under `acme` and `nova` are separate.
- [ ] **Step 2:** `cargo test ledger::` → FAIL.
- [ ] **Step 3: Implement.**
  - The SQL uses `CREATE TABLE IF NOT EXISTS`, as in spec §7, with primary keys
    `(tenant, task_id)` and `(tenant, task_id, idx)`.
  - `subtasks_ok` runs one transaction: delete the rows, insert them, upsert the list row with
    `error = NULL`.
  - `subtasks_failed` upserts `tried_at` and `error` only.
- [ ] **Step 4:** `cargo test` → green, including the existing migration tests (they assert
  `SCHEMA_VERSION`).
- [ ] **Step 5:** Commit `feat(ledger): schema v4, subtask lists`.

### Task 4: Runner env profile and a strict Windows bash

**Files:**
- Modify: `src/inspector/runner.rs` (`RunSpec`, `OsProcs::start`, `resolve_program`
  callers), `src/ledger/jobs.rs` (`Purpose::Subtasks`), every `RunSpec { … }` literal (6:
  add `env: RunEnv::Job`).

**Interfaces:**
- Produces:
  - `pub enum RunEnv { Job, Subtasks { task: String } }`;
  - `RunSpec.env: RunEnv`;
  - `Purpose::Subtasks` (`as_str` `"subtasks"`; never stored);
  - `fn program_path(program: &str, path: Option<&OsStr>, pathext: Option<&OsStr>) -> anyhow::Result<Option<PathBuf>>`.

- [ ] **Step 1: Write failing tests**
  - `subtasks_env_sets_task_and_hides_job_vars` (runs a real child like the existing env
    test).
    - Spec: `RunEnv::Subtasks { task: "HRB-705" }` and an echo of `KITCHEN_TENANT`,
      `KITCHEN_TASK`, `KITCHEN_JOB` and `KITCHEN_OUT`.
    - Stdout has `HRB-705` and the tenant, and the job and out values are empty.
    - Use `%VAR%` on Windows and `$VAR` elsewhere, as the existing test does.
  - `bare_bash_without_git_bash_fails_clearly`: `program_path("bash", Some(dir with only
    System32\bash.exe), None)` errors with a message containing
    `bash not found on PATH (Git bash)`. `program_path("cmd", empty path, None)` gives
    `Ok(None)` (falls back to the bare name).
- [ ] **Step 2:** `cargo test inspector::runner` → FAIL.
- [ ] **Step 3: Implement.**
  - **Env:** `RunEnv::Job` keeps today's variables. `RunEnv::Subtasks` sets
    `KITCHEN_TENANT` and `KITCHEN_TASK` and calls `env_remove` on `KITCHEN_JOB`,
    `KITCHEN_RUN`, `KITCHEN_OUT` and `KITCHEN_PROD`.
  - **Program lookup:** `program_path` wraps `resolve_program`. A bare `bash`
    (case-insensitive) that resolves to nothing is an error. On Windows `start` uses it;
    elsewhere nothing changes.
- [ ] **Step 4:** `cargo test` → green.
- [ ] **Step 5:** Commit `feat(runner): per-run env profile; bare bash without Git bash fails`.
- Ruling to ledger: the strict bash rule also applies to inspector jobs. The inspector spec
  already promises Git bash, so a silent WSL fallback was the bug.

### Task 5: The poller

**Files:**
- Create: `src/subtasks/poller.rs`
- Modify: `src/subtasks/mod.rs` (`pub mod poller;`)

**Interfaces:**
- Consumes:
  - `Procs`, `RunSpec`, `RunEnv`, `Finished` (Task 4);
  - `parse_output`, `run_error` (Task 2);
  - the ledger methods (Task 3);
  - `Tenant::subtasks_every` (Task 1).
- Produces:
  - `pub struct Poller`;
  - `Poller::new(home: PathBuf, state_dir: PathBuf, procs: Box<dyn Procs>) -> Poller`;
  - `Poller::tick(&mut self, ledger: &Ledger, now: DateTime<Local>)`: loads `kitchen.toml`
    and keeps the last good config;
  - `pub(crate) fn tick_with(&mut self, ledger: &Ledger, cfg: &Config, now: DateTime<Local>)`;
  - `pub const TIMEOUT: Duration = 60 s`.
- **Internal state:**
  - `keys: HashMap<(String, String), KeyState { gen: u64, due: DateTime<Local>, running: Option<i64> }>`;
  - `gens: HashMap<(String, String), u64>`, which outlives `keys`;
  - `runs: HashMap<i64, ((String, String), u64, PathBuf)>`;
  - `next_run: i64`.
- **Tick order:**
  1. Poll finished runs.
  2. Rebuild the active set from `ledger.pane_agents()`. Each key that left bumps `gens`.
  3. Start due runs.

- [ ] **Step 1: Write failing tests.** Use `FakeProcs`, an in-memory ledger, and a `Config`
  built in the test with a tenant `nova` that has `subtasks_cmd = ["bash","s.sh"]` and
  root = a tempdir. Use `state_dir` = a tempdir.
  - `polls_each_open_cook_task_once`: two cooks on `HRB-705` and one on `HRB-712`. One tick
    starts 2 runs, each with `RunEnv::Subtasks`, cwd = the tenant root, and timeout 60 s.
  - `skips_scheduled_blank_and_tenantless_cooks`: three cooks, none polled:
    - `job = Some("server")`;
    - `task_id = Some("  ")`;
    - `tenant = None`.
  - `skips_tenants_without_cmd`.
  - `success_writes_the_list_and_deletes_the_run_dir`: finish exit 0 with the spec JSON.
    `subtask_list` has 2 items, and the run dir does not exist.
  - `failure_writes_error_and_next_run_waits_the_interval`:
    - finish exit 1 with stderr `401 Unauthorized`; the error is `exit 1: 401 Unauthorized`;
    - a tick at +4 min starts nothing; a tick at +5 min starts the next run.
  - `one_run_per_key_at_a_time`: a second tick while it runs starts nothing.
  - `closing_one_of_two_cooks_keeps_polling`.
  - `late_result_after_key_left_and_came_back_is_discarded`: start a run, close the cook, add
    a new cook on the same task. A fresh run starts. Finishing the old run writes nothing
    (`subtask_list` is `None`).
  - `start_failure_is_recorded`: `fail_next_start` produces an error row.
  - `inspector_runs_are_untouched`: put a `check_runs` row id 1 via `begin_run`. A poller
    run with number 1 finishes and the `check_runs` row is unchanged.
- [ ] **Step 2:** `cargo test subtasks::poller` → FAIL.
- [ ] **Step 3: Implement.**
  - **Stderr:** the first non-empty line, cut to 200 chars.
  - **Clock:** `due` for a new key is `now`. After a start (or a start failure) it becomes
    `now + every`.
  - **Removal:** the run dir is removed with `remove_dir_all` after parsing, whether or not
    the result was written.
- [ ] **Step 4:** `cargo test` → green.
- [ ] **Step 5:** Commit `feat(subtasks): bus poller with its own runner`.

### Task 6: Bus wiring

**Files:**
- Modify: `src/bus/mod.rs` (next to `inspector` at ~278 and its tick at ~366)

**Interfaces:**
- Consumes: `Poller::new` and `Poller::tick` (Task 5).

- [ ] **Step 1: Write a failing test.** `subtasks_poller_ticks_with_the_bus`, modeled on
  `inspector_error_does_not_stop_the_bus`:
  - `opts.home` points at a temp home whose `kitchen.toml` has a tenant with
    `subtasks_cmd`, and the ledger has a cook on `HRB-1`;
  - run 2 cycles;
  - a `subtask_lists` row exists for (tenant, `HRB-1`). It holds an error, because the
    command does not exist. That proves the poller ran.
- [ ] **Step 2:** Run it → FAIL.
- [ ] **Step 3: Implement.**
  - Build `Poller` when `opts.home` is `Some`, with `OsProcs::default()` and
    `state_dir(home)`.
  - Call `tick(ledger, Local::now())` right after the inspector tick. It never returns an
    error; it logs its own errors with the bus `log`.
- [ ] **Step 4:** `cargo test` → green.
- [ ] **Step 5:** Commit `feat(bus): run the subtasks poller on each tick`.

### Task 7: Board data and the brigade column

**Files:**
- Modify:
  - `src/tui/model.rs`: `Inputs.subtasks`, `Model.subtasks`, `Model::subtasks_of`;
  - `src/tui/runtime.rs`: `load_inputs`;
  - `src/tui/view/table.rs`: the column.
- Test: `src/tui/view/tests.rs`, `src/tui/model.rs` tests.

**Interfaces:**
- Consumes: `SubtaskList`, `progress` (Tasks 2-3).
- Produces:
  - `Inputs.subtasks: HashMap<(String, String), SubtaskList>`, and the same on `Model`;
  - `Model::subtasks_of(&self, n: &Node) -> Option<&SubtaskList>`: cook nodes with a tenant
    and a task id only.

- [ ] **Step 1: Write failing tests**
  - `brigade_shows_subtask_progress`: a cook with a 12-item list, 7 done, rendered at
    160×40.
    - The cook's line contains `7/12`.
    - The header contains `SUBTASKS`.
    - The bar's filled cells use `theme::GREEN` once all items are done (a second model with
      12/12).
  - `no_subtask_column_without_lists`: the header has no `SUBTASKS`.
  - `narrow_table_keeps_only_the_count`: at 99 columns the line has `7/12` and no bar glyph
    `▰`.
  - `list_hidden_when_tenant_drops_cmd`: `load_inputs` with a cfg whose tenant has no
    `subtasks_cmd` loads no list for that cook, even though the ledger row exists.
- [ ] **Step 2:** `cargo test tui::` → FAIL.
- [ ] **Step 3: Implement.**
  - **Loading:** `load_inputs` loads lists for cook agents with `job == None`, a non-blank
    `task_id`, and a tenant that has `subtasks_cmd` in the given cfg.
  - **Column:** `SUBTASKS`, 13 wide, between TITLE and the status column. It holds 6 bar
    cells (`▰` filled, `▱` empty) and the count.
    - The column is shown only when some visible cook has a non-empty list.
    - When `main.width < 100` the column is 6 wide and holds the count only.
- [ ] **Step 4:** `cargo test` → green.
- [ ] **Step 5:** Commit `feat(tui): subtask progress on the brigade`.

### Task 8: The right panel: tabs, list, scroll, links

**Files:**
- Modify:
  - `src/tui/app.rs`: `SideTab`, `App.side`, `App.sub_scroll`, the targets, `Act::OpenUrl`,
    the `s` key, the wheel;
  - `src/tui/view/thread.rs`: tabs and the tasks view;
  - `src/tui/runtime.rs`: `open_url`;
  - `src/tui/view/help.rs`: the `s` line.
- Test: `src/tui/view/tests.rs`, `src/tui/app.rs` tests.

**Interfaces:**
- Consumes: `Model::subtasks_of`, `flatten`, `is_web_url`, `SubState::glyph/label`.
- Produces:
  - `pub enum SideTab { Question, Tasks }`;
  - `App.side: Option<SideTab>` (the user's choice; `None` means the default);
  - `App.sub_scroll: usize`;
  - `Target::SideTab(SideTab)`, `Target::SubtaskRow(usize)` (the index into `flatten`'s
    output), `Target::SubtaskList`;
  - `Act::OpenUrl(String)`;
  - `fn side_tabs(m: &Model, node: &Node) -> Vec<SideTab>`, in `thread.rs`, pub(crate).
    - `Question` is included when `m.pass` has a row for the node's agent.
    - `Tasks` is included when the list has items or an error.
  - `fn open_url(url: &str) -> anyhow::Result<String>` (runtime).

- [ ] **Step 1: Write failing tests**
  - `tasks_tab_lists_subtasks_beside_the_thread`: a working cook with the canvas list, at
    160×40.
    - Shows `tasks 7/12`.
    - Shows `[~]` and `HRB-710`.
    - Shows `HRB-711 › HRB-735 › Call flow` or its cut form; assert the prefix
      `HRB-711 ›`.
    - Shows `youtrack`.
    - `[x]` is drawn in `theme::GREEN` and `[!]` in `theme::RED`.
  - `waiting_cook_opens_on_question_and_s_switches`: a cook with a pass question and a list.
    It shows `waiting for you`. After the `s` key it shows `HRB-710`; after `s` again,
    `waiting for you`.
  - `red_cook_without_pass_question_gets_tasks`: Herdr `blocked`, no pass row, so the tasks
    tab shows.
  - `error_only_list_shows_the_error`: the list has an error and no items. The panel shows
    `failed` and the error text, in `theme::AMBER`. A list with no items and no error gives
    no tasks tab and no panel.
  - `tab_click_switches`: a click on the `tasks` tab hit gives `App.side == Some(Tasks)`.
  - `wheel_over_list_scrolls_it_not_the_brigade`:
    - over `Target::SubtaskList`, `ScrollDown` gives `sub_scroll == 1` and the selected
      brigade key is unchanged;
    - over the brigade, it still moves the selection.
  - `row_click_opens_only_web_urls`: a row with `https://yt.x/1` gives
    `Some(Act::OpenUrl(..))`; a row with `file:///c` gives `None`.
  - `tasks_tab_survives_a_model_refresh`: with `side = Tasks` and `sub_scroll = 2`,
    `app.sync(&new_model)` with the same cook keeps both. Selecting another agent resets both.
  - `panel_widths`:
    - at 99 and 109 columns no panel is drawn, though the brigade still has `7/12`;
    - at 120 columns the panel is drawn without the `closed` column (no `11-18`);
    - at 140 columns `11-18` and a spent value `3h 10m` appear.
- [ ] **Step 2:** `cargo test tui::` → FAIL.
- [ ] **Step 3: Implement.**
  - **Panel width:** the `Question` tab keeps `SIDE_W` (48). `Tasks` is 66 when
    `area.width >= 140`, else 48 in compact form (columns: box, id, path+title, status).
  - **Tab strip:** the first panel line, one hit per tab.
  - **Tasks header:** root id, a bar of 10 cells, `N of M closed`, the total spent
    (`27h 10m spent`), and `source · <age of ok_at>`. An error adds a line
    `failed <age> ago: <error>`.
  - **Rows:**
    - one line each, with a rule line between the open items and the closed ones;
    - `sub_scroll` is clamped to the row count;
    - each visible row gets a `SubtaskRow(i)` hit, and the whole list area a `SubtaskList`
      hit, added first so the rows win.
  - **Wheel:** in `mouse()`, if `hits.at(...)` is `SubtaskList` or `SubtaskRow`, adjust
    `sub_scroll` instead of sending Up/Down.
  - **`s` key:** on a brigade node with two tabs it flips `app.side`.
  - **Reset:** `side` and `sub_scroll` reset where `thread_scroll` is reset on a selection
    change (`app.rs:425`, `:556`).
  - **`open_url`:**
    - re-checks `is_web_url`;
    - runs `rundll32.exe url.dll,FileProtocolHandler <url>` on Windows, `open <url>` on
      macOS, `xdg-open <url>` elsewhere;
    - uses `std::process::Command`, no shell, spawn without waiting;
    - returns `"opened <url>"`.
- [ ] **Step 4:** `cargo test` and `cargo clippy --all-targets` → green.
- [ ] **Step 5:** Commit `feat(tui): tasks tab beside the thread`.

### Task 9: Docs and a live run in kitchen-lab

**Files:**
- Modify:
  - `README.md`: the tenant keys and the script contract (a short copy of spec §5 with the
    JSON example);
  - `AGENTS.md`: Phase 3 status line;
  - `docs/history/2026-11-origin-and-decisions.md`: a subtasks paragraph and next steps;
  - the spec Status line, which becomes "implemented".
- Create: `templates/kitchen-subtasks.example.sh`, a commented skeleton that prints the JSON
  (no tracker calls; placeholders where the tenant's tracker CLI goes).

- [ ] **Step 1: Live run.** Work in a throwaway `KITCHEN_HOME` under `$TEMP` with
  `HERDR_SESSION=kitchen-lab`.
  - A tenant `lab` with `subtasks_cmd = ["bash","stub.sh"]` and `subtasks_every = "1m"`.
    `stub.sh` cats a fixed 12-item JSON copied from the canvas sample.
  - Register a cook on task `HRB-705` in the lab session (as the inspector run did).
  - Start the bus. Within a minute, `subtask_lists` has `ok_at` set and 12 rows.
  - Open `kitchen tui` in the lab and select the cook. The column shows `7/12`, the tasks tab
    lists the rows, and `s` and the wheel work.
  - Break the stub (`exit 1`). After the next minute the amber error shows and the 12 rows
    stay.
  - Fix the stub. The error clears.
- [ ] **Step 2:** Clean up the lab home. Never touch the author's default session.
- [ ] **Step 3:** Write the docs. Run `cargo test` and `cargo clippy --all-targets` → green.
- [ ] **Step 4:** Commit `docs: subtasks (README, template, status)`.
