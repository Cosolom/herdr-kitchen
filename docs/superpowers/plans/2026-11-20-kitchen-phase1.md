# Kitchen Phase 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A working `kitchen` binary that covers four things:
- the bus: a deterministic event loop over Herdr;
- the ledger: SQLite;
- the CLI verbs a sous and its cooks use;
- the generic skills.

Together they prove the brigade loop on real Herdr panes: assign, spawn, cook asks, pass, answer,
done with the retro gate.

**Architecture:**
- One Rust crate with a single binary.
- Herdr access goes through a `HerdrApi` trait, so the bus and the CLI are testable against
  `FakeHerdr`.
- Pure decision logic (`bus::logic`, `dialog`, `gates`) is separated from I/O.
- Phase 2 (TUI) and phase 3 (history, inspector, chef) build on the same ledger and trait. They
  are outlined at the end.

**Tech Stack:** Rust 1.95 stable, edition 2024. Crates:
- `clap` (derive), `serde`, `serde_json`, `toml`;
- `rusqlite` (feature `bundled`);
- `anyhow`, `thiserror`, `chrono`, `dirs`, `fs4` (file lock), `glob`.

**Spec:** `docs/superpowers/specs/2026-11-20-kitchen-design.md`, §5.5 revised after the phase 0
spikes.

## Global Constraints

- **Herdr:**
  - `min_herdr_version = "0.9.4"`, protocol 22.
  - NDJSON `{"id","method","params"}` per line.
  - On Windows the endpoint is the named pipe `\\.\pipe\<HERDR_SOCKET_PATH>`; on unix, the
    socket path itself.
  - Socket resolution: env `HERDR_SOCKET_PATH`, else `herdr status` → `socket:` line. Honor
    `HERDR_SESSION` by shelling `herdr --session <s> status`.
- **Platform:** Windows x64 first. Everything must also compile on Linux; gate pipe code with
  `#[cfg(windows)]` / `#[cfg(unix)]`.
- **Copy and docs:** code comments, docs and skill text in English.
- **Repo contents:** no tenant names, paths or secrets in the plugin repo. Examples use
  `example-tenant`.
- **Defaults:**

  | Key | Value |
  |---|---|
  | `retro_ctx_threshold_k` | 200 |
  | `autonomy` | `command` |
  | `card_style` | `c` |
  | `max_cooks` | 3 |
  | answer-delivery timeout | 10 s |
  | question capture window | 30 lines |

- **Ledger:** `<HERDR_PLUGIN_STATE_DIR or <home>/.state>/ledger.sqlite`, WAL mode.
- **Questions:**
  - Only AskUserQuestion dialogs (`kind=dialog`) and raw blocks (`kind=raw`).
  - There is no `kitchen ask`.
- **Never force agent state on a Claude pane.** Bubbling to the sous and chef panes uses
  `pane.report_metadata` only, with `source = "kitchen"`.
- **Lab testing:** use only the named Herdr session `kitchen-lab`
  (`herdr --session kitchen-lab server`). Never touch the default session.
- **Test spending:** real-Claude tests are capped at $20 total. Use `--model haiku` for test cooks.

## Review Focus

1. **Bus restart while questions are open must not duplicate them.**
   - `Ledger::open_question` is idempotent per agent while one is open.
   - Pinned in Task 3 (`open_question_is_idempotent`) and Task 6 (`resync_does_not_duplicate`).
2. **A human closes a cook's pane while its question is open.**
   - The question closes with reason `pane_closed` and the agent is marked closed.
   - Pinned in Task 5 (`pane_closed_closes_question_and_agent`).
3. **Half-rendered, unknown or non-dialog blocked screens.**
   - Must yield `kind=raw` and never panic.
   - Pinned in Task 4 (`garbage_screen_is_raw`, `trust_prompt_is_raw`).
4. **Herdr goes away.** This covers a server restart, `events_lost`, a broken pipe.
   - The bus reconnects with backoff (1s → 30s) and reconciles from the snapshot; it does not
     exit.
   - Pinned in Task 6 (`events_lost_triggers_resync`).
5. **A question is answered twice** (CLI twice, or human in pane then CLI).
   - The second answer is refused with "question already closed", and no keys are sent.
   - Pinned in Task 7 (`answer_refuses_closed_question`).

---

## File Structure

