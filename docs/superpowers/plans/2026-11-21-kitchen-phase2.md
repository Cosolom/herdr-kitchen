# Kitchen phase 2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The kitchen TUI (brigade, pass, history, inspector placeholder) as part of the Herdr
plugin, with the ledger, bus and CLI changes it needs: phase-1 fixes, ledger v2, plan autonomy,
pass mechanics, commis, live tokens and daily spend, board tab, releases.

**Architecture:** One Rust binary. The TUI is a standalone ledger client: a refresh thread reads
the ledger and the Herdr snapshot, a worker thread runs actions, the UI thread only draws and
handles keys. Every TUI action is a CLI-verb function in `src/commands/`. The bus stays the only
writer of derived state and the only notifier.

**Tech Stack:** Rust 1.95, edition 2024. Existing crates plus `ratatui = "0.30"` (use its
re-exported `ratatui::crossterm`; no separate crossterm dependency).

**Spec:** `docs/superpowers/specs/2026-11-21-kitchen-phase2-design.md` (rev 2), on top of
`docs/superpowers/specs/2026-11-20-kitchen-design.md`. Read both. Section refs below (`§5.6`) are
to the phase-2 spec.

## Global Constraints

- Work in `C:\projects\herdr-kitchen-wt\phase2`, branch `phase2`. Never on `main`.
- TDD: failing test first (`FakeHerdr` + `Ledger::open_memory()` or a tempfile ledger), watch it
  fail, then fix. After each task: `cargo test` and `cargo clippy --all-targets -- -D warnings`
  green, then commit.
- Commit messages end with the two attribution lines given in the session
  (`Co-Authored-By: …`, `Claude-Session: …`).
- Code comments and docs in English. No tenant names, paths or secrets in the repo; examples use
  `example-tenant`.
- Live Herdr only in session `kitchen-lab` **with a temporary `KITCHEN_HOME`** (§3). Never touch
  the default session from tests. `herdr plugin link/unlink` needs the author's OK.
- Windows first; everything compiles on Linux (`#[cfg(windows)]`/`#[cfg(unix)]` where needed).
- Defaults: snooze 30 min; refresh ~1 s; socket read timeout 5 s; hook ledger busy timeout
  500 ms; pass side column at ≥ 140 columns; budget amber ≥ 80 %, red ≥ 100 %.
- Colors (canvas): chef `#b4a3f5`, sous `#ead9a2`, cook `#7fbbe3`, commis `#7fd1c2`,
  inspector `#e3b566`; red `#f07272`, blue `#7fbbe3`, green `#a7cf7f`, amber `#e3b566`,
  dim `#9195ad`, text `#dcd8c8`, guide line `#5d6180`, selected bg `#2f3247`, panel bg `#24263a`,
  border `#3a3d54`.
- Glyphs: working/waiting `●`, idle `○`, done `✓`, failed `✕`, warn `▲`, ok `◆`.
- The release exe is locked while the bus runs: lab runs use `target\debug` or a copied exe.

## Review Focus

1. **A pane leaves the snapshot for one tick (Herdr hiccup, `unknown` status)**: nothing is closed
   or re-filed; questions survive. Tests in Task 3 and Task 7.
2. **The human acts on a row that moved** (pass reorders between refresh and keypress): the action
   still targets the `qid`/`agent_id` that was selected. Test in Task 21.
3. **Herdr hangs mid-call**: the TUI keeps drawing and `q` quits within 1 s. Test in Task 25
   (refresh thread with a blocking fake) and Task 19 (socket read timeout).
4. **The live v1 ledger with real rows** opens under the new binary, migrates once, and an old
   binary opening it afterwards cannot break it. Tests in Task 6.
5. **A sous submits a plan while blocked on its own dialog**: both stay on the pass; unblocking
   closes only the dialog. Tests in Task 7 and Task 16.

---

## Part A — phase-1 fixes (§5.0)

### Task 1: Transcript usage counted once per message

**Files:** Modify `src/transcript.rs`.

**Interfaces:**
- Produces: `pub struct Usage { pub total_tokens: u64, pub ctx_peak: u64, pub last_ctx: u64 }`;
  `pub fn usage(session_id: &str, projects_dir: &Path) -> Option<Usage>` (unchanged signature);
  `pub fn usage_of_file(path: &Path) -> Option<Usage>`;
  `pub struct Cursor` (incremental reader, Task 17) with
  `pub fn new(path: PathBuf) -> Self`, `pub fn advance(&mut self) -> std::io::Result<Usage>`.

- [ ] **Step 1: Failing tests**
  - `usage_counts_each_message_id_once`: two lines with `message.id = "m1"` and identical usage
    `(10, 490, 500)/10`, one line `m2` `(0,1000,2000)/20` → `total_tokens == 1010 + 3020`,
    `ctx_peak == 3000`, `last_ctx == 3000`.
  - `lines_without_message_id_still_count` (old transcripts): keep the current sum behavior.
  - `cursor_skips_half_written_line`: write `line(m1)` + half of `line(m2)` (no `\n`) → `advance`
    gives m1 only; append the rest + `\n` → `advance` gives m1 + m2, m1 not doubled.
  - `cursor_recounts_after_truncation`: file shrinks → totals recomputed from scratch.
- [ ] **Step 2:** `cargo test transcript` → FAIL.
- [ ] **Step 3:** Implement. Dedup key = `message.id`; `last_ctx` = ctx of the last counted
  message. `Cursor` keeps `offset`, `len`, `seen: HashSet<String>`, running `Usage`; advances the
  offset only to the byte after the last `\n`; if the file length < stored offset, reset all state.
  `usage_of_file` = fresh `Cursor` + one `advance`.
- [ ] **Step 4:** `cargo test transcript` → PASS. **Step 5:** commit
  `fix: count transcript usage once per message id`.

### Task 2: Bus tick on a monotonic deadline

**Files:** Modify `src/bus/mod.rs` (`run`, loop near line 231).

- [ ] **Step 1: Failing test** `tick_fires_under_a_steady_event_stream`: `BusOpts { tick: 50ms,
  max_cycles: Some(1) }`, a fake event batch whose iterator yields an `Event::Other` every 10 ms for
  300 ms (wrap a `std::iter::from_fn` with `thread::sleep`); a cook pane with
  `tokens.cost = "$1.50"` → after `run` returns, `ledger.agent(id).cost_usd == 1.5`.
