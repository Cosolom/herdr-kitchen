# Setting up kitchen: instructions for a coding agent

You are a coding agent (Claude Code, Codex or another) on the user's machine. The user gave you
this repository and asked you to set kitchen up. Walk them through the questions below, write
the files, install, check, and end with a short guide. Read `README.md`,
`docs/GETTING-STARTED.md` and `docs/configuration.md` once before you start, so you can answer
questions on the way.

Kitchen is a Herdr plugin: a **chef** (one orchestrator), one **sous** per project ("tenant")
that hires **cooks** (one Claude Code session per task), and **the pass**, one queue of every
question an agent waits on. **This guide sets up Claude Code agents**: the user needs Claude Code
even if you are another agent. Codex agents work too but are new and set by hand afterwards
(`docs/configuration.md`, "Agents"); say so if the user asks for them.

## How to ask

- **In the user's language:** the language they wrote to you in. Every question, option and
  explanation in it; files, commands and paths as they are.
- **One topic at a time.** Each question names its recommended answer first, marked
  "(recommended)": that is the default below.
- **Your structured-question tool** if you have one (Claude Code: `AskUserQuestion`).
  Otherwise ask in chat as a short numbered list and say "reply with a number, or your own
  answer".
- **"Defaults for the rest"** at any point: take the recommended answer for every question
  left, list what you took, and go on.
- **Never write or run anything that changes the machine before step 8**, and there show it
  first. What touches Herdr gets its own yes.
- Explain a term the first time it comes up, in one line (tenant, sous, cook, the pass,
  autonomy, budget).

## 0. Check the machine

Run these and report what is missing in one list. Stop until it is fixed (give the fix).

| Check | Command | Needed |
|---|---|---|
| OS and CPU | `uname -sm` | Linux `x86_64` and Windows get a prebuilt binary; others build with Rust (`cargo`) |
| Herdr | `herdr --version` | 0.9.4 or newer; install: <https://herdr.dev> |
| Herdr's Claude integration | `herdr integration status` | `claude: installed` (else `herdr integration install claude`) |
| Claude Code | `claude --version`, `claude auth status` | on `PATH` and logged in |
| git | `git --version` | any |
| Clipboard (Linux only; optional) | `command -v wl-paste xclip` | one of them, for images pasted into the board (Wayland: `wl-clipboard`, X11: `xclip`); not a blocker |
| jq | `jq --version` | for the cost status line (step 8) |

Also look at the environment: if `KITCHEN_HOME` or `KITCHEN_STATE_DIR` is set, say so and ask
whether to keep it (it overrides the home chosen below).

## 1. Kitchen home

A private folder that holds the config, the chef's portfolio and the runtime state (ledger).

- Ask where. Recommended: `$HOME/kitchen-home`.
- Every path you write into a file is **absolute and keeps its case** (TOML does not expand
  `~`; Linux paths are case-sensitive).

## 2. Language of the pass

What the user reads from kitchen and its agents: `ru` or `en`. Recommended: the user's
language if it is one of them, else `en`.

## 3. Models

Two commands, written as `agent_cmd` (chef and sous) and `cook_cmd` (cooks).

- Chef and sous, recommended: the strongest Claude model the user's account has, effort
  `medium`.
- Cooks, recommended: the next tier, effort `medium`.
- Name the model ids you know; the user may type others. Check each id before writing it:
  `claude --model <id> -p "reply ok"` must answer.

## 4. Autonomy

How freely a sous hires cooks. Explain each in one line:

- `command` (recommended): only for tasks the human gave it;
- `plan`: it proposes a staffing plan, the human approves on the pass;
- `auto`: it hires on its own within the limits.

## 5. Tenants (a loop)

Ask "add a project?" until the user says no (at least one). For each:

| Field | Ask | Default |
|---|---|---|
| `root` | the project folder (absolute; must exist; a git repo or a plain folder) | — |
| `id` | a short id (not `chef` or `orcha`: reserved) | the folder name, lower case |
| `workspace` | the Herdr workspace label | the id; unique, never `orcha` |
| `priority` | lower = earlier on the pass | the next number (1, 2, …) |
| `max_cooks` | cooks at once | `2` |
| `daily_budget_usd` | stops new hires once today's cost reaches it | `50` |
| `group` | a group to hide together on the board | none |
| `tracker_skill` | the tracker the sous uses: none / YouTrack / ClickUp / another skill name | none |
| `task_prefix` | the tracker's prefix (`ACME` → `assign 123` means `ACME-123`) | none |
| `repos` | other git repos with this project's code, for cooks' worktrees (`/*` = every repo in a folder) | none |
| `language` | only if it differs from step 2 | none |

- **Write `max_cooks` and `daily_budget_usd` always**, even at the default (the code's own
  default for `max_cooks` is 3).
