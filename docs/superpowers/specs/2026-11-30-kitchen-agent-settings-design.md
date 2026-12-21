# Kitchen — agent settings out of the box (design, 2026-11-30)

Approved by the author in the 2026-11-30 session ("approved").

## Why

The author's chef did not run in the Concise output style, while the threads they open by hand
do. The style is not a global setting: it sits in each repo's `.claude/settings.local.json`
(acme, bot-b, market, nova), so an agent started anywhere else (the chef in the kitchen home,
the sous of bot-a or bot-c) misses it. The author wants every kitchen agent, the chef
included, started with the settings a thread gets, out of the box, for every user of the
plugin.

What the survey of the author's repos found (2026-11-30): the only project-level overrides are
`outputStyle = "Concise"` (4 tenants) and nova's `skillOverrides`. Model, effort, permissions and
hooks come from the user settings, which every agent already loads. Cooks in a worktree already
get the tenant's `settings.local.json`: `hooks::copy_local_settings` copies it on spawn.

## Goals

- Every agent kitchen launches (chef, sous, cook; fresh, resumed, woken) gets kitchen's agent
  settings. Out of the box that is `outputStyle = "Concise"`.
- A setting the user or the project already chose wins: kitchen only fills gaps.
- Configurable per kitchen and per tenant; can be turned off.

Non-goals: different settings per role; writing into tenant repos or the user's settings.

Anti-goal: kitchen silently overriding a choice the user made somewhere else.

## Approaches

1. **Kitchen passes `--settings <file>` on every launch, gaps only. Chosen.** One place, works
   for every user and every launch path, the chef included.
2. `outputStyle` in the user's global settings. Changes every Claude session on the machine,
   not only kitchen's; nothing for other users of the plugin. Dropped.
3. `settings.local.json` in each repo and in the kitchen home. Manual, per user, per repo.
   Dropped.

## The design

- **Config.** `[defaults] agent_settings` is a TOML table of Claude Code settings. When the key
  is absent (with or without a `[defaults]` section) it is `{ outputStyle = "Concise" }`;
  `agent_settings = {}` turns it off. A tenant's non-empty `agent_settings` is laid over the
  defaults key by key (tenant wins) for its sous and cooks; a tenant's `agent_settings = {}`
  turns it off for that tenant. The chef uses the defaults.
- **Gaps only, by top-level key.** At launch kitchen drops every top-level key already set in a
  settings source the agent will load:
  - `user`: `<claude config dir>/settings.json` (`CLAUDE_CONFIG_DIR`, else `~/.claude`);
  - `project`, `local`: `.claude/settings.json`, `.claude/settings.local.json` in the agent's
    actual directory (the kitchen home for the chef, the tenant root for a sous, the cook's
    worktree or adopted directory, the pane's directory on wake).

  A launch command with `--setting-sources a,b` limits this to those sources. A key is taken as
  a whole: a project that sets any `env` or `hooks` keeps kitchen's `env` / `hooks` out. Files
  that cannot be read or are not JSON objects take no keys.
- **Cooks: no prompt suggestions** (2026-12-02). A cook's launch always adds
  `"promptSuggestionEnabled": false`, past the gaps rule and with `agent_settings = {}` too
  (`--settings` outranks the user and project sources). Nobody types in a cook's pane, and a
  sous reading it (`herdr agent read`) took the greyed suggestion on the input line for text
  someone had typed (found live in acme). The chef and the sous keep suggestions: the human
  types there. A launch command with its own `--settings` is still left alone.
- **Delivery.** What is left is written to `<state>/agent-settings/<hash>.json`, named by a hash
  of its content (so concurrent launches never swap files and no tenant id becomes a path), and
  passed as `--settings '<absolute path>'`. Nothing left → no flag, the command is unchanged.
  The settings are prepared before kitchen opens a tab or touches the ledger: a failure leaves
  nothing behind.
- **A launch command that already has `--settings`** (the lean cook profile) is left as it is.
  Merging was rejected in review (permission paths anchor to the settings file's directory,
  quoting in TOML is ambiguous, Claude caps the file at 2 MiB): put the keys in that file.
- **Every launch path:** `start-sous`; the chef (fresh, resumed in its pane, continued in a new
  tab); `spawn` (sous-hired, bus-hired, adopted with `--resume`); waking an asleep agent.
- **Not covered:** Herdr's own session restore after a Herdr restart runs `claude --resume`
  without kitchen; whether the style survives that is checked in the lab.
- **When it applies:** at the next launch. Running agents keep what they started with; the
  board reads `kitchen.toml` once, at its start (restart the board after a change).
- **Quoting fix found on the way:** PowerShell treats `‘ ’ ‚ ‛` as single quotes, so
  `shell_quote` doubles them too (a chef's first message "it’s …" broke the launch line).
- The built-in Concise style needs Claude Code 2.1.237 or later.

## Left to the builder

- Module layout and names.
- How tests point the user settings dir away from the real `~/.claude`.

## To check live (kitchen-lab)

- A chef and a sous start with the flag typed into PowerShell, and `/output-style` shows
  Concise.
- A project with its own `outputStyle` keeps it (no flag).
- After a lab Herdr server restart, what style the restored agents have.

Reviewed by Codex on 2026-11-30 before building; the findings are folded in above.
