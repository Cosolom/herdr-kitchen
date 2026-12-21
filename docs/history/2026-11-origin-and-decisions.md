# Kitchen — origin, requirements and decisions (Nov 2026)

This file records the conversation that produced kitchen (2026-11-20 … 2026-11-21) so work can
continue in this repository without the original session. The design itself is in
[`../superpowers/specs/2026-11-20-kitchen-design.md`](../superpowers/specs/2026-11-20-kitchen-design.md);
this is the *why* and the decision log around it.

> Tenant, client and project names in this repository are fictional stand-ins (`acme`,
> `nova`, `market`, `harbor`, …) for the author's real ones.

## 1. The problem

The author is a team lead running ~8 projects ("tenants") in parallel, each with Claude Code
agents in Herdr workspaces (~30 manual sessions at peak):

| Tenant | Herdr workspace | Root | Owner |
|---|---|---|---|
| acme-docs (main project) | `acme` | `~/projects/acme-docs` | a client |
| bot-a, bot-b, bot-c | same names | `~/projects/<name>` | the same client |
| market-docs | `market` | `~/projects/market-docs` | another client |
| nova-app | `nova` | `~/projects/nova-app` | personal |
| harbor | `harbor` | `~/projects/harbor` (no git) | personal |
| beacon | `beacon` | `~/projects/beacon` | personal |

Every tenant has daily checks and alert channels, and the author has to remember all of it.
The live config is the author's `kitchen.toml` in their kitchen home.

## 2. How the requirements evolved

1. **Monitoring first.** The first research covered schedulers and agent platforms (Hermes and
   alternatives; openclaw was ruled out). The author pushed back: any plan that still needs them
   to remember to run checks is not a solution.
2. **Task management is the priority.**
   - One orchestrator per tenant, which spawns task agents and clears or compacts their context.
   - Per-tenant checks with their own reactions.
   - Tenant contexts and data never cross unless explicitly asked.
   - Global plans need a periodic "are we still on course" check.
   - All tenants run in parallel.
3. **Why the predecessor (maestro) failed.**
   - Agents' questions got lost in the orchestrator's stream.
   - There was no notification when an agent asked something or finished.

   Hence: routing is deterministic code, never an LLM relaying messages.
4. **The author's own design** (kept almost verbatim in the spec):
   - **Spaces:**
     - Herdr space `orcha` holds the main orchestrator;
     - each tenant space has exactly one orchestrator agent.
   - **TUI:**
     - shows the hierarchy;
     - when a child waits, its parents turn red up the tree;
     - questions queue in one place.
   - **History:** tenant, task number, short title, status (in progress, canceled, done,
     scheduled, backlog).
   - **Monitoring:** a collapsible row per tenant.
5. **Additions:**
   - **Retro:** every agent runs a retro after its session when its context passed a threshold
     (small tasks are exempt).
   - **Spend:** shown at every level as own / subtree, for both $ and tokens.
   - **Packaging:** ship it as a **Herdr plugin** for the community.
   - **Notifications:** native in Herdr. The old `notify.ps1` hook was retired.
   - **Naming:** a kitchen.
6. **Design in Claude Design.**
   - The tree has visible hierarchy lines.
   - A second main view: nested cards in three styles (A outline, B detailed, C state-colored).
   - Toggles: all levels / one level with drill-down, and cards / table.
   - The author: "I like it, let's build it."

## 3. Naming

| Kitchen | Meaning |
|---|---|
| **chef** | main orchestrator, space `orcha` |
| **sous** | one orchestrator per tenant workspace |
| **cook** | one Claude Code session per task, own Herdr tab, optional git worktree |
| **commis** | sub-agent of a cook, only when allowed |
| **inspector** | per-tenant checks and reactions (phase 3) |
| **the pass** | the single queue of questions to the human |

## 4. Decisions the author made

- **Architecture approach A:** one Rust binary (bus + CLI, later the TUI) plus skills.
- **Retro:** required at peak context ≥ **200k** tokens, overridable per tenant.
- **Autonomy:** per tenant, default **`command`** (the sous hires cooks only for tasks the
  human assigned); `plan` and `auto` are opt-in.
- **Design:** the approved design doc became the spec; the author said "write the plan".
- **Overnight build, then:**
  - no subagents;
  - live experiments only in a separate Herdr session `kitchen-lab`;
  - up to $20 on real test cooks;
  - a GitHub repo (`Cosolom/herdr-kitchen`), private at first.
