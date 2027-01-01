# Cooks

How cooks are named, what they track while they work, and how a sous gets to hire them.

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
- **Example:** a YouTrack script walks `Subtask` links, makes GET requests only, and reads its
  token from the tenant repo's `.env`.

A skeleton to start from: `templates/kitchen-subtasks.example.sh`.

## Commis

`kitchen install-skills --tenant T` (or `kitchen install-hooks --tenant T`) adds Claude Code
`SubagentStart`/`SubagentStop` hooks to the tenant's `.claude/settings.local.json`. A cook's
subagents then appear under it on the board with their tokens. `spawn --worktree` copies that
file into the new worktree, since git does not carry it.

## Questions in plain text

The same commands add a `Stop` hook (`kitchen hook stop`). When the chef, a sous or a cook that runs
Claude Code ends its turn with a question in plain text, the hook sends it back once to ask with
`AskUserQuestion`: only that reaches the pass. A question is a sentence with `?` in the last two
blocks of the final message; quotes, code and links do not count, nor does an offer ("tell me and
I will …"). Left alone: a turn that already asked or wrote through `AskUserQuestion`,
`kitchen ask`, `notice`, `propose`, `message` or `SendMessage`, a turn opened by another
agent's message, a Claude session that is not kitchen's (another one in the chef's home too).
The chef's hook comes with `kitchen start-chef` (a new tab) or `kitchen install-skills` without
`--tenant`. Agents other than Claude Code have no such hook.

## A cook's context

- **Warnings:** kitchen writes to a cook with an open task when its context passes each size in
  `ctx_warn_k` (300k and 350k tokens), once each: finish the step, write the state down, hand the
  rest over with `kitchen message sous --text "…"`. After a compact the thresholds count anew. A
  task handed to a cook that is already over one is warned at its start.
- **A smaller start:** the sous may hire a cook with a leaner profile (see
  [cook profiles](configuration.md#cook-profiles)).
- **Retro:** `kitchen done` asks for one when the context peaked over `retro_ctx_threshold_k` (300k)
  since the task began. The peak of an earlier task with its retro written does not count; one
  that still owes its retro does.

## A cook whose session was restarted

A restart of a Claude Code session (Herdr came back, kitchen woke the cook, you resumed it) kills the
commands it ran in the background. Claude Code notes that in the conversation but starts no turn, so
the cook would wait for a result that never comes.

- **What kitchen does:** the bus sees the note in the transcript, whoever restarted the session, and
  writes to the cook within about 10 seconds: look at what the command left, start again what is still
  needed, go on.
- **Who is told:** a cook at rest with an open task that lost a command and has not gone on since; once
  per restart. One in a dialog is told after it.
- **Not for Codex:** its sessions carry no such note. There the sous hears after an hour of rest.

## Staffing plans (`plan` autonomy)

The sous writes a TOML plan (one `[[item]]` per cook: `task`, `name`, optional `title`, `model`,
`note`) and runs `kitchen plan submit --file plan.toml`. The plan lands on the pass; you approve
some or all items on the board (or `kitchen plan approve QID --items 1,3`). Approval writes one
`plan` assignment per item and tells the sous; `kitchen spawn` then accepts exactly those tasks.
When a cook of a `plan`-mode tenant closes, the bus asks the sous for the next plan.
