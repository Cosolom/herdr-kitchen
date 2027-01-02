# Configuration

Everything in `kitchen.toml`, the file in your kitchen home.

## `kitchen.toml` (in the kitchen home)

```toml
[defaults]
agent_cmd = ["claude"]          # sous and chef
# cook_cmd = [...]               # cooks; defaults to agent_cmd (see "Lean cooks" below)
# agent_settings = { outputStyle = "Concise" }  # the default (see "Agent settings" below)
# agent = "claude"               # which agent runs (see "Agents" below)
# model = "opus"                 # passed to the agent as its model
# effort = "high"                # passed to the agent as its effort
retro_ctx_threshold_k = 300      # cooks write a retro when their context peaked above this
# ctx_warn_k = [300, 350]        # a cook is told to hand over at these sizes; [] = never
autonomy = "command"             # command | plan | auto
# allow = ["hire"]               # what agents do without asking (see "Standing permissions")
# language = "ru"                # ru | en: the language of the pass (see "Language" below)
# notice_remind = "4h"           # a notice unread this long goes to the top of the pass
# close_accepted = "4h"          # a cook nobody needs closes after this: accepted, a scheduled one
#                                # whose run ended, one whose task another took over; "off" = never
# order_remind = "4h"            # an order without news this long: amber, the sous is reminded once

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
# allow = []                     # instead of defaults.allow for this tenant; [] = ask everything
# subtasks_cmd = ["bash", "scripts/kitchen-subtasks.sh"]  # a cook task's subtasks (see cooks.md, "Subtasks")
# subtasks_every = "5m"          # how often it runs per task (at least 1m)
# agent_settings = { outputStyle = "Explanatory" }  # over the defaults for this tenant; {} = off
# language = "en"                # over defaults.language for this tenant
# notice_remind = "2h"           # over defaults.notice_remind for this tenant
# close_accepted = "1d"          # over defaults.close_accepted for this tenant
# order_remind = "2h"            # over defaults.order_remind for this tenant
# ctx_warn_k = [200]             # over defaults.ctx_warn_k for this tenant
# repos = ["/path/to/code", "/path/to/sites/*"]  # code repos besides root (see "Worktrees")
# agent = "claude"               # this tenant's sous and cooks (see "Agents")

# [phone]                        # the pass on your phone over Tailscale (see phone.md)
# login = "you@example.com"      # your Tailscale login, the only one let in
# port = 8790
```

## Agents

Kitchen runs Claude Code by default. Any agent can be named for a role:

```toml
[defaults]
agent = "claude"                 # chef, sous and cooks unless a level below says otherwise
model = "opus"
effort = "high"

[defaults.cook]                  # every tenant's cooks
agent = "claude"
cmd = ["claude", "--setting-sources", "project,local"]
model = "sonnet"

[[tenant]]
id = "example-tenant"
agent = "claude"                 # this tenant's sous and cooks
# [tenant.cook]                  # this tenant's cooks only (TOML: after the tenant's own keys)
# agent = "opencode"
# cmd = ["opencode"]
```

- **Which agent.** A cook's agent is the first of `[tenant.cook]`, the tenant, `[defaults.cook]`
  and `[defaults]` that names one; a sous's the tenant's, then the defaults'; the chef's the
  defaults'. None names one: `claude`.
- **Its command, model and effort** come from the levels that name the same agent (or name
  none, under one that does): a `cmd` written for Claude is never handed to another agent.
  `cook_cmd` and `agent_cmd` are the `cmd` of the levels they sit in.