- **A tracker skill** only if it is installed for Claude (look in `~/.claude/skills/` and the
  project's `.claude/skills/`). If not, say tasks will be given as text and leave it out.
- **Budgets rest on the cost Herdr shows for a pane.** Without the status line of step 8 that
  cost is never reported and a budget never stops a hire. Say so here.
- **Existing checks:** if `<root>/.kitchen/checks.toml` exists, list its jobs: the bus runs
  them on their schedules once kitchen starts.

## 6. Step templates

Checklists a sous picks when it hires a cook (`kitchen steps`; required steps gate `kitchen
done`). Ask: use the shipped set (recommended) or none. The shipped set: `bugfix`, `feature`,
`config`, `research`, `umbrella`, in `templates/step-templates.en.toml` and
`templates/step-templates.ru.toml`; take the file of the step-2 language.

## 7. Checks (the inspector)

Scheduled checks per tenant (a script, a script then a cook, or a cook). Recommended: skip for
now. If the user wants one, show `docs/examples/checks.toml` and say a tenant's file is
`<root>/.kitchen/checks.toml` (or ask the chef later: "check X in <tenant> every morning").

## 8. Write and install

First show every file in full and every command, then ask once ("write these?"). Then, apart,
ask for the plugin install (it touches Herdr).

1. **`<home>/kitchen.toml`:** `templates/kitchen.example.toml` filled in: the `[defaults]` from
   steps 2–4 (replace `<chef-model>`, `<cook-model>`), the example tenants replaced by the
   step-5 tenants (keep the commented fields as help), then the chosen step-template file
   appended as is.
2. **`<home>/portfolio.md`:** a copy of `templates/portfolio.md`.
3. **`<home>/.gitignore`:** `.state/`.
4. **The plugin config:** `<dir>/config.toml` with `home = "<home>"`, where `<dir>` is what
   `herdr plugin config-dir herdr-kitchen` prints.
5. **The cost status line** (if the user has none in `~/.claude/settings.json`): copy
   `templates/statusline-cost.sh` to `~/.claude/statusline-kitchen.sh`, `chmod +x`, and set
   `"statusLine": {"type": "command", "command": "<that path>"}` in `~/.claude/settings.json`
   (merge, keep the rest). If they have one, offer to add its `herdr pane report-metadata` line
   to theirs instead.
6. **The plugin** (its own yes: the plugin is registered for every Herdr session of the user,
   and its startup hook runs `kitchen ensure` whenever a Herdr server starts):
   - from GitHub: `herdr plugin install --yes --ref v0.3.0 <owner>/herdr-kitchen`;
   - or from this checkout: `sh scripts/fetch-or-build.sh` (Windows:
     `powershell -File scripts/fetch-or-build.ps1`), then `herdr plugin link <this checkout>`.

   Kitchen's commands call `herdr`, so it must be on `PATH` for them.
   Find the plugin's folder (the checkout, or where `herdr plugin list` says it was
   installed). From here on run kitchen by its absolute path,
   `<plugin folder>/target/release/kitchen`, and check `kitchen --version` says `0.3.0`.
7. **The state dir:** `kitchen state-dir` must print `<home>/.state`. If it does not, stop: the
   environment points elsewhere (step 0).
8. **Per tenant:** `kitchen install-skills --tenant <id>`. It writes four skills to
   `<root>/.claude/skills/kitchen-*` and kitchen's subagent hooks (the binary's absolute path)
   into `<root>/.claude/settings.local.json`; check that file is valid JSON first, if it
   exists. Then, in a git repo, add `.claude/skills/kitchen-*` and
   `.claude/settings.local.json` to the file `git -C <root> rev-parse --git-path
   info/exclude` names (relative to `<root>`; a plain folder: skip).
9. **`kitchen` on `PATH`** (ask): a symlink `~/.local/bin/kitchen` → the plugin's binary
   (Windows: add the folder to the user `Path`).

## 9. Check

1. `kitchen status`: the tenants, their limits and the templates are as answered; the
   autonomy shown is the chosen one.
2. With the user's yes, and Herdr running: `kitchen ensure --wait 60`. It returns once the
   bus beats. The workspace `orcha` has the `bus` and `kitchen` (the board) tabs.
3. After the first agent has worked a minute: `herdr pane list` shows a `cost` token on its
   pane. If not, say budgets do not apply until the status line reports it.

## 10. Hand over

A short summary in the user's language, from `docs/GETTING-STARTED.md`:

- the roles and the pass, in two lines;
- what was set up: the home, the tenants with their limits, the autonomy, the models;
- how to start: open Herdr, go to `orcha`, open the chef (`kitchen start-chef`, or the
  plugin action "Kitchen: start chef") and tell it what to do; or start a tenant's sous
  ("Kitchen: start sous here" in its workspace);
- the board's tabs and the five keys that matter most;
- what "done" and "accepted" mean for a cook;
- where the config is and how to add a tenant later (edit `kitchen.toml`, then
  `kitchen install-skills --tenant <id>`, reopen the board);
- a first question on the pass may be Claude's folder-trust prompt: `kitchen open <qid>`
  takes the user to that pane to answer it;
- where to read more: `docs/GETTING-STARTED.md`, then the pages listed in `README.md`.

## Run again

When `<home>/kitchen.toml` exists, read it and ask what to change: add a tenant, change an
answer. Show the diff before writing, never overwrite silently. Afterwards:

- `kitchen status` shows the effective autonomy: a `kitchen autonomy` set earlier overrides the
  file; offer `kitchen autonomy --tenant <id> <mode>` if they differ;
- a board already open shows a new tenant only once reopened (`kitchen open-board` after
  closing its tab).
