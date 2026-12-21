<!-- Status: Draft for approval (rev 2, after Codex review) | Owner: dev | Last Updated: 2026-11-21 -->

# Kitchen phase 2 — TUI, commis, plan autonomy, releases

Builds on the binding spec [`2026-11-20-kitchen-design.md`](2026-11-20-kitchen-design.md)
(§7 TUI, §8 phase 2) and the approved canvas in [`docs/design/`](../../design/README.md).
Where this document and the base spec differ, this document wins for phase 2.

Rev 2 folds in a Codex review of rev 1 (20 findings, all verified against the code). Six of them
are phase-1 bugs; they are fixed first (§5.0).

## 1. Intent

Phase 1 made the brigade work, but the human still sees it only through `kitchen status` and
Herdr's sidebar, and answers through CLI verbs. Phase 2 gives the human one screen to run the day
from: see every agent and its spend, answer the pass, approve staffing plans, start sous, assign
tasks, nudge or stop agents, without opening cook panes except through that screen.

**Done when** the author can run a day on acme, nova and market without opening cook panes except
through the TUI (base spec §8).

## 2. Scope

The author chose the full phase-2 outline (option C, 2026-11-21):

0. **Phase-1 fixes** found by the review (§5.0).
1. **TUI** `kitchen tui`: tabs brigade, pass, history, inspector, following the canvas.
2. **Board tab** in the `orcha` workspace, opened by `kitchen ensure`.
3. **Live tokens and context** per agent, and per-day spend.
4. **Commis** rows from the cook's `SubagentStart` / `SubagentStop` hooks.
5. **`plan` autonomy**: the sous posts a staffing plan; the human approves items on the pass.
6. **Pass mechanics missing from phase 1**: let sous decide, snooze with re-notify.
7. **Tenant actions from the board**: start sous, assign a task, switch autonomy (base spec
   §5.3a, §5.3b).
8. **Releases**: CI, a tag-triggered release workflow, fetch-or-build install.

**Non-goals (phase 3):**
- the inspector (checks, reactions): the tab is a placeholder;
- history filters beyond the `/` text filter;
- budget enforcement beyond what `spawn` already does; the TUI only *shows* budget bars;
- chef drift.

**Anti-goals:**
- The TUI freezing on Herdr I/O, including a hung socket.
- The TUI becoming a second router: it never files, closes or notifies questions itself.
- A plan item, snoozed or delegated question, or commis row being closed or miscounted by bus
  logic written for dialogs or panes.
- Anything sending one tenant's question, plan, screen or text to another tenant's agent.
- A staffing permission (`plan` assignment) created without the human's approval.

## 3. Constraints

- Everything in base spec §3 and the phase-1 plan's global constraints still holds.
- Ratatui + crossterm. Windows first (ConPTY inside a Herdr pane), must build on Linux and macOS.
- The live ledger at `C:\Users\you\kitchen-home\.state\ledger.sqlite` is schema v1 and must migrate in place.
- No subagents during the build.
- **Lab isolation:** every live experiment (automated lab tests and the manual TUI acceptance)
  runs in Herdr session `kitchen-lab` **and** with a temporary `KITCHEN_HOME` (own `kitchen.toml`,
  tenant roots and `.state`). The `kitchen-lab` socket alone does not isolate the ledger: with the
  default home, a lab bus would reconcile the live ledger against the lab snapshot and close every
  live agent. `pane_env` already passes `KITCHEN_HOME` to child panes; hooks get it the same way.
- No pushes of tags or `main` without the author's OK.

## 4. Approaches (how the TUI gets data and acts)

| | Approach | Trade-off |
|---|---|---|
| **A (chosen)** | TUI is a standalone ledger client: reads `ledger.sqlite` (WAL) and the Herdr snapshot every ~1 s on a background thread; every action is a CLI-verb function called on a worker thread. | Matches the base-spec rule "CLI verbs write their own rows, the bus writes derived state". Works with the bus down (red banner). |
| B | TUI subscribes to Herdr events itself | Duplicates the bus and races it on the same questions, the bug class fixed after the phase-1 Codex review. |
| C | Bus exposes IPC; TUI is a thin client | TUI useless without the bus (against §5.1), a second protocol, ~30 % more code, no gain for the human. |