- [ ] **Step 2:** run → FAIL (cost never sampled).
- [ ] **Step 3:** Keep `next_tick: Instant`; `recv_timeout(next_tick.saturating_duration_since(now))`;
  run `tick` whenever `Instant::now() >= next_tick` (also right after handling an event), then
  `next_tick += opts.tick` (reset to now + tick if far behind).
- [ ] **Step 4:** PASS. **Step 5:** commit `fix(bus): tick on a fixed deadline, not after idle`.

### Task 3: One rule for `unknown`; closing a cook pane cancels its task

**Files:** Modify `src/bus/mod.rs` (`reconcile`), `src/bus/logic.rs` (`on_event`, `Action`),
`src/ledger/mod.rs`.

**Interfaces:**
- Produces: `Ledger::cancel_open_task(&self, agent_id: i64) -> anyhow::Result<bool>` (sets
  `status='canceled'`, `ended_at`, `cost_usd` from the agent, only where `ended_at IS NULL`);
  `Action::CancelTask { agent_id: i64 }`;
  `pub fn closes_question(status: AgentStatus) -> bool` in `logic` (true for idle/working/done).

- [ ] **Step 1: Failing tests**
  - `reconcile_keeps_questions_on_unknown`: cook blocked with an open question, snapshot status
    `Unknown` → question still open after `reconcile`.
  - `pane_closed_cancels_open_task` (logic): `on_event(PaneClosed)` for a cook includes
    `CancelTask { agent_id }`; for a sous it does not.
  - `reconcile_missing_cook_pane_cancels_task`: task row `in progress` → `canceled`, `ended_at`
    set; a task already `done` stays `done`.
- [ ] **Step 2:** FAIL. **Step 3:** use `closes_question` in both paths; push `CancelTask` for
  cooks wherever `CloseAgent { reason: "pane_closed" }` is pushed; `apply` calls
  `cancel_open_task`. **Step 4:** PASS. **Step 5:** commit
  `fix(bus): keep questions on unknown; cancel the task of a closed cook`.

### Task 4: `kitchen status` scoped to the caller's tenant

**Files:** Modify `src/commands/status.rs`.

- [ ] **Step 1: Failing test** `status_from_a_sous_shows_only_its_tenant`: Kit with a second
  tenant `u` (extend the Kit config in the test), questions in `t` and `u`; `status(&k.ctx(Some(sous_t_pane)))`
  contains the `t` question text and not the `u` one; `status(&k.ctx(None))` shows both; the chef
  sees both.
- [ ] **Step 2:** FAIL. **Step 3:** if `ctx.caller()` is a non-chef agent, filter tenants and
  questions to its tenant. **Step 4:** PASS. **Step 5:** commit
  `fix(status): a tenant agent sees only its own tenant`.

### Task 5: Launcher executable bit

**Files:** `scripts/run-kitchen.sh` (mode only).

- [ ] **Step 1:** `git update-index --chmod=+x scripts/run-kitchen.sh`.
- [ ] **Step 2:** `git ls-files -s scripts/run-kitchen.sh` → `100755`. **Step 3:** commit
  `fix: run-kitchen.sh is executable in git`. (CI smoke test comes in Task 28.)

## Part B — ledger v2 (§5.8, §5.9)

### Task 6: Migrator and schema v2

**Files:** Modify `src/ledger/mod.rs` (`open`, `init`), `src/ledger/schema.sql` (becomes the v2
schema for empty databases); Create `src/ledger/migrate.rs`; Test fixture
`tests/fixtures/ledger_v1.sql` (the current v1 schema + one row per table).

**Interfaces:**
- Produces: `pub const SCHEMA_VERSION: i64 = 2;`
  `pub(crate) fn migrate(conn: &Connection) -> anyhow::Result<()>`;
  `Ledger::immediate<T>(&self, f: impl FnOnce(&Ledger) -> anyhow::Result<T>) -> anyhow::Result<T>`
  (`BEGIN IMMEDIATE` … `COMMIT`, `ROLLBACK` on error).
- v2 DDL exactly as §5.9: `agents` + `tokens INTEGER`, `ctx_k INTEGER`, `ctx_peak_k INTEGER`;
  `questions` + `notified_at TEXT`, `decision_delivered_at TEXT`; `assignments` +
  `plan_item_id INTEGER` with `CREATE UNIQUE INDEX assignments_plan_item ON
  assignments(plan_item_id) WHERE plan_item_id IS NOT NULL`; tables `plan_items(id INTEGER PRIMARY
  KEY, question_id INTEGER NOT NULL, idx INTEGER NOT NULL, task_id TEXT NOT NULL, title TEXT, name
  TEXT NOT NULL, model TEXT, note TEXT, approved INTEGER)`, `spend_days(agent_id INTEGER NOT NULL,
  day TEXT NOT NULL, cost_start REAL, tokens_start INTEGER, PRIMARY KEY(agent_id, day))`,
  `tenant_overrides(tenant TEXT PRIMARY KEY, autonomy TEXT NOT NULL, set_at TEXT NOT NULL)`;
  `DROP INDEX questions_one_open` + `CREATE UNIQUE INDEX questions_one_open ON
  questions(agent_id) WHERE status IN ('open','delivery_failed') AND kind IN ('dialog','raw')`;
  `CREATE UNIQUE INDEX plans_one_open ON questions(tenant) WHERE kind = 'plan' AND status = 'open'`;
  `UPDATE questions SET notified_at = asked_at WHERE status IN ('open','delivery_failed')`;
  delete unconsumed `source='plan'` assignments with an `events` row `plan_assignments_dropped`.

- [ ] **Step 1: Failing tests** (in `migrate.rs`, tempfile ledgers):
  - `empty_db_gets_v2`: `user_version == 2`, `plan_items` exists.
  - `v1_file_migrates_with_rows`: load `ledger_v1.sql`, `Ledger::open` → version 2, every v1 row
    still readable through `live_agents`/`question`/`task_of`, open question has `notified_at`.
  - `migration_is_idempotent_after_downgrade_stamp`: migrate, set `user_version = 1` by hand,
    reopen → no error, still version 2, columns not duplicated.
  - `concurrent_first_open`: two threads `Ledger::open` the same v1 file at once → both `Ok`.
  - `newer_version_is_refused`: `user_version = 3` → `open` errors with "newer than this kitchen".