```
Cargo.toml                      # package "kitchen", bin "kitchen"
.gitignore                      # /target, *.sqlite*
herdr-plugin.toml               # Task 9
scripts/run-kitchen.ps1         # Task 9: locate plugin root, run target\release\kitchen.exe <args>
src/main.rs                     # clap CLI → commands::*
src/config.rs                   # Config, Defaults, Tenant, Autonomy; load from home/kitchen.toml
src/herdr/mod.rs                # HerdrApi trait + DTOs (PaneInfo, AgentStatus, Event, PaneMeta…)
src/herdr/transport.rs          # Conn (Read+Write), connect(), call(), subscribe()
src/herdr/client.rs             # HerdrClient: HerdrApi over transport
src/herdr/fake.rs               # FakeHerdr (cfg(test) + feature "fake"): scripted state, call log
src/ledger/mod.rs               # Ledger: open/migrate + typed CRUD
src/ledger/schema.sql
src/dialog.rs                   # parse(screen) -> Parsed { Dialog | Raw }
src/transcript.rs               # usage(session_id, projects_dir) -> Option<Usage>
src/gates.rs                    # spawn gates: autonomy, max_cooks, budget, caller role
src/bus/mod.rs                  # run(): connect, subscribe, reconcile, apply actions, reconnect
src/bus/logic.rs                # pure: on_pane(...) -> Vec<Action>, sync_labels(...)
src/commands/{mod,register,assign,spawn,answer,done,status,ensure,install_skills}.rs
skills/kitchen-sous/SKILL.md    # Task 8
skills/kitchen-cook/SKILL.md
skills/kitchen-chef/SKILL.md
templates/cook-preamble.md
templates/retro.md
tests/fixtures/dialog_ask.txt   # captured AskUserQuestion screen (Cyrillic, 4 options)
tests/fixtures/trust_prompt.txt
tests/fixtures/permission_prompt.txt
tests/lab.rs                    # #[ignore] tests against kitchen-lab
```

---

### Task 1: Crate scaffold and config

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `src/main.rs`, `src/config.rs`
- Test: `src/config.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Produces:
  - `pub struct Config { pub home: PathBuf, pub defaults: Defaults, pub tenants: Vec<Tenant> }`
  - `pub struct Defaults { pub agent_cmd: Vec<String>, pub retro_ctx_threshold_k: u32, pub autonomy: Autonomy, pub card_style: char, pub notify: Vec<String> }`
  - `pub struct Tenant { id, workspace, root: PathBuf, priority: u32, daily_budget_usd: f64, max_cooks: u32, autonomy: Option<Autonomy>, retro_ctx_threshold_k: Option<u32>, tracker_skill: Option<String>, group: Option<String> }`
    with `fn autonomy(&self, d: &Defaults) -> Autonomy` and `fn retro_threshold_k(&self, d: &Defaults) -> u32`.
  - `pub enum Autonomy { Command, Plan, Auto }`: serde lowercase.
  - `pub fn load(home: &Path) -> anyhow::Result<Config>` reads `home/kitchen.toml`.
  - `pub fn resolve_home() -> anyhow::Result<PathBuf>`, in this order:
    1. env `KITCHEN_HOME`;
    2. `HERDR_PLUGIN_CONFIG_DIR/config.toml` key `home`;
    3. error "kitchen home not configured".
  - `impl Config { pub fn tenant(&self, id: &str) -> anyhow::Result<&Tenant> }`

- [ ] **Step 1: Write failing tests**
  - `defaults_apply`: a toml with one `[[tenant]]` lacking optional keys.
    - `autonomy(&defaults) == Autonomy::Command`
    - `retro_threshold_k == 200`
    - `max_cooks == 3`
    - `agent_cmd == ["claude"]`
  - `tenant_overrides`: a tenant with `autonomy = "auto"` and `retro_ctx_threshold_k = 120`; both
    are returned.
  - `bad_autonomy_errors`: `autonomy = "yolo"` fails to load, and the error mentions `autonomy`.
  - `unknown_tenant_errors`: `cfg.tenant("nope")` fails with "unknown tenant: nope".
- [ ] **Step 2:** `cargo test config` → FAIL (does not compile).
- [ ] **Step 3: Implement.**
  - Serde with `#[serde(default)]` on `Defaults`.
  - `main.rs` has a clap skeleton with subcommands `bus`, `register`, `assign`, `spawn`, `answer`,
    `open`, `done`, `retro`, `status`, `ensure`, `install-skills`, `start-sous`. Each is a stub
    returning `todo!()`, except `--version`.
- [ ] **Step 4:** `cargo test config` → PASS. `cargo build` → OK.
- [ ] **Step 5:** Commit `feat: crate scaffold and kitchen.toml config`.

### Task 2: Herdr transport, client, fake

**Files:**
- Create: `src/herdr/{mod,transport,client,fake}.rs`
- Test: unit tests in `transport.rs`, `client.rs`; `tests/lab.rs::lab_ping` (`#[ignore]`)

**Interfaces:**
- Produces, in `herdr/mod.rs`:
  - `pub enum AgentStatus { Idle, Working, Blocked, Done, Unknown }` (serde lowercase)
  - `pub struct PaneInfo { pane_id, workspace_id, tab_id, agent: Option<String>, agent_status: AgentStatus, agent_session: Option<AgentSession>, tokens: BTreeMap<String,String>, title: Option<String>, cwd: Option<String> }`
    (unknown fields ignored)
  - `pub struct AgentSession { pub source: String, pub kind: String, pub value: String }`
  - `pub struct WorkspaceInfo { workspace_id, label, agent_status }`
  - `pub struct Snapshot { pub panes: Vec<PaneInfo>, pub workspaces: Vec<WorkspaceInfo> }`.
    Map from `session.snapshot`; the builder adapts to the actual result shape; the agents list is
    ignored.
  - `pub enum Event { PaneUpdated(PaneInfo), PaneCreated(PaneInfo), PaneClosed { pane_id: String }, PaneExited { pane_id: String }, Lost, Other }`
  - `pub struct PaneMeta { pane_id, title: Option<String>, display_agent: Option<String>, state_labels: BTreeMap<String,String>, tokens: BTreeMap<String,Option<String>> }`
  - The trait:

```rust
pub trait HerdrApi {
    fn snapshot(&self) -> anyhow::Result<Snapshot>;
    fn workspace_create(&self, label: &str, cwd: &Path) -> anyhow::Result<String>; // workspace_id
    fn tab_create(&self, workspace_id: &str, label: &str, cwd: &Path, env: &BTreeMap<String,String>) -> anyhow::Result<String>; // pane_id
    fn send_text(&self, pane_id: &str, text: &str) -> anyhow::Result<()>;
    fn send_keys(&self, pane_id: &str, keys: &[&str]) -> anyhow::Result<()>;
    fn read_visible(&self, pane_id: &str, lines: u32) -> anyhow::Result<String>;
    fn report_metadata(&self, meta: &PaneMeta) -> anyhow::Result<()>; // source="kitchen", agent="claude"
    fn notify(&self, title: &str, body: &str) -> anyhow::Result<()>;   // sound="request"
    fn agent_prompt(&self, pane_id: &str, text: &str) -> anyhow::Result<()>;
    fn wait_status(&self, pane_id: &str, until: &[AgentStatus], timeout_ms: u64) -> anyhow::Result<AgentStatus>;
    fn focus_pane(&self, pane_id: &str) -> anyhow::Result<()>;
    fn subscribe(&self) -> anyhow::Result<Box<dyn Iterator<Item = anyhow::Result<Event>> + Send>>;
}
```

  - `subscribe()` subscribes to `pane.created`, `pane.updated`, `pane.closed` and `pane.exited`.
    All are global; per-pane subscriptions are never used.
  - An `events_lost` error line yields `Event::Lost`.
- `transport.rs`:
  - `pub fn connect(socket: &Path) -> io::Result<Box<dyn Conn>>`
  - `pub fn call(conn: &mut dyn Conn, method: &str, params: Value) -> anyhow::Result<Value>`:
    writes one line, reads one line, maps `error.code`/`message` into `HerdrError { code, message }`.
  - Generic over `Read + Write`, so it is testable with an in-memory duplex.
- `fake.rs`:
  - `FakeHerdr { panes: RefCell<…>, calls: RefCell<Vec<String>>, events: RefCell<VecDeque<Event>>, screens: HashMap<pane_id,String> }`
  - Implements `HerdrApi`. Every call is appended as `"method arg…"` for assertions.

- [ ] **Step 1: Failing tests**
  - `call_roundtrip`: with a duplex returning `{"id":"x","result":{"type":"pong"}}`, `call` returns
    `{"type":"pong"}`, and the written line ends with `\n` and has `"method":"ping"`.
  - `call_maps_error`: with a response `{"id":"x","error":{"code":"not_found","message":"pane not found"}}`,
    the error displays `not_found: pane not found`.
  - `parse_pane_updated`: the JSON line
    `{"event":…}` / pushed shape with `type":"pane_updated"` and pane `{"pane_id":"w1:p1","agent_status":"blocked","tokens":{"cost":"$0.01"}}`
    becomes `Event::PaneUpdated` with `Blocked` and the cost token.
    - The builder captures one real pushed line in the `kitchen-lab` session first.
    - It saves it to `tests/fixtures/event_pane_updated.json` and asserts against that.
  - `lab_ping` (`#[ignore]`): `HerdrClient::from_env()` with `HERDR_SESSION=kitchen-lab` →
    `snapshot()` is `Ok`.
- [ ] **Step 2:** `cargo test herdr` → FAIL.
- [ ] **Step 3: Implement.**
  - Windows: `OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\{}", path))`.
  - Unix: `UnixStream::connect`.
  - Use a new connection per `call`, and one long-lived connection for `subscribe`.
  - `HerdrClient::from_env()` resolves the socket per Global Constraints.
- [ ] **Step 4:** `cargo test herdr` → PASS. `cargo test --test lab -- --ignored lab_ping` with
  `HERDR_SESSION=kitchen-lab` → PASS.
- [ ] **Step 5:** Commit `feat: herdr NDJSON transport, client and fake`.

### Task 3: Ledger

**Files:**
- Create: `src/ledger/mod.rs`, `src/ledger/schema.sql`
- Test: unit tests in `ledger/mod.rs` (in-memory DB)