The author approved A on 2026-11-21.

## 5. Design

### 5.0 Phase-1 fixes (first, each RED → GREEN)

| Bug | Where | Fix |
|---|---|---|
| Token totals overcount ~2.3×: Claude Code writes one transcript line per content block, each repeating the message's `usage` (measured: 1825 usage lines, 801 unique `message.id`). | `transcript.rs:28` | Count each `message.id` once. Fixes `done` and the live sampler. |
| `cost_today` sums the lifetime cost of agents *created* today; a sous started yesterday shows 0. | `ledger/mod.rs:326` | Per-day spend snapshots (§5.8). `spawn`'s budget gate uses the same source. |
| Closing a cook's tab leaves its task `in progress` forever. | `bus/logic.rs:65` | On `PaneClosed`/`PaneExited` of a cook, finish an `in progress` task as `canceled` (`ended_at`, cost frozen). |
| Reconcile closes questions on status `unknown`; the event path keeps them. | `bus/mod.rs:82` | One rule in both paths: only `idle`/`working`/`done` closes. |
| `kitchen status` prints every tenant's pass to a sous. | `commands/status.rs:53` | Called from an agent pane (not the chef), print only that agent's tenant. |
| `run-kitchen.sh` is `100644` in git; unix manifest entries exec it directly → `Permission denied` on a clean checkout. | `scripts/`, `herdr-plugin.toml:28` | `git update-index --chmod=+x`; CI smoke test runs it from a clean checkout. |
| The bus tick starves: `recv_timeout(tick)` restarts after every event, so a steady event stream means no tick. | `bus/mod.rs:231` | Tick on a monotonic deadline, independent of events. |

### 5.1 Every TUI action is a CLI verb

Each action the TUI offers exists as a CLI verb first, so it is testable with `FakeHerdr`,
scriptable, and usable by agents. The TUI calls the same functions on a worker thread.

| Verb | Effect and guards |
|---|---|
| `kitchen delegate <qid>` | Let sous decide. Only `kind = dialog` questions with options; refused when the asker *is* that tenant's sous, or the tenant has no live sous. `agent prompt` to the sous first (question text, options, "reply with `kitchen answer <qid> --option N`"); **only after the prompt succeeds** set `owner = sous`. On failure the question stays with the human. |
| `kitchen snooze <qid> --minutes N` | Sets `snooze_until`. |
| `kitchen message <agent-id> --text "…"` | `agent prompt` to that agent's pane. Commis are refused (no pane). |
| `kitchen nudge-retro <agent-id>` | Cooks only: `agent prompt` "write your retro now (`kitchen retro`)". |
| `kitchen stop <agent-id>` | Cooks only (§5.10). |
| `kitchen start-sous --tenant` | exists |
| `kitchen assign --tenant --task [--note]` | exists; **`--source` is removed**: assignments from the CLI are always `human`. `plan` assignments are written only by plan approval (§5.6). |
| `kitchen autonomy --tenant <id> <command\|plan\|auto>` | Runtime override stored in the ledger (`tenant_overrides`), logged in `events`; `kitchen.toml` stays the default. Gates read the override first. |
| `kitchen plan submit / approve / reject / return` | §5.6 |
| `kitchen hook subagent` | §5.5 |
| `kitchen install-hooks --tenant <id>` | §5.5 |
| `kitchen tui` | the TUI |