- [ ] **Step 2:** FAIL. **Step 3:** `init` no longer writes `user_version`; `migrate` runs under
  `BEGIN IMMEDIATE`, detects empty (no `agents` table) vs v0/v1 vs 2 vs >2; column adds check
  `pragma_table_info` first; `user_version = 2` last. Keep `busy_timeout` 5 s. `open_memory`
  runs the same path. **Step 4:** PASS (all 102 old tests too). **Step 5:** commit
  `feat(ledger): schema v2 with a locked, idempotent migrator`.

### Task 7: Question kinds, dialog-only predicates, queues, pane agents

**Files:** Modify `src/ledger/mod.rs`, `src/bus/mod.rs`, `src/bus/logic.rs`.

**Interfaces:**
- Produces:
  - `QKind::Plan`; `Question` gains `notified_at: Option<String>`,
    `decision_delivered_at: Option<String>`.
  - `Agent` gains `tokens: Option<i64>`, `ctx_k: Option<i64>`, `ctx_peak_k: Option<i64>`.
  - `Ledger::pane_agents(&self) -> Result<Vec<Agent>>` (live, role ≠ commis).
  - `Ledger::human_queue(&self) -> Result<Vec<Question>>` (open, owner human, not snoozed,
    priority then age; all kinds) — replaces `open_questions` (keep `open_questions` as an alias
    for callers until Task 16, then delete).
  - `Ledger::sous_queue(&self) -> Result<Vec<Question>>` (open, owner sous).
  - `Ledger::snoozed_count(&self) -> Result<u32>`.
  - `Ledger::pass_counts(&self) -> Result<PassCounts>` with
    `pub struct PassCounts { pub human: BTreeMap<String,u32>, pub sous: BTreeMap<String,u32> }`
    (replaces `open_count_by_tenant`).
  - `has_open_question`, `close_open_questions`, `insert_question` (both the `ON CONFLICT … WHERE`
    and the reselect) filter `kind IN ('dialog','raw')`; the `WHERE` text must equal the index
    predicate.
- [ ] **Step 1: Failing tests**
  - `plan_and_dialog_coexist_for_one_agent`: insert a `plan` question row by SQL for agent A,
    `open_question(dialog for A)` succeeds and returns a different id; `close_open_questions(A)`
    closes the dialog only.
  - `queues_split_by_owner_and_snooze`: one human, one `owner = sous`, one snoozed →
    `human_queue().len() == 1`, `sous_queue().len() == 1`, `snoozed_count() == 1`,
    `pass_counts().human["t"] == 1`, `.sous["t"] == 1`.
  - `pane_agents_skip_commis`.
  - bus `reconcile_and_tick_ignore_commis`: a live commis row with pane `commis:p1:a1` and its cook
    on `p1`: `reconcile` does not close it; two `tick`s return `false` (no resubscribe); the
    subscribe call lists `p1` only.
- [ ] **Step 2:** FAIL. **Step 3:** implement; bus `reconcile`/`tick`/subscription use
  `pane_agents`; labels use `pass_counts` (`logic::labels(&PassCounts, &[Agent])`: sous label
  `"<state> · N on the pass"` plus `" · M to decide"` when M > 0; chef = sum of human).
  **Step 4:** PASS. **Step 5:** commit `feat(ledger): plan kind, split queues, pane agents`.

### Task 8: Daily spend and live usage columns

**Files:** Modify `src/ledger/mod.rs`, `src/gates.rs`.

**Interfaces:**
- Produces:
  - `Ledger::set_usage(&self, id: i64, tokens: u64, ctx_k: u32, ctx_peak_k: u32) -> Result<()>`.
  - `Ledger::ensure_spend_baseline(&self, agent_id: i64, day: &str, cost: Option<f64>, tokens:
    Option<i64>) -> Result<()>` (insert-or-ignore).
  - `Ledger::spend_today(&self, tenant: &str, day: &str) -> Result<Option<f64>>` (Σ over agents of
    the tenant with a baseline today: `cost_usd − cost_start`; `None` when no agent of the tenant
    has a known cost) and `tokens_today(&self, tenant, day) -> Result<Option<i64>>`.
  - `pub fn local_day() -> String` (`%Y-%m-%d`, local).
  - `cost_today` is removed; `gates::check_spawn` uses `spend_today(..).unwrap_or(0.0)`.
- [ ] **Step 1: Failing tests**
  - `spend_today_counts_only_todays_delta`: agent created "yesterday" (SQL update of
    `created_at`), baseline today `cost_start = 5.0`, `cost_usd = 7.5` → `Some(2.5)`.
  - `spend_today_unknown_is_none`: no baselines → `None`.
  - `baseline_is_written_once`: second `ensure_spend_baseline` with another value keeps the first.
  - gates `budget_uses_todays_spend` (existing budget test rewritten on baselines).
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS. **Step 5:** commit
  `feat(ledger): per-day spend baselines and live usage`.

## Part C — verbs (§5.1, §5.6, §5.10)

### Task 9: Human-only guard, `assign` without `--source`, runtime autonomy

**Files:** Modify `src/commands/mod.rs`, `src/commands/assign.rs`, `src/main.rs`, `src/gates.rs`,
`src/config.rs`, `src/ledger/mod.rs`; Create `src/commands/autonomy.rs`.

**Interfaces:**
- Produces:
  - `Ctx::require_human(&self) -> anyhow::Result<()>`: error `"only the human can do this"` when
    `caller()` is any live kitchen agent.
  - `assign(ctx, tenant, task, note)` (no `source`), always `human`, human-only.
  - `Ledger::autonomy_override(&self, tenant) -> Result<Option<Autonomy>>`,
    `Ledger::set_autonomy_override(&self, tenant, Autonomy) -> Result<()>` (+ `events` row
    `autonomy_changed`).
  - `pub fn effective_autonomy(cfg: &Config, ledger: &Ledger, tenant: &Tenant) -> Autonomy`
    in `gates.rs`; `check_spawn` and `status` use it.
  - `commands::autonomy::set(ctx, tenant, mode: Autonomy) -> Result<String>`; CLI
    `kitchen autonomy --tenant <id> <command|plan|auto>`. `Autonomy` gains `FromStr`.