**Interfaces:**
- Produces:
  - `pub struct Ledger`, with `Ledger::open(path)` and `Ledger::open_memory()`. Both run the
    migration from `schema.sql` (`PRAGMA user_version = 1`).
  - Types:
    - `Role { Chef, Sous, Cook, Commis }`
    - `QKind { Dialog, Raw }`
    - `QStatus { Open, Answered, Closed, DeliveryFailed }`
    - `Agent { id: i64, tenant: Option<String>, role, parent_id: Option<i64>, pane_id: String, session_id: Option<String>, name, task_id: Option<String>, title: Option<String>, state: String, cost_usd: f64, created_at, closed_at: Option<_> }`
    - `Question { id: i64, tenant, agent_id, owner: String, kind, text, options: Vec<String>, type_option: Option<u8>, raw: Option<String>, status, answer: Option<String>, asked_at, snooze_until: Option<_> }`
  - Methods:
    - `sync_tenants(&self, tenants: &[Tenant])`
    - `register_agent(&self, a: NewAgent) -> i64`. It upserts by `pane_id` for live agents, so
      re-registering the same pane returns the same id.
    - `agent_by_pane(&self, pane_id) -> Option<Agent>`
    - `agent(&self, id) -> Option<Agent>`
    - `live_agents(&self) -> Vec<Agent>`
    - `sous_of(&self, tenant) -> Option<Agent>`
    - `chef(&self) -> Option<Agent>`
    - `set_state(&self, id, state)`, `set_cost(&self, id, usd)`, `close_agent(&self, id, reason)`
    - `open_question(&self, q: NewQuestion) -> i64`: returns the existing open question id for that
      agent if there is one.
    - `close_open_questions(&self, agent_id, reason: &str) -> usize`
    - `open_questions(&self) -> Vec<Question>`: ordered by tenant priority (from `sync_tenants`),
      then `asked_at`; snoozed ones excluded while `snooze_until > now`.
    - `question(&self, id) -> Option<Question>`
    - `mark_answered(&self, id, answer: &str) -> anyhow::Result<()>`: errors with
      "question already closed" unless `Open`.
    - `mark_delivery_failed(&self, id)`
    - `add_assignment(&self, tenant, task_id, source: &str)`
    - `take_assignment(&self, tenant, task_id, agent_id) -> bool`: true only if an unconsumed row
      existed.
    - `create_task(&self, tenant, task_id, title, agent_id)`
    - `finish_task(&self, agent_id, status: &str, ctx_peak_k: Option<u32>, tokens: Option<u64>, retro: &str)`
    - `set_retro(&self, agent_id, path: &str)`
    - `retro_recorded(&self, agent_id) -> bool`
    - `active_cooks(&self, tenant) -> u32`
    - `cost_today(&self, tenant) -> f64`: sum of `cost_usd` of agents created today, local date.
    - `open_count_by_tenant(&self) -> BTreeMap<String,u32>`
    - `log_event(&self, kind, detail: &serde_json::Value)`

- [ ] **Step 1: Failing tests**
  - `register_is_upsert_by_pane`
  - `open_question_is_idempotent`: two `open_question` calls for one agent return the same id, and
    `open_questions().len() == 1`.
  - `close_then_reopen_creates_new`: after `close_open_questions`, a new `open_question` returns a
    new id.
  - `ordering_by_priority_then_age`: tenant `a` with priority 2 and an older question, tenant `b`
    with priority 1 and a newer one. `b` comes first.
  - `mark_answered_twice_errors`: the second call's error contains "question already closed".
  - `assignment_consumed_once`: `take_assignment` returns true, then false.
  - `cost_today_sums_live_and_closed`
- [ ] **Step 2:** `cargo test ledger` → FAIL.
- [ ] **Step 3: Implement** with plain SQL. Store timestamps as UTC RFC 3339 text and options as
  JSON text.
- [ ] **Step 4:** `cargo test ledger` → PASS.
- [ ] **Step 5:** Commit `feat: sqlite ledger`.

### Task 4: Dialog parser

**Files:**
- Create: `src/dialog.rs`, `tests/fixtures/{dialog_ask,trust_prompt,permission_prompt}.txt`
- Test: unit tests in `dialog.rs` reading the fixtures with `include_str!`

**Interfaces:**
- Produces:
  - `pub enum Parsed { Dialog(Dialog), Raw(String) }`
  - `pub struct Dialog { pub title: String, pub body: String, pub options: Vec<String>, pub type_option: Option<u8> }`
  - `pub fn parse(screen: &str) -> Parsed`

The `dialog_ask.txt` fixture is the spike capture, verbatim:

```
 ☐ Цвет

Выберите цвет

❯ 1. red (красный)
     Красный цвет
  2. blue (синий)
     Синий цвет
  3. Type something.
───────────────
  4. Chat about this

Enter to select · ↑/↓ to navigate · Esc to cancel
```

The other two fixtures:

