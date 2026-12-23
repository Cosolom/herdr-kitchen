# Setting up kitchen: instructions for a coding agent

You are a coding agent (Claude Code, Codex or another) on the user's machine. The user gave you
this repository and asked you to set kitchen up. Walk them through the questions below, write
the files, install, check, and end with a short guide. Read `README.md`,
`docs/GETTING-STARTED.md` and `docs/configuration.md` once before you start, so you can answer
questions on the way.

Kitchen is a Herdr plugin: a **chef** (one orchestrator), one **sous** per project ("tenant")
that hires **cooks** (one agent session per task), and **the pass**, one queue of every question
an agent waits on. Its agents run on **Claude Code**, on **Codex**, or on both (the chef and the
sous on one, the cooks on the other). Which one is the user's choice (step 3), not yours: you may
be another agent than the ones kitchen will run.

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

First ask which agent kitchen runs: **Claude Code**, **Codex**, or **both** (then: which one for
the chef and the sous, which for the cooks). Recommended: the one the user works in; Claude Code
if they have both, as Codex support is new. Below, "Claude" and "Codex" rows count only for an
agent they chose.

Run these and report what is missing in one list. Stop until it is fixed (give the fix).

| Check | Command | Needed |
|---|---|---|
| OS and CPU | `uname -sm` | Linux `x86_64` and Windows get a prebuilt binary; others build with Rust (`cargo`) |
| Herdr | `herdr --version` | 0.9.4 or newer; install: <https://herdr.dev> |
| Herdr's Claude integration | `herdr integration status` | `claude: installed` (else `herdr integration install claude`) |
| Claude Code | `claude --version`, `claude auth status` | on `PATH` and logged in |
| Herdr's Codex integration | `herdr integration status` | `codex: current` (else `herdr integration install codex`; it adds a hook to `~/.codex`, so ask) |
| Codex | `codex --version`, `codex login status` | on `PATH` and logged in |
| Rust, for Codex | `cargo --version` | v0.3.0, the last release, cannot run Codex: kitchen is built from this checkout (<https://rustup.rs>). Not needed once a newer release exists |
| git | `git --version` | any |
| Clipboard (Linux only; optional) | `command -v wl-paste xclip` | one of them, for images pasted into the board (Wayland: `wl-clipboard`, X11: `xclip`); not a blocker |
| jq (Claude) | `jq --version` | for the cost status line (step 8) |

Codex on Windows: have the user run `codex` once outside kitchen and let it finish its sandbox
setup (it asks for elevation once).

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

One for the chef and the sous, one for the cooks.

- Chef and sous, recommended: the strongest model the user's account has, effort `medium`.
- Cooks, recommended: the next tier, effort `medium`.
- Name the model ids you know; the user may type others. Check each id before writing it (it
  spends a little of the user's quota): `claude --model <id> -p "reply ok"`, or
  `codex exec --skip-git-repo-check -m <id> "reply ok"`, must answer.

How they are written in step 8, by the agent from step 0:

**Claude Code for all:** `agent_cmd` and `cook_cmd`, as in the template.

**Codex for all.** No `agent_cmd` and no `cook_cmd`: they would start Claude.

<!-- setup: codex -->
```toml
[defaults]
agent = "codex"
model = "<chef-model>"
effort = "medium"

[defaults.cook]
model = "<cook-model>"
effort = "medium"
```

**Claude Code for the chef and the sous, Codex for the cooks.** No `cook_cmd`:

<!-- setup: claude + codex cooks -->
```toml
[defaults]
agent_cmd = ["claude", "--model", "<chef-model>", "--effort", "medium"]

[defaults.cook]
agent = "codex"
model = "<cook-model>"
effort = "medium"
```

**Codex for the chef and the sous, Claude Code for the cooks:**

<!-- setup: codex + claude cooks -->
```toml
[defaults]
agent = "codex"
model = "<chef-model>"
effort = "medium"

[defaults.cook]
agent = "claude"
model = "<cook-model>"
effort = "medium"
```

`[defaults.cook]` goes after every key of `[defaults]` (the language, the autonomy) and before
the first `[[tenant]]`. One project may differ: `agent` in its `[[tenant]]`.

**Codex prices.** Nothing reports what Codex costs. Ask whether the user wants an estimate on the
board: then they give (or you look up on OpenAI's page and show) the USD prices per million
tokens for `[prices."<model>"]`: `input`, `cached_input`, `output`. Without them the cost reads
`—` and no budget counts Codex agents. Never write a price you did not look up.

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
- **A tracker skill** only if it is installed for the sous's agent (Claude: `~/.claude/skills/`
  and the project's `.claude/skills/`; Codex: `~/.codex/skills/`). If not, say
  tasks will be given as text and leave it out.
- **Budgets rest on the agents' cost:** Claude's from the status line of step 8, Codex's from the
  prices of step 3. Without it a budget never stops a hire. Say so here.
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
   steps 2–4 (replace `<chef-model>`, `<cook-model>`; with Codex the block of step 3 instead of
   the template's `agent_cmd` and `cook_cmd`, and the prices), the example tenants replaced by the
   step-5 tenants (keep the commented fields as help), then the chosen step-template file
   appended as is.
2. **`<home>/portfolio.md`:** a copy of `templates/portfolio.md`.
3. **`<home>/.gitignore`:** `.state/`.
4. **The plugin config:** `<dir>/config.toml` with `home = "<home>"`, where `<dir>` is what
   `herdr plugin config-dir herdr-kitchen` prints.
5. **The cost status line** (Claude only; if the user has none in `~/.claude/settings.json`): copy
   `templates/statusline-cost.sh` to `~/.claude/statusline-kitchen.sh`, `chmod +x`, and set
   `"statusLine": {"type": "command", "command": "<that path>"}` in `~/.claude/settings.json`
   (merge, keep the rest). If they have one, offer to add its `herdr pane report-metadata` line
   to theirs instead.
6. **The plugin** (its own yes: the plugin is registered for every Herdr session of the user,
   and its startup hook runs `kitchen ensure` whenever a Herdr server starts):
   - from GitHub: `herdr plugin install --yes --ref v0.3.0 <owner>/herdr-kitchen`;
   - or from this checkout: `sh scripts/fetch-or-build.sh` (Windows:
     `powershell -File scripts/fetch-or-build.ps1`), then `herdr plugin link <this checkout>`;
   - **with Codex:** `cargo build --release` in this checkout, then `herdr plugin link <this
     checkout>`. Not the two ways above while the last release is v0.3.0: both install its
     binary, which cannot run Codex.

   Kitchen's commands call `herdr`, so it must be on `PATH` for them.
   Find the plugin's folder (the checkout, or where `herdr plugin list` says it was
   installed). From here on run kitchen by its absolute path,
   `<plugin folder>/target/release/kitchen`, and check `kitchen --version` says `0.3.0`. With
   Codex also check that `kitchen ask --help` answers: the released v0.3.0 has no such command,
   and a build from this checkout has the same version number. If it does not answer, the
   released binary took its place: run `cargo build --release` again.
7. **The state dir:** `kitchen state-dir` must print `<home>/.state`. If it does not, stop: the
   environment points elsewhere (step 0).
8. **Per tenant:** `kitchen install-skills --tenant <id>`. It writes four skills to
   `<root>/.claude/skills/kitchen-*` and kitchen's subagent hooks (the binary's absolute path)
   into `<root>/.claude/settings.local.json`; check that file is valid JSON first, if it
   exists. Then, in a git repo, add `.claude/skills/kitchen-*` and
   `.claude/settings.local.json` to the file `git -C <root> rev-parse --git-path
   info/exclude` names (relative to `<root>`; a plain folder: skip). A tenant with no Claude role
   prints `skipped: no Claude role`: a Codex agent gets its role as a file from kitchen.
   **Codex:** the user opens `codex` once in each tenant's `<root>` and trusts the folder.
9. **`kitchen` on `PATH`** (ask): a symlink `~/.local/bin/kitchen` → the plugin's binary
   (Windows: add the folder to the user `Path`).

## 9. Check

1. `kitchen status`: the tenants, their limits and the templates are as answered; the
   autonomy shown is the chosen one.
2. With the user's yes, and Herdr running: `kitchen ensure --wait 60`. It returns once the
   bus beats. The workspace `orcha` has the `bus` and `kitchen` (the board) tabs.
3. After the first Claude agent has worked a minute: `herdr pane list` shows a `cost` token on
   its pane. If not, say budgets do not apply until the status line reports it.
4. **Codex:** after the chef starts, it must be able to run `kitchen status` from its own shell.
   If Codex asks to run it outside its sandbox, the user answers "don't ask again" for commands
   that start with `kitchen`. If it fails with no question, show the user the error: Codex's
   sandbox blocks kitchen, and which sandbox mode to use is their choice, never yours.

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
- a first question on the pass may be the agent's folder-trust prompt: `kitchen open <qid>`
  takes the user to that pane to answer it;
- where to read more: `docs/GETTING-STARTED.md`, then the pages listed in `README.md`.

## Run again

When `<home>/kitchen.toml` exists, read it and ask what to change: add a tenant, change an
answer. Show the diff before writing, never overwrite silently. Afterwards:

- `kitchen status` shows the effective autonomy: a `kitchen autonomy` set earlier overrides the
  file; offer `kitchen autonomy --tenant <id> <mode>` if they differ;
- a board already open shows a new tenant only once reopened (`kitchen open-board` after
  closing its tab).