- [ ] **Step 1: Failing tests** `assign_from_an_agent_pane_is_refused`,
  `assign_writes_human_source`, `autonomy_override_beats_config` (config `command`, override
  `plan` → `check_spawn` wants a `plan` assignment), `autonomy_from_agent_refused`.
- [ ] **Step 2–4:** FAIL → implement → PASS. Update `kitchen-sous` skill text: the sous asks the
  human to run `kitchen assign` (it can no longer run it itself from its pane).
- [ ] **Step 5:** commit `feat: human-only assign and runtime autonomy`.

### Task 10: Spawn reserves before launching

**Files:** Modify `src/commands/spawn.rs`, `src/ledger/mod.rs`.

**Interfaces:**
- Produces: `Ledger::reserve_assignment(&self, tenant, task_id, source, agent_id) -> Result<bool>`
  (consumes the oldest unconsumed row of exactly that `source`);
  `Ledger::set_pane(&self, agent_id, pane_id) -> Result<()>`;
  `Ledger::delete_agent(&self, agent_id) -> Result<()>` (only rows in state `starting`; also
  releases assignments it consumed).
- Flow (§5.6): `immediate { check_spawn; register_agent(state "starting", pane_id =
  "starting:<uuid-ish>"); reserve_assignment (required source) or refuse; create_task }` → Herdr
  `tab_create` + launch → `set_pane`, state `unknown`; on any Herdr error → `delete_agent`, task row
  removed, error returned.
- [ ] **Step 1: Failing tests** `spawn_in_plan_mode_ignores_human_assignment` (only `human`
  assignment present, override `plan` → refused, no `tab_create` call),
  `spawn_consumes_exactly_one_assignment` (two `plan` rows → one left), `failed_launch_releases`
  (FakeHerdr with a `fail_tab_create` flag → assignment unconsumed, no live agent, no task),
  `cook_row_exists_before_launch` (FakeHerdr records `live_agents().len()` at `send_text` time via
  a hook closure — or assert order through `events`).
- [ ] **Step 2–4.** Add `pub fail: RefCell<HashSet<&'static str>>` to `FakeHerdr` for injected
  failures (`"tab_create"`, `"agent_prompt"`, `"notify"`, `"close_tab"`).
- [ ] **Step 5:** commit `feat(spawn): reserve the assignment and register before launch`.

### Task 11: `delegate`, `snooze`, `message`, `nudge-retro`

**Files:** Create `src/commands/pass.rs` (delegate, snooze) and `src/commands/agent.rs` (message,
nudge-retro, stop); Modify `src/main.rs`.

**Interfaces:**
- Produces: `pass::delegate(ctx, qid) -> Result<String>`; `pass::snooze(ctx, qid, minutes: i64)`;
  `agent::message(ctx, agent_id, text: &str)`; `agent::nudge_retro(ctx, agent_id)`.
  Tenant guard: reuse `answer::load_question` (make it `pub(crate)`) and add
  `agent::load_agent(ctx, id)` with the same rule.
- Delegate prompt text (exact):
  `"Question #{qid} from {asker} ({task}) is yours to decide:\n{text}\n{options numbered}\nReply with `kitchen answer {qid} --option N`."`
- [ ] **Step 1: Failing tests** `delegate_moves_owner_after_prompt`,
  `delegate_keeps_owner_when_prompt_fails`, `delegate_refuses_raw`,
  `delegate_refuses_when_asker_is_the_sous`, `delegate_refuses_without_live_sous`,
  `snooze_sets_until`, `message_refuses_commis`, `nudge_retro_only_cooks`,
  `cross_tenant_message_refused`.
- [ ] **Step 2–4.** **Step 5:** commit `feat: delegate, snooze, message, nudge-retro verbs`.

### Task 12: `stop`

**Files:** Modify `src/commands/agent.rs`, `src/ledger/mod.rs`, `src/main.rs`.

**Interfaces:**
- Produces: `agent::stop(ctx, agent_id) -> Result<String>`;
  `Ledger::close_children(&self, parent_id, reason) -> Result<usize>` (commis).
- Steps exactly as §5.10.
- [ ] **Step 1: Failing tests** `stop_closes_tab_and_cancels_task`,
  `stop_keeps_done_status` (task `done` before stop stays `done`), `stop_refuses_shared_tab`
  (two panes with the same `tab_id` in the fake snapshot), `stop_refuses_sous`,
  `stop_closes_commis`.
- [ ] **Step 2–4.** **Step 5:** commit `feat: kitchen stop for cooks`.

### Task 13: `plan submit`

**Files:** Create `src/commands/plan.rs`, `src/plan.rs` (file format); Modify `src/ledger/mod.rs`,
`src/main.rs`.

**Interfaces:**
- Produces:
  - `plan::PlanFile { item: Vec<PlanItemIn> }`,
    `PlanItemIn { task: String, title: Option<String>, name: String, model: Option<String>,
    note: Option<String> }` (serde, TOML); validation: ≥ 1 item, `name` and `model` pass
    `safe_token`, no duplicate `task`.
  - `Ledger::submit_plan(&self, tenant, sous_id, items: &[PlanItemIn]) -> Result<i64>` (qid; one
    `immediate` transaction: supersede the open plan, insert question `kind='plan'`,
    `text = "staffing plan · N items"`, insert `plan_items` with `idx` 1..N).
  - `Ledger::plan_items(&self, qid) -> Result<Vec<PlanItem>>`,
    `PlanItem { id, idx, task_id, title, name, model, note, approved: Option<bool> }`.
  - `commands::plan::submit(ctx, file: &Path) -> Result<String>`; CLI
    `kitchen plan submit --file <f>`.
- [ ] **Step 1: Failing tests** `submit_requires_sous_and_plan_mode`,
  `submit_supersedes_previous`, `submit_rejects_bad_file` (dup task, bad model token, empty),
  `submit_leaves_question_unnotified` (`notified_at IS NULL`).
- [ ] **Step 2–4.** **Step 5:** commit `feat: kitchen plan submit`.

### Task 14: Plan decisions and delivery

**Files:** Modify `src/commands/plan.rs`, `src/ledger/mod.rs`, `src/main.rs`,
`skills/kitchen-sous/SKILL.md`.

