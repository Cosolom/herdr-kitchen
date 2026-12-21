# Kitchen handover: a public-ready repo, a Linux release, a guided setup

Date: 2026-12-21. Status: approved by the author (after the Codex review).

## Intent

The author wants a second person (a Linux user) to install kitchen and test it in parallel.
The handover is a link: the new user gives the repo URL to a local coding agent and says
"set it up". The agent walks the user through a questionnaire in the user's language,
writes the config with the author's defaults, starts kitchen and ends with a short guide to
working with it. The repo may become public soon, so nothing of the author's own projects,
paths or people may remain in it.

The new user works with Codex. Making kitchen run any agent (Codex first) is a separate,
later project (an agent-neutral core with per-agent adapters; its own spec). This design
covers what comes first and does not depend on it.

## Goals

1. **No personal data in the tree.** Tenant ids, task ids, project and client names, paths,
   people, Slack threads, the author's live config: replaced by neutral examples, everywhere
   (README, AGENTS.md, skills, templates, examples, specs, plans, acceptance logs, history,
   the design canvas, code comments, test names and fixtures, scripts).
2. **A Linux binary on GitHub** for the current version, downloaded by the plugin's build
   step (`scripts/fetch-or-build.sh`), no Rust toolchain needed.
3. **A guided setup** (`SETUP.md`) any coding agent can follow: questions in the user's
   language, the author's defaults offered first, files written only after the user sees them.
4. **A getting-started guide** (`docs/GETTING-STARTED.md`): what the setup ends with and
   what the README links to.

## Non-goals

- Running agents other than Claude Code (the later project). Until then `SETUP.md` checks
  that `claude` is on `PATH` and says plainly that kitchen's agents are Claude Code sessions.
- Rewriting git history now. The tree is cleaned now; making the repo public is the
  author's later step (below).
- A setup wizard inside the binary (`kitchen init`). The agent is the wizard.

## Anti-goals

- The setup touching the user's running Herdr session without the user's yes (plugin link,
  `ensure`).
- A cleaned tree that breaks the tests: fixtures and test names change together with the
  assertions that read them.
- Docs that read as made up: examples stay concrete and consistent (one fictional set of
  tenants used throughout), not `foo`/`bar`.

## Part 1: anonymize the tree

**One fictional cast, used everywhere** (my call; consistent names keep the specs readable):

| Was (kind) | Becomes |
|---|---|
| the main work tenant (YouTrack, a docs repo and many site repos) | `acme`, prefix `ACME`, docs repo `acme-docs`, code `acme-shop`, sites `acme-shop/sites/*` |
| the ClickUp tenant | `nova`, prefix `NOV` |
| the second YouTrack tenant with three code repos | `market`, prefix `MRK` |
| other small tenants | `harbor` (`HRB`), `atlas`, `beacon`, `clientco` |

Prefixes equal the ids' default badges (`tui::model::default_badge`), so chips and task ids
agree.
| small bot / side tenants | `bot-a`, `bot-b`, `lab` |
| the author's tenant groups | `Work`, `Clients`, `Personal` |
| the author's home and project paths | `~/kitchen-home`, `~/projects/<x>` (Windows examples: `C:\projects\<x>`) |
| real task ids and titles | `ACME-1204 login-rate-limit` and the like, keeping the shape |
| people, Slack channels and threads, clients, hosts | removed or "a teammate", "a Slack alert" |

A mapping table is kept only during the work (scratch), not committed.

**The workspace label `orcha`** is the product's own name for the chef's workspace (code:
`setup::ORCHA`), not personal; it stays. The repo owner in `scripts/fetch-or-build.*`
stays (the download source).