- **Claude Code** has everything on the board.
- **Codex** (`agent = "codex"`) has, on the board: the thread with its commands' output, tokens,
  context, model, the session's name, compact, restart (`/new`), resume, and adopting a thread.
  It needs kitchen v0.4.0 or newer. What differs from Claude:
  - its approval menus go on the pass; "No, and tell Codex what to do differently" is an option
    that also takes words. Any other question it asks with `kitchen ask`: its role tells it
    not to use Codex's own question tool, whose questions stay in its pane;
  - kitchen adds its home to the folders Codex may write in (`--add-dir`), so `kitchen` works
    inside Codex's sandbox. The approval and sandbox modes stay yours. If Codex still asks for
    each `kitchen` command, allow them once with "don't ask again". On Windows run Codex once
    outside kitchen first and let it finish its sandbox setup;
  - its cost is an estimate from [prices](#prices);
  - Herdr must report it: `herdr integration install codex`. Open Codex once in each tenant's
    `root` to trust the folder.
- **Any other agent** runs as a plain one:
  - kitchen starts it with its `cmd` and follows its status through Herdr; a blocked screen
    goes on the pass as it is;
  - it asks you with `kitchen ask` and gets your answer as a message (see
    [commands](commands.md));
  - its role comes as a file, not a skill: the chef's and a sous's in
    `.state/roles/`, a cook's at the top of its brief; its first prompt says to read it.
    Kitchen writes no skills or hooks into a tenant that runs no Claude role;
  - the board shows its pane's screen instead of the thread, `—` for cost and context, and
    compact and restart dimmed;
  - woken after its pane lost it, it starts anew with its role file or its brief (no resume);
  - it needs a `cmd`, and `model` and `effort` do not reach it: put its flags in the `cmd`.

  The role file, `kitchen ask` and "no skills or hooks" hold for Codex too.
- **A running agent keeps its agent.** The ledger records each agent's kind when it starts;
  a later change of `agent` applies to the agents started after it. An adopted thread goes on
  in the agent it was made by.

## Prices

Claude Code reports its cost through its status line. Nothing reports Codex's, so kitchen
estimates it from the session's tokens and the prices you give, in USD per million tokens (look
them up on the provider's page):

```toml
[prices."<model>"]               # the model's name as the board shows it
input = 0.0                      # input that was not cached
cached_input = 0.0
output = 0.0
```

- All three are required. The bus reads a change within a tick.
- **Without a model's price** the agent's cost is unknown: `—` on the board, no budget counts it,
  and `kitchen status` names the agent. A session that used two models needs both prices.
- **Today's spend** counts only today's part: what an adopted or older session had used before is
  left out, by its share of the tokens.
- It is an estimate: a ChatGPT plan bills in its own way.

## Autonomy

**Autonomy** decides what a sous may start on its own. `kitchen spawn` enforces it:

| Mode | The sous may hire a cook for… |
|---|---|
| `command` (default) | only tasks you assigned (`kitchen assign`) |
| `plan` | only tasks in an approved plan ([staffing plans](cooks.md#staffing-plans-plan-autonomy)) |
| `auto` | the next tasks it picks, within `max_cooks` and the daily budget |

## Standing permissions

`allow = [...]` (in `[defaults]`, or per tenant: a tenant's list replaces the default one) names
what agents do without a question on the pass. Default: nothing.

| Name | Without asking |
|---|---|
| `hire` | in `command` autonomy `kitchen propose` assigns the task at once; `max_cooks` and the daily budget still hold |
| `server-read` | read on the project's servers as their normal user: logs, status, files, `SELECT` |
| `ship` | merge the task's own PR and deploy it, once the tests are green and the review is done |
| `server-write` | change things on the servers as their normal user, within the task, after a copy |

- **Always asked:** root, deleting data, money, access rights and secrets, a planned outage,
  messages to people. A sous's own idea too (`kitchen propose --ask`).
- **Who enforces it:** kitchen carries out `hire`. The others are instructions: a cook reads them
  in its brief, a sous in `kitchen status`. Kitchen does not stand between an agent and a server.
- **Your project's rules** on how the work is done still hold; one that says "ask first" counts as
  answered, unless it wants your word for each single run.
- **Scheduled jobs** follow the `prod` line of their `checks.toml`.
- **What was done:** a proposal hired this way is kept in the ledger as answered `hire (allowed)`,
  its cook is on the board as any other; a cook names in its summary what it merged, deployed or
  changed on a server.
- **When:** `hire` at once; a cook at its hiring, a sous at its next `kitchen status`. The skills'
  part arrives with `kitchen install-skills`.

## Language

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

## Agent settings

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
- **Your own `--settings`** in `agent_cmd` / `cook_cmd` or a cook profile is left alone:
  add the keys to that file (`"outputStyle": "Concise"` and `"promptSuggestionEnabled": false`
  in `cook-lean.json`).
- **When:** at the next launch. Running agents keep their settings; the board reads
  `kitchen.toml` when it starts, so restart it after a change.
- **Not after a Herdr restart:** Herdr resumes agents itself with a plain `claude --resume`,
  without kitchen's flags (neither `--settings` nor others such as `--model` from
  `agent_cmd`). An agent that kitchen wakes (`kitchen wake`, a message to an asleep agent) gets
  them again.

## Cook profiles

A cook usually does one task in one repository. It seldom needs your global plugins, skills, MCP
servers or auto-memory, yet carries them in its context on every turn. A profile is another way to
start a cook; the sous picks one at hire (`kitchen spawn --profile lean`):

```toml
[defaults.profiles.lean]
when = "code or docs in the project's repo; not for tasks that need a global plugin or an MCP server"
args = ["--setting-sources", "project,local", "--settings", "/path/to/cook-lean.json",
        "--strict-mcp-config", "--chrome"]
rules = """
- Speak English to the human.
- Never push to `main`.
"""
# agent = "claude"               # the agent the arguments are for (the default)
# trial = "7d"                   # compare it with full (below)
```

- **`full`** is built in and the default: the cook's command as it is.
- **`args`** go after the cook's command, so its model and effort stay in one place. **`when`** is what
  the sous reads in `kitchen status`. **`rules`** go into the brief: such a cook does not read your
  global `CLAUDE.md`, so repeat here what must hold.
- **What it saves:** about 10k tokens of a start of 50-60k (measured on 2027-01-01 with a few global
  plugins). The rest is Claude Code, the project's instructions and the brief. `--no-chrome` saves 2.5k more.
- **What stays:** the project's own skills and instructions, kitchen's cook skill among them.
- **Per tenant:** `[tenant.profiles.lean]` replaces the default of that name, for example with
  `--mcp-config <file>` for a server its cooks need. A tenant whose cooks run another agent is not
  offered it.
- **Kept** when kitchen wakes the cook and with `spawn --to`. Not after a Herdr restart (see "Agent
  settings"): the cook comes back as `full`. Scheduled cooks are always `full`.

**Comparing it with `full`** (`trial = "7d"`, only in `[defaults.profiles.<name>]`): the sous gives a
lean cook the simpler tasks, so comparing all lean cooks with all others would flatter lean. While the
trial runs, kitchen starts every other cook asked for with the profile, tenant by tenant, as `full`, and
compares these two groups: tasks accepted, not finished, taken up again after `done`, questions to
you; cost, time, context.

- After the period the report comes to the pass by itself, as a notice from the chef. With under 15
  finished tasks in a group the trial goes on, at most four periods.
- A difference is named only when chance is an unlikely cause. How good the code is, these numbers
  do not show.
- `kitchen profiles` prints them at any time. After the report every cook asked for with the
  profile gets it.

`cook-lean.json` carries only what a cook still needs from your user settings:

- the Herdr session hook, so kitchen learns the cook's session id;
- the permission mode; with `bypassPermissions` also `"skipDangerousModePermissionPrompt": true` if
  your user settings have it, else the cook stops at Claude Code's warning about that mode;
- any guard hooks;
- `"env": {"CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1"}`, so global memories do not leak across tenants;
- `"promptSuggestionEnabled": false`, and `"outputStyle": "Concise"` if you want it: kitchen leaves a
  command with its own `--settings` alone (see "Agent settings").

To start every cook this way, put the same arguments into `cook_cmd`.

## Worktrees

A tenant's code may live outside `root` (a docs repo with the code in other repos). `repos`
lists those git repos; a trailing `/*` takes every direct subdirectory that is a repo.

- **Where:** a worktree of repo R lives in `R/.claude/worktrees/<task>[-suffix]`, branch
  `kitchen/<task>[-suffix]`. A cook makes one with `kitchen wt add <repo>` (a path or the repo's
  folder name), the sous with `spawn --worktree` for the `root` repo. Kitchen records the owner
  (ledger v13 `worktrees`) and adds `/.claude/worktrees/` to the repo's `info/exclude`.
- **Start:** both begin at `origin/<default branch>`, fetched first (up to 20 s), so local
  commits you have not pushed are not in it. A failed fetch prints a warning and the known
  `origin/<default branch>` is used. `wt add --base B` starts from B as it is here. A repo with
  no `origin` starts from its local main branch (below). With no known default branch `wt add`
  asks for `--base`, and `spawn --worktree` warns and starts from the local HEAD. Kitchen
  records the branch a worktree started from (ledger v25 `worktrees.base`).
- **Brief:** the cook's brief lists the tenant's repos and the rule; a lean cook gets no global
  instructions, so the brief is where the rule lives.
- **`done`:** lists the task's worktrees (no removal, no network); the sous's "Cooks finished"
  prompt names them on the cook's line.
- **Ownership:** a worktree is kitchen's while its recorded row matches: same path, same repo,
  still on the branch kitchen made. A switched branch, a detached HEAD or a folder re-made by
  hand makes it unowned. A cook re-hired on the same task takes over the task's worktree. If an
  earlier cook left commits that are not on the base or uncommitted changes in it, `wt add`
  refuses and lists them: `--reuse` continues that work, `--suffix S` makes a fresh worktree.
- **Cleanup:** `kitchen wt gc --apply` removes a worktree only when kitchen owns it, it is not in
  use (its task ended; one the cook's pane starts in also needs the cook closed), it has no
  changes or untracked files (ignored build output does not count, its number is shown; nor do
  files that differ from HEAD only by CR at line ends, which git reports as modified when an
  `eol` attribute came after the file was committed with CRLF), no
  merge or rebase is in progress, and it is merged: its HEAD is on `origin/<default>`, or on the
  branch it started from, after a fetch of both (that branch does not count while it is the
  worktree's own upstream: work pushed to a pull request's branch is not merged), or `gh` shows a MERGED PR with exactly that head. A CLOSED PR never counts. Its branch
  goes with `update-ref -d` against the checked OID. A worktree that holds another registered
  worktree inside it is skipped (git would delete both). On Windows `gc` and `rm` first remove
  the junctions and directory symlinks in the worktree, only the links: git would delete what
  they point to (a `vendor` linked to the main checkout). Kitchen's settings copy is dropped
  before removal only when untracked, a plain file and identical to its source; it is put back
  if git refuses. Unowned and misplaced worktrees are only listed; `kitchen wt rm` removes one
  on the human's or the chef's word (refused when dirty, busy, missing, in use, or detached on a
  commit no ref holds). Empty leftover folders in `.claude/worktrees/` are removed; others are
  listed.
- **Default branch:** `origin/HEAD` names it; there is no `main`/`master` guess. Without it the
  state is `unknown` (fix: `git remote set-head origin -a`) and `wt add` asks for `--base`.
- **A repo with no `origin`** is compared with its local main branch: the one `git config
  kitchen.mainBranch <branch>` names, else the only one of `main` and `master`; never the
  branch the main checkout is on. `wt list` then reads `against local main`. With both or
  neither, the state is `unknown` until the setting is there.
- **Network:** `wt list` reads local refs and makes no `gh` calls (`--fetch` to fetch and ask
  `gh`); `gc` fetches `origin <default>` into `refs/remotes/origin/<default>` by an explicit
  refspec (20 s, no prompts, `--no-prune`); `gh` calls time out after 10 s. A failed fetch makes
  the state `unknown`, never `merged`.
- **Config:** one repo in two tenants makes every `wt` command refuse.