**Who may act.** Tenant isolation as in phase 1: a verb called from a kitchen agent pane acts
only within that agent's tenant; the chef may act on any. Plan decisions (`approve`, `reject`,
`return`) and `autonomy` are **human-only**: refused when the caller is any kitchen agent, chef
included. "Human" means: no `HERDR_PANE_ID`, or a pane that is not a live kitchen agent (the
board, the human's shell).

`assign`, `delegate` and `snooze` are open to the human **and the chef** (refused from a sous or a
cook). The chef uses them only on the human's word: **only the human sets the scope of work.**
The chef assigns exactly the tasks the human gave it and never invents, widens, splits or merges
one (author's ruling, 2026-11-22). The CLI cannot tell what the human said in the chef's pane, so
this half of the rule lives in the `kitchen-chef` skill.

### 5.2 TUI structure

- **Threads.**
  - UI thread: crossterm event poll (~100 ms) and drawing only. **No Herdr or SQLite I/O.**
  - Refresh thread: every ~1 s loads a `Model` (own `Ledger` connection plus one
    `session.snapshot`) and hands it to the UI over a channel. If Herdr does not answer, the UI
    keeps the last model and shows `herdr not responding` with its age. Socket reads get a
    timeout (`transport`: 5 s read timeout on the connection), which also benefits the CLI.
  - Worker thread: runs actions and on-demand reads (`read_visible` for the pass detail), each
    with its own connections. Status line shows `sending…`, then the result or error.
- **Stable targets.** Every action and every on-demand read is addressed by `qid` or `agent_id`,
  never by row index. A `read_visible` reply is shown only if it still matches the selected `qid`.
  Confirm prompts (`stop`) name the agent and bind to its id.
- **Pure core, thin view.** Modules (names are the builder's):
  - `tui::model`: builds the brigade tree, derives display states, waiting counts, own/subtree
    sums of $ and tokens, pass ordering, history rows. No I/O, unit-tested.
  - `tui::app`: UI state (tab, selection by id, toggles, filter, input mode) and key handling as
    `(state, key) -> (state, Option<Action>)`. Unit-tested.
  - `tui::view::*`: ratatui widgets per tab, tested on `TestBackend` for strings and colors.
- **Toggles persist** in `<state>/tui.toml` (levels, view, card style, last tab). The initial card
  style comes from `defaults.card_style`.

**The brigade tree is logical, not `parent_id`.** Phase-1 rows do not link sous to the chef, and a
restarted sous leaves cooks pointing at a closed row. So:

```
chef (if registered; else a virtual "kitchen" root)
└── one node per configured tenant (sous row if live; else "sous not started")
    ├── live cooks of that tenant
    │   └── commis whose parent_id is that cook
    └── inspector placeholder
```

`parent_id` is used only for commis → cook.

**Display state of a node** (glyphs and colors from `Legend.dc.html`):

| State | Rule | Glyph |
|---|---|---|
| waiting | an open human-owned, non-snoozed question, or Herdr status `blocked` | red `●` |
| working | Herdr status `working` | blue `●` |
| idle | Herdr status `idle`, `done` (a finished *turn*) or `unknown` | grey `○` |
| done | the agent's `tasks` row is `done` (tab still open) | green `✓` |
| failed | `tasks` row `failed` | red `✕` |

The status comes from the snapshot when it is fresh, else from the ledger's last `state`. A parent
with waiting descendants shows `● N waiting`, red.

### 5.3 Screens

**Header (all tabs):** tabs `brigade · the pass N · history · inspector`; today's `$spent of
$budget` and tokens today (§5.8); live cooks; `● N on the pass`. A red `bus down` banner when the
bus lock is free; an amber `herdr not responding` when the snapshot is stale.

**Brigade, table view** (canvas `Main`): rows `caret glyph role name task title status
$own/$tree tok own/tree`, tree guide lines as in the canvas (`│ ├ └`), role colors, selected row
highlighted. A tenant row also shows autonomy (`cmd`/`plan`/`auto`) and `cooks n/max`. Right
column at ≥ 140 columns: a short pass list.

**Brigade, card view** (canvas `Cards`, `CardsB`, `CardsC`): cards in a grid that fits the
terminal width; nested children inside the parent's card in "all levels", direct children only in
"one level".

| Style | Card |
|---|---|
| A outline | border in role color; glyph, name, role tag, status; task id + title; `$own/$tree`, `tok own/tree` |
| B detailed | A plus budget bar (sous, chef) or context bar (cook), autonomy (sous), inspector counts (sous, `—` until phase 3), the waiting question's first line, age, retro |
| C state-colored (default) | B's content, border and title bar colored by display state |

- **Budget bar:** today's spend / `daily_budget_usd`; chef: sums. Amber at ≥ 80 %, red at ≥ 100 %.
- **Context bar (cook):** `ctx_k` against `retro_ctx_threshold_k`, with the retro mark.
- **Money unknown:** when Herdr publishes no `tokens.cost` for a pane, show `—`, not `$0.00`.
- **Levels:** "all" shows the whole tree; "one" shows one level with a breadcrumb
  (`chef › sous acme`), `⏎` drills in, `⌫` goes up.

**The pass** (canvas `Pass`): left, the human queue ordered by tenant priority then age (tenant,
agent, task, age, first line). Below it, dimmed: delegated items (`sous deciding`) and a count of
snoozed ones. Right, the selected item:
- breadcrumb `chef › sous › cook`, task id and title, asked-ago, $ and ctx;
- full question text;
- the last terminal lines (`read_visible` on the worker, fetched on selection);
- numbered options; `i` opens a text box when the dialog has a "Type something" option;
- `raw` items: the captured screen; actions `open` and `snooze` only;
- `plan` items: §5.6.

**History:** tasks newest first: tenant, task id, title, status (colored), $, tokens, ctx peak,
retro (`✓`, `skipped <Nk`, `—`), started, duration. `/` filters by text.

**Inspector:** a placeholder card per tenant: "checks arrive in phase 3".

### 5.4 Keys

| Where | Key | Action |
|---|---|---|
| global | `Tab` / `Shift-Tab`, `1`–`4` | switch tab (`1`–`4` not inside the pass detail) |
| global | `/`, `Esc` | filter; clear filter / cancel input |
| global | `q` | quit |
| brigade | `↑↓`, `e` | move, expand/collapse |
| brigade | `⏎` | one level: drill in; all levels: focus the agent in Herdr (commis: its cook) |
| brigade | `⌫` | one level: up |
| brigade | `a` | jump to this agent's question on the pass |
| brigade | `m` | message the agent (text box) |
| brigade | `r` | nudge retro (cooks) |
| brigade | `x` | stop (cooks), after a `y/n` confirm naming the cook |
| brigade, tenant row | `S` / `A` / `M` | start sous / assign a task (text box: task id, optional note) / cycle autonomy with confirm |
| brigade | `l` / `v` / `c` | levels all/one, view cards/table, card style A→B→C |
| pass | `1`–`9`, `i`, `⏎` | pick option, type answer, send |
| pass | `o`, `s`, `z`, `n` | open in Herdr, let sous decide, snooze 30 m, next |
| pass, plan | `space`, `⏎`, `e`, `x` | toggle item, approve selected, comment and return, reject |

### 5.5 Commis

- **Agents with a real pane.** One ledger helper, `pane_agents()`, returns live agents whose role
  is not commis. The bus uses it for reconcile, tick, subscription; the TUI for focus/message.
  Commis never reach Herdr calls.
- **Install.** `kitchen install-hooks --tenant <id>` merges `SubagentStart` and `SubagentStop`
  hooks into the tenant root's `.claude/settings.local.json`, running
  `<absolute exe> hook subagent`; `install-skills --tenant` calls it. It preserves other hooks and
  is idempotent. `settings.local.json` is git-ignored, so **`spawn --worktree` copies it into the
  new worktree's `.claude/`** (merging if one exists).
- **Fast path.** `kitchen hook subagent` does not use the normal CLI setup: no `sync_tenants`, no
  Herdr client, ledger busy timeout 500 ms. It reads the hook JSON from stdin, finds the parent cook
  by `HERDR_PANE_ID` (or the hook's `session_id` = the cook's `session_id`), writes, and **always
  exits 0**; errors go to `<state>/hooks.log`. Not a kitchen cook → no-op.
- **Idempotent, order-tolerant writes**, keyed by `(cook id, hook agent_id)`:
  - Start: insert a `commis` row (`parent_id` = the cook, `name` = `agent_type`,
    `pane_id = "commis:<cook pane>:<agent_id>"` to satisfy the live-pane unique index) unless the
    key exists.
  - Stop: tokens from `agent_transcript_path` (deduped by `message.id`), then close the row; if no
    Start was seen, insert and close in one statement.
  - Spawn registers the cook *before* sending the launch command, so a subagent can never start
    before its parent row exists. (Today `spawn` registers after; reorder, and delete the row if
    launching fails.)
- **Payload check.** Field names (`hook_event_name`, `session_id`, `agent_id`, `agent_type`,
  `agent_transcript_path`) come from Claude Code's hook docs. A short lab spike (temporary home)
  records the real payload as a test fixture before the hook is built; it also checks the hooks
  fire for a lean-profile cook in a worktree.
- **Lifecycle.** The TUI shows live commis only (since 2026-12-11; before that finished ones
  stayed under a live cook as `✓` rows); a finished commis's tokens stay in its cook's tree
  tokens. When a cook closes, the bus closes its commis.
- **Money.** Herdr's pane cost covers the whole Claude session, commis included. A commis shows
  tokens and `$ —`; the cook's `$own` already includes its commis. Tokens: cook own = main
  transcript, tree = own + commis.

### 5.6 Plan autonomy

**Submit.** The sous writes `plan.toml` and runs `kitchen plan submit --file plan.toml`:

```toml
[[item]]
task = "ACME-2786"
title = "Brute-force traces in access.log"
name = "security"
model = "sonnet"      # optional
note = "why now"      # optional, one line
```

- Refused unless the caller is the tenant's live sous and the tenant's autonomy is `plan`.
- In one `BEGIN IMMEDIATE` transaction: close the tenant's pending plan (`superseded`), insert a
  `questions` row `kind = plan`, `owner = human`, text `staffing plan · N items`, and its
  `plan_items`. A partial unique index allows one open plan per tenant.

**Decide** (TUI or `kitchen plan approve <qid> [--items 1,3]`, `reject <qid> [--comment]`,
`return <qid> --comment`; human-only, §5.1):

1. One `BEGIN IMMEDIATE` transaction, conditional on the question still being `kind = plan` and
   open: record the decision on the question (`answered` / `rejected` / `returned`) and items; for
   approve, insert one `assignments` row per approved item (`source = plan`, `plan_item_id`,
   unique per item). A plan superseded meanwhile → the decision is refused ("plan #N was replaced,
   reload").
2. Then `agent prompt` to the sous: approved items with name and model, the ones not approved,
   and the comment. The outcome is stored on the question (`decision_delivered_at`).
3. If the prompt fails, the decision stands and the pass shows the item as `decided · not
   delivered`; `⏎` re-sends the same message. Re-sending never creates assignments again.

**Spawn consumes exactly one approved item.** Today `spawn` checks the assignment before
`tab_create`, consumes it after, ignores the result, and `take_assignment` ignores `source`. New
order:

1. In one `BEGIN IMMEDIATE` transaction: re-check the gates, then reserve the oldest unconsumed
   assignment of the **required source** for `(tenant, task)` and register the cook row (state
   `starting`). No matching assignment → refused.
2. Launch in Herdr. On failure: delete the cook row and release the reservation.
3. On success: bind the pane to the row.

**Bus rules for `kind = plan`:**
- Dialog logic never sees it. All per-agent dialog queries (`insert_question`'s `ON CONFLICT`
  target, the reselect after insert, `has_open_question`, `close_open_questions`) filter
  `kind IN ('dialog','raw')`; the `questions_one_open` index gets the same predicate, and the
  upsert's `ON CONFLICT … WHERE` repeats it exactly (SQLite requires a match).
- Counted in "N on the pass"; notified like any question (§5.7).
- **Waking the sous:** when a cook of a `plan`-mode tenant closes and the tenant has no open plan,
  the bus prompts the sous once: "a slot is free; submit a plan if there is work".

The `kitchen-sous` skill's `plan` row changes from "treat as command" to the submit flow.

### 5.7 Notifications, snooze, delegation in the bus

- **One notification path.** The bus no longer emits `Notify` before `OpenQuestion`. It notifies
  by `qid` after the row exists: every open, human-owned question with `notified_at IS NULL` and
  no future `snooze_until`; it sets `notified_at` only after `notify` succeeded, so a failed notify
  retries on the next tick and a bus restart never notifies twice.
- **Snooze.** When `snooze_until` has passed, the tick re-checks the row (still open, still
  human-owned), clears `snooze_until`, sets `notified_at = NULL`; the normal path re-notifies.
- **Counts.** Two ledger queries replace `open_count_by_tenant`:
  - human queue: open, `owner = human`, not snoozed. Drives the chef label, the header and the
    TUI's pass count.
  - sous queue: open, `owner = sous`, per tenant. The sous label shows
    `N on the pass · M to decide`.
  - Labels resync after every change: question filed or closed, plan submit or decision,
    delegate, snooze expiry.

### 5.8 Live tokens, context and daily spend

- New `agents` columns: `tokens`, `ctx_k` (last turn's context), `ctx_peak_k`.
- The bus tick (now on a fixed deadline) reads the transcript of each pane agent with a
  `session_id`:
  - it keeps, per agent, the file's byte offset, the set of seen `message.id`s and running
    totals, in memory;
  - it advances the offset only past the last complete line (a half-written line is read again
    next time);
  - on a new session id, a shorter file, or a bus restart, it recounts the file from the start and
    **replaces** the totals (never adds to the stored value).
- **Daily spend.** New table `spend_days (agent_id, day, cost_start, tokens_start)`: the first
  tick of a local day (or of an agent's life) records the agent's current cumulative cost and
  tokens. Today's spend = current − start, summed per tenant. Used by the header, budget bars and
  `spawn`'s budget gate. An agent with no published cost contributes `—`, and a tenant with only
  unknown costs shows `—`.

### 5.9 Ledger migration

- **Versioning.** `init` stops writing `user_version` unconditionally. `Ledger::open` runs the
  migrator: `BEGIN IMMEDIATE`, read `user_version` under the lock, then
  - empty database → create the v2 schema;
  - version 0 or 1 with the v1 tables → apply v1 → v2;
  - version 2 → nothing;
  - higher → refuse ("ledger is newer than this kitchen; update the plugin").
  `user_version = 2` is the last statement before `COMMIT`. Two processes opening at once: the
  second waits on the lock and then sees version 2.
- **Old binaries.** A v1 binary would set `user_version` back to 1 on open. So the rollout
  replaces every entry point at once: close the `bus` tab (it holds `kitchen.exe` open anyway),
  `cargo build --release`, `kitchen ensure`. The v1 → v2 step is idempotent per column
  (`ALTER TABLE … ADD COLUMN` only when the column is missing), so an accidental downgrade and
  re-open cannot break the database.
- **v2 changes:**
  - `agents` + `tokens`, `ctx_k`, `ctx_peak_k`; state `starting`;
  - `questions` + `notified_at`, `decision_delivered_at`; kind `plan`; close reasons `returned`,
    `rejected`, `superseded`, `stopped`;
  - `assignments` + `plan_item_id` (unique where not null);
  - new `plan_items` (`id`, `question_id`, `idx`, `task_id`, `title`, `name`, `model`, `note`,
    `approved`);
  - new `spend_days`, `tenant_overrides (tenant, autonomy, set_at)`;
  - `questions_one_open` recreated with `AND kind IN ('dialog','raw')`; new
    `plans_one_open ON questions(tenant) WHERE kind = 'plan' AND status = 'open'`;
  - existing open questions: `notified_at = asked_at`, so the migration does not re-notify;
  - existing unconsumed `plan` assignments (none expected; `plan` mode was never usable) are
    deleted and logged, since no approval backs them.
- **Tests:** migrate a v1 file with rows in every table; open twice concurrently; open a v2 file
  that an old binary re-stamped as v1; refuse a v3 file.

### 5.10 Stop

`kitchen stop <agent-id>`, cooks only:
1. Read the snapshot. If the cook's tab holds other panes, refuse: "tab has N panes; close the
   cook's pane in Herdr".
2. Write intent first: `events` row `stop_requested`, cook state `stopping`.
3. `close_tab`.
4. One transaction: task `canceled` if still `in progress` (a task already `done`/`failed` keeps
   its status), close open questions (`stopped`), close the cook and its commis (`stopped`).

If the process dies after step 3, the bus's `PaneClosed` handling (now also finishing the task,
§5.0) completes the same end state. Sous and chef: refused ("close it in Herdr").

### 5.11 Board tab

- `kitchen ensure` records the board's pane id in `<state>/board.json`. It opens a new `kitchen`
  tab in `orcha` running `kitchen tui` only when that pane is not in the snapshot. Extra TUIs
  started by hand are independent and never block the board.
- `ensure` runs from the startup hook and from actions; concurrent runs are serialized by an
  `ensure.lock` in the state dir.
- A plugin action "Kitchen: open board" (Windows and unix variants) focuses the board or opens it.
- **No `[[panes]]` manifest entry**: Windows cannot spawn it (relative command), and one code path
  through `tab_create` on every platform is testable with `FakeHerdr`.

### 5.12 Releases

Modeled on herdr-file-viewer (`scripts/fetch-or-build.*`, `.github/workflows/`):

- `ci.yml`: `cargo test` and `cargo clippy --all-targets -- -D warnings` on Windows, Linux, macOS,
  plus a smoke test from a clean checkout: run the unix launcher (`run-kitchen.sh --version`) and
  the Windows one.
- `release.yml` on tag `v*`: builds `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`,
  `aarch64-apple-darwin`, uploads each binary with a `.sha256`.
- `scripts/fetch-or-build.ps1` / `.sh`: download the release asset matching `Cargo.toml`'s version
  and the platform, verify SHA-256, place it at `target/release/kitchen[.exe]`; on any miss, fall
  back to `cargo build --release`. Both scripts are committed with the executable bit.
- `[[build]]` entries switch to these scripts. While the repo is private, the download misses and
  the fallback builds.
- Tags and their pushes need the author's OK. README gets install-from-release instructions.

## 6. Testing

- TDD per change: failing test first with `FakeHerdr` and an in-memory ledger.
- **Unit tests:**
  - every phase-1 fix in §5.0, each with a test that fails on `main`;
  - `tui::model`: logical tree with and without chef/sous, state derivation (Herdr `done` → idle),
    bubbling counts, sums, unknown money, pass order, filter;
  - `tui::app`: key → action tables, actions bound to ids after the list reorders;
  - views on `TestBackend`: one test per tab and card style, asserting strings and state colors;
  - every new verb, including human-only refusals and cross-tenant refusals;
  - plan: a sous with an open plan *and* a dialog; approve after supersede refused; failed
    delivery then re-send without new assignments; spawn consumes exactly one `plan` assignment
    and ignores `human` ones in `plan` mode;
  - migration (§5.9);
  - bus: plan items survive unblock and reconcile; commis never reach subscribe/tick/reconcile;
    tick fires under a steady event stream; snooze re-notify; notify failure retries; no double
    notify;
  - transcript: dedup by `message.id`, half-written last line, truncation and session change;
  - hook: Stop before Start, repeated Start, unknown pane.
- **Lab** (`kitchen-lab` + temporary `KITCHEN_HOME`, serial):
  - hook payload spike (fixture);
  - a cook asks → answer through the TUI action path → unblocked;
  - plan submit → approve 2 of 3 → `spawn` allowed for 2, refused for the 3rd;
  - a cook in a worktree runs a `Task` subagent → a commis row appears and closes.
- **Manual acceptance** in the same lab setup: every tab, toggle and action; screenshots into
  `docs/acceptance/2026-11-xx-phase2.md`.
- **Final acceptance:** the author's day on acme, nova and market (after the bot-c pilot).

## 7. Calls made by Claude (please check)

1. The TUI is a standalone ledger client (approach A); the author approved it.
2. Every TUI action is also a CLI verb; plan decisions, `assign` and `autonomy` are human-only.
3. `kitchen assign --source` is removed; only plan approval writes `plan` assignments.
4. `x stop` is for cooks only, refuses a shared tab, and cancels the task.
5. The board is a tab opened by `ensure` and tracked by pane id, not a `[[panes]]` entry.
6. The brigade tree is built from roles and tenants; `parent_id` only links commis.
7. Commis show tokens but no `$`, because Herdr's cost is per session.
8. Plan files are TOML; one open plan per tenant, a new one supersedes it; refused outside `plan`
   mode. The bus nudges an idle `plan`-mode sous when a slot frees.
9. Runtime autonomy switches live in the ledger and override `kitchen.toml`.
10. Daily spend comes from per-day snapshots; unknown cost shows `—`.
11. The inspector tab is a placeholder; history gets only the text filter.
12. Toggles persist in `<state>/tui.toml`; the pass side column appears at ≥ 140 columns.

## 8. Left to the builder

- Crate versions (ratatui, crossterm), module names, layout arithmetic.
- Refresh cadence within ~0.5–2 s; socket read timeout value.
- Colors: truecolor hex from the canvas; nearest 256-color value without truecolor.
- **Plan order:** phase-1 fixes (§5.0) → migration → new verbs and spawn reservation → plan
  flow → bus changes (notify path, counts, commis filter, tokens, spend) → TUI model → app → views
  → board tab → hooks and commis → releases.
