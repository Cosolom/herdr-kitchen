# Kitchen handoff Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The sous can hand an assigned task to a live cook already on the topic
(`kitchen spawn --to <cook>`); a busy cook gets it right after its `kitchen done`.

**Architecture:** A new ledger table `handoffs` (v6) holds handed tasks. `spawn --to` checks
the gates, consumes the assignment, writes the brief with a "continuing" preamble and records
the handoff; it delivers at once to a cook with no open task. Otherwise the bus delivers on the
first tick after the cook's `done`, once its pane is idle. Delivery opens the next task row,
moves `agents.task_id/title`, retitles the tab and prompts the cook, so the board, the pass,
subtasks and `done` follow with no change of their own.

**Tech Stack:** Rust, rusqlite, clap, `FakeHerdr` + in-memory ledger for tests.

**Spec:** `docs/superpowers/specs/2026-11-30-kitchen-handoff-design.md`

## Global Constraints

- Ledger `SCHEMA_VERSION` goes 5 → 6; every v6 step is idempotent (`CREATE TABLE IF NOT EXISTS`).
- Refusals exit with `DENIED` (4) and a reason, like every spawn gate.
- Not allowed with `--to`: `--name`, `--worktree`, `--model`, `--resume`, `--allow-commis`.
- A cook has at most one open task and at most one queued handoff.
- Context gate: refuse when the cook's `ctx_k >= tenant.retro_threshold_k(&cfg.defaults)`.
- The continuing line, verbatim: "You are still cook `{name}`. Your previous task is closed; do
  not reopen it. This is your next task. What you learned about this repository still holds;
  re-read only what this task needs."
- Code comments and docs in English. `cargo test` and `cargo clippy --all-targets` green after
  every task. Never run a dev build against `C:\Users\you\kitchen-home`.

## Review Focus

1. A handoff to a cook whose pane is still working after `done` (writing its summary): the
   bus must wait for idle/done, not prompt mid-turn. Test in Task 5.
2. Two `--to` calls for the same cook racing: the second must be refused inside the
   transaction, not only by the pre-check. Test in Task 4.
3. A plan-mode cook that consumed a plan item for its first task: the second task's plan
   check must read the item of *this* task, not the first. Test in Task 4.
4. A cook's tab closed while a handoff waits: the assignment comes back and can be hired again
   with a plain `spawn`. Test in Task 5.
5. History after two tasks on one cook: costs and tokens per task add up to the agent's
   totals, not twice them. Test in Task 1.

---

### Task 1: Ledger: several tasks per cook

**Files:**
- Modify: `src/ledger/mod.rs` (`active_cooks`, `finish_task`, `cancel_open_task`,
  `retro_recorded`, new `start_next_task`, `reserved_plan_item_for`)

