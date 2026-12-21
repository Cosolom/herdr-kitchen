<!-- Status: Draft for approval | Owner: dev | Last Updated: 2026-11-20 -->

# Kitchen — multi-tenant agent orchestration as a Herdr plugin

Visual draft: a Claude Design canvas (sources in `docs/design/canvas/`).

## 1. Intent

One developer runs 8+ projects ("tenants") for several clients at once: acme, market, nova
(nova-app), harbor, beacon, bot-c, bot-a, bot-b. Today each task is a
hand-managed Claude Code session in Herdr (~30 panes). Work moves one tenant at a time because
the human is the scheduler, the router and the monitor.

Kitchen turns this into a brigade:

- **chef**: one main orchestrator (Herdr workspace `orcha`). Holds global plans and checks that the
  week stays on course.
- **sous**: one orchestrator per tenant, the only agent in that tenant's workspace. Takes tasks,
  hires cooks, closes them.
- **cook**: one agent per task, a real interactive Claude Code session in its own Herdr tab and git
  worktree. It can be opened and talked to directly.
- **commis**: an in-process sub-agent of a cook, allowed only when the task permits it.
- **inspector**: per-tenant scheduled checks with a reaction per check.
- **the pass**: one queue of every question waiting for the human.

### Why the predecessor failed

The predecessor was `maestro`, a single-session orchestrator in acme and nova that dispatched
background workers. It was abandoned because:

1. Workers' questions got lost in the orchestrator's chat stream.
2. Nothing told the human when an agent freed up, asked something or finished.
3. The human did not feel in control: background workers were invisible.

It closed tasks faster but burned many tokens. Kitchen keeps the speed and fixes visibility. All
routing (state propagation, question queue, notifications, history) is **deterministic code**,
not an LLM. LLM agents only make decisions.

## 2. Goals, non-goals, anti-goals

**Goals**

- Tenants progress in parallel. The human only answers questions and makes decisions.
- Every question reaches the human in one place and in priority order, with a notification.
- Hierarchy is visible at a glance:
  - A waiting cook turns its sous red, and the chef shows the count.
  - Spend is visible at every level as `own / subtree`, for both dollars and tokens.
- Any agent at any level can be opened in Herdr and messaged directly.
- History of tasks and sessions: tenant, task id, title, status, cost, tokens, retro.
- A cook runs a retro before closing when its context reached a threshold.
- Per-tenant checks with configurable reactions, surfaced in the same UI.
- Shareable with the Herdr community as a generic plugin.

**Non-goals (v1)**

- Running when the laptop sleeps. A remote server is supported later via `herdr --remote`; not
  designed here.
- Replacing tenant trackers (YouTrack, ClickUp, markdown backlogs). Sous agents keep using each
  tenant's existing skills.
- Supporting agents other than Claude Code for cooks. The agent command is configurable, but
  only Claude Code is tested.
- A Telegram or mobile channel.

**Anti-goals: failure even if it works**

- Questions that can be missed, or that need scrolling an orchestrator's chat to find.
- Data or context crossing tenants without an explicit human request.
- A plugin that only works on this machine: no hardcoded paths, tenants or credentials in the
  plugin repo.
- An LLM deciding that a check is green.
- Being forced into one card style or view.

## 3. Constraints

- **Herdr 0.9.x plugin v1:**
  - The manifest `herdr-plugin.toml` supports `[[build]]`, `[[startup]]`, `[[actions]]`,
    `[[events]]` and `[[panes]]`.
  - There are no supervised daemons. Long-lived processes must live in a pane.
  - There is no native UI: the UI is a terminal program in a pane.
  - The full CLI and the socket API are the plugin API.
  - `events.subscribe` streams `pane.agent_status_changed`, `pane.created`, `pane.closed` and
    more. On `events_lost`, resync with `session.snapshot`.
  - `pane.report_agent` (`state`: idle, working, blocked, unknown; `--source`, `--message`) and
    `pane.report_metadata` (title, state labels, tokens, `ttl_ms`).