- **2026-11-21:**
  - merge to `main` locally;
  - prepare a pilot;
  - propose a lean cook profile;
  - talk to the chef to start sous and hand out tasks.
- **2026-11-21/22 (phase 2):**
  - **Scope:** only the human sets the scope of work. The chef assigns exactly the tasks the
    human gave it and never invents, widens, splits or merges one (it may suggest and wait).
    `assign`, `delegate`, `snooze` are open to the human and the chef; plan decisions and
    autonomy are human-only. The CLI cannot see what was said in the chef's pane, so this half
    lives in the `kitchen-chef` skill.
  - **Design first:** UI changes go to the Claude Design canvas first, then into the board.
  - **The board is one cockpit:** everyone in kitchen is a row; select one and its thread
    (conversation) opens below, with a line to write to it. The chef is the top row; there is
    no separate chef chat. Writing to cooks directly (bypassing chef and sous) is fine: it is
    the human's manual control.
  - **Board UX:** mouse (tabs, rows, cards, options, segments; double click = ⏎), F1 key
    reference, all arrows navigate (cards move by grid rows and columns), Esc goes up a level,
    canvas look (header segments, tab dividers, the pass beside the table as cards).
  - **Tenant badges:** a three-letter code per tenant on its own color (`acme` → `ACM`),
    overridable in `kitchen.toml`.
  - **Behave like Herdr across restarts:** closing the board or Herdr loses nothing; agents
    come back with their own sessions; nothing is started fresh (or billed) unless needed. A
    fresh chef starts only on the human's first message to it.
  - **Retro:** kitchen ships the `kitchen-retro` skill, adapted from a tenant's `retro`
    (knowledge goes into the tenant's own docs now; process changes wait for the human). A
    tenant's own retro skill still wins.
- **2026-11-23, scheduled work (inspector),** spec `2026-11-23-kitchen-inspector-design.md`:
  - **One job concept** for every recurring thing, after Hermes Agent's cron: a check (script),
    a checkup (script, then a cook), a routine (a cook); each tenant its own
    `.kitchen/checks.toml` and schedules, the chef's in `kitchen.toml`.
  - **Agent work is a cook in the tenant's brigade,** hired by the bus itself under the sous,
    within `max_cooks` and the budget; no separate runner.
  - **Standing read-only prod access** per job (`prod = "read"`); writes always ask, except the
    standing exceptions a tenant's own skill documents (nova approves partner applications).
  - **The chef sees escalations on the pass in full,** like any question; `kitchen report`
    (phase 3) gets counts only.
  - **Kitchen reads nova's `envelopes: <path>` line** instead of changing nova's collector; the
    job's command maps `KITCHEN_PROD` to nova's `CHECKUP_NO_PROD`.
  - The plan was reviewed by Codex before building; its findings shaped the ledger (run
    phases, per-job check state, separate escalation uniqueness) and the runner (process-tree
    kill).
  - **2026-11-27: jobs are set up through the chef** (how to set up inspector jobs):
    - the author tells the chef; the chef keeps `portfolio.md` and hands a tenant's job to its
      sous as a task;
    - the sous's cook edits `.kitchen/checks.toml` in the tenant repo;
    - the chef edits only its own `[[job]]` tables in `kitchen.toml`.

    The `kitchen-chef` and `kitchen-sous` skills say so. The chef's old line "kitchen does
    not run recurring work on a schedule yet" was stale.
- **2026-11-26, adopting a thread** (spec `2026-11-26-kitchen-adopt-design.md`):
  - An existing Claude session (an "umbrella" thread started outside kitchen) becomes a cook
    **through the chef**: the author tells the chef the cook's name, the session id and the
    task; the chef runs `assign --session S --name N`.
  - **The sous hires it** (`spawn --resume`), so the sous knows about the new cook like the
    chef does: "subordination is not broken" (approach B).
  - One session, one cook; a session still open in a Herdr pane is refused.
- **2026-11-26, branches:** work directly on `main` in the current checkout; a branch or a
  worktree only when the author asks for one (rule in `AGENTS.md`).
- **2026-11-26, rebuild and restart** (spec `2026-11-26-kitchen-reload-design.md`):
  - The author asked for one command that closes the bus and the board, rebuilds and starts
    again, **with the agents surviving the build**.
  - The first design (stop, build in place, start) was reshaped after a Codex review:
    - build aside while the kitchen runs;
    - close only the recorded panes (`bus.json`, `board.json`), never by tab label;
    - a maintenance marker gates `ensure` and makes the restarted inspector quiet;
    - no rollback after the swap (the new exe migrates the ledger).
  - The final Codex review of the branch found 17 issues; 15 were fixed (see the acceptance
    log).
  - **Entry points the author chose:**
    - the board's `F5` (asks `y / n`, then runs the plugin action);
    - the Herdr key `prefix+shift+k`;
    - `scripts\reload.ps1`.
  - **Build number:** every reload build is numbered as the version's fourth part (`0.2.0.17`),
    so the board shows which build runs. `Cargo.toml` and release tags stay `0.2.0`. The author
    picked this over `0.2.17` and `0.2.0+17`.

- **2026-12-10, cook names, task steps, questions** ("naming agents", "a progress bar", "a questionnaire"; spec
  `2026-12-10-kitchen-names-and-steps-design.md`). The board showed names like `crowdsec`,
  `checkout` and `secaudit`, each picked by its cook.
  - **Why names (the author):** two uses. The author has a task number and wants to see at
    once whether a cook already works on it ("is there a cook already on it"). And they scan
    the brigade to see what each cook does. So the name is `<number> <short>`: the
    tracker number leads, and without one kitchen's task id leads.
  - **The name follows the current task** (the author picked option 1 of 2). A cook handed
    the next task (`--to`) takes that task's name and its tab is renamed. Earlier tasks stay
    in history. A search by number never misleads.
  - **Kitchen composes the name** from `--ref` and `--short` (approach 1). Rejected: the agent
    writes a checked free name (fragile parsing); the board composes the label (tabs and `--to`
    keep free names).
  - **Steps are a checklist, not only a bar** (option b). Required steps gate `kitchen done`,
    and a cook may skip one only with a reason.
  - **Templates are config, not code.** The author's reasons: different tasks need different
    steps; some tasks have none; other people using kitchen as a module have their own
    templates. Kitchen ships none.
  - **Who picks the template** (option c): the sous picks it at hire. The cook may switch it
    with a reason, and the board shows the reason.
  - **Umbrella task:** progress comes from tracker subtasks "on me" (the tenant script
    filters them), not from steps.
  - **Questions through the dialog:** a rule in the sous and chef skills only. The author
    declined a bus fallback that would catch a plain-text question ("the rule in the skills is
    enough for now").
  - **Live set-up the same day** (the author reloaded the install; Claude did the rest):
    - five templates in `[defaults.step_templates]` of the live `kitchen.toml`, step titles in
      Russian (`bugfix`, `feature`, `config`, `research`, `umbrella`);
    - the personal tenants (nova, harbor, beacon) override them without "log hours".
      beacon has no tracker, so its templates also have no "close the task";
    - the acme and nova `checks.toml` give their jobs' fix cooks `steps = "bugfix" | "config"`.
      Jobs whose cause may be either code or config got none: the sous picks for those.

## 5. Facts learned from spikes (Herdr 0.9.4)

- **Agent state:**
  - `pane.report_agent` from another source cannot override Herdr's Claude integration state.
  - So the pane cannot be forced red. Questions use the native `AskUserQuestion` / permission
    dialogs, which Herdr already shows as `blocked`, and the workspace rolls up to red.
  - Herdr reports `done` after a finished turn.
- **Answering dialogs:** a digit sent with `send_keys` answers a dialog. Permission and trust
  prompts are numbered too.
- **Pane metadata:** metadata with a mismatched `agent` is silently ignored. The sous pane shows
  "N on the pass" through `report_metadata`.
- **Sockets:**
  - Pane shells inherit the live session's `HERDR_SOCKET_PATH`, so tooling must prefer
    `HERDR_SESSION`.
  - This once created a stray workspace in the live session; it was closed at once and is now
    guarded.
- **Plugins:**
  - The plugin registry is shared by all Herdr sessions, so `herdr plugin link` touches the live
    session. Ask first.
  - On Windows a manifest command must be absolute; hence `scripts/run-kitchen.ps1`.
  - **Starting any Herdr server runs the plugin's `[[startup]]` hook** (`kitchen ensure` with
    the linked exe), `kitchen-lab` included. Without a throwaway `KITCHEN_HOME` in the server's
    environment, that hook uses the author's home from the plugin config, i.e. a lab bus on the
    live ledger. Start the lab server with the lab env already exported.
  - **Plugin actions have no menu in Herdr.** Bind one to a key in `config.toml`
    (`[[keys.command]]`, `type = "plugin_action"`, `command = "<plugin>.<action-id>"`), or run
    `herdr plugin action invoke <id> --plugin <plugin>`. Kitchen's reload is bound to
    `prefix+shift+k`. `prefix+shift+r` is a Herdr default, already taken.
  - Herdr runs an action in a process of its own, so an action survives the closing of the
    pane that invoked it.
  - `herdr plugin log list` shows every startup/action run with its exit code and stdout. Use it
    to check whether an action (e.g. the board's `F5`) really ran.
- **CLI and socket details (2026-11-26):**
  - `herdr workspace|tab|pane list` print `{"id":…,"result":{"workspaces"|"tabs"|"panes":[…]}}`.
  - Panes carry `tab_id`; `agent` and `agent_session` appear only while an agent runs.
  - The bus pane carries neither (its `display_agent` metadata does not set `agent`).
  - `pane.close` (`herdr pane close <id>`) closes one pane; a split neighbour survives. Herdr
    closes the tab with its last pane.
  - Also: `herdr pane split <id> --direction right`, `herdr workspace close <id>` and
    `herdr server stop`.
- **Windows exe swap (2026-11-26):**
  - A running exe cannot be overwritten, but it can be **renamed**. The reload swap renames
    `kitchen.exe` → `.old` and `.new` → `kitchen.exe`, and never had to retry in the lab.
  - The action runs `powershell -NoProfile` (Windows PowerShell 5.1). Three traps there:
    - `Get-FileHash` was missing (its module did not load);
    - `Write-Output` inside a function becomes part of its return value;
    - `$LASTEXITCODE` keeps the previous command's code when an exe cannot start.
- **Cargo:** `option_env!("KITCHEN_BUILD")` is tracked, so a changed build number rebuilds.
- **Session ids** come from the user's SessionStart hook `~/.claude/hooks/herdr-agent-state.ps1`.
- **Pane cost:**
  - The `$` a pane shows (`tokens.cost` in `pane list` / snapshot) is pushed by the author's
    Claude status line script (`~/.claude/statusline-command.sh`, from `.cost.total_cost_usd`)
    through `herdr pane report-metadata <PANE_ID> --source X --token cost=$...`.
  - The pane id must come first, or the call fails with "unknown option".
  - Kitchen's cost sampling reads this token, so a cook launched without that status line shows
    no cost.
- **Herdr config and theme:**
  - The config is `%APPDATA%\herdr\config.toml`.
  - Sidebar rows can show custom tokens (`{ token = "$name" }`).
  - The selected sidebar row is painted by `[theme.custom] surface_dim`.
  - Apply changes with `herdr server reload-config`; validate with `herdr config check`.
  - The full option reference exists only inside the binary
    (`~\.herdr\packages\standalone\current\herdr.exe`; grep strings for `# herdr configuration`).
- **Restarts (2026-11-22):**
  - Pane ids are public and stable (`wH:p3`, `w1:p4X`); Herdr keeps them in
    `%APPDATA%\herdr\session.json` and restores them on restart, so the ledger's pane ids stay
    valid.
  - `resume_agents_on_restore = true` is the default: Herdr resumes each pane's Claude session
    (saved per pane as `agent_session`) on restore.
  - A snapshot pane has `agent` (and `agent_session`) only while an agent runs in it. A pane
    whose Claude exited, or that came back without its agent, has no `agent` and status
    `unknown`: kitchen calls that agent **asleep** and resumes it with
    `claude --resume <session>` in the same pane.
- **Mouse:** Herdr forwards mouse events to a pane that enables mouse capture. (A "second
  click" bug turned out to be the board's own ↑↓ in cards walking invisible rows.)
- **Transcripts:** `~/.claude/projects/<slug>/<session>.jsonl`. A thread is: `user` turns
  (string content, or `text` items; skip `isMeta`, `isSidechain`, tool results and harness
  markup), `assistant` `text` items and one line per `tool_use`. Slash commands appear as
  `<command-name>/x</command-name>`.

- **Tab labels take spaces** (Herdr 0.9.5, `tab.rename`, `kitchen-lab` 2026-12-10). A label
  such as `LAB-101 probe-names@lab` shows as given.
- **`kitchen.toml` trap:** a `[[tenant]]` table does not reject unknown keys. `agent_cmd`
  placed in a tenant is silently ignored, and the cook runs on the user's default model. The
  key belongs in `[defaults]`; the per-tenant key is `cook_cmd`. Seen in the 2026-12-10 lab:
  "haiku" was configured, Opus ran.
- **Waiting for a lab cook:** `herdr pane wait-output <pane> --source recent --match "DONE X"
  --timeout 300000` blocks until the reply. No sleep loop needed.
- **Claude Code 2.1.341** asks for folder trust in a fresh repo. "No, exit" is the default and
  the footer is lower case (`enter to confirm · esc to cancel`). The dialog reaches the pass as
  a raw screen.

## 6. What exists (2026-11-21)

**Phase 1 is done and merged to `main`:**
- bus, ledger, CLI, skills and plugin manifest;
- unit tests: 102;
- 3 lab tests.

The acceptance run on real Claude sessions cost $0.05 (`docs/acceptance/2026-11-20-phase1.md`).

The Codex review gave the verdict "with fixes". Seven findings were fixed, each RED→GREEN:
- reconnect backoff;
- atomic question insert;
- tenant guard on answer;
- lock-based bus liveness;
- quoted cook prompt;
- path-boundary tenant match;
- `unknown` status keeps the question.

**After the merge (2026-11-21):**
- **One state dir:** `<home>/.state` is shared by plugin hooks, panes and the human's shell. It
  was `HERDR_PLUGIN_STATE_DIR` for hooks and `<home>/.state` for panes, which would have split
  the ledger.
- **`cook_cmd`** — a lean cook profile.
- **`kitchen start-chef`:**
  - the chef starts sous and assigns tasks;
  - `assign --note` covers free-form tasks;
  - the chef keeps recurring work in `portfolio.md`.

**Not built yet:**
- **TUI** (phase 2). Today the brigade and the pass are only `kitchen status` plus Herdr's own
  sidebar.
- **History view, inspector and scheduled recurring checks, chef drift reports, enforced
  budgets** (phase 3).

**Unverified live:**
- the plugin link and startup flow in the real session;
- notifications with an attached client;
- the chef → sous → cook chain started from the chef;
- the lean cook profile in interactive mode.

**Phase 2 (2026-11-21/22), on `main`:** plan `docs/superpowers/plans/2026-11-21-kitchen-phase2.md`,
then `docs/superpowers/plans/2026-11-22-kitchen-thread.md` and the addendum spec
`docs/superpowers/specs/2026-11-22-kitchen-board-and-resume.md`.
- The board `kitchen tui` (tab `kitchen` in `orcha`): brigade table / cards A·B·C, the pass,
  history, inspector placeholder; mouse, F1, arrows, Esc; header segments; tenant badges.
- The agent thread under the brigade (transcript-based, senders from logged prompts); writing
  to any agent, the chef included.
- Ledger v2 (migration), `plan` autonomy (staffing plans approved on the pass), commis rows
  from Claude Code hooks, live tokens and daily spend, delegate / snooze, CI, releases,
  fetch-or-build.
- Asleep agents and resume (`kitchen wake`, Herdr-like `start-chef`), the prompt log.
- `kitchen-retro` skill.
- Tests: 326 unit, 6 lab. Acceptance log: `docs/acceptance/2026-11-21-phase2.md`.

**Inspector (2026-11-23), on `main`:** plan `docs/superpowers/plans/2026-11-23-kitchen-inspector.md`.
- `src/inspector/`: job files and a hand-written cron, envelopes and verdicts, a polled process
  runner (tree kill on timeout), the scheduler (catch-up once, no overlap), the reaction ladder,
  briefs, and `Inspector::tick` on every bus tick.
- Ledger v3: jobs, job files, runs with phases, per-check results and state, `check` questions.
- Scheduled cooks (`spawn::hire`), chef jobs through `kitchen jobs deliver`, `kitchen jobs
  list|run|pause|resume|ack|validate`, the inspector tab, `docs/examples/checks.toml`.
- Tests: 469 unit, 6 lab.
- Live in `kitchen-lab` (2026-11-23), two `every 1m` script checks: notify → escalate (a check
  question for the sous) → page_me → ack (silent while still failing) → recovered (question
  closed). Found and fixed: on Windows `command = ["bash", …]` started WSL's `bash.exe`
  (System32 is searched before PATH), which lost `KITCHEN_OUT` and every envelope; bare names
  now resolve on PATH, skipping the WSL launchers.

**Cook subtasks (2026-11-26):**
- **The ask:** the author wants to see how far an umbrella task (SEO, SECURE) has got, from
  its tracker subtasks.
- **Docs:**
  - canvas `Subtasks.dc.html`;
  - spec `docs/superpowers/specs/2026-11-26-kitchen-subtasks-design.md`, reviewed by Codex
    (13 of 15 findings folded in, see its §13);
  - plan `docs/superpowers/plans/2026-11-26-kitchen-subtasks.md`.
- **Decisions:**
  - The author picked a tenant script (`subtasks_cmd`) that kitchen runs. Rejected: cooks
    pushing snapshots, and kitchen-side tracker adapters.
  - The script prints a flat list with `parent` links; kitchen flattens the tree for the board.
- **What exists:**
  - `src/subtasks/`: parsing, flattening, progress, the URL check, and a bus poller on its own
    runner (never `check_runs`);
  - ledger v4 (`subtask_lists`, `subtasks`);
  - a `SUBTASKS` column on the brigade and a `tasks` tab beside the thread (`s` switches);
  - a script env profile (`KITCHEN_TENANT`, `KITCHEN_TASK` only);
  - a bare `bash` with no Git bash on PATH now fails clearly instead of starting WSL;
  - config load rejects duplicate tenant ids.
- **Tests:** 521 unit.
- **Live in `kitchen-lab`:** a stub script with the canvas's 12 items gave a list (7/12) on
  the board. A failing stub showed the amber error and kept the list; the fixed stub cleared
  it.
- **Tails fixed after the merge** (526 tests):
  - the wheel stops at the end of the list;
  - a task id with spaces still finds its list;
  - a killed bus's run dirs are cleared at start;
  - lists not polled for 30 days are pruned;
  - `kitchen.toml` is read once per tick: the poller uses the inspector's copy.
- **acme:**
  - `scripts/kitchen-subtasks.sh` in `acme-docs` (commit `277bff0b`, documented in
    its `runbooks/youtrack/README.md`) walks YouTrack `Subtask` links read-only with the
    repo's `.env` token;
  - live on ACME-1251 it gave 7 subtasks;
  - found on the way: Windows `jq` ends lines with CRLF and the stray `\r` broke ids in URLs
    (curl exit 3);
  - wired as acme's `subtasks_cmd` in `C:\Users\you\kitchen-home\kitchen.toml`.
- **Incident:** checking the live config with a debug build migrated the live ledger from v3
  to v4. The migration is additive, but the installed v3 release then refused the ledger. The
  release was rebuilt from `main` and the bus and board were restarted with `kitchen ensure`.
  AGENTS.md now forbids dev builds against the live home.

**Adopting a thread (2026-11-26):**
- `assign --session --name`, `spawn --resume`, ledger v5. Run in `kitchen-lab`
  (`docs/acceptance/2026-11-26-adopt-lab.md`).
- Not yet: a real sous hiring one, a real umbrella thread.

**Rebuild and restart (2026-11-26):**
- What it consists of:
  - `scripts/reload.ps1` / `reload.sh`;
  - `kitchen shutdown [--maintenance]`;
  - `ensure --after-maintenance --wait`;
  - the hidden `state-dir` and `bus-lock` commands;
  - the board's `F5`;
  - build numbers.
- **Tests:** 595.
- **Lab** (`docs/acceptance/2026-11-26-reload-lab.md`):
  - the first-reload fallback and the normal path both work;
  - a Haiku cook kept its pane and session;
  - a split shell survived;
  - a broken build changed nothing;
  - a second reload was refused.
- **Live, the same evening:** the first reload ran on the author's kitchen.
  - It took the fallback; the bus was down, and there were no agents.
  - The live ledger is now **v5**; the old release (`kitchen.exe.old`) can no longer open it.
  - Then the author ran `prefix+shift+k` and `F5`; both reloads ended `reload: ok`.
- Pushed to `origin/main` (`2e6365f`).

## 7. Lean cook profile (proposal, 2026-11-21)

Measured with `claude -p … --model haiku`. The first-turn context of the lab cooks was 52–54k.

| Where | Default | Lean |
|---|---|---|
| empty dir | 34k | ~23–25k |
| acme-docs | 46k | 34k |

The interactive surplus (~18k) comes from:
- the skill listing (~10k);
- the deferred-tool and MCP descriptions;
- the superpowers SessionStart hook;
- the agent listing.

Lean drops them with:
- `--setting-sources project,local`;
- `--strict-mcp-config`;
- `--no-chrome`;
- `--settings cook-lean.json`. It keeps the Herdr hook, `bypassPermissions` and the guard hooks,
  and turns auto-memory off, which also stops global memories leaking across tenants.

Tenant knowledge bases already use progressive disclosure: `AGENTS.md` router → domain packs →
`docs/`. So cooks start lean and pull context on demand. The sous names the entry points in a
"Knowledge" section of the brief.

The profile is off until the pilot compares two cooks.

## 8. Next

0. **Names and steps, live** (2026-12-10). In place:
   - the author reloaded the install (ledger v15);
   - skills installed in every tenant and in `orcha`;
   - templates set in the live `kitchen.toml`;
   - three hand-hired cooks renamed: `MRK-524 checkout-chad-edits`, `MRK-525
     aftership-replacement`, `fix-security-audit composer-advisories`.

   The release live then refused `kitchen rename` to the human (only a cook or its sous), so
   the renames ran as each tenant's sous (`HERDR_PANE_ID=<sous pane> kitchen rename --cook
   <old> --short "..."`). Since the next commit the human and the chef rename any cook with
   `--cook` (the author's "yes" in the retro); it reaches the live install with the next
   reload.

   Still open:
   - the `checks.toml` changes in acme and nova are not committed (the tenant repos are the
     author's);
   - scheduled cooks keep their old names until their job's next run replaces them;
   - not yet seen: a real sous hiring with `--ref` / `--short` / `--steps`, a real cook
     marking steps, the `steps` tab and the PROGRESS column on live cooks.

1. **Live check of phase 2** in the author's session: the chef thread, writing to an asleep
   chef (resume), a Herdr restart with a running sous and cook.
2. **Pilot** on `bot-c`, following the `START.md` in the author's kitchen home; then a working day on
   acme / nova / market (phase 2's done criterion).
3. **Open points:**
   - the bus's own prompts (the slot-free nudge to a sous) do not wake an asleep sous: the bus
     must not block for a resume;
   - the canvas still shows two-letter badges;
   - history selection is clamped to the full list while it scrolls the filtered one (minor).
4. **Release:** v0.2.0 tagged (release with Windows, Linux and macOS binaries) and the plugin
   relinked on 2026-11-23 (author's OK). While the repo is private an anonymous download gets
   404; since 2026-12-21 the build step tries a logged-in `gh` first, then falls back to
   `cargo build --release`.
5. **Inspector:** nova's real `checks.toml` in the nova repo (from `docs/examples/checks.toml`),
   a live checkup and routine (scheduled cooks), then acme's daily plan / wrap as routines.
6. **Rest of phase 3** (spec §8): chef drift (`kitchen report`), enforced weekly budgets.
7. **Subtasks:**
   - see the acme list on the board with a real cook on an umbrella task (e.g. ACME-1251:
     `0/7`);
   - then nova (ClickUp), from `templates/kitchen-subtasks.example.sh`.
8. **Adopt:** a real umbrella thread handed over through the chef and hired by a real sous.
9. **Reload, open points:**
   - **The stale-dialog bug on any bus restart** (separate task, found by the reload review):
     - question A stays on the pass while the pane already shows dialog B
       (`bus/mod.rs`, the reconcile of blocked panes);
     - `kitchen answer` would then send A's option number into B.
   - The Windows action strips `\\?\` with `TrimStart`, which breaks a UNC plugin root. All
     actions share this; deferred.
   - `reload.sh` is only syntax-checked (no Linux/macOS host).
   - Shutdown does not check pane ownership by `terminal_id` (a stale `board.json` id in the
     same session could close a non-agent pane).

## Before publishing

- **Anonymized on 2026-12-21** (spec `2026-12-21-kitchen-handover-design.md`): the tree uses a
  fictional cast. The git history still holds the real names: the public repo starts from one
  root commit of the cleaned tree (the author's step).
- **Release v0.3.0** with binaries, after the handover work.
