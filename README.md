# Kitchen — a Herdr plugin for running many projects at once

> **Install with an agent:** give your coding agent (Claude Code, Codex, …) this repository and
> say "set up kitchen". It follows [`SETUP.md`](SETUP.md): a few questions in your language,
> then it writes the config, installs and checks. New to kitchen? Read
> [`docs/GETTING-STARTED.md`](docs/GETTING-STARTED.md).

Kitchen turns a pile of hand-managed agent panes into a **brigade**:

| Role | What it is |
|---|---|
| **chef** | One orchestrator above everything, in the `orcha` workspace. |
| **sous** | One orchestrator per project (a *tenant*): the only agent you talk to in that project's Herdr workspace. It hires and closes cooks. |
| **cook** | One Claude Code session per task, in its own Herdr tab (and optionally its own git worktree). You can open it and talk to it at any time. |
| **the pass** | One queue of every question any agent is waiting on, with notifications. |

Routing is **deterministic code**, not an LLM:

- A small **bus** watches Herdr.
- When a cook stops on a question (`AskUserQuestion`, a permission prompt, anything blocked), the
  bus files it on the pass and sends a Herdr notification.
- It puts "N on the pass" on the sous pane. The tenant's workspace dot turns red natively.
- You answer from one place: `kitchen answer`, or the TUI in phase 2. The key goes straight to the
  waiting cook.

> Status: **phase 2**. The bus, ledger, CLI, skills and the board (TUI) are in. The inspector
> (per-tenant checks), history filters, chef drift checks and budget enforcement come in phase 3.
> Design: `docs/superpowers/specs/2026-11-20-kitchen-design.md`, phase 2:
> `docs/superpowers/specs/2026-11-21-kitchen-phase2-design.md`.

## Requirements

- Herdr ≥ 0.9.4 with its Claude Code integration installed (`herdr integration install claude`).
- A Rust toolchain only when no release binary exists for your platform and version: the build
  step downloads the prebuilt binary first and falls back to `cargo build --release`.
- Claude Code (`claude`) on `PATH`.

## Install

```sh
herdr plugin install <owner>/herdr-kitchen     # or, for a local checkout:
cargo build --release && herdr plugin link /path/to/herdr-kitchen
```

Point the plugin at your **kitchen home**: a private directory with your tenants. Put this in the
plugin config file (`herdr plugin config-dir herdr-kitchen` prints its folder):

```toml
# config.toml
home = "/path/to/kitchen-home"
```

`KITCHEN_HOME` overrides it. A plain shell finds the home through the same file in Herdr's
default plugin config directory. Runtime state (ledger, bus lock, briefs, retros) lives in
`<home>/.state` (override: `KITCHEN_STATE_DIR`), so plugin hooks, kitchen's panes and your shell
share one ledger.

### `kitchen.toml` (in the kitchen home)

```toml
[defaults]
agent_cmd = ["claude"]          # sous and chef
# cook_cmd = [...]               # cooks; defaults to agent_cmd (see "Lean cooks" below)
# agent_settings = { outputStyle = "Concise" }  # the default (see "Agent settings" below)
retro_ctx_threshold_k = 200      # cooks write a retro when their context peaked above this
autonomy = "command"             # command | plan | auto
# language = "ru"                # ru | en: the language of the pass (see "Language" below)

[[tenant]]
id = "example-tenant"
workspace = "example"            # Herdr workspace label for this project
root = "/path/to/example-repo"
priority = 1                     # lower = earlier on the pass
daily_budget_usd = 40
max_cooks = 3
tracker_skill = "youtrack"       # the tenant's own tracker skill, used by the sous
# task_prefix = "ACME"           # `assign 123` means ACME-123; a link or text becomes an
                                 # intake task the sous turns into a tracker task
# autonomy = "auto"              # per-tenant override
# subtasks_cmd = ["bash", "scripts/kitchen-subtasks.sh"]  # a cook task's subtasks (see "Subtasks")
# subtasks_every = "5m"          # how often it runs per task (at least 1m)
# agent_settings = { outputStyle = "Explanatory" }  # over the defaults for this tenant; {} = off
# language = "en"                # over defaults.language for this tenant
# repos = ["/path/to/code", "/path/to/sites/*"]  # code repos besides root (see "Worktrees")
```

### Worktrees

A tenant's code may live outside `root` (a docs repo with the code in other repos). `repos`
lists those git repos; a trailing `/*` takes every direct subdirectory that is a repo.

- **Where:** a worktree of repo R lives in `R/.claude/worktrees/<task>[-suffix]`, branch
  `kitchen/<task>[-suffix]`. A cook makes one with `kitchen wt add <repo>` (a path or the repo's
  folder name), the sous with `spawn --worktree` for the `root` repo. Kitchen records the owner
  (ledger v13 `worktrees`) and adds `/.claude/worktrees/` to the repo's `info/exclude`.
- **Brief:** the cook's brief lists the tenant's repos and the rule; a lean cook gets no global
  instructions, so the brief is where the rule lives.
- **`done`:** lists the task's worktrees (no removal, no network); the sous's "Cooks finished"
  prompt names them on the cook's line.
- **Ownership:** a worktree is kitchen's while its recorded row matches: same path, same repo,
  still on the branch kitchen made. A switched branch, a detached HEAD or a folder re-made by
  hand makes it unowned. A cook re-hired on the same task takes over the task's worktree.