- **Windows first, then Linux and macOS.** On Windows Herdr cannot spawn a manifest pane's relative
  command. Launch by absolute path, the way `herdr-file-viewer` does (see its manifest and
  launcher scripts).
- **Tenant isolation:**
  - Each tenant has its own workspace, repo root, secrets and memory.
  - Kitchen stores only metadata about tenants (ids, titles, statuses, costs, check verdicts,
    question text), never their data.
  - Chef reads only kitchen's ledger, never tenant repos.
- Code comments and docs in English.
- Plugin repo is public-ready. Private configuration lives in a separate home directory,
  `C:\Users\you\kitchen-home` here, pointed to by config.

## 4. Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (chosen)** | One Rust binary `kitchen` with subcommands: `bus`, the TUI, and CLI verbs (`spawn`, `ask`, `done`, …). Chef and sous are Claude Code sessions driven by skills. | Same stack as Herdr and herdr-file-viewer, which serves as the reference. Single exe, no runtime to install, natural to share. The TUI is slower to write than in Python. |
| B | Python + Textual for the TUI and bus | Faster UI iteration. Needs Python on every machine, more painful on Windows, alien to the Herdr ecosystem. |
| C | No custom UI: bus plus Herdr metadata only | Fixes visibility within days but never gives the card view. It survives as phase 1 of A. |

**Chosen: A, in phases.** Phase 1 delivers C's value: bus, ledger, CLI and skills, with visibility
through Herdr metadata. Phase 2 adds the TUI. Phase 3 adds inspector, history, retro and budgets.

## 5. Architecture

```
Herdr server ──events.subscribe──▶ kitchen bus ──▶ ledger.sqlite (in <kitchen home>/.state)
     ▲                               │  │
     │ report_agent / metadata       │  └─▶ herdr notification show
     │ tab.create / pane run         │
     └──────── kitchen CLI ◀─────────┘◀── kitchen TUI (reads ledger + snapshot, writes answers)
                 ▲
     sous / cook skills call it (spawn, ask, done, retro, register)
```

### 5.1 Processes and placement

- The `orcha` workspace has three tabs:
  - `chef`: a Claude Code session; the cwd is the orcha home.
  - `kitchen`: the TUI, a plugin pane.
  - `bus`: `kitchen bus`, a plugin pane.
- A `[[startup]]` hook runs `kitchen ensure`. It creates the `orcha` workspace and the bus pane if
  they are missing. It is idempotent.
- `kitchen bus` holds a singleton lock in the state dir. A second instance exits with a message.
- The TUI runs fine without the bus but shows a red "bus down" banner. The bus is the only writer
  of derived state (bubbling, notifications). CLI verbs write their own rows.

### 5.2 Tenants

`<orcha-home>/kitchen.toml` (path from `HERDR_PLUGIN_CONFIG_DIR/config.toml` → `home = "C:\\Users\\you\\kitchen-home"`):

```toml
[defaults]
agent_cmd = ["claude"]          # cook/sous launcher
agent_settings = { outputStyle = "Concise" }  # default; see 2026-11-30-kitchen-agent-settings-design.md
retro_ctx_threshold_k = 200     # per-tenant overridable
autonomy = "command"            # command | plan | auto, per-tenant overridable (§5.3b)
card_style = "c"                # a | b | c, switchable in the TUI
notify = ["question", "cook_done", "cook_idle", "check_fail"]

[[tenant]]
id = "acme"
workspace = "acme"              # Herdr workspace name
root = "C:\\projects\\acme-docs"
priority = 1                    # pass ordering: priority, then age
daily_budget_usd = 120
max_cooks = 3
checks = "C:\\projects\\acme-docs\\.kitchen\\checks.toml"   # optional, lives in tenant repo
```

A tenant is one project (one repo, one workspace). A client is not a tenant. Grouping by client is
only a display tag (`group = "personal"`); since 2026-12-09 the board can hide a group's tenants from
the brigade (`2026-12-09-kitchen-groups-design.md`).

### 5.3 Agent identity

Every kitchen-managed agent has a ledger row:

