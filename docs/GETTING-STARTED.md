# Getting started with kitchen

Kitchen runs many projects at once in [Herdr](https://herdr.dev): you talk to a few
orchestrators, they hire Claude Code sessions per task, and every question any of them waits on
comes to one place. This page is the short version; the other pages in `docs/` have everything
(the list is in `README.md`).

## The kitchen in one minute

| Who | What it does |
|---|---|
| **chef** | One orchestrator above everything, in the Herdr workspace `orcha`. You tell it what you want across projects; it starts the sous and hands them tasks. It keeps `portfolio.md` (your priorities and recurring work). |
| **sous** | One per project (a *tenant*), in that project's Herdr workspace. It takes tasks, hires cooks, checks their work and *accepts* it. |
| **cook** | One Claude Code session per task, in its own tab (`ACME-1204 login-rate-limit@acme`), maybe in its own git worktree. Open it and talk to it any time. |
| **commis** | A cook's subagent, shown under the cook. |
| **the pass** | One queue of every question an agent waits on (dialogs, permission prompts), with a Herdr notification. You answer there; the answer goes to the agent. |
| **the bus** | Deterministic code (no LLM) that watches Herdr, files questions on the pass, runs scheduled checks and records everything in a SQLite ledger. |
| **the board** | The TUI in the `kitchen` tab of `orcha`: the brigade, the pass, history, the inspector. |

## A first day

1. **Open Herdr.** The plugin's startup hook opens `orcha` with the `bus` and `kitchen` (board)
   tabs. If not: `kitchen ensure`.
2. **Start the chef:** `kitchen start-chef` (or the plugin action "Kitchen: start chef") and
   tell it, in plain words, what to do: "start the sous for acme and give it ACME-1204".
   Or go to a project's workspace and run the action "Kitchen: start sous here", then talk to
   the sous directly.
3. **A sous hires a cook** for the task (in `command` autonomy only for tasks you gave). The
   cook appears in the brigade with its task, progress, context, model and cost.
4. **Answer on the pass.** When anything waits on you, the board's pass tab shows it (a red
   dot rises up the tree): press `1`–`9` for an option or `i` to type. The first question of
   a new project may be Claude's "trust this folder?": `o` (or `kitchen open <id>`) takes you
   to the pane.
5. **Done, then accepted.** A cook says `kitchen done` when it thinks it is finished (`○` on the
   board). Its sous checks the work, updates the tracker and runs `kitchen accept` (`✓`).
   Anything that needs you (a UI check, a decision) comes to the pass first. An accepted cook
   nobody needs closes by itself after 4 hours (`close_accepted` in `kitchen.toml`).

## The board

Tabs: **brigade** (the tree: chef → tenants → cooks → commis), **the pass**, **history**,
**inspector** (scheduled checks). Below a selected row: its thread, the conversation, with a box
to write to it.

| Key | Does |
|---|---|
| `↑↓←→`, `⏎` | move, fold and unfold; open a level, focus the agent in Herdr |
| `n` / `N` | next / previous row that needs you |
| `F` | focus: only what needs you |
| `m` / `i` | message the selected agent / type an answer on the pass |
| `A` | assign a task to the selected tenant's sous |
| `1`–`9` | pick an option of the question on the pass |
| `s` | let the sous decide the question |
| `,` | settings (columns, the tenant strip) |
| `y` | hand the mouse to the terminal to select and copy text (`y` / Esc back) |
| `F1` | every key |

## Commands you use

| Command | What |
|---|---|
| `kitchen status` | the brigade and the pass, as text |
| `kitchen start-chef`, `kitchen start-sous --tenant T` | open the chef or a sous |
| `kitchen assign --tenant T --task ACME-123 [--note …]` | give a sous a task (a link or text works too) |
| `kitchen answer Q --option N` / `--text "…"` | answer a question on the pass |
| `kitchen autonomy --tenant T command\|plan\|auto` | how freely a sous hires |
| `kitchen stop <cook>` | stop a cook (closes its tab, cancels its task) |
| `kitchen jobs list` | the scheduled checks |
| `kitchen install-skills --tenant T` | (re)install kitchen's skills into a project |

## Where things are

- **The kitchen home** (the folder you chose at setup): `kitchen.toml` (tenants, limits,
  models, step templates), `portfolio.md`, `.state/` (the ledger and runtime files).
- **The plugin config:** `config.toml` in the folder `herdr plugin config-dir herdr-kitchen`
  prints; it names the home.
- **In each project:** `.claude/skills/kitchen-*` (the sous and cook skills),
  `.claude/settings.local.json` (kitchen's subagent hooks), and optionally
  `.kitchen/checks.toml` (scheduled checks).

**Add a project:** a `[[tenant]]` in `kitchen.toml`, then `kitchen install-skills --tenant
<id>`, then reopen the board. Or ask your setup agent to run `SETUP.md` again.

## Updating

- **Installed from GitHub:** `herdr plugin update herdr-kitchen`.
- **A linked checkout:** `git pull`, then `sh scripts/fetch-or-build.sh` (Windows:
  `powershell -File scripts\fetch-or-build.ps1`).

Then `kitchen install-skills` for every tenant (the skills change with kitchen), point the
`kitchen` link on your `PATH` at the new binary if it moved, and restart the bus and the board:
`kitchen shutdown`, then `kitchen ensure --wait 60`. The agents keep running.

## Known gaps

- **Codex agents are new** (since v0.4.0) and little tried inside Codex's sandbox; their cost
  shows only with [prices](configuration.md#prices). Other agents run in a
  [plain mode](configuration.md#agents).
- **Budgets need the pane's cost:** a Claude status line that reports it to Herdr
  (`templates/statusline-cost.sh`). Without it the board shows `$—` and a budget never stops a
  hire.
- **Clipboard on Linux and macOS:** pasting an image into a box (`alt+v`) and the double-click
  copy of a turn need `wl-clipboard` (Wayland) or `xclip` (X11) on Linux, `pngpaste` (images)
  on macOS. Without them `y` still selects text in the terminal.
- A Herdr restart resumes agents without kitchen's launch flags (settings, name).