**Interfaces:**
- Produces: `Ledger::start_next_task(&self, agent_id: i64, task_id: &str, title: &str) -> anyhow::Result<()>`
  (inserts the `tasks` row with the agent's tenant, sets `agents.task_id`, `agents.title`);
  `Ledger::reserved_plan_item_for(&self, agent_id: i64, task_id: &str) -> anyhow::Result<Option<PlanItem>>`.

- [ ] **Step 1: Write the failing tests** (in `src/ledger/mod.rs` tests)

```rust
#[test]
fn active_cooks_counts_a_cook_on_its_second_task() {
    let l = Ledger::open_memory().unwrap();
    let a = cook(&l, "t", "p1");
    l.create_task("t", "T-1", "x", a).unwrap();
    l.finish_task(a, "done", None, None, "—").unwrap();
    assert_eq!(l.active_cooks("t").unwrap(), 0);
    l.start_next_task(a, "T-2", "y").unwrap();
    assert_eq!(l.active_cooks("t").unwrap(), 1);
    let ag = l.agent(a).unwrap().unwrap();
    assert_eq!((ag.task_id.as_deref(), ag.title.as_deref()), (Some("T-2"), Some("y")));
}

#[test]
fn second_task_records_only_its_own_cost_and_tokens() {
    let l = Ledger::open_memory().unwrap();
    let a = cook(&l, "t", "p1");
    l.create_task("t", "T-1", "x", a).unwrap();
    l.set_cost(a, 1.0).unwrap();
    l.finish_task(a, "done", None, Some(1000), "—").unwrap();
    l.start_next_task(a, "T-2", "y").unwrap();
    l.set_cost(a, 1.5).unwrap();
    l.finish_task(a, "done", None, Some(1600), "—").unwrap();
    let t = l.task_of(a).unwrap().unwrap();
    assert_eq!(t.task_id, "T-2");
    assert!((t.cost_usd.unwrap() - 0.5).abs() < 1e-9, "{:?}", t.cost_usd);
    assert_eq!(t.tokens, Some(600));
}

#[test]
fn a_retro_of_the_first_task_does_not_cover_the_second() {
    let l = Ledger::open_memory().unwrap();
    let a = cook(&l, "t", "p1");
    l.create_task("t", "T-1", "x", a).unwrap();
    l.set_retro(a, "r1.md").unwrap();
    assert!(l.retro_recorded(a).unwrap());
    l.finish_task(a, "done", None, None, "✓").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5)); // distinct timestamps
    l.start_next_task(a, "T-2", "y").unwrap();
    assert!(!l.retro_recorded(a).unwrap());
}
```

Plus the same cost check for `cancel_open_task` (second task canceled at cost 1.5 records 0.5),
and `reserved_plan_item_for` returning the item of `T-2` when the agent consumed items for
`T-1` and `T-2`.

- [ ] **Step 2: Run them, expect FAIL** — `cargo test --lib ledger::` (no `start_next_task`).

- [ ] **Step 3: Implement**
  - `active_cooks`: `EXISTS (SELECT 1 FROM tasks t WHERE t.agent_id = a.id AND t.ended_at IS NULL)`.
  - `finish_task` / `cancel_open_task`: cost = agent's `cost_usd` minus
    `COALESCE(SUM(cost_usd), 0)` of the agent's ended tasks; tokens likewise (`tokens` argument
    in `finish_task`, the agent's `tokens` in `cancel_open_task`).
  - `retro_recorded`: true only for a retro whose `created_at >=` the agent's open task's
    `started_at` (no open task: any retro, as today).
  - `reserved_plan_item_for`: as `reserved_plan_item`, filtered by `a.task_id = ?2`.

- [ ] **Step 4: Run, expect PASS** — `cargo test` and `cargo clippy --all-targets`.

- [ ] **Step 5: Commit** — `feat(ledger): a cook can carry several tasks, one at a time`

---

### Task 2: Ledger v6: the handoffs table

**Files:**
- Create: `src/ledger/schema_v6.sql`
- Modify: `src/ledger/migrate.rs` (`SCHEMA_VERSION = 6`, `v5_to_v6`), `src/ledger/schema.sql`
  stays v1 (fresh files run all steps), `src/ledger/mod.rs` (struct + methods)

**Interfaces:**
- Produces:
  ```rust
  pub struct Handoff { pub id: i64, pub tenant: String, pub agent_id: i64, pub task_id: String,
                       pub title: String, pub brief: String, pub sender: String }
  ```
  - `add_handoff(&self, tenant: &str, agent_id: i64, task_id: &str, title: &str, brief: &str, sender: &str) -> anyhow::Result<i64>`
  - `queued_handoff(&self, agent_id: i64) -> anyhow::Result<Option<Handoff>>` (not delivered,
    not dropped)
  - `deliverable_handoffs(&self) -> anyhow::Result<Vec<Handoff>>` (queued, agent live, agent
    has no open task; oldest first)
  - `mark_handoff_delivered(&self, id: i64) -> anyhow::Result<()>`
  - `drop_handoffs(&self, agent_id: i64) -> anyhow::Result<Vec<Handoff>>` (sets `dropped_at`
    on the queued ones, returns them, and sets `consumed_by = NULL` on the assignment each
    consumed: `tenant`, `task_id`, `consumed_by = agent_id`)

Table: `handoffs(id INTEGER PRIMARY KEY, tenant TEXT NOT NULL, agent_id INTEGER NOT NULL,
task_id TEXT NOT NULL, title TEXT NOT NULL, brief TEXT NOT NULL, sender TEXT NOT NULL,
created_at TEXT NOT NULL, delivered_at TEXT, dropped_at TEXT)` plus
`CREATE UNIQUE INDEX handoffs_one_queued ON handoffs(agent_id) WHERE delivered_at IS NULL AND dropped_at IS NULL`.

- [ ] **Step 1: Failing tests**
  - `migrate.rs`: a v5 file opens as v6 with table `handoffs` (pattern of the existing v4 → v5
    test).
  - `mod.rs`: `add_handoff` twice for one agent errors (the unique index); `deliverable_handoffs`
    is empty while the agent has an open task and returns the handoff after `finish_task`;
    after `mark_handoff_delivered` it is empty; `drop_handoffs` returns it and a consumed
    `human` assignment for its task is unconsumed again (`has_assignment` true).
- [ ] **Step 2: Run, expect FAIL.**
- [ ] **Step 3: Implement** the table, `v5_to_v6`, the struct and methods.
- [ ] **Step 4: Run, expect PASS** (`cargo test`, clippy).
- [ ] **Step 5: Commit** — `feat(ledger): v6, handoffs`

---

### Task 3: Gates and the continuing preamble

**Files:**
- Modify: `src/gates.rs`, `templates/cook-preamble.md`, `src/commands/spawn.rs` (`prepare`,
  `Target`, the `ADOPTED` constant)

**Interfaces:**
- Produces: `gates::check_handoff(cfg: &Config, ledger: &Ledger, tenant: &Tenant, caller: Option<&Agent>, task_id: &str, force: bool, needs_slot: bool) -> Result<(), Deny>`
  — `check_spawn`'s sous, budget and assignment checks; `max_cooks` only when `needs_slot`.
  Share the body with `check_spawn` (one private fn), do not copy it.
- Produces: `Target { name, adopt, continuing: bool }`; the template's `{adopted}` placeholder
  is renamed `{lead}`, filled with `ADOPTED`, the continuing line (Global Constraints) or "".

- [ ] **Step 1: Failing tests**
  - `gates.rs`: tenant at `max_cooks`: `check_handoff(.., needs_slot: false)` is `Ok`,
    `needs_slot: true` is `Err(Deny::MaxCooks(_))`; no assignment in `command` mode →
    `Deny::NotAssigned`; a non-sous caller → `Deny::NotSous`.
  - `spawn.rs`: `prepare` with `continuing: true` writes a brief containing "You are still cook
    `fixer`" and not "continuing your own earlier conversation".
- [ ] **Step 2: Run, expect FAIL.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run, expect PASS** (all existing spawn and adopt tests still green).
- [ ] **Step 5: Commit** — `feat: handoff gate and the continuing preamble`

---

### Task 4: `kitchen spawn --to`

**Files:**
- Create: `src/commands/handoff.rs` (`hand`, `deliver`)
- Modify: `src/commands/mod.rs` (module), `src/commands/spawn.rs` (`SpawnArgs.to:
  Option<String>`; `spawn` calls `handoff::hand` when set), `src/main.rs` (`--to`, clap
  `conflicts_with_all = ["name", "worktree", "model", "resume", "allow_commis"]`),
  `src/commands/done.rs` (output line)

**Interfaces:**
- Consumes: Task 1 `start_next_task`, `reserved_plan_item_for`; Task 2 handoff methods; Task 3
  `check_handoff`, `Target.continuing`.
- Produces:
  - `handoff::hand(ctx: &Ctx, a: &SpawnArgs, to: &str) -> anyhow::Result<String>`
  - `handoff::deliver(api: &dyn HerdrApi, ledger: &Ledger, h: &Handoff) -> anyhow::Result<()>`
    — in one `ledger.immediate`: `start_next_task`, `mark_handoff_delivered`, then
    `api.agent_prompt(pane, "Read <brief> and follow it.")` (a failed prompt rolls back, the
    handoff stays queued). After commit: `log_prompt` signed `h.sender`, event `task_handed`
    `{agent, task}`, `report_metadata` title `"<task> · <name>"`. The bus (Task 5) calls it
    too.

`hand`, in order:
1. `--prompt-file` required; forbidden flags bail (also guarded by clap).
2. Target: the live cook of `a.tenant` named `to` with a real pane; else `DENIED` "no live cook
   <to> in <tenant>". `job` set → `DENIED` "scheduled cook". `ctx_k >= threshold` →
   `DENIED` "cook <to> is at <n>k context (threshold <k>k); hire a fresh cook".
3. `busy` = the cook has an open task.
4. `ledger.immediate`: `check_handoff(.., needs_slot: !busy)`; `queued_handoff(cook)` is some →
   `DENIED` "cook <to> already has <task> queued"; reserve the assignment for the autonomy's
   source with `consumed_by = cook id` (`DENIED` when none); in `plan` mode
   `reserved_plan_item_for(cook, task)` must name `to`, else `DENIED` "<task> was approved for
   cook <name>"; `prepare(.., continuing: true)`; `add_handoff(.., sender = ctx.sender()?)`.
5. Not busy → `deliver` now; a delivery error is reported but the handoff stays queued for the
   bus. Output `handed <task> to cook <to>` + ` (queued: it gets it after its current task)`
   when busy.

`done.rs`: when `queued_handoff(me)` is some, append to the output: "next task <task> is
queued for you: kitchen sends it after your summary; do not start it yourself."

- [ ] **Step 1: Failing tests** (`src/commands/handoff.rs`, `Kit` + `FakeHerdr`)
  - `to_a_done_cook_delivers_at_once`: cook `fixer` finished `T-1`; human assignment `T-2`;
    `spawn --to fixer` → `agent_prompt` call to its pane with "Read " and "and follow it.",
    `agent.task_id == "T-2"`, `task_of` is `T-2` "in progress", assignment consumed, a
    `report_metadata` with title `T-2 · fixer`, `prompts_to(cook)` last entry signed `sous t`.
  - `to_a_busy_cook_queues`: cook on open `T-1` → no `agent_prompt`; `queued_handoff` is `T-2`;
    output contains "queued"; `active_cooks` unchanged.
  - `done_cook_needs_a_slot`: tenant at `max_cooks` (other cooks busy), target done → `DENIED`
    with "max_cooks"; target busy → accepted.
  - Refusals, each `exit_code == 4` with its reason: cook of another tenant, closed cook,
    scheduled cook (`set_agent_job`), second `--to` for a queued cook (a second `hand` after
    the first commits), `ctx_k` at the threshold, no assignment in `command` mode, plan item
    approved for a different name.
  - `plan_check_reads_this_tasks_item`: cook consumed an item for `T-1` named `fixer`; plan
    item for `T-2` names `fixer` → accepted (Review Focus 3).
  - `done` output mentions the queued task.
- [ ] **Step 2: Run, expect FAIL.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run, expect PASS** (`cargo test`, clippy).
- [ ] **Step 5: Commit** — `feat: kitchen spawn --to hands a task to a live cook`

---

### Task 5: The bus delivers and drops

**Files:**
- Modify: `src/bus/mod.rs` (`tick_with`, `apply` `CloseAgent`)

**Interfaces:**
- Consumes: `deliverable_handoffs`, `drop_handoffs`, `handoff::deliver`.

Behaviour:
- `tick_with`, after sampling: for each `deliverable_handoffs()` whose cook's pane status is
  `Idle` or `Done` in the snapshot, `handoff::deliver`; log `handoff: <task> → agent #<id>`.
  Errors are logged; the handoff stays queued.
- `apply(CloseAgent)` for a cook: `drop_handoffs(id)`; for each, prompt the tenant's sous
  (signed `kitchen`): "<name> closed before taking <task>; the assignment is back: hire a cook
  or hand it to another one."

- [ ] **Step 1: Failing tests** (`src/bus/mod.rs` tests)
  - `queued_handoff_waits_for_done_and_idle`: cook with open `T-1` and a queued `T-2`; tick →
    no prompt; `finish_task`; pane `Working` → tick, no prompt (Review Focus 1); pane `Idle` →
    tick, one prompt, `task_of == T-2`; another tick → still one prompt.
  - `closed_cook_drops_its_handoff`: queued `T-2` (assignment consumed), reconcile with the
    cook's pane gone → handoff dropped, `has_assignment("t", "T-2", "human")` true, sous
    prompted with "closed before taking T-2" (Review Focus 4).
- [ ] **Step 2: Run, expect FAIL.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run, expect PASS.**
- [ ] **Step 5: Commit** — `feat(bus): deliver a queued handoff after done; drop it when the cook closes`

---

### Task 6: Status, the assign message, the sous skill, docs

**Files:**
- Modify: `src/commands/status.rs`, `src/commands/assign.rs`, `skills/kitchen-sous/SKILL.md`,
  `README.md` (spawn options), `AGENTS.md` (status entry)

- [ ] **Step 1: Failing tests**
  - `status.rs`: a cook with a queued handoff shows ` → next: T-2` on its line.
  - `assign.rs`: the sous message contains `--to <cook>`.
- [ ] **Step 2: Run, expect FAIL.**
- [ ] **Step 3: Implement**
  - status: append ` → next: <task>` from `queued_handoff`.
  - assign message: "...write a brief file and hire a cook with `kitchen spawn --tenant {t}
    --task {task} ...`, or hand it with `--to <cook>` to a live cook already on this topic."
  - Sous skill, "Staffing a task": a step before hiring: check live cooks in `kitchen status`
    (busy or done); a cook on the same topic (same files, same subsystem, a follow-up of its
    task) gets the task with `kitchen spawn --tenant <t> --task <ID> --title "..." --to <cook>
    --prompt-file <brief>`; the brief can be short. A busy cook gets it after its current task.
    Hire only when no cook fits. Note the refusals (scheduled cook, context near the retro
    threshold, one queued task per cook).
  - Sous skill, "While cooks work": after `done`, close the tab only when no more work on the
    cook's topic is likely or its context is near the retro threshold.
  - README: `--to` under `spawn`. AGENTS.md: a status entry for the handoff (spec, plan, "not
    yet run live").
- [ ] **Step 4: Run, expect PASS** (`cargo test`, clippy).
- [ ] **Step 5: Commit** — `docs: sous hands tasks to cooks on the topic`

---

### Task 7: Lab run

**Files:**
- Create: `docs/acceptance/2026-11-30-handoff-lab.md`

- [ ] **Step 1:** Build, start `kitchen-lab` from a lab environment (throwaway `KITCHEN_HOME`,
  `HERDR_*` vars removed; see AGENTS.md "Live Herdr").
- [ ] **Step 2:** A sous hires cook `alpha` for `L-1`; `alpha` finishes (`done`). Assign `L-2`;
  `spawn --to alpha`. Expect: the prompt reaches alpha, tab title `L-2 · alpha`, alpha runs
  `done` for `L-2`; `tasks` has two rows for alpha with separate costs.
- [ ] **Step 3:** With alpha busy on `L-3`, assign `L-4`, `spawn --to alpha` → queued; after
  alpha's `done` and summary, the bus delivers `L-4`.
- [ ] **Step 4:** Queue `L-5` for a busy cook, close its tab → the sous gets the "closed
  before taking" prompt; `kitchen status` shows the assignment back.
- [ ] **Step 5:** Write the acceptance log (what ran, what was seen) and commit —
  `docs: handoff lab run`.