**Interfaces:**
- Produces:
  - `pub enum Decision { Approve(Vec<u32>), Reject(Option<String>), Return(String) }`
    (`Approve(vec![])` = all items).
  - `Ledger::decide_plan(&self, qid, &Decision) -> Result<()>` (one `immediate`; refuses unless
    `kind='plan' AND status='open'`; error text for superseded: `"plan #{qid} was replaced;
    reload"`; sets status `answered`/`closed` with `closed_reason` `rejected`/`returned`, items'
    `approved`, inserts `assignments(source='plan', plan_item_id)`).
  - `commands::plan::decide(ctx, qid, Decision) -> Result<String>` (human-only; decide, then
    `deliver`) and `commands::plan::deliver(ctx, qid) -> Result<String>` (builds the sous message
    from the stored decision, `agent_prompt`, sets `decision_delivered_at`; idempotent).
  - Sous message (exact first line): `"Plan #{qid}: approved {n} of {m}."` then one line per
    approved item `"- {task} as {name}{ (model)}"`, then `"Not approved: …"`, then
    `"Comment: …"`, then `"Hire the approved ones with kitchen spawn."` (approve only).
  - CLI `kitchen plan approve <qid> [--items 1,3]`, `plan reject <qid> [--comment]`,
    `plan return <qid> --comment`, `plan deliver <qid>`.
- [ ] **Step 1: Failing tests** `approve_selected_writes_plan_assignments`,
  `approve_after_supersede_refused`, `decide_from_agent_refused`,
  `failed_delivery_keeps_decision_and_resend_adds_nothing` (fail `agent_prompt`, then `deliver`
  succeeds; assignment count unchanged), `spawn_after_approve_allows_two_refuses_third`.
- [ ] **Step 2–4.** Update the sous skill's `plan` row and add a "Staffing plans" section
  (format, `kitchen plan submit`, wait for the decision message).
- [ ] **Step 5:** commit `feat: plan approve, reject, return and delivery`.

## Part D — bus (§5.6, §5.7, §5.8)

### Task 15: One notification path, snooze re-notify, label resync

**Files:** Modify `src/bus/logic.rs`, `src/bus/mod.rs`, `src/ledger/mod.rs`.

**Interfaces:**
- Produces: `Ledger::to_notify(&self) -> Result<Vec<Question>>` (open, owner human,
  `notified_at IS NULL`, not snoozed); `Ledger::mark_notified(&self, qid)`;
  `Ledger::wake_snoozed(&self) -> Result<usize>` (open, human, `snooze_until <= now` → clear
  `snooze_until`, `notified_at = NULL`); `Action::NotifyPending` replaces `Action::Notify`.
- Notification text: title `"{tenant} › {agent name}"`; body = first line of the question text
  (plan: `"staffing plan · N items"`).
- Bus runs `wake_snoozed` + `NotifyPending` + `SyncLabels` on every tick and after every
  `OpenQuestion`/`CloseQuestions`.
- [ ] **Step 1: Failing tests** `blocked_event_notifies_once_by_qid` (event, then reconcile, then
  tick → one `notify` call), `notify_failure_retries_next_tick` (fail `notify` once),
  `snooze_expiry_renotifies`, `answered_snoozed_question_is_not_notified`,
  `plan_submit_is_notified_by_tick`, `delegated_question_not_counted_for_chef`
  (labels: chef label without it, sous label `· 1 to decide`).
- [ ] **Step 2–4.** **Step 5:** commit `feat(bus): notify by qid, snooze re-notify, split counts`.

### Task 16: Live tokens, spend baselines, plan nudge, commis lifecycle

**Files:** Modify `src/bus/mod.rs`, `src/bus/logic.rs`.

**Interfaces:**
- Consumes: `transcript::Cursor` (Task 1), `Ledger::set_usage`, `ensure_spend_baseline`,
  `local_day` (Task 8), `effective_autonomy` (Task 9), `close_children` (Task 12).
- Produces: `pub struct Sampler { cursors: HashMap<i64, (String /*session*/, transcript::Cursor)> }`
  with `fn sample(&mut self, ledger, agents: &[Agent], projects_dir: &Path)`; `BusOpts` gains
  `projects_dir: PathBuf`.
- On tick: baseline for each pane agent (`cost` known or not, `tokens`); usage → `set_usage`
  (replace, never add); a session change resets that agent's cursor.
- On `CloseAgent` of a cook: `close_children(cook, "parent_closed")`; if the tenant's effective
  autonomy is `plan` and it has no open plan and a live sous → `agent_prompt(sous, "A cook slot is
  free in {tenant}. If there is work, submit a staffing plan with kitchen plan submit.")`.
- [ ] **Step 1: Failing tests** `tick_sets_usage_from_transcript` (fixture transcript under a temp
  projects dir), `bus_restart_does_not_double_tokens` (two Samplers over the same file → same
  `tokens`), `first_tick_of_day_writes_baseline`, `cook_close_closes_commis`,
  `plan_mode_cook_close_nudges_sous_once`, `plan_item_survives_unblock` (sous with a plan blocks
  and unblocks → plan still open).
- [ ] **Step 2–4.** **Step 5:** commit `feat(bus): live usage, daily baselines, plan nudge, commis cleanup`.

## Part E — commis (§5.5)

### Task 17: Hook payload spike (lab, throwaway)

**Files:** Create `tests/fixtures/hook_subagent_start.json`, `tests/fixtures/hook_subagent_stop.json`.

- [ ] **Step 1:** Temp home (`%TEMP%\kitchen-lab-home`) with a `kitchen.toml` for one tenant whose
  root is a temp git repo. In that repo's `.claude/settings.local.json`, register `SubagentStart`
  and `SubagentStop` hooks that append stdin to a file.
- [ ] **Step 2:** In `herdr --session kitchen-lab`, run `claude -p "Use the Task tool with the
  general-purpose agent to list files, then stop." --model haiku` in that repo (cost < $0.05).
  Repeat once from a `git worktree` with the lean flags
  (`--setting-sources project,local --strict-mcp-config`).
- [ ] **Step 3:** Save one start and one stop payload (scrub paths to `C:/example`) as fixtures.
  Record field names and whether the worktree run fired the hooks in the plan's notes at the end
  of this file. If names differ from §5.5, the fixtures win.
- [ ] **Step 4:** commit `test: Claude Code subagent hook payload fixtures`.