**What goes away instead of being renamed:**
- `.claude/skills/retro` (the author's dev skill): kept only if it reads as a generic dev
  skill for this repo after cleaning; otherwise removed.
- Live-config snippets in specs and plans (the author's tenants' `repos`, budgets, scripts in
  other repos): replaced by the example cast.
- `docs/history/2026-11-origin-and-decisions.md`: rewritten in the third person about "the
  author", without the author's projects, clients and private context; decisions stay.

**Russian text:** docs in English. The design canvas's mock data (Russian chat turns,
answers, step titles) becomes English. Russian stays where it is the product: `src/lang.rs`
(the `ru` pass texts) and the tests of it. Test fixtures (captured Claude Code screens) keep
their layout; their content is anonymized and, where Russian is incidental, translated, as long
as the parser tests still cover a non-ASCII dialog (one fixture keeps Russian on purpose).

**AGENTS.md** gains a fork at the top: "Asked to install or set up kitchen for a user? Follow
`SETUP.md`; the rest of this file is for developing kitchen." Its status log stays (it is
the dev history), anonymized; "Found live: …" lines keep the finding, lose the tenant.

**Check that it is done:** a scan script (scratch) with the old names, ids, paths, people,
hosts, captured session ids and private artifact links as patterns,
over file contents and file paths. Each commit of this part: zero hits in the files it touches.
The last commit of the part: zero hits in the whole tree. Then `cargo test`, `cargo clippy
--all-targets`.

**Tests keep what they test.** Renaming must keep each test's condition, not only its
green: the badge test needs three ids whose default badges clash (`acme`, `acm`, `a-c-m`, as the
old ones did); dialog fixtures keep their tabs distinct, their line wraps and
footer case; the `checks.toml` example test keeps a checkup with the same fields.

**The design canvas link** (a private Claude Design artifact, in `docs/design/README.md` and
the first spec) is removed; the canvas files in `docs/design/canvas/` stay the source.