- `id`
- `tenant`
- `role`: chef, sous, cook or commis
- `parent_id`
- `pane_id`
- `agent_session_id`
- `name`
- `task_id`
- `title`
- `state`
- `created_at`
- `closed_at`

How rows are created:

- **chef and sous:** `kitchen register --role sous --tenant acme`, called by the sous skill at
  session start. It binds the current `HERDR_PANE_ID`.
- **cook:** created by `kitchen spawn`.
- **commis:** created by the bus from the cook's Claude Code `SubagentStart`/`SubagentStop` hook,
  through `kitchen hook subagent`, installed by `kitchen install-hooks`. Commis are not separate
  panes; they cannot be messaged directly.

### 5.3a Starting sous and shipping skills

- The plugin ships generic skills in `skills/`:
  - `kitchen-sous`: day loop, staffing, closing, reacting to checks;
  - `kitchen-cook`: preamble rules, `AskUserQuestion`, `done`, retro;
  - `kitchen-chef`.
- `kitchen install-skills --tenant <id>` links the generic skills into the tenant repo's
  `.claude/skills/`.
- Tracker access (YouTrack, ClickUp, markdown) stays in each tenant's own skills. The sous skill
  calls them by name, taken from `kitchen.toml` (`tracker_skill = "youtrack"`).
- A sous is never started automatically, because that costs tokens. The TUI action "start sous",
  or `kitchen start-sous --tenant <id>`, opens the tenant workspace and launches
  `agent_cmd /kitchen-sous` there.

### 5.3b Sous autonomy (per tenant)

`autonomy` in `kitchen.toml`. The default is `command`; each tenant can override it.

| Mode | What the sous does on its own | Human action |
|---|---|---|
| `command` (default) | Nothing. Hires and runs cooks only for tasks the human names. | "take ACME-2786" in the sous pane, or `kitchen assign --tenant acme --task ACME-2786` from the TUI |
| `plan` | When a slot frees, or at day start, posts a staffing plan to the pass: tasks, cook names, model per cook. Hires only after approval. | Approve, edit or reject on the pass |
| `auto` | Takes the next tracker tasks by priority, up to `max_cooks` and the budget. | Watches the cards; can stop any cook |

- The mode is enforced in code. `kitchen spawn` checks it:
  - In `command` mode it requires a task the human assigned (an `assignments` row).
  - In `plan` mode it requires an approved plan item.
- The sous skill reads the mode, but the CLI is the gate.
- The mode is shown on the sous card and switchable from the TUI. A switch is logged in `events`.

### 5.4 Spawning a cook

`kitchen spawn --tenant acme --task ACME-2786 --title "…" --name security [--worktree] [--allow-commis] --prompt-file brief.md`

1. Refuses if:
   - the tenant is at `max_cooks`;
   - the daily budget is spent;
   - the caller is not that tenant's sous (checked through `HERDR_PANE_ID`);
   - the autonomy gate is not met (§5.3b).
2. Optionally creates a git worktree under the tenant root (`herdr worktree`, or `git worktree`
   as a fallback).
3. Runs `tab.create` in the tenant workspace, then runs `agent_cmd` in the new pane with the
   brief as the first prompt.
4. The brief is wrapped by a kitchen preamble. The preamble tells the cook:
   - to ask questions only through the `AskUserQuestion` tool, with options and a recommendation;
   - to finish through `kitchen done`;
   - the retro rule;
   - whether commis are allowed.
5. Writes the agent and task rows, then prints the `agent_id`.

### 5.5 Questions and the pass

Revised after the phase 0 spikes (2026-11-20, Herdr 0.9.4). Findings:

- **Herdr ignores other sources while its Claude integration owns a pane.**
  - Once Herdr detects Claude in a pane, `pane.report_agent` from another source, and even from
    a spoofed `herdr:claude`, is ignored.
  - Kitchen therefore cannot force a Claude pane red.