- `trust_prompt.txt`: the trust screen captured in the spike ("Quick safety check: Is this a
  project you created or one you trust?" with `❯ No, exit` / `Yes, I trust this folder`).
- `permission_prompt.txt`: the builder captures a real Bash permission prompt in `kitchen-lab` by
  running claude without bypass mode.

- [ ] **Step 1: Failing tests**
  - `parses_ask_dialog`:
    - `title == "Цвет"`, `body == "Выберите цвет"`;
    - `options == ["red (красный) — Красный цвет", "blue (синий) — Синий цвет"]`;
    - `type_option == Some(3)`.
    - "Chat about this" is excluded.
  - `trust_prompt_is_raw`: returns `Raw`, and the text contains "trust".
  - `permission_prompt_is_raw`
  - `garbage_screen_is_raw`: `parse("")` and `parse("\u{1b}[31m???")` → `Raw`, no panic.
- [ ] **Step 2:** `cargo test dialog` → FAIL.
- [ ] **Step 3: Implement.**
  - A dialog requires both a line matching `^\s*(❯\s*)?(\d+)\.\s+(.+)$` and the footer containing
    `Enter to select`.
  - The title is the line starting with `☐` or `☒`, with the box stripped.
  - The body is the non-empty lines between the title and the first option.
  - A description line is an indented non-numbered line right after an option; join it as
    `"<label> — <desc>"`.
  - The `Type something.` option sets `type_option` and is excluded from `options`.
  - Anything else is `Raw` with the last 30 lines.
- [ ] **Step 4:** `cargo test dialog` → PASS.
- [ ] **Step 5:** Commit `feat: AskUserQuestion screen parser`.

### Task 5: Bus logic (pure)

**Files:**
- Create: `src/bus/logic.rs`
- Test: unit tests in `bus/logic.rs`

**Interfaces:**
- Consumes: `Agent`, `Question` (Task 3), `PaneInfo`, `AgentStatus`, `Event` (Task 2), `Parsed`
  (Task 4).
- Produces:

```rust
pub enum Action {
    OpenQuestion { agent_id: i64, tenant: String, parsed: Parsed },
    CloseQuestions { agent_id: i64, reason: &'static str },   // "unblocked" | "pane_closed"
    CloseAgent { agent_id: i64, reason: &'static str },
    SetCost { agent_id: i64, usd: f64 },
    SetState { agent_id: i64, state: AgentStatus },
    Notify { title: String, body: String },
    SyncLabels,                                                // recompute sous/chef metadata
}
pub fn on_event(ev: &Event, agent: Option<&Agent>, prev: Option<AgentStatus>, screen: Option<&str>) -> Vec<Action>;
pub fn labels(counts: &BTreeMap<String,u32>, agents: &[Agent]) -> Vec<PaneMeta>;
pub fn parse_cost(s: &str) -> Option<f64>; // "$6.87" -> 6.87
```

Rules:

- An event for a pane with no kitchen agent → `[]`.
- **`PaneUpdated`:**
  - Always emits `SetState`, plus `SetCost` when `tokens["cost"]` parses.
  - On a transition into `Blocked` (`prev != Blocked`) with `screen = Some`, it also emits:
    - `OpenQuestion`;
    - `Notify { title: "<tenant> › <agent name>", body: <dialog title or first raw line> }`;
    - `SyncLabels`.
  - On a transition out of `Blocked`: `CloseQuestions{reason:"unblocked"}` and `SyncLabels`.
- **`PaneClosed` / `PaneExited`:** `CloseQuestions{reason:"pane_closed"}`,
  `CloseAgent{reason:"pane_closed"}` and `SyncLabels`.
- **`labels`:**
  - For each live sous: title `"sous · <tenant>"`, display agent `"sous"`, and the state labels
    `idle` and `working` both set to `"<state> · N on the pass"` when N > 0. When N = 0,
    `state_labels` is empty and `tokens {"pass": None}` clears the token.
  - For the chef, the same with the sum over tenants.

- [ ] **Step 1: Failing tests**
  - `blocked_transition_opens_question_and_notifies`
  - `staying_blocked_does_not_reopen`: `prev = Blocked` and new `Blocked` → no `OpenQuestion`.
  - `unblocked_closes_questions`
  - `pane_closed_closes_question_and_agent`
  - `unknown_pane_is_ignored`
  - `cost_is_parsed`: `"$6.87"` → 6.87, `"n/a"` → None.
  - `labels_show_count_and_clear_at_zero`
- [ ] **Step 2:** `cargo test bus::logic` → FAIL.
- [ ] **Step 3: Implement** as plain matches; no I/O.
- [ ] **Step 4:** `cargo test bus::logic` → PASS.
- [ ] **Step 5:** Commit `feat: bus decision logic`.

### Task 6: Bus runtime

**Files:**
- Create: `src/bus/mod.rs`
- Modify: `src/main.rs` (wire `kitchen bus`)
- Test: unit tests with `FakeHerdr` in `bus/mod.rs`; `tests/lab.rs::lab_bus_sees_block` (`#[ignore]`)

**Interfaces:**
- Consumes: `HerdrApi`, `Ledger`, `logic::on_event`, `logic::labels`.
- Produces:
  - `pub fn run(api: &dyn HerdrApi, ledger: &Ledger, cfg: &Config, stop: &AtomicBool) -> anyhow::Result<()>`
  - `pub fn reconcile(api: &dyn HerdrApi, ledger: &Ledger) -> anyhow::Result<()>`
  - `pub fn apply(api, ledger, actions: Vec<Action>)`

Behavior:

1. Take an exclusive `fs4` lock on `<state>/bus.lock`. If it is held, exit with "bus already
   running".
2. Run `reconcile`:
   - For each live agent whose pane is missing from the snapshot: `CloseQuestions` + `CloseAgent`
     (`pane_closed`).
   - For each live agent whose snapshot status is `Blocked` and that has no open question: read the
     screen and open one.
   - For each live agent not blocked: close its open questions.
   - Then `SyncLabels`.
3. Loop over `subscribe()`:
   - Keep `prev: HashMap<pane_id, AgentStatus>`, seeded from the snapshot.
   - For a blocked transition, call `read_visible(pane, 30)` before `on_event`.
   - Apply the actions.
4. On `Event::Lost` or an iterator error, sleep with backoff 1, 2, 4, …, 30 s, then reconnect and
   re-run `reconcile`.
5. Print one log line per action to stdout. The bus pane is the log.

- [ ] **Step 1: Failing tests**
  - `resync_does_not_duplicate`: a fake has a blocked pane with an existing open question;
    `reconcile` twice leaves exactly one open question.
  - `reconcile_closes_missing_panes`
  - `events_lost_triggers_resync`: the fake yields `Lost` then ends. `run` with a stop flag set
    after the 2nd reconnect has called `snapshot` at least twice.
  - `sync_labels_calls_report_metadata`: one open question for tenant `t` → the fake's call log
    has `report_metadata <sous pane> pass=1`.
- [ ] **Step 2:** `cargo test bus` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `cargo test bus` → PASS.
- [ ] **Step 5:** `lab_bus_sees_block` (`#[ignore]`):
  - With the bus running in a thread against `kitchen-lab`, register a pane running `claude --model haiku`.
  - Prompt it to call AskUserQuestion.
  - Assert an open `Dialog` question appears within 5 s.
  - Then `send_keys("1")` and assert it closes within 10 s.
  - Run: `cargo test --test lab -- --ignored lab_bus_sees_block`. Expected: PASS.
- [ ] **Step 6:** Commit `feat: bus runtime with reconcile and reconnect`.

### Task 7: CLI verbs — register, assign, spawn, answer, open, done, retro, status

**Files:**
- Create: `src/gates.rs`, `src/transcript.rs`, `src/commands/{mod,register,assign,spawn,answer,done,status}.rs`,
  `templates/cook-preamble.md`, `templates/retro.md`
- Modify: `src/main.rs`
- Test: unit tests in `gates.rs`, `transcript.rs`; command tests with `FakeHerdr` + in-memory
  ledger in `commands/*.rs`

**Interfaces:**
- `gates.rs`:
  - `pub enum Deny { NotSous, MaxCooks(u32), Budget { spent: f64, cap: f64 }, NotAssigned(String) }`
    (Display gives a human message).
  - `pub fn check_spawn(cfg: &Config, ledger: &Ledger, tenant: &Tenant, caller: Option<&Agent>, task_id: &str, force: bool) -> Result<(), Deny>`
  - Rules:
    - The caller must be the live sous of `tenant`, unless `force` (human).
    - `active_cooks < max_cooks`.
    - `cost_today < daily_budget_usd`.
    - Autonomy `Command` or `Plan` needs an unconsumed assignment for `task_id`. Assignment source
      is `human` for command mode and `plan` for plan mode. `Auto` needs none.
- `transcript.rs`:
  - `pub struct Usage { pub total_tokens: u64, pub ctx_peak: u64 }`
  - `pub fn usage(session_id: &str, projects_dir: &Path) -> Option<Usage>`:
    - Glob `projects_dir/*/<session_id>.jsonl`.
    - For every line with `message.usage`: `ctx = input + cache_creation_input + cache_read_input`,
      `peak = max(ctx)`, and `total += ctx + output`.
  - The default `projects_dir` is `~/.claude/projects`.
- Commands, all printing short human-readable lines:
  - `kitchen register --role sous|chef [--tenant T]`:
    - binds `HERDR_PANE_ID`;
    - errors if it is not inside Herdr;
    - prints `registered <role> #<id>`.
  - `kitchen assign --tenant T --task ID [--source human|plan]` (human-facing)
  - `kitchen spawn --tenant T --task ID --title "…" --name N --prompt-file F [--worktree] [--model M] [--allow-commis] [--force]`:
    1. Runs `check_spawn`.
    2. With `--worktree`: `git -C <root> worktree add <root>/.claude/worktrees/<task-lowercase> -b kitchen/<task-lowercase>`.
       If it exists, reuse it.
    3. Writes `<state>/briefs/<agent_id>.md`. Its content is `templates/cook-preamble.md`,
       rendered with `{tenant} {task} {title} {name} {allow_commis} {retro_k} {agent_id}`, followed
       by the prompt file contents.
    4. Resolves the workspace id by tenant workspace label (`snapshot().workspaces`).
    5. `tab_create` with env `KITCHEN_AGENT_ID`, `KITCHEN_TENANT` and `KITCHEN_HOME`.
    6. `send_text(pane, "<agent_cmd joined> [--model M]")` followed by `send_keys(["enter"])`.
    7. `wait_status(pane, [Idle, Blocked], 60000)`.
       - If `Blocked` (for example the trust prompt), leave it; the bus files it on the pass.
       - Otherwise `agent_prompt(pane, "Read <brief path> and follow it.")`.
    8. Records the agent (role cook, `parent_id` = sous id) and the task, and consumes the
       assignment.
    9. `report_metadata` with title `"<task> · <name>"` and display agent `"cook <name>"`.
    10. Prints `cook #<id> <name> → <pane>`.
  - `kitchen answer <qid> (--option N | --text T)`:
    1. Refuses unless the question is `Open` ("question already closed").
    2. `--option`: `send_keys([N])`.
    3. `--text`: requires `type_option`, then `send_keys([type_option])`, `send_text(T)`,
       `send_keys(["enter"])`.
    4. `mark_answered`.
    5. `wait_status(pane, [Idle, Working, Done], 10000)`. On timeout, `mark_delivery_failed` and
       exit code 2.
  - `kitchen open <qid>` → `focus_pane`.
  - `kitchen done --status done|failed|canceled`:
    1. Resolves the caller via `KITCHEN_AGENT_ID`, else `agent_by_pane(HERDR_PANE_ID)`.
    2. Computes `usage(session_id)`.
    3. If `ctx_peak >= retro_threshold_k * 1000` and no retro is recorded: exit 3 with
       "retro required: run kitchen retro --file <path> (template: templates/retro.md)".
    4. Otherwise `finish_task`. The retro is `"✓"` when recorded, else `"skipped <Nk"`; with no
       usage it is `"—"`.
    5. Closes the agent's ledger row (`state=done`). It does not close the pane; the sous does.
  - `kitchen retro --file F`: copies to `<state>/retros/<agent_id>.md` and calls `set_retro`.
  - `kitchen status`: tree per tenant — sous, then cooks with state and cost — and below it the
    open pass questions with their ids. Plain text.
- Templates:
  - `templates/cook-preamble.md` must state:
    - ask the human only through the AskUserQuestion tool, with 2–4 options and the recommended
      one first, marked "(Recommended)";
    - finish with `kitchen done --status …`;
    - the retro rule with `{retro_k}`;
    - commis are allowed only if `{allow_commis}`;
    - stay inside the current directory.
  - `templates/retro.md` has the sections: What went well / What went wrong / What to change in
    skills or docs / Time and cost.

- [ ] **Step 1: Failing tests**
  - `gates.rs`:
    - `gate_command_mode_requires_assignment`
    - `gate_auto_mode_needs_none`
    - `gate_max_cooks`
    - `gate_budget`
    - `gate_caller_must_be_sous` (and `force` bypasses it)
  - `transcript.rs`: `usage_sums_and_peaks`. A temp file with two assistant lines,
    ctx 1000 / output 10 and ctx 3000 / output 20, gives `peak == 3000` and `total == 4030`.
    `usage_missing_is_none`.
  - `commands/answer.rs`:
    - `answer_option_sends_digit`: the fake call log has `send_keys <pane> 2`.
    - `answer_text_uses_type_option`: the log has `send_keys 3`, `send_text …` and
      `send_keys enter`, in order.
    - `answer_refuses_closed_question`: no `send_keys` in the log.
  - `commands/done.rs`:
    - `done_requires_retro_over_threshold`: usage peak 250k with threshold 200 → exit code 3.
    - `done_skips_retro_under_threshold`: retro is `"skipped <200k"`.
  - `commands/spawn.rs`:
    - `spawn_records_agent_and_consumes_assignment`: the fake log contains `tab_create` with env
      `KITCHEN_AGENT_ID`, then `send_text … claude`, then `agent_prompt … Read`.
- [ ] **Step 2:** `cargo test` → the new tests FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** Commit `feat: brigade CLI verbs and spawn gates`.

### Task 8: Skills, install-skills, start-sous, ensure

**Files:**
- Create: `skills/kitchen-sous/SKILL.md`, `skills/kitchen-cook/SKILL.md`,
  `skills/kitchen-chef/SKILL.md`, `src/commands/{install_skills,ensure}.rs`
- Modify: `src/main.rs`
- Test: unit tests with `FakeHerdr`

**Interfaces:**
- `kitchen install-skills --tenant T`: copies `skills/kitchen-*` into
  `<tenant root>/.claude/skills/`.
  - It copies rather than links: symlinks need admin rights on Windows.
  - It overwrites only files carrying the header line `<!-- managed by kitchen -->`.
- `kitchen start-sous --tenant T`:
  1. Ensures the workspace labelled `tenant.workspace` exists; if not, `workspace_create` with
     cwd = root.
  2. Opens a tab `sous` and runs `agent_cmd` in it.
  3. Waits for idle, then `agent_prompt("/kitchen-sous")`.
  - The sous registers itself through its skill.
- `kitchen ensure`:
  - Ensures workspace `orcha` (cwd = home), plus a tab `bus` running `<current_exe> bus` unless a
    pane titled `bus` already exists.
  - Idempotent.
- Skill content, in brief. Each skill starts with the managed header and frontmatter `name` and
  `description`.
  - **`kitchen-sous`:**
    1. Run `kitchen register --role sous --tenant <from kitchen.toml by cwd>`.
    2. Read the autonomy mode: `kitchen status` prints it.
    3. In `command` mode, wait for the human to name tasks. For each one, pull the task text with
       the tenant's tracker skill (`tracker_skill`).
    4. Write a brief file, then `kitchen spawn …`.
    5. Answer "let sous decide" prompts with `kitchen answer`.
    6. When a cook reports done, review its summary and close its tab with
       `herdr tab close <tab>`.
    7. Never do task work itself.
  - **`kitchen-cook`:** repeats the preamble rules and how to write a retro.
  - **`kitchen-chef`:** a phase 1 stub. Run `kitchen register --role chef`; on request, summarize
    `kitchen status` against `portfolio.md` in its cwd.

- [ ] **Step 1: Failing tests**
  - `ensure_is_idempotent`: two runs on the fake create the workspace and tab once.
  - `install_skills_preserves_unmanaged`: an existing file without the header is not overwritten.
- [ ] **Step 2:** `cargo test` → FAIL.
- [ ] **Step 3: Implement** the commands and write the three SKILL.md files.
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** Commit `feat: brigade skills and setup commands`.

### Task 9: Plugin manifest and Windows launcher

**Files:**
- Create: `herdr-plugin.toml`, `scripts/run-kitchen.ps1`, `scripts/run-kitchen.sh`, `README.md`

**Interfaces:**
- **Manifest:**
  - `id = "herdr-kitchen"`, `min_herdr_version = "0.9.4"`, `platforms = ["windows","linux","macos"]`.
  - `[[build]]`: `cargo build --release`, with per-platform entries like herdr-file-viewer.
  - `[[startup]]`: the launcher with `ensure`.
  - `[[actions]]`:
    - `kitchen-status`: opens a popup pane running `status` with pause;
    - `kitchen-start-sous`: prompts for a tenant through `HERDR_PLUGIN_CONTEXT_JSON` workspace →
      tenant by label.
  - Windows actions and startup locate the plugin root through `herdr plugin list --json`
    (stripping `\\?\`) exactly as herdr-file-viewer does, and run
    `target\release\kitchen.exe` by absolute path.
- **README:** the concept (brigade, pass), install, `kitchen.toml` example with
  `example-tenant`, the phase status.

- [ ] **Step 1:** Write the files.
- [ ] **Step 2:** `herdr --session kitchen-lab plugin link C:\projects\herdr-kitchen` → listed by
  `herdr --session kitchen-lab plugin list`.
- [ ] **Step 3:** `herdr --session kitchen-lab plugin action invoke herdr-kitchen.kitchen-status`
  exits 0. The startup `ensure` created the workspace `orcha` with a `bus` tab (check
  `workspace list`, `pane list`).
- [ ] **Step 4:** Commit `feat: herdr plugin manifest and launchers`.

### Task 10: End-to-end acceptance in kitchen-lab

**Files:**
- Create: `docs/acceptance/2026-11-20-phase1.md` (the run log with commands and observed output)

Setup: lab home `%TEMP%\kitchen-lab-home\kitchen.toml` with two tenants. Each tenant root is a tiny
git repo with a README, under `%TEMP%`.

| | Tenant `lab-a` | Tenant `lab-b` |
|---|---|---|
| Autonomy | `command` | `auto` |
| `daily_budget_usd` | 5 | 5 |
| Model | haiku | haiku |

- [ ] **Step 1:** `kitchen ensure` → bus running.
  - `kitchen start-sous --tenant lab-a`; the sous registers.
  - `kitchen spawn --tenant lab-a --task LAB-1 …` without an assignment → refused with
    `NotAssigned`.
  - `kitchen assign --tenant lab-a --task LAB-1`, then the sous spawns. Cook appears.
- [ ] **Step 2:** The brief asks the cook to ask one AskUserQuestion with two options.
  - Within 2 s, `kitchen status` shows the question with parsed options.
  - `workspace get` for `lab-a` shows `blocked`.
  - The sous pane metadata shows `1 on the pass`.
  - A notification was attempted (bus log line).
- [ ] **Step 3:** `kitchen answer <qid> --option 2` → the cook continues, and the question closes.
  Repeat the answer → "question already closed".
- [ ] **Step 4:** A second question is answered with `--text`.
- [ ] **Step 5:** The cook runs `kitchen done --status done`, and the retro is skipped (under the
  threshold).
  - The gate is forced with `retro_ctx_threshold_k = 1` on `lab-b`: `done` exits 3 until
    `kitchen retro --file`.
- [ ] **Step 6:** Kill the bus pane and restart it → no duplicate questions; labels resynced.
- [ ] **Step 7:** Record the total spend; it must be ≤ $20. Commit the acceptance log:
  `docs: phase 1 acceptance run`.

---

## Phase 2 outline (TUI) — separate plan after phase 1 acceptance

- `kitchen tui` with ratatui and crossterm:
  - tabs brigade, pass, history, inspector;
  - brigade in cards and table, all and one level, styles A/B/C as on the canvas;
  - pass actions answer, open, let sous decide, snooze;
  - keys as in spec §7.
- A plugin `[[panes]]` entry `board` opened in the `orcha` workspace; on Windows through the
  launcher.
- Commis rows from the cook's `SubagentStart`/`SubagentStop` hooks (`kitchen hook subagent`).
- The `plan` autonomy flow: the sous posts a staffing plan as a pass item; approval writes
  `plan` assignments.
- Prebuilt release binaries and a fetch-or-build script.

## Phase 3 outline

- History view with filters.
- `checks.toml`, the scheduler in the bus and the reaction ladder (port nova daily-checkup first).
- `kitchen report --since 7d --json` for the chef, and the chef drift skill.
- Budget bars, `kitchen bridge`.