### Task 18: `hook subagent`, `install-hooks`, worktree copy

**Files:** Create `src/commands/hooks.rs`; Modify `src/main.rs` (fast path before `env()`),
`src/commands/setup.rs` (`install_skills` calls `install_hooks`), `src/commands/spawn.rs`
(`worktree` copies settings), `src/ledger/mod.rs`.

**Interfaces:**
- Produces:
  - `hooks::subagent(ledger: &Ledger, pane_id: Option<&str>, payload: &serde_json::Value) ->
    anyhow::Result<()>`; main: `Cmd::Hook { kind: HookKind::Subagent }` opens the ledger with
    `Ledger::open_with_timeout(path, Duration::from_millis(500))`, reads stdin, calls it, logs
    errors to `<state>/hooks.log`, **always exits 0**, never builds a `HerdrClient` or syncs
    tenants.
  - `Ledger::commis_start(&self, cook_id, agent_key: &str, name: &str) -> Result<i64>`;
    `Ledger::commis_stop(&self, cook_id, agent_key, name, tokens: Option<u64>) -> Result<()>`
    (insert-and-close if no start). Pane id `format!("commis:{cook_pane}:{agent_key}")`.
  - `hooks::install(root: &Path, exe: &Path) -> Result<String>` (merge into
    `.claude/settings.local.json`: `hooks.SubagentStart` / `hooks.SubagentStop` entries with
    `{"type":"command","command":"\"<exe>\" hook subagent"}`; keep other hooks; idempotent by
    command string); CLI `kitchen install-hooks --tenant <id>`.
  - `spawn --worktree`: after creating the worktree, merge the tenant root's
    `.claude/settings.local.json` into the worktree's.
- [ ] **Step 1: Failing tests** `start_then_stop_records_commis` (fixtures),
  `stop_without_start_inserts_closed`, `repeated_start_is_one_row`, `unknown_pane_is_noop`,
  `install_hooks_merges_and_is_idempotent` (existing unrelated hook preserved; second run → no
  duplicate), `worktree_gets_local_settings`.
- [ ] **Step 2–4.** **Step 5:** commit `feat: commis rows from subagent hooks`.

## Part F — TUI (§5.2–§5.4, §5.11)

### Task 19: Socket read timeout and the TUI model (tree)

**Files:** Modify `Cargo.toml` (`ratatui = "0.30"`), `src/herdr/transport.rs` (read timeout:
Windows via a reader thread + `recv_timeout`, unix via `set_read_timeout`), `src/lib.rs`;
Create `src/tui/mod.rs`, `src/tui/model.rs`.

**Interfaces:**
- Produces (`tui::model`, pure):
  - `pub enum Disp { Waiting, Working, Idle, Done, Failed }`;
  - `pub struct Node { pub key: NodeKey, pub role: NodeRole, pub name: String, pub tenant:
    Option<String>, pub agent_id: Option<i64>, pub task_id: Option<String>, pub title: String,
    pub disp: Disp, pub waiting_below: u32, pub cost_own: Option<f64>, pub cost_tree: Option<f64>,
    pub tok_own: Option<i64>, pub tok_tree: Option<i64>, pub ctx_k: Option<i64>, pub age: String,
    pub retro: Option<String>, pub question: Option<String>, pub autonomy: Option<Autonomy>,
    pub cooks: Option<(u32, u32)>, pub budget: Option<(f64, f64)>, pub children: Vec<Node> }`;
  - `pub enum NodeRole { Kitchen, Chef, Tenant, Sous, Cook, Commis, Inspector }`;
    `pub enum NodeKey { Root, Tenant(String), Agent(i64), Inspector(String) }`;
  - `pub struct Inputs { pub agents: Vec<Agent>, pub closed_commis: Vec<Agent>, pub tasks:
    Vec<TaskRow>, pub human: Vec<Question>, pub sous_q: Vec<Question>, pub tenants:
    Vec<TenantView>, pub statuses: HashMap<String, AgentStatus>, pub now: DateTime<Utc> }`,
    `pub struct TenantView { pub id: String, pub priority: u32, pub autonomy: Autonomy,
    pub max_cooks: u32, pub active_cooks: u32, pub budget_usd: f64, pub spent_today: Option<f64>,
    pub retro_k: u32 }`;
  - `pub fn build_tree(i: &Inputs) -> Node` (logical tree, §5.2);
  - `pub fn disp_of(herdr: Option<AgentStatus>, ledger_state: &str, task_status: Option<&str>,
    waiting: bool) -> Disp`.
  - `TaskRow` gains `started_at`, `ended_at`, `cost_usd`, `tokens`, `ctx_peak_k`;
    `Ledger::tasks_recent(&self, limit: u32) -> Result<Vec<TaskRow>>`.
- [ ] **Step 1: Failing tests** `tree_without_chef_has_kitchen_root`,
  `tenant_without_sous_shows_not_started`, `restarted_sous_keeps_cooks_under_tenant`,
  `commis_under_their_cook`, `herdr_done_is_idle_task_done_is_done`,
  `waiting_bubbles_counts_to_root` (one waiting cook → tenant 1, root 1),
  `tree_sums_tokens_and_unknown_money` (commis tokens add to cook tree; commis `$` is `None`; a
  cook with no cost leaves the tenant `$tree` `None` only when no child has a cost),
  transport `read_times_out` (a `Conn` that never returns → error within 6 s, unix and Windows).
- [ ] **Step 2–4.** **Step 5:** commit `feat(tui): brigade model; socket read timeout`.

### Task 20: Model: pass, history, filter, header totals

**Files:** Modify `src/tui/model.rs`.

**Interfaces:**
- Produces: `pub struct PassRow { pub qid: i64, pub tenant: String, pub who: String, pub task:
  Option<String>, pub age: String, pub first_line: String, pub kind: QKind, pub delegated: bool,
  pub undelivered: bool }`; `pub fn pass_rows(i: &Inputs) -> (Vec<PassRow>, Vec<PassRow> /*delegated*/)`;
  `pub struct HistRow { … tenant, task_id, title, status, cost, tokens, ctx_peak_k, retro,
  started, duration }`; `pub fn history_rows(tasks: &[TaskRow], now) -> Vec<HistRow>`;
  `pub fn filter_tree(n: &Node, q: &str) -> Option<Node>` (keeps ancestors of matches;
  case-insensitive over tenant, name, task, title); `pub struct Totals { spent: Option<f64>,
  budget: f64, tokens: Option<i64>, cooks: u32, on_pass: u32 }`; `pub fn totals(i: &Inputs) ->
  Totals`; `pub fn age(since: &str, now) -> String` (`"6m"`, `"2h"`, `"3d"`).