- **A native Claude dialog is detected as `blocked` within about a second.** This covers
  `AskUserQuestion`, permission prompts and the folder-trust prompt.
  - The workspace `agent_status` rolls up to `blocked`.
  - So the tenant's space turns red in Herdr natively whenever any cook in it waits.
- **`pane.read --source visible` shows the dialog text.** It includes the numbered options
  (`1. red …`, `2. blue …`, `N. Type something.`, `Chat about this`).
- **`pane.send_keys <digit>` selects and submits that option.**
- **`pane.report_metadata` works on Claude panes.** It sets title, `display_agent`,
  `state_labels` and tokens. The integration already publishes `tokens.cost`.

Design:

- **Asking.** A cook asks questions only through Claude's `AskUserQuestion` tool, as the cook
  preamble instructs. There is no `kitchen ask` verb.
- **Capture.**
  - When a kitchen-managed pane turns `blocked`, the bus reads its visible screen.
  - `dialog::parse` extracts the question title, the body and the numbered options.
  - The bus files a `questions` row:
    - `kind = dialog` when options were parsed;
    - `kind = raw` otherwise, for permission prompts, trust prompts and anything unparsed. A raw
      row keeps the last 30 lines.
  - The question closes automatically when the pane leaves `blocked`.
- **Answering** (CLI in phase 1, TUI in phase 2):
  - `kitchen answer <qid> --option N` sends the digit key.
  - `kitchen answer <qid> --text "…"` selects the "Type something" option, types the text and
    presses Enter.
  - A multiSelect `AskUserQuestion` (rows `[ ]` / `[✔]`, footer `space to toggle`, an
    unnumbered `Submit` row, `Next` on a tab before the last) is a `multi` question, stored
    as `dialog` with `raw = "multi-select"` (no migration). `kitchen answer <qid> --option N
    --option M [--text …]` reads the screen, toggles the rows whose check differs (a digit
    toggles its row and leaves the cursor; 300 ms between keys, or Claude Code drops one),
    types the text (the cursor jumps into the free-text row and checks it), goes down to
    Submit and presses Enter only once the screen shows the cursor there. On the board,
    digits and clicks toggle on the board only, ⏎ sends (canvas `Pass` prop `multi`,
    2026-12-15).
  - `kitchen open <qid>` focuses the pane in Herdr.
  - The bus confirms the pane left `blocked` within 10 s. Otherwise the question stays open and is
    flagged `delivery_failed`.
- **Bubbling.**
  - **Tenant level:** native, through the workspace rollup. Cooks run as tabs of the tenant
    workspace.
  - **Sous pane:** the bus keeps `pane.report_metadata` on the sous pane with the state labels
    `idle` and `working` set to `"<state> · N on the pass"`, the token `pass=N` and `title`.
  - **Chef pane:** the same, with the global count.
  - **TUI:** full bubbling, drawn from the ledger.
  - Deviation from the original idea: the sous's own dot is not forced red. Herdr does not allow
    it, and its space dot already is red.
- **Ordering and notifications.**
  - The pass is ordered by tenant priority, then question age.
  - Every new question fires `notification.show`: title `"<tenant> › <agent>"`, body the first
    line, `sound = request`.
  - Snooze hides a question for N minutes, then it re-notifies.
- **"Let sous decide".**
  - `agent.prompt` sends the question text and options to the sous with an instruction to reply
    through `kitchen answer`.
  - The question stays open with `owner = sous`.

### 5.6 Finishing, retro, cost

- `kitchen done --status done|failed|canceled [--summary-file f]` is called by the cook.
- If the cook's context peak is at least `retro_ctx_threshold_k`, `done` refuses until
  `kitchen retro --file r.md` was recorded.
  - The retro uses the tenant's own retro skill if it has one, else a generic template shipped
    with the plugin.
  - Smaller tasks are marked `retro skipped <Nk`.
- The sous closes the cook's tab after `done`, or the human does it from the TUI.
- **Cost** comes from the Herdr snapshot (`tokens.cost` per agent pane), sampled by the bus and
  frozen at `done`.