**Making it public (the author's step, not done here):** the history holds the old data in
431 commits. When the author decides, the public repo starts from one root commit of the
cleaned tree; the full history stays in a private copy. Written down in the handover notes,
not executed.

## Part 2: a Linux release

`release.yml` already builds `x86_64-unknown-linux-gnu`, macOS and Windows on a `v*` tag
whose version matches `Cargo.toml`; `fetch-or-build.sh` downloads
`kitchen-<version>-<target>` and checks its sha256. The last release is v0.2.0 (2026-11-23).

- Bump the version (`Cargo.toml`, `Cargo.lock`'s `kitchen` entry, `herdr-plugin.toml`) to
  `0.3.0`, after parts 1, 3, 4 and the Linux fixes are in.
- Tag `v0.3.0` and push: CI publishes the binaries.
- **A private repo:** `fetch-or-build.sh` today downloads with an anonymous `curl`/`wget`,
  which a private repo's assets refuse (it then falls back to Cargo). It gets a first try
  through `gh release download v<version> -R <repo> -p <asset> -p <asset>.sha256` when `gh`
  is logged in, keeping the sha256 check; then the plain URL; then the build. Herdr's own
  `plugin install` fetches the source with git, so the user's git must reach the repo too
  (collaborator access, HTTPS credentials or SSH). Once the repo is public none of this is
  needed.
- **Architecture:** only `x86_64` Linux has a prebuilt binary; elsewhere the build needs
  Rust. The setup says so before installing.
- Check: in a clean checkout on Linux (CI or WSL), `fetch-or-build.sh` downloads, not builds.

The new user has collaborator access while the repo is private (the author grants it).

## Linux fixes found in review (before the release)

- **Path case.** `config::normalize` lowercases paths for comparison, and the worktree code
  keeps the lowered string as the repo's path (`worktrees/repos.rs` `Repo::top`, used as a
  working dir by `wt add`). On Linux `~/Projects/Shop` becomes `~/projects/shop`: wrong or
  missing directory. Fix: keep the real path for use; compare case-insensitively only on
  Windows (and macOS's default file system); a test with two repos differing in case.
- **Unknown top-level keys.** `kitchen.toml`'s root (`FileConfig`) ignores unknown keys, so
  `[[tenants]]` (a typo) loads as zero tenants. Fix: `deny_unknown_fields` on the root, as
  `[defaults]` and `[[tenant]]` already have; a test.

## Part 3: the guided setup (`SETUP.md`)

**For whom:** a coding agent (Claude Code, Codex, any) on the user's machine, reading the
repo. English, written as instructions to an agent.

**How to ask:**
- in the language the user writes in;
- one topic at a time; every question names the recommended answer (the author's default)
  first;
- with the agent's structured-question tool if it has one (Claude Code `AskUserQuestion`),
  else as a numbered list in chat with "reply with a number or your own answer";
- the user may say "defaults for the rest" at any point.

**Steps:**

0. **Check the machine:** OS and architecture (`uname -sm`; only `x86_64` Linux gets a
   prebuilt binary, elsewhere Rust is needed); Herdr ≥ 0.9.4 (`herdr --version`; install link
   if missing); `herdr integration install claude` done (`herdr integration status`);
   `claude` on `PATH` and logged in (`claude auth status`); `git`; while the repo is private,
   `gh auth status` and that git reaches the repo (`git ls-remote <url> v0.3.0`). Report what
   is missing, stop until it is fixed. Say plainly: kitchen's agents are Claude Code sessions
   (other agents come later).
1. **Kitchen home:** where (default `$HOME/kitchen-home`); every path written to a file is
   absolute and keeps its case (TOML does not expand `~`). Created with a `.gitignore` for
   `.state/`. If `KITCHEN_HOME` or `KITCHEN_STATE_DIR` is set in the environment, the agent
   says so and asks before going on.
2. **Language of the pass:** the user's language if `ru` or `en`, else `en`.
3. **Models:** chef and sous (default: the strongest Claude model the user's account has,
   effort medium); cooks (default: the next tier, effort medium). Written as `agent_cmd` /
   `cook_cmd`. The agent checks a model id with a one-line `claude --model <id> -p ok` before
   writing it.
4. **Autonomy:** `command` (default; the sous hires cooks for the human's commands only),
   `plan`, `auto`, each explained in one line.
5. **Tenants, in a loop** ("add a project?"):
   - id (from the folder name), root (absolute path, must exist; a git repo or a folder);
   - workspace label (default: the id; unique, not `orcha`);
   - group (optional, default none);
   - priority (default: next number);
   - `max_cooks` (default 2), `daily_budget_usd` (default 50), always written explicitly
     (the code's own default for `max_cooks` is 3). The agent says what a budget rests on:
     the cost Herdr reports for a pane; without it a budget never stops a hire (step 9);
   - tracker: none / YouTrack / ClickUp / other skill name → `tracker_skill`, only if that
     skill is installed for Claude (else none, and tasks are given as text); `task_prefix`
     if the tracker has one;
   - other code repos for worktrees (`repos`, optional, absolute);
   - language override (optional);
   - an existing `<root>/.kitchen/checks.toml`: its jobs listed; they start with the bus.
6. **Step templates:** use the shipped set (default) / none. The shipped set is the author's
   five (`bugfix`, `feature`, `config`, `research`, `umbrella`), kept in
   `templates/step-templates.en.toml` and `templates/step-templates.ru.toml`, written in the
   chosen language. Steps that name the author's own routine (logging hours, Sentry) become
   neutral ("check monitoring and alerts", "log time if you track it").
7. **Checks** (the inspector): skip (default) or point at `docs/examples/checks.toml` and
   explain where a tenant's `checks.toml` goes.
8. **Write and install** (shows every file in full first, asks once; then asks separately for
   what touches Herdr):
   - `<home>/kitchen.toml` from `templates/kitchen.example.toml` filled with the answers;
   - `<home>/portfolio.md` from a template (the chef keeps it);
   - the plugin config: `<dir>/config.toml` with `home = "<home>"`, `<dir>` being what
     `herdr plugin config-dir herdr-kitchen` prints;
   - **the plugin** (asked: it is registered for every Herdr session of the user, and its
     startup hook runs `kitchen ensure` whenever a Herdr server starts): `herdr plugin
     install --yes --ref v0.3.0 <owner>/herdr-kitchen`, or for a local checkout `sh
     scripts/fetch-or-build.sh` then `herdr plugin link <path>`. From here on the agent runs
     the plugin's own binary by absolute path (`<plugin root>/target/release/kitchen`) and
     checks `--version`;
   - `kitchen state-dir` printed and checked against `<home>/.state` before any command that
     opens the ledger;
   - per tenant, `kitchen install-skills --tenant <id>`: it writes four skill files to
     `<root>/.claude/skills/` and kitchen's subagent hooks (the binary's absolute path) into
     `<root>/.claude/settings.local.json` (a broken JSON there stops it: checked first). The
     agent adds `.claude/skills/kitchen-*` and `.claude/settings.local.json` to the file
     `git rev-parse --git-path info/exclude` names (a plain folder: skipped);
   - `kitchen` on `PATH` (a symlink in `~/.local/bin` to the plugin's binary), asked.
9. **Verify:** `kitchen status` (tenants, limits and templates as answered);
   `kitchen ensure --wait 60` only on the user's yes (it returns once the bus beats); the
   `orcha` workspace with the bus and board tabs appears. After the first agent works:
   whether its pane reports a cost (budgets work) or not (say so).
10. **Hand over:** a short summary in the user's language (from `docs/GETTING-STARTED.md`):
    the roles, the board's tabs and main keys, how to give the chef or a sous a task, what
    the pass is, what "accept" means, where the config is, how to add a tenant later, where
    to read more. Then: "open Herdr, go to `orcha`, start the chef". A first question may be
    Claude's folder-trust prompt: `kitchen open <qid>` takes the user to the pane.

**Templates in the repo:** `templates/kitchen.example.toml` (every field, commented, the
author's defaults, the example cast), `templates/step-templates.{en,ru}.toml`,
`templates/portfolio.md`.

**Idempotent:** run again, the agent reads the existing `kitchen.toml`, offers to add a
tenant or change one answer, never overwrites without showing the diff. Afterwards it checks the effective autonomy in
`kitchen status` (a `kitchen autonomy` set earlier overrides the file) and says that a board
already open shows a new tenant only once reopened.

## Part 4: `docs/GETTING-STARTED.md`

One page, English: the model (chef, sous, cook, commis, the pass, the bus), a first day (start
the chef, hand a task, answer on the pass, accept a done task), the board's tabs and the keys
that matter, the CLI commands a human uses, where state lives, how to update (`herdr plugin update
herdr-kitchen` with the new tag, or pull and rebuild a linked checkout; then `install-skills`
per tenant, the `PATH` link, and `kitchen shutdown` + `ensure` to restart the bus and the
board), known gaps (on Linux: `alt+v` images and double-click copy use Windows PowerShell and
do not work; `y` hands the mouse to the terminal for selecting text). The README's top links to it and to `SETUP.md`.

## Approaches considered

- **Setup by an agent following `SETUP.md`** (picked): works with any agent the user has,
  speaks the user's language, needs no new code; its risk (an agent straying) is held by
  explicit steps and "show before write".
- **`kitchen init` in the binary:** one fixed flow, but English only (or translated in
  code), and the user still needs an agent to explain kitchen afterwards.
- **A Claude Code skill (`/kitchen-setup`):** Claude only, and it must be installed before
  kitchen is; rules out the Codex user.

## Left to the builder

- The exact fictional task ids and titles (keep the shapes the parsers and tests need).
- Whether `.claude/skills/retro` survives cleaning.
- The wording of `SETUP.md` and `GETTING-STARTED.md`.

## Order

The Linux fixes (test first), part 1 (one commit per area: user-facing docs and skills; specs
and plans; acceptance and history; canvas; code comments, tests, fixtures), parts 3 and 4,
the `gh` download in `fetch-or-build.sh`, then the release (it tags the cleaned tree with the
setup in it).

## Review

Codex (xhigh) read this design on 2026-12-21; its confirmed findings are folded in above:
path case, unknown top-level keys, the private-repo download and `--yes`, budgets resting on
the pane's cost, `~` in paths and the state dir, existing checks, what `install-skills`
writes, `claude auth`, update steps, architecture, the scan's per-commit rule, tests that keep
their condition, the Windows-only clipboard.