- [ ] **Step 1: Failing tests** `pass_rows_order_priority_then_age`,
  `plan_row_marked_undelivered_after_decision` (decided, `decision_delivered_at` null),
  `filter_keeps_ancestors`, `history_newest_first_with_duration`, `age_formats`.
- [ ] **Step 2–4.** **Step 5:** commit `feat(tui): pass, history and filter model`.

### Task 21: App state and keys

**Files:** Create `src/tui/app.rs`.

**Interfaces:**
- Produces:
  - `pub enum Tab { Brigade, Pass, History, Inspector }`; `pub enum Levels { All, One }`;
    `pub enum View { Cards, Table }`; `pub enum Style { A, B, C }`;
  - `pub struct Toggles { levels, view, style, tab }` (serde, `<state>/tui.toml`);
  - `pub enum Input { None, Filter(String), Answer(String), Message(String), Assign(String),
    Comment(String), Confirm(Pending) }`;
  - `pub enum Act { Focus(i64), Answer { qid: i64, reply: Reply }, Open(i64), Delegate(i64),
    Snooze(i64), Message { agent: i64, text: String }, NudgeRetro(i64), Stop(i64),
    StartSous(String), Assign { tenant: String, task: String, note: Option<String> },
    Autonomy { tenant: String, mode: Autonomy }, PlanApprove { qid: i64, items: Vec<u32> },
    PlanReturn { qid: i64, comment: String }, PlanReject { qid: i64 }, PlanDeliver(i64),
    ReadScreen(i64), Quit }`;
  - `pub struct App { pub toggles: Toggles, pub sel_brigade: Option<NodeKey>, pub sel_pass:
    Option<i64>, pub plan_checks: HashMap<i64, BTreeSet<u32>>, pub drill: Vec<NodeKey>,
    pub input: Input, pub status: String, pub collapsed: HashSet<NodeKey> }`;
  - `pub fn on_key(app: &mut App, model: &Model, key: KeyEvent) -> Option<Act>` — `Model` = the
    refresh snapshot (`tree`, `pass`, `delegated`, `history`, `totals`, `bus_up`, `herdr_age`).
  - Keys exactly as §5.4. Selection is stored by key/qid; when the model changes and the selected
    key is gone, select the nearest row by previous index.
- [ ] **Step 1: Failing tests** (table-driven): `enter_in_all_levels_focuses_agent`,
  `enter_in_one_level_drills`, `backspace_goes_up`, `x_asks_confirm_then_y_stops_same_agent`,
  `pass_digit_answers_selected_qid`, `selection_follows_qid_after_reorder`,
  `i_opens_text_only_with_type_option`, `raw_has_no_answer_keys`, `plan_space_toggles_enter_approves`,
  `tenant_row_S_A_M`, `quit_from_anywhere_but_input`, `toggles_cycle_l_v_c`.
- [ ] **Step 2–4.** **Step 5:** commit `feat(tui): app state and key map`.

### Task 22: Views: chrome, brigade table

**Files:** Create `src/tui/theme.rs` (colors, glyphs from Global Constraints), `src/tui/view/mod.rs`,
`src/tui/view/chrome.rs` (header, tabs, banners, footer key hints, status line),
`src/tui/view/table.rs`.

**Interfaces:**
- Produces: `pub fn draw(f: &mut Frame, app: &App, model: &Model)`; `table::rows(tree: &Node,
  app: &App) -> Vec<TableRow>` with guide-line prefixes computed like the canvas `withGuides`
  (`│ ` continuing, `├─`/`└─` own level).
- [ ] **Step 1: Failing tests** (`TestBackend` 160×40 and 100×30):
  `header_shows_totals_and_pass_count`, `bus_down_banner_red`, `herdr_stale_banner_amber`,
  `table_guides_match_canvas` (`├─` for a cook with a following sibling, `└─` for the last),
  `waiting_row_red_glyph_and_count`, `side_pass_only_when_wide`, `unknown_money_dash`.
- [ ] **Step 2–4.** **Step 5:** commit `feat(tui): header and brigade table`.

### Task 23: Views: cards A/B/C and one-level mode

**Files:** Create `src/tui/view/cards.rs`.

**Interfaces:** `pub fn draw_cards(f, area, tree: &Node, app: &App)`; card min width 34 cols,
columns = `area.width / 36` (≥ 1); "all" nests children inside the parent card, "one" shows the
breadcrumb line and direct children.
- [ ] **Step 1: Failing tests** `style_a_border_in_role_color`, `style_b_has_budget_and_ctx_bars`
  (bar text `▓▓▓░░` with percentage), `style_c_border_in_state_color`,
  `one_level_shows_breadcrumb_and_children_only`, `budget_bar_amber_at_80_red_at_100`.
- [ ] **Step 2–4.** **Step 5:** commit `feat(tui): cards A, B, C`.

### Task 24: Views: the pass, plan items, history, inspector placeholder

**Files:** Create `src/tui/view/pass.rs`, `src/tui/view/history.rs`, `src/tui/view/inspector.rs`.

- [ ] **Step 1: Failing tests** `pass_detail_shows_options_and_breadcrumb`,
  `pass_detail_screen_only_for_selected_qid` (screen tagged with another qid is not drawn),
  `raw_item_shows_screen_and_limited_keys`, `plan_item_checkboxes`, `delegated_dimmed_below`,
  `snoozed_counter`, `history_columns_and_status_colors`, `inspector_placeholder_text`
  (`"checks arrive in phase 3"`).
- [ ] **Step 2–4.** **Step 5:** commit `feat(tui): pass, history, inspector views`.

### Task 25: Runtime: threads, terminal, `kitchen tui`

**Files:** Create `src/tui/runtime.rs`; Modify `src/main.rs` (`Cmd::Tui`), `src/commands/mod.rs`
(an owned `CtxOwned` so worker threads build a `Ctx` with their own `Ledger`/`HerdrClient`).