- **Tokens and context size** come from the Claude Code session transcript. It is located by
  `agent_session_id`. Usage is summed and the context peak recorded.
  - The builder finds the transcript path convention for Claude Code on Windows and Linux.
  - If unavailable, show `—` and do not block retro.
- Subtree values are summed over `parent_id`, live, in the TUI.

### 5.7 Inspector (phase 3)

**Superseded** by `2026-11-23-kitchen-inspector-design.md` (one job concept: checks, checkups,
routines; scheduled cooks; standing read-only prod access). The original text stays below for
history.

- Each tenant's `checks.toml` lists checks: `id`, `command` (argv, cwd = tenant root),
  `schedule` (cron or `every 15m`), `severity`, and a reaction ladder.
- The command prints one JSON envelope per check, compatible with nova's daily-checkup:
  `check`, `verdict` (PASS, WARN, FAIL, UNKNOWN), `collected_at`, `metrics`, `evidence`, plus an
  optional `message`.
- The bus schedules and runs the checks. Verdicts come only from the command; no LLM.
- Reactions:

  | Reaction | Effect |
  |---|---|
  | `notify` | Herdr notification |
  | `create_task` | Prompt the sous to file and staff a task, passing the envelope |
  | `run_runbook` | Run a read-only command |
  | `escalate` | Open a pass question owned by the sous |
  | `page_me` | Notification marked urgent; repeats until acknowledged |

- The ladder is per consecutive FAIL count. Example: 1 → `create_task`, 2 → `escalate`,
  3 or 30 minutes unanswered → `page_me`.
- `UNKNOWN` is never treated as OK.

### 5.8 Chef (phase 3)

- The chef session runs skills in the orcha home: `portfolio.md` holds goals, weekly budgets and
  tenant priorities.
- `kitchen report --since 7d --json` gives the chef ledger summaries: per tenant, tasks, cost,
  time in waiting and checks.
- The chef compares plan against actual and posts its findings to the pass as a `chef` question
  ("drift").
- The chef never reads tenant repos.

## 6. Ledger (SQLite, WAL)

Tables:

- `tenants` (mirror of config)
- `agents` (§5.3)
- `tasks`: `tenant`, `task_id`, `title`, `status`, `agent_id`, `started_at`, `ended_at`,
  `cost_usd`, `tokens`, `ctx_peak_k`, `retro`
- `questions`: `id`, `tenant`, `agent_id`, `owner`, `kind`, `text`, `options_json`, `status`,
  `answer`, `asked_at`, `answered_at`, `snooze_until`
- `events`: append-only audit
- `assignments`: `tenant`, `task_id`, `source` (`human` or `plan`), `plan_question_id`,
  `created_at`, `consumed_by_agent_id`
- `checks`, `check_runs` (phase 3)

Task statuses: `backlog`, `scheduled`, `in progress`, `waiting`, `done`, `failed`, `canceled`.
`waiting` is derived from open questions.

## 7. TUI (phase 2)

The TUI follows the canvas.

- **Tabs:** brigade, the pass, history, inspector.
- **Brigade, toggles:**
  - levels: all, or one level with drill-down, breadcrumb and `⌫ up`;
  - view: cards or table, the table drawn with tree guide lines;
  - card style: A outline, B detailed, C state-colored.
- **Card content:**
  - glyph, name, role tag and status (a parent shows "● N waiting");
  - task id and title;
  - `$ own / $ tree` and `tok own / tok tree`;
  - a budget bar (sous, chef) or context bar (cook);
  - inspector counts (sous);
  - the question (waiting);
  - age and retro.
- **Keys:** `⏎` open level / focus in Herdr, `a` answer, `m` message the agent
  (`herdr agent prompt`), `r` request retro, `x` stop, `l` / `v` / `c` toggles, `/` filter.
- **Colors:** role colors (chef violet, sous cream, cook blue, commis teal); state colors (red
  waiting, blue working, grey idle, green done). Every state also has a distinct glyph, not only
  a hue.

## 8. Phases and acceptance

**Phase 0: spikes** (throwaway, 1–2 days):