- **Cleanup:** `kitchen wt gc --apply` removes a worktree only when kitchen owns it, it is not in
  use (its task ended; one the cook's pane starts in also needs the cook closed), it has no
  changes or untracked files (ignored build output does not count, its number is shown; nor do
  files that differ from HEAD only by CR at line ends, which git reports as modified when an
  `eol` attribute came after the file was committed with CRLF), no
  merge or rebase is in progress, and it is merged: its HEAD is on `origin/<default>` after a
  fetch, or `gh` shows a MERGED PR with exactly that head. A CLOSED PR never counts. Its branch
  goes with `update-ref -d` against the checked OID. A worktree that holds another registered
  worktree inside it is skipped (git would delete both). Kitchen's settings copy is dropped
  before removal only when untracked, a plain file and identical to its source; it is put back
  if git refuses. Unowned and misplaced worktrees are only listed; `kitchen wt rm` removes one
  on the human's or the chef's word (refused when dirty, busy, missing, in use, or detached on a
  commit no ref holds). Empty leftover folders in `.claude/worktrees/` are removed; others are
  listed.
- **Default branch:** `origin/HEAD` names it; there is no `main`/`master` guess. Without it the
  state is `unknown` (fix: `git remote set-head origin -a`) and `wt add` asks for `--base`.
- **Network:** `wt list` reads local refs and makes no `gh` calls (`--fetch` to fetch and ask
  `gh`); `gc` fetches `origin <default>` into `refs/remotes/origin/<default>` by an explicit
  refspec (20 s, no prompts, `--no-prune`); `gh` calls time out after 10 s. A failed fetch makes
  the state `unknown`, never `merged`.
- **Config:** one repo in two tenants makes every `wt` command refuse.

### Language

`language = "ru" | "en"` (in `[defaults]`, or per tenant) is the language of what you read on
the pass:

- **Kitchen's own texts** in it: escalations, "fix did not hold", untriaged WARNs, a sous's
  report and the options of all of them. A question keeps the language it was opened in.
- **Agents are told to write in it:** the cook's brief names it (rule 7), and `kitchen status`
  opens with `language: Russian`, which the sous and chef skills follow. That covers their chat,
  `AskUserQuestion`, `kitchen jobs report --note/--fix`, `kitchen jobs triage --why`. Briefs,
  prompts and files stay English.
- **Unset** (the default): kitchen writes English; agents write in the language your user
  instructions ask for, else the one you write in.
- **When:** kitchen's texts at once (the bus reads `kitchen.toml` each tick); a cook at its
  hiring; a sous or chef at its next `kitchen status`. The skills' Language section arrives
  with `kitchen install-skills --tenant T` (the chef's at its next start). The board's own
  labels and hints stay English.

### Agent settings

Every agent kitchen starts (chef, sous, cooks, and an asleep agent it wakes) gets
`agent_settings` as Claude Code settings through `--settings <file>`. The default is
`{ outputStyle = "Concise" }`: agents write to a busy human. It needs Claude Code 2.1.237 or
later (the built-in Concise style).

- **Your choices win.** A top-level key already set in your user settings or in the agent's
  project (`.claude/settings.json`, `.claude/settings.local.json` of the kitchen home, the
  tenant root or the cook's worktree) is left out. A key counts as a whole: a project that sets
  any `env` keeps kitchen's `env` out. `--setting-sources` in the launch command limits which
  sources count.
- **Per tenant:** a tenant's `agent_settings` is laid over the defaults key by key for its sous
  and cooks; `agent_settings = {}` turns it off there, or in `[defaults]` everywhere.
- **Cooks start without prompt suggestions** (`"promptSuggestionEnabled": false`), whatever
  your settings and `agent_settings` say: nobody types in a cook's pane, and the sous reading it
  would take the greyed suggestion on the input line for typed text.
- **Your own `--settings`** in `agent_cmd` / `cook_cmd` (the lean cook profile) is left alone:
  add the keys to that file (`"outputStyle": "Concise"` and `"promptSuggestionEnabled": false`
  in `cook-lean.json`).
- **When:** at the next launch. Running agents keep their settings; the board reads
  `kitchen.toml` when it starts, so restart it after a change.
- **Not after a Herdr restart:** Herdr resumes agents itself with a plain `claude --resume`,
  without kitchen's flags (neither `--settings` nor others such as `--model` from
  `agent_cmd`). An agent that kitchen wakes (`kitchen wake`, a message to an asleep agent) gets
  them again.

**Autonomy** decides what a sous may start on its own. `kitchen spawn` enforces it:

| Mode | The sous may hire a cook for… |
|---|---|
| `command` (default) | only tasks you assigned (`kitchen assign`) |
| `plan` | only tasks in an approved plan (the approval UI comes in phase 2) |
| `auto` | the next tasks it picks, within `max_cooks` and the daily budget |

### Lean cooks

A cook does one task in one repository. It does not need your global plugins, skills, MCP
servers or auto-memory, and every cook pays for them on every turn. Launch cooks with only the
project's own instructions and let them pull knowledge on demand. The brief names the entry
points; the cook searches the tenant's docs for the rest.

```toml
[defaults]
cook_cmd = ["claude", "--setting-sources", "project,local", "--settings", "/path/to/cook-lean.json",
            "--strict-mcp-config", "--no-chrome"]
```

`cook-lean.json` carries only what a cook still needs from your user settings:

- the Herdr session hook, so kitchen learns the cook's session id;
- the permission mode;
- any guard hooks;
- `"env": {"CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1"}`, so global memories do not leak across tenants;
- `"outputStyle": "Concise"` if you want it: kitchen leaves a command with its own `--settings`
  alone (see "Agent settings").

A tenant whose cooks need MCP servers overrides `cook_cmd` and adds `--mcp-config <file>`.

## The board

`kitchen ensure` opens a `kitchen` tab in `orcha` running `kitchen tui`; the plugin action
"Kitchen: open board" focuses it. A running board holds `.state/board.lock`; when the recorded
board pane holds no board (Herdr restores the tab as a bare shell after a restart), `ensure`
and "open board" close that pane and open a new board. In Herdr's sidebar the board is the
agent `kitchen`, red with `N on the pass` while questions wait; with `kitchen` on `PATH`,
Herdr restarts it itself after a restart. The board reads the ledger and Herdr once a second and runs
every action through the same functions as the CLI, so it works (with a red "bus down" banner)
even when the bus is not running.

| Tab | What |
|---|---|
| brigade | chef → tenants (sous) → cooks → commis, as a table with tree lines; all levels, or one level at a time like folders. `$` and tokens as own / subtree. What needs you stands out (below). The top bar's segments switch levels (`tree │ one level`), focus (`all │ needs you`); the settings (`,`) show or hide columns (`progress ctx model $ tok`); kept in `.state/tui.toml`. |
| the pass | every question waiting for you, by tenant priority then age: options, the asker's last terminal lines, staffing plans with checkboxes. |
| history | tasks newest first: status, $, tokens, context peak, retro, duration. |
| inspector | scheduled jobs per tenant: tenants with check counts (`✓ ▲ ✕ ?`), each job's kind, schedule, last and next run, verdict and the ladder step it reached, checks expanded under a job with several; the selected row's message, last runs, ladder, log, or its cook's thread. |

Keys: `↑↓←→` move (`←` folds then goes to the parent, `→` unfolds then goes to the first child;
in one level `←` goes up, `→` opens), `⏎` open level / go up / focus in Herdr, `Esc` clears the
filter, then goes one level up, `n` / `N` next / previous row that needs you, `F` focus, `a` jump
to the agent's question,
`m` message, `r` ask for a retro, `x` stop a cook, `S`/`M` on a tenant row start the sous /
switch autonomy, `A` on any row of a tenant (a cook too) assigns a task to its sous, `l` levels, `/` filter, `q` quit.
On the pass: `1-9` pick an option, `i` type an answer, `o` open in Herdr, `s` let the sous decide,
`z` snooze 30 min, `n` next; on a plan `1-9` toggle an item, space toggles all, `⏎` approves the
checked ones, `e` returns it with a comment, `x` rejects it. On the inspector: `↑↓` job or
check, `←→` tenant, `r` run now, `p` pause / resume the job or the check, `P` the tenant, `a` ack
(stop paging), `⏎` open the run directory in Herdr. Its buttons do the same by mouse:
- `[‖ pause all]` (no key) stops every tenant and the chef;
- `[‖ pause <tenant> P]` stops one tenant;
- the selected row's `[↻ run now r] [‖ pause job p]` or `[‖ pause check p] [ack a]`.

A run you asked for shows until the bus takes it (its tick is 10 s): NEXT reads `◌ now`, or
`◌ after` when a run of the job is at work; the button reads `[◌ requested r]`; the log's top
line says when it starts. A paused job (or tenant, or all) refuses `r` with an error.

Anywhere: `F5` (or a click on `F5 reload`) asks, then rebuilds and
restarts kitchen through the plugin's reload action. **`F1` shows every key.**

Writing: a message, an answer, an assign and a plan comment open a box that word-wraps and grows
up to 8 rows (then scrolls). The thread ends in it; elsewhere it sits above the status line. `⏎`
sends, `Esc` cancels, the arrows, `Home`/`End` and `Ctrl+←→` move the cursor, `Ctrl+Z`/`Ctrl+Y`
undo and redo. `Alt+⏎` starts a new line in a message to an agent or the chef and in a plan
comment; an answer (typed into a Claude dialog, where Enter submits) and an assign stay one line,
so a new line there becomes a space. `Shift+⏎` and `Ctrl+J` do the same only where the terminal
reports them: through Herdr they arrive as a plain `⏎` and send. A paste lands whole, with the
same rule. The filter `/` stays a one-line input in the status line.

An image: `Ctrl+V` (or `Alt+V`, or a paste with no text) in a message to a running agent sends
`Alt+V` to its pane, and Claude Code attaches the clipboard's image to its own prompt as
`[Image #N]`; the box's bottom border counts them (`▣ 1 image in the agent's prompt`). `⏎` sends
the text after it, or the image alone. `Esc` keeps the text as a draft; the image stays in the
agent's prompt.

Mouse: click a tab, a row or a question to select it; double click acts like `⏎`; click
an answer option to answer, a plan item to check it, the thread's input box to write (as `i`);
the wheel scrolls (over a subtask list,
the list). A click never does anything a key could not, except opening a subtask's link. While a text
box is open (`i`, `a`, `A`, `/`) the board lets the mouse go, so the terminal selects and copies
text; clicks come back after `⏎` or `esc`. Otherwise hold Shift to select text, if your terminal
supports it.

**The agent thread.** Under the brigade, the selected agent's conversation: who wrote each turn
(`you`, `sous acme`, `chef`, `kitchen`; a turn typed in the agent's own pane shows as `you`), the
agent's answers and one line per tool call, newest at the bottom. A turn keeps its lines and its
markdown is drawn the way Claude Code draws it: `**bold**`, `` `code` `` in cook blue, headings,
`-` / `1.` items with a hanging indent, fenced blocks behind a guide bar and never reflowed; a
blank row opens where the speaker changes. Two or more tool calls in a row fold to one line
(`▸ 4 calls · PowerShell ×4 · last: …`): a click unfolds that run, `f` unfolds or folds them all.
Select the chef row to talk to the chef. `i` (or `m`) writes to the agent, `t` switches the panel
between hide / half / full, `PgUp` / `PgDn` scroll. A waiting agent's question and its options sit beside the thread; a cook
whose task has subtasks gets a `tasks` tab there (`s` switches). The
thread is read from the agent's Claude transcript; every prompt kitchen sends is logged with its
sender (`prompt` events) so the turns can be labeled.

**Tenant badges.** Each tenant gets a chip, a three-letter code on its own color, on its sous
row, on the pass and in history. The default code comes from the id (`acme` → `ACM`,
`bot-c` → `BTC`, `market` → `MRK`); override per tenant in `kitchen.toml`: `badge = "ACE"`,
`color = "#f2a65a"`.

**Tenant groups.** `group = "work"` in a `[[tenant]]` puts it in a group. The brigade tab's top
bar shows one segment per group (config order); a click, or `g` then `1`…`9`, hides or shows
that group's tenants in the brigade; `g0` shows them all. Only the brigade is
filtered: the pass, history, the inspector and the totals keep every tenant, and a hidden
tenant keeps working. The choice is kept in `.state/tui.toml`.

**What needs you.** A row whose agent waits on your answer (a question on the pass not handed
to the sous, or a blocked pane), or an inspector row with a check question on the pass, gets a
red bar on its left and a faint red background; its chef and tenant rows read a red `● N`.
Rows where nothing works or waits are dim. A folded tenant reads its summary in place of its
title (`● 1 · 1 waiting · 2 working · 1 done · 3 idle · ✕ 1 fail`; done means said done, not yet
accepted), its progress summed and its largest context. `n` / `N` jump to the next / previous
row that needs you, unfolding (or drilling) to it. **Focus** (`F`, `all │ needs you`) keeps only
those rows, their parents and every tenant (a calm one folded to its summary); with none, it
reads `nothing needs you`. **One level** works like folders: the first row is the level itself
(the chef on top, the tenant inside it, `▴`), `⏎` or a double click on it goes up, on a child
with children goes in; the table's header line reads the path (`orcha › acme`).

**Tenants in a strip.** `l` cycles `tree` → `one level` → `tenants` (also the top bar's
segments). In `tenants` the chef and every shown tenant sit in one line, a `│` between them,
each with a dot that rolls up its agents: red, something waits on you; amber, an agent works;
blue, a finish nobody has read; green `○`, a cook rests without acceptance; `✓`, every cook
accepted or none. Below it only the picked one's tree (the chef's: itself, its commis, its jobs).
`[` / `]` or a click picks; `n` / `N` pick the tenant they jump into. The table view only; the
cards draw it as the tree.

**Cards.** `v` switches the brigade between the table and cards (back since 2026-12-14 for a
trial), `c` the card style A (outline) / B (detailed) / C (state-colored); `card_style` in
`kitchen.toml` is the default style, a tenant's `about` the line under its card's title.

**Settings** (`,` on any tab): the strip's tenant style, short (`● MRK`) or full (the title on
the chip, `● Marketplace`: `title = "Marketplace"` in the `[[tenant]]`, default its id), and the
tenants' order in the brigade (`shift+↑↓` or `K` / `J` move one; tenants not in the order go
last). `⏎` saves to `.state/tui.toml`, `esc` cancels.

## Staffing plans (`plan` autonomy)

The sous writes a TOML plan (one `[[item]]` per cook: `task`, `name`, optional `title`, `model`,
`note`) and runs `kitchen plan submit --file plan.toml`. The plan lands on the pass; you approve
some or all items on the board (or `kitchen plan approve QID --items 1,3`). Approval writes one
`plan` assignment per item and tells the sous; `kitchen spawn` then accepts exactly those tasks.
When a cook of a `plan`-mode tenant closes, the bus asks the sous for the next plan.

## Commis

`kitchen install-skills --tenant T` (or `kitchen install-hooks --tenant T`) adds Claude Code
`SubagentStart`/`SubagentStop` hooks to the tenant's `.claude/settings.local.json`. A cook's
subagents then appear under it on the board with their tokens. `spawn --worktree` copies that
file into the new worktree, since git does not carry it.

## Scheduled jobs (inspector)

Each tenant's recurring work lives in its repo, `.kitchen/checks.toml` (or the tenant's
`checks = "path"`); the chef's in `kitchen.toml` as `[[job]]` tables (prompts only). The bus
runs them on its tick; see [`docs/examples/checks.toml`](docs/examples/checks.toml) and the
spec `docs/superpowers/specs/2026-11-23-kitchen-inspector-design.md`.

**Through the chef:** tell the chef what to run and when ("check X in nova every morning").
- A tenant's job goes to its sous as a task, and a cook edits that repo's `checks.toml`.
- A job of the chef's own goes into `kitchen.toml`.

- **Three kinds**, from the fields: `command` → a check (a script, no model); `command` +
  `skill`/`prompt` → a checkup (the script, then a cook reads its envelopes when something is
  not PASS, or always with `wake = "always"`); `skill`/`prompt` only → a routine (a cook).
- **Schedules:** `every 15m|2h|1d` or five-field cron in local time. A job missed while the
  laptop slept runs once on wake (`catch_up = false` skips it); a job still running is skipped.
- **Verdicts come from the script only:** envelopes (JSON lines with `check`, `verdict`
  `PASS|WARN|FAIL|UNKNOWN|N/A`, `message`, …) in `$KITCHEN_OUT/envs.jsonl`, or a stdout line
  `envelopes: <path>`, or stdout JSON lines. A non-zero exit, a timeout (the whole process tree
  is killed), no envelopes or a missing `expects` check is `UNKNOWN`, never OK.
- **Incident keys** (optional `keys`: strings naming what is wrong, e.g. the ids of open
  alerts; each at most 200 characters, at most 500 per envelope): an ack holds while the
  script reports only keys its incident has seen; a new key lifts the ack and starts a new
  incident (a new pass question; the inspector's log reads `↻ new after ack: …`). A key that
  leaves wakes nobody. Without `keys` an ack holds until the next PASS.
- **Windows:** `command = ["bash", …]` runs the first `bash` on PATH (Git bash), never WSL's
  `bash.exe` launcher in System32 or WindowsApps.
- **Ladder** per check: consecutive FAIL/UNKNOWN runs step through `notify`, `create_task` (a
  cook investigates), `run_runbook`, `escalate` (a question on the pass: hand it to the sous or
  ack it), `sous` (no question: the sous gets the checks and the assignment `fix-<job>`; the
  inspector reads `→ sous`, then `◐ in work` while a `fix-<job>` cook works, and that cook's
  `done` runs the check at once), `page_me` (every 10 minutes until ack). PASS recovers and
  closes the escalation. The default (no `ladder` in the job or `[defaults]`, since
  2026-12-06) is `{ 1 = "sous", 2 = "escalate", 3 = "page_me" }`: the sous first, the author on
  the second FAIL in a row; a tenant without a sous gets a notification instead. In the
  inspector `s` / `[→ sous]` hands a failing check (or a job's) to the sous at once, whatever
  the ladder (`kitchen jobs hand`); on a check row `r` / `[↻ run job]` runs its job.
  A WARN is triaged:
  - who decides: the checkup's cook (its brief lists the WARN checks), else the sous (the bus
    prompts it); nobody within an hour, the human on the pass;
  - `ok`: this run counts as PASS, for this run only;
  - `fail`: the ladder starts as for a FAIL.

  The inspector shows who decides, the decision and why; `o` / `x` decide from the board. `accept = { "check" = "UNKNOWN" }` marks a verdict the author expects daily.
  - `create_task`, `run_runbook`, `escalate` and `sous` fire once per job run, however many checks
    failed. One bad run with five failing checks gets one cook, whose brief lists all five, and
    one pass question that lists them; ack or hand-off covers every check on it.
  - No second cook is hired while the job's cook is queued or at work. No second question is
    opened while the job's escalation is open: a check failing later joins it.
  - **Verification run:** when the job's fix cook (`create_task`, or a checkup's cook on a bad
    run) ends with `kitchen done --status done`, the bus runs the job's command at once, not
    at the next scheduled time. Its results count like any run's and it shows as
    `verify run` in the inspector's log. PASS recovers as usual (streak reset, "recovered",
    the escalation closed). Still FAIL/UNKNOWN: no new cook in this streak, and a pass
    question "fix did not hold" with the bad envelopes (hand it to the sous, or ack) replaces
    the job's open escalation. A verification run never wakes a checkup's cook.
    `kitchen jobs verify` asks for one by hand.
- **Scheduled cooks** are hired by the bus under the tenant's sous, need no assignment, skip
  the retro, keep `max_cooks` and the budget (no slot → queued; a day queued → FAIL). They
  never take the tenant's last free slot, which is the sous's, unless `max_cooks = 1`. Each is
  named after its job, and its task title says the kind: `scheduled checkup`. A done one stays
  open, its summary readable, until the next run
  of its job hires a cook: then kitchen closes it, so a job keeps one tab.
- **Prod:** `prod = "read"` is standing read-only production access for that job
  (`KITCHEN_PROD=read` for the script, a line in the cook's brief); writes still ask.
- **Output** stays in the tenant repo, `.kitchen/runs/<job>/<run>/` (gitignore it; pruned after
  14 days); the ledger keeps verdicts and one-line messages.

## Cook names and steps

A cook is named `<task number> <short>`: `ACME-3609 crowdsec-bans`, `MRK-525
aftership-replacement`. The number is the tracker's (`--ref`), else kitchen's task id; the
short is 2–4 words (`--short`, lowercased, joined with `-`). A scheduled cook is `<job> <kind>`
(`sentry-sweep checkup`). The name follows the task: a cook handed the next one (`--to`) takes
its name. The board shows the number in the row's state color; `--to`, `rename --cook` and the
filter take a number alone.

**Steps** are a cook's plan for its task and a checklist of what must not be skipped. Templates
live in `kitchen.toml`; kitchen ships none, so a home without them works as before:

```toml
[defaults.step_templates.bugfix]
when  = "a bug in code that ships to prod"
steps = [
  "red test", { title = "fix", split = true }, "green test",
  { title = "deploy", required = true },
  { title = "check the deploy", required = true },
  { title = "Sentry and alerts", required = true },
  { title = "log hours", required = true },
  { title = "close the task", required = true },
]

[[tenant]]
id = "acme"
[tenant.step_templates.bugfix]     # replaces the default of the same name for acme
when = "..."
steps = ["..."]
```

- A step is a string (optional) or `{ title, required, split }`. `none` is built in: no steps.
- `split = true` marks the work itself ("fix", "make the changes"): the cook cannot start or
  finish it, only split it into its own concrete steps (`kitchen steps split N "a" "b" …`, at
  least two). They take its place under its title (required when it was), and the progress
  counts them. A step added right after one of them joins the group.
- A tenant sees the defaults and its own; its own win by name. `kitchen status` lists them.
- The sous picks one at hire (`spawn --steps`, required once the tenant has templates); a
  job's `steps = "<template>"` in `checks.toml` is the default for its `fix-<job>` cook.
- The cook marks steps (`kitchen steps start|done N`), adds its own big ones (never
  required), skips a required one with `--why`, or switches the template with `--why`.
- `kitchen done --status done` waits until every required step is done or skipped.
- The board's `PROGRESS` column shows `▰▰▰▱▱▱ 5/7 ·1 skip`: tracker subtasks when the
  subtasks script returns some, else the steps; the `steps` tab beside the cook's thread lists
  them with the reasons.

## Subtasks

When a cook's task is an umbrella with child tasks in the tracker (several levels deep), the
board shows its progress: the `PROGRESS` column on the brigade (`▰▰▰▱▱▱ 7/12`) and a `tasks` tab
beside the cook's thread with one flat list.
- **The list:** each subtask's state box (`[x]` done, `[~]` in progress, `[?]` review,
  `[!]` blocked, `[ ]` open), id, its parents dimmed, status, time spent and close date.
- **Order:** open items first, closed ones below.
- **Mouse:** the wheel scrolls the list; a click opens a subtask's `http(s)` link in the
  browser.

Kitchen does not talk to trackers. The tenant gives it a script (`subtasks_cmd`, run in the
tenant root). The bus runs it for every open cook with a tracker task id, once when the cook
appears and then every `subtasks_every`.
- **Env:** `KITCHEN_TENANT` and `KITCHEN_TASK` (the task's tracker number, `--ref`, when it has
  one, else the cook's task id). The script reads its
  tracker credentials itself, as the tenant's skills do.
- **Limits:** 60 s and 1 MB of stdout.
- **Output:** one JSON object with every descendant of the task, at any depth, in tracker
  order:

```json
{"source": "youtrack",
 "items": [
   {"id": "HRB-707", "parent": "HRB-705", "title": "Semantic core", "state": "done",
    "spent_min": 340, "closed": "2026-11-19", "url": "https://yt.example/issue/HRB-707"},
   {"id": "HRB-731", "parent": "HRB-707", "title": "City clusters", "state": "in_progress"}
 ]}
```

- **Item fields:**
  - `parent` is the immediate parent's id (the task itself for a first-level child);
  - `state` is one of `done`, `in_progress`, `review`, `blocked`, `open`;
  - `spent_min`, `closed`, `url` and `source` are optional;
  - `{"items": []}` means no subtasks.
- **Errors:** a non-zero exit, a timeout, invalid JSON, an unknown state, a duplicate id or
  the task itself as an item each fail the run. The board keeps the last good list and shows
  the error in amber. Nothing goes to the pass.
- **Isolation:** the lists live in the ledger (`subtask_lists`, `subtasks`) and on the board
  only; no agent reads them.
- **Housekeeping:**
  - A list stays after its cook closes. It is dropped once it is not polled and was last
    tried more than 30 days ago.
  - Each run's stdout and stderr go to `.state/subtasks/<n>/`, which is deleted after
    parsing and cleared when the bus starts.
- **Windows:** `bash` is Git bash from PATH. With none on PATH the run fails with "bash not
  found on PATH (Git bash)" instead of starting WSL. `jq` there ends lines with CRLF, so strip
  `\r` before using its output in URLs.
- **Example:** acme's YouTrack script is `scripts/kitchen-subtasks.sh` in
  `acme-docs`. It walks `Subtask` links, makes GET requests only, and uses the token
  from that repo's `.env`.

A skeleton to start from: `templates/kitchen-subtasks.example.sh`.

## A day in the kitchen

```sh
kitchen install-skills --tenant example-tenant   # once: copies kitchen-sous/cook/chef skills
kitchen install-skills                           # the same for every tenant (after an upgrade)
kitchen ensure                                   # orcha workspace + bus (runs at Herdr startup)
kitchen start-chef                               # chef tab in orcha: "start the sous for X, take Y"
kitchen start-sous --tenant example-tenant       # tab sous@example-tenant in the tenant workspace
kitchen assign --tenant example-tenant --task EX-42
#   → the sous fetches EX-42, writes a brief, runs `kitchen spawn ...`; a cook tab appears
kitchen status                                   # brigade + the pass
kitchen answer 7 --option 2                      # or: --text "use the staging DB"
kitchen open 7                                   # jump to the asking pane in Herdr
```

A cook finishes with `kitchen done`. If its context grew past the retro threshold, `done` refuses
until the cook records a retro (`kitchen retro --file`).

## Commands

| Command | Who | What |
|---|---|---|
| `kitchen bus` | Herdr (bus tab) | Event loop: files questions, notifies, labels, cost and token sampling. One per session. |
| `kitchen ensure [--after-maintenance] [--wait SECS]` | startup hook / reload | Creates `orcha`, the bus tab and the board tab if missing. Refused while a reload runs, unless `--after-maintenance` (which also lifts the marker); `--wait` returns only once the bus beats. |
| `kitchen shutdown [--maintenance]` | you / chef / reload | Closes the bus and board panes kitchen recorded (never a split neighbour, never an agent) and waits for the bus to exit. `--maintenance` leaves a marker (15 min) that keeps `ensure` and `open-board` from restarting the old exe. |
| `kitchen tui` / `kitchen open-board` | board tab / action | The board; focus it (opening it if needed). |
| `kitchen start-chef` | you / action | The chef, like a Herdr agent: running → left alone; asleep → its session resumed in its pane; pane gone → a new tab continues the last chef session; never started → a fresh chef. On the board, writing on the top row does the same with your message. |
| `kitchen start-sous [--tenant T]` | you / chef / action | Opens the sous tab (`sous@T`); without `--tenant`, uses the current workspace. Every tenant agent's tab is `<name>@<tenant>` (cooks: `ACME-3609 crowdsec-bans@T`); `kitchen ensure` renames older tabs of live agents. |
| `kitchen install-skills [--tenant T]` | you | Copies the generic skills (without `--tenant`: into every tenant, one line each); never overwrites files it does not manage. |
| `kitchen assign --tenant T --task ID [--note "..."]` | you / chef | Unlocks a task for a `command`-mode sous and tells it; `--note` describes a task that has no tracker id. Refused from a sous or cook pane. |
| `kitchen decline --task ID --why "..."` | sous | Turns down an assignment (not this tenant's work, nothing to do): it is removed. A check's `fix-<job>` reaches you on the pass as the sous's report on the job's handed check (ack / run now); any other task reaches the chef. |
| `kitchen propose --task ID [--title "..."] --why "..."` | sous | For a task you gave the sous in chat that is more than a few minutes of work: a question on the pass, "hire a cook" (kitchen assigns it as you), "do it yourself", "not needed", or your own words. |
| `kitchen assign [--tenant T] --task ID --session S --short "…" [--ref NUM] [--note "..."]` | you / chef | Hands over an existing Claude session as cook `<NUM or ID> <short>`: the tenant comes from the session's directory (its root or a git worktree of it), and a session still open in a Herdr pane is refused. The sous hires it with `spawn --resume`. Close the old thread first. |
| `kitchen autonomy --tenant T command\|plan\|auto` | you | Switches autonomy at runtime (logged; overrides `kitchen.toml`). |
| `kitchen plan submit --file F` | sous | Files a staffing plan on the pass (`plan` mode). |
| `kitchen plan approve QID [--items 1,3]` / `reject` / `return --comment` / `deliver` | you | Decides a plan; `deliver` re-sends a decision that did not reach the sous. |
| `kitchen delegate QID` | you | Let the sous decide a dialog question. |
| `kitchen snooze QID [--minutes 30]` | you | Hides a question; it notifies again afterwards. |
| `kitchen message AGENT --text T` / `nudge-retro AGENT` / `stop AGENT` | you | Prompt an agent (an asleep one is resumed first); ask a cook for its retro; stop a cook (closes its tab, cancels its task). |
| `kitchen wake AGENT` | you | Resume an asleep agent (its pane is there, Claude is not) with its own session. |
| `kitchen install-hooks --tenant T` | you | Installs the commis hooks into the tenant repo. |
| `kitchen spawn --tenant T --task ID --title "…" --short "…" [--ref NUM] --steps TPL\|none --prompt-file F …` | sous | Hires a cook named `<NUM or ID> <short>` (see "Cook names and steps"): gates, brief, tab, launch. `--steps` is required when the tenant has templates (a `fix-<job>` takes the job's `steps`). Exit 4 when a gate refuses. |
| `kitchen spawn --tenant T --task ID --title "…" --to C --short "…" [--ref NUM] [--steps TPL] --prompt-file F` | sous | Hands the task to live cook `C` (its full name or its number) of the tenant instead of hiring; the cook takes the new task's name and its tab is renamed: same gates (a done cook needs a free slot, a busy one keeps its own). A done cook gets `Read <brief> …` at once; a busy one gets it from the bus right after its `kitchen done`, once its pane is idle. Refused for a scheduled cook, a cook at the retro context threshold, or one with a task already queued. The brief opens with "You are the same cook, now named …". |
| `kitchen rename [--ref NUM] --short "…" [--cook C]` | cook / sous / you / chef | A cook renames itself `<NUM or task> <short>` (its tab too). With `--cook` (a name or a number) the sous renames one of its cooks, you or the chef any cook. Without `--ref` the task keeps its number. |
| `kitchen steps [show\|add T [--after N]\|start N\|done N\|skip N --why "…"\|template TPL --why "…"\|split N "a" "b" …]` | cook | The task's steps: the list, the cook's own step, marks, a required step skipped, another template (`none`: no steps), a split step broken into the cook's own. |
| `kitchen spawn --tenant T --task ID --title "…" --resume [--prompt-file F]` | sous | Hires the thread handed over with `assign --session`: a new tab in the session's directory runs `claude --resume S 'Read <brief> …'`: the thread keeps its history and its next turn is the cook preamble (and `F`). Any autonomy mode; tokens count from the adoption. |
| `kitchen answer QID --option N \| --text T` | you / sous | Answers a question. Exit 2 if the agent did not resume. A multi-select question (`☑` on the pass) takes `--option N --option M` and a `--text` with them: kitchen checks them in the dialog, then presses Submit. |
| `kitchen open QID` | you | Focuses the asking pane. |
| `kitchen done [--status done\|failed\|canceled]` | cook | Finishes the task. Exit 5 while a required step is open (`done` only), exit 3 when a retro is required. |
| `kitchen retro --file F \| --template` | cook | Records or prints a retro (the cook follows the tenant's retro skill, else `kitchen-retro`). |
| `kitchen status` | anyone | Brigade per tenant and the pass. |
| `kitchen wt add REPO [--suffix S] [--base B]` | cook | A worktree of one of the tenant's repos for its task, recorded as its own; prints the path. |
| `kitchen wt list [--tenant T] [--fetch]` | sous / you / chef | Every worktree of the tenants' repos: state (`merged`, `unmerged`, `dirty`, `in-use`, `busy`, `unknown`, `missing`), owner, `misplaced`, age, leftovers. A sous sees its own tenant. |
| `kitchen wt gc [--tenant T] [--apply]` | sous / you / chef | Fetch and classify; `--apply` removes owned merged worktrees and empty leftovers (see "Worktrees"). |
| `kitchen wt rm PATH [--branch]` | you / chef | Remove one worktree (refused when dirty, busy or in use); `--branch` also drops its branch when its HEAD is on a remote ref. |
| `kitchen jobs list [--tenant T]` | anyone | Scheduled jobs: last verdict, next run, failing checks, job-file errors. A tenant agent sees its own tenant. |
| `kitchen jobs run T/JOB` | you / chef | Run on the bus's next tick (within 10 s), or after the run at work. Refused while the job, its tenant or all checks are paused. |
| `kitchen jobs verify JOB` (sous) / `T/JOB` (you / chef) | sous / you / chef | A verification run of the job on the bus's next tick (a sous: only its own tenant's jobs). Its result reaches the pass as for a fix cook; never a schedule change, a pause or an ack. |
| `kitchen jobs pause` / `resume` `--all` \| `T` \| `T/JOB` \| `T/JOB/CHECK` | you / chef | Pause or resume, each level its own switch. All, a tenant or a job: nothing runs (cooks at work finish, open escalations stay). A check: its job still runs it, and its result is recorded but climbs nothing; on resume its streak goes on. |
| `kitchen jobs ack T/JOB/CHECK` (or `T/CHECK`) | you / chef | Stop paging a failing check; it is still watched and recovers as usual. |
| `kitchen jobs hand T/JOB` (or `T/JOB/CHECK`) | you / chef | Hand the job's failing checks (or one) to the tenant's sous now, as the ladder's `sous` step: the `fix-JOB` assignment and a prompt; its fix cook's `done` runs the check. Refused when nothing there fails, it is acked or already with the sous, or the tenant has no sous. |
| `kitchen jobs triage JOB/CHECK ok\|fail --why "..."` (sous, the job's cook) / `T/JOB/CHECK` (you / chef) | sous / cook / you / chef | Decide a WARN: `ok` (this run counts as PASS) or `fail` (the ladder starts). The bus applies it on its next tick. |
| `kitchen jobs report JOB/CHECK --note "..." [--fix "..."]` | sous | Bring the finding on an escalated check back: shown in the inspector; while the check is bad, a pass question with ack / assign `fix-JOB` options that kitchen carries out. |
| `kitchen jobs validate --tenant T` | anyone | Parse the tenant's job file (`chef`: the jobs in `kitchen.toml`) and print each job's next five runs. |

## Notes

- **Isolation:**
  - Every ledger row carries its tenant, and cooks start inside their tenant root.
  - The chef sees tenants only through `kitchen status`.
  - Keep tenant-specific facts out of your global `~/.claude` memory, or they leak into every
    tenant's sessions.
- **Windows:** manifest entries go through `scripts/run-kitchen.ps1`, because Herdr cannot spawn
  relative commands there.
- Agents run with your permissions. Kitchen does not sandbox them.
- **Restarts:** closing the board or the bus loses nothing; the ledger holds the state. Herdr
  restores panes with the same ids and resumes their Claude sessions. An agent whose pane came
  back without Claude shows as `◌ asleep`; writing to it (or `kitchen wake`) resumes its own
  session in its own pane. `kitchen ensure` starts the bus and the board, never agents.

## Development

```sh
cargo test                                        # unit tests (FakeHerdr, in-memory ledger)
herdr --session kitchen-lab server                # isolated Herdr session for live tests
HERDR_SESSION=kitchen-lab cargo test --test lab -- --ignored --test-threads=1
```

**Rebuild and restart** (a local checkout): `scripts/reload.ps1` (Windows) or
`scripts/reload.sh`, also the plugin action "Kitchen: rebuild & restart".
- It builds the release into `target/reload` while the kitchen keeps working; a failed build
  changes nothing.
- Then `kitchen shutdown --maintenance`, a swap of `target/release/kitchen(.exe)` (the old one
  is kept as `.old`), `kitchen ensure --after-maintenance --wait 60`, and `kitchen
  install-skills` (every tenant gets the skills of the new exe; a session that already read a skill keeps that copy until it reads it again).
- The chef, the sous and the cooks keep their panes and sessions. Scheduled checks cut short by
  the restart end `UNKNOWN` ("maintenance") without reactions and run again when next due.
- There is no rollback after the swap: the new exe may migrate the ledger.
- Herdr has no menu for plugin actions. Run it from the board (`F5`), or bind a key in Herdr's
  `config.toml`:

  ```toml
  [[keys.command]]
  key = "prefix+shift+k"
  type = "plugin_action"
  command = "herdr-kitchen.reload-windows"   # reload-unix on Linux/macOS
  description = "kitchen: rebuild & restart"
  ```

  You can also run `herdr plugin action invoke reload-windows --plugin herdr-kitchen`.
- Each reload build is numbered: the version gets a fourth part (`0.2.0.17`, from
  `target/build-number`), shown in the board's footer and `kitchen --version`. A plain
  `cargo build` has none. Both lead with the ledger schema the exe migrates to, the build
  staying the last number: `kitchen ledger v17 · 0.2.0.17`; an exe with a higher schema
  migrates the live ledger on its first command, after which an older exe refuses it.
- Every step prints `step <name>: ok|failed (<code>)` and lands in `target/reload.log`; the
  action shows the result as a Herdr notification.
- The first reload from an exe without `shutdown` closes the single pane of the `bus` and
  `kitchen` tabs of `orcha`. It refuses a split tab or a pane running an agent session. On
  Linux/macOS, close those tabs by hand once; the reload continues once the bus lock is free.

Lab tests refuse to run unless the resolved socket belongs to the `kitchen-lab` session. For
manual experiments also point `KITCHEN_HOME` at a throwaway home: the lab socket alone does not
isolate the ledger, and a lab bus on your real home would close every live agent it cannot see.

Releases: pushing a tag `v<version>` (matching `Cargo.toml`) runs `.github/workflows/release.yml`,
which publishes Windows x64, Linux x64 and macOS arm64 binaries with SHA-256 files.
`scripts/fetch-or-build.*` (the plugin's build step) downloads the one for the installed version
and falls back to `cargo build --release` on any miss.