**Interfaces:**
- Produces: `pub fn run_tui(home: &Path) -> anyhow::Result<()>`;
  `pub fn spawn_refresh(make: impl Fn() -> anyhow::Result<(Ledger, Box<dyn HerdrApi + Send>)>,
  tx: Sender<RefreshMsg>, every: Duration) -> JoinHandle<()>` where
  `RefreshMsg::{Model(Model), HerdrStale(Duration), Error(String)}`;
  `pub fn spawn_worker(make: …, rx: Receiver<Act>, tx: Sender<WorkerMsg>)`;
  `fn execute(ctx: &Ctx, act: &Act) -> Result<String>` maps each `Act` to its verb (Answer →
  `answer::answer`, Delegate → `pass::delegate`, …, ReadScreen → `read_visible(pane, 30)` tagged
  with the qid). Terminal setup/teardown restores the screen on panic (panic hook).
  Toggles load/save at start/exit. Holds no lock (board identity is Task 26).
- [ ] **Step 1: Failing tests** `refresh_keeps_last_model_when_herdr_hangs` (a fake whose
  `snapshot` sleeps 3 s; the channel still gets `HerdrStale` and the UI loop's `poll` returns
  within 150 ms), `worker_executes_answer_by_qid`, `execute_maps_every_act` (FakeHerdr call log per
  act).
- [ ] **Step 2–4.** Manual: `cargo run -- tui` against a temp home and `kitchen-lab`; `q` quits;
  terminal restored.
- [ ] **Step 5:** commit `feat(tui): runtime threads and kitchen tui`.

### Task 26: Board tab, `ensure.lock`, open-board action

**Files:** Modify `src/commands/setup.rs` (`ensure`), `src/main.rs` (`Cmd::OpenBoard`),
`herdr-plugin.toml`, `scripts/run-kitchen.ps1`/`.sh` (unchanged entry, new arg).

**Interfaces:**
- Produces: `setup::ensure` opens a `kitchen` tab running `kitchen tui` unless the pane id in
  `<state>/board.json` (`{"pane_id": "…"}`) is in the snapshot; `setup::open_board(ctx, exe)`
  focuses or opens it; both under `<state>/ensure.lock` (blocking lock, 10 s).
  Manifest actions `open-board-windows` / `open-board` titled `"Kitchen: open board"`.
- [ ] **Step 1: Failing tests** `ensure_opens_board_once`, `ensure_reopens_board_if_pane_gone`,
  `manual_tui_does_not_block_board`, `open_board_focuses_existing`.
- [ ] **Step 2–4.** **Step 5:** commit `feat: board tab in orcha`.

## Part G — release and acceptance

### Task 27: CI, release, fetch-or-build, README

**Files:** Create `.github/workflows/ci.yml`, `.github/workflows/release.yml`,
`scripts/fetch-or-build.ps1`, `scripts/fetch-or-build.sh` (mode 100755); Modify
`herdr-plugin.toml` (`[[build]]`), `README.md`.

- Asset names: `kitchen-<version>-x86_64-pc-windows-msvc.exe`,
  `kitchen-<version>-x86_64-unknown-linux-gnu`, `kitchen-<version>-aarch64-apple-darwin`, each with
  `.sha256`. Download URL
  `https://github.com/<owner>/herdr-kitchen/releases/download/v<version>/<asset>`; `<owner>` from
  `git config --get remote.origin.url` in the plugin root, fallback `Cosolom`.
- CI: `cargo test`, `cargo clippy --all-targets -- -D warnings`, then
  `sh scripts/run-kitchen.sh --version` (unix) / `powershell -File scripts/run-kitchen.ps1 --version`
  (Windows) after `cargo build --release`.
- [ ] **Step 1:** `fetch-or-build.ps1` on this machine with no release → falls back, builds,
  `target\release\kitchen.exe --version` prints `kitchen 0.2.0`. Bump `Cargo.toml` and manifest
  version to `0.2.0`.
- [ ] **Step 2:** `actionlint` if available, else YAML parse check with `python -c "import yaml"`.
- [ ] **Step 3:** README: TUI section (tabs, keys, toggles), plan mode, `install-hooks`,
  install-from-release, lab isolation note. Update `docs/design/README.md` status line,
  AGENTS.md status.
- [ ] **Step 4:** commit `build: CI, release workflow, fetch-or-build`. No tag, no push.

### Task 28: Lab tests and manual acceptance

**Files:** Modify `tests/lab.rs`; Create `docs/acceptance/2026-11-2x-phase2.md`.

- [ ] **Step 1:** lab tests (`#[ignore]`, temp home, `HERDR_SESSION=kitchen-lab`):
  `lab_answer_through_tui_execute` (cook asks → `execute(Act::Answer)` → unblocked),
  `lab_plan_approve_two_of_three`, `lab_commis_row_from_worktree_cook`.
- [ ] **Step 2:** `HERDR_SESSION=kitchen-lab cargo test --test lab -- --ignored --test-threads=1`
  → all pass.
- [ ] **Step 3:** manual: TUI in `kitchen-lab` with the temp home: every tab, `l/v/c`, cards
  A/B/C, answer option and text, open, delegate (sous answers by CLI), snooze 1 min → re-notify,
  plan approve/return, stop, start sous, assign, autonomy switch, filter. Record results and
  terminal captures in the acceptance doc.
- [ ] **Step 4:** Codex review of the branch (AGENTS.md procedure); fix confirmed findings
  RED → GREEN.
- [ ] **Step 5:** commit `test: phase 2 lab tests and acceptance log`. Ask the author before
  merging to `main` and before rebuilding the live release exe / migrating the live ledger.

## Notes (filled during execution)

- Hook payload (Task 17, Claude Code on Windows, 2026-11-21): fields match §5.5.
  - `SubagentStart`: `session_id`, `transcript_path`, `cwd`, `prompt_id`, `agent_id`,
    `agent_type`, `hook_event_name`.
  - `SubagentStop`: the same plus `agent_transcript_path`
    (`<project>/<session>/subagents/agent-<agent_id>.jsonl`), `last_assistant_message`,
    `permission_mode`, `stop_hook_active`, `background_tasks`.
  - A `git worktree` has no `.claude/` (untracked): hooks fire only after copying
    `settings.local.json` in. With the copy, `--setting-sources project,local
    --strict-mcp-config` still runs them.