- **Done 2026-11-20** (§5.5): `report_agent` does not override the integration. Native dialogs
  roll up to the workspace. Metadata works. Digit keys answer a dialog.
- **Done:** on Windows the socket is the named pipe `\\.\pipe\<HERDR_SOCKET_PATH>`. The protocol is
  NDJSON `{id, method, params}`, and `ping` works.
- `events.subscribe` with the global `pane.updated`, `pane.created` and `pane.closed`, from Rust.
- Launching a plugin pane by absolute path on Windows.
- Locating Claude transcripts by session id.

**Phase 1: bus, ledger, CLI, skills.** Done when, on acme and nova:

- In `command` mode, `kitchen spawn` refuses an unassigned task. After `kitchen assign`, the sous
  spawns two cooks through `kitchen spawn`.
- A cook's `AskUserQuestion` is filed on the pass within 2 s with parsed options. The tenant
  space turns red, the sous label shows "1 on the pass", and a Herdr notification fires.
- `kitchen answer <qid> --option N` and `--text` unblock the cook.
- A permission or trust prompt is captured as a `raw` question.
- A bus restart resyncs without duplicate questions.
- `kitchen done` with the retro gate works.

**Phase 2: TUI.**

- Brigade in cards and table, all and one level, styles A, B and C.
- The pass with answer, open in Herdr, let sous decide and snooze.
- Done when the human can run a day on acme, nova and market without opening cook panes except
  through the TUI.

**Phase 3: history, inspector, chef drift, budgets.**

- History view with filters.
- `checks.toml` and the reaction ladder, ported from nova daily-checkup as the first tenant.
- Budget caps enforced in `spawn`.
- `kitchen report` for the chef.

**Packaging, at phase 2 end:**

- GitHub repo `herdr-kitchen` with `herdr-plugin.toml` and prebuilt release binaries (Windows
  x64, Linux x64, macOS arm64).
- Fallback to `cargo build`, mirroring herdr-file-viewer.
- README with the brigade concept and setup.

## 9. Isolation rules (enforced, not prompted)

- `kitchen spawn` sets the cook's cwd to the tenant root or its worktree, never elsewhere.
- Ledger rows carry `tenant`. CLI verbs called from a pane resolve the tenant from the pane's
  ledger row and refuse cross-tenant ids.
- The chef's `kitchen report` exposes aggregates and titles only.
- Moving anything across tenants is a human action: `kitchen bridge` (later), logged in `events`.
- Out of scope for the plugin, but a prerequisite noted for the owner:
  - Move tenant-specific facts out of the global `~/.claude/CLAUDE.md` and the user-level memory
    into project-level files.
  - Today these are loaded into every tenant's sessions.

## 10. Left to the builder

- Crate choices: ratatui and crossterm for the TUI, rusqlite for the ledger, tokio or blocking
  I/O for the socket.
- Exact Herdr socket transport on Windows.
- Internal module layout, CLI argument naming beyond the verbs above, and test strategy:
  unit tests on ledger and bubbling logic; integration tests against a fake Herdr socket.
- The generic retro template and the cook preamble text.
- Refresh cadence for cost sampling; 10 s is suggested.

## 11. Calls made by Claude (please check)

1. A tenant is a project, not a client. Client grouping is only a display tag.
2. Questions go through Claude's own `AskUserQuestion` dialog. They are captured from the screen and
   answered with keys. This was revised after the spikes (§5.5).
3. Card style stays switchable; the default is C (state-colored).
4. Checks live in each tenant's repo (they need tenant secrets). Kitchen only schedules them and
   reads verdicts.
5. Plugin repo `C:\projects\herdr-kitchen` (public-ready); private home `C:\Users\you\kitchen-home`.
6. Cooks are Claude Code only in v1.
7. A sous is never auto-started. The human starts it from the TUI or the CLI.

Decided by the owner (2026-11-20):

- Retro threshold: 200k tokens of peak context, overridable per tenant.
- Sous autonomy is set per tenant. The default is `command`: the sous takes nothing on its own.
