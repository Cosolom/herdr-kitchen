# Kitchen board: agent thread, tenant badges, tab dividers — Implementation Plan

> Executed inline (superpowers:executing-plans) in `C:\projects\herdr-kitchen-wt\phase2`.

**Goal:** pick any agent on the brigade tab and read and write its conversation in a panel
below; tell tenants apart at a glance; make the header tabs read as tabs.

**Design (approved 2026-11-22):** Claude Design canvas, artboards `Thread`, `ThreadChef`
(agent thread), `Main` / `Cards` / `Legend` (tab dividers, tenant badges). Copies in
`docs/design/canvas/`.

**Architecture:** the worker thread reads the selected agent's Claude transcript incrementally
(like `transcript::Cursor`) and sends thread lines to the UI; the UI never does I/O. Every
prompt kitchen sends to an agent is logged as a `prompt` event with its sender, so the thread
can label user turns (`you`, `sous acme`, `kitchen`); a user turn with no logged prompt was typed
in the agent's pane by the human and shows as `you`.

## Global constraints

- Code comments and docs in English. TDD: failing test first (FakeHerdr, in-memory ledger,
  TestBackend).
- The board stays human-only (`board_allowed`); nothing here lets one tenant's agent see
  another tenant's data.
- The UI thread never touches disk, SQLite or Herdr.

## Tasks

1. **Header tabs.** Tabs separated by `│` dividers; the active tab on `SELECTED_BG` with the
   cream underline under the whole tab, count included. Tests: divider between tabs, underline
   under the count of an active "the pass 3".
2. **Tenant badges.** `Tenant.badge: Option<String>`, `Tenant.color: Option<String>` (hex) in
   `kitchen.toml`. Defaults: initials of the id's `-`/`_` parts, or its first two letters,
   upper case; color from an 8-color palette by tenant order (`#f2a65a #6fb3ff #f27ea9 #9ad46a
   #c58af9 #5bc0de #e3d26f #ff8f70`). `TenantView` and `Node` carry it; drawn as a dark-text
   chip on the tenant color: sous / tenant rows and cards, pass items (list and side), history
   tenant column, thread header. Tests: defaults, config override, chip colors in table and
   pass.
3. **Prompt log.** `commands::prompt(ctx, agent, from, text)` logs `prompt {agent, from, text}`
   and calls `agent_prompt`; every kitchen prompt goes through it (message, nudge-retro,
   assign, delegate, plan deliver, bus slot_freed as `kitchen`); spawn logs the launch prompt
   from the caller. `Ledger::prompts_to(agent) -> Vec<(from, text)>`. Tests: message logs
   `you` for the human and `sous <tenant>` for a sous; `prompts_to` returns them in order.
4. **Thread reader.** `transcript::Thread` (incremental): user text turns (not meta, not
   sidechain, not tool results), assistant text, one line per tool use (`Name · summary` from
   `command` / `file_path` / `pattern` / `url` / `description`), local `HH:MM`; keeps the last
   500 lines. Labels from `prompts_to`; unmatched user turns are `you`. Tests on a fixture
   transcript: kinds, order, sidechain and meta skipped, tool summary, tail line re-read.
5. **Thread panel.** `Toggles.thread: Hide | Half | Full` (persisted, `t` cycles, clickable
   segments). Brigade tab body splits: brigade above, thread below (Full hides the brigade,
   Hide leaves the 1-row bar). Header row: glyph, badge, role, name, task · title, `$ · ctx`.
   Lines: label column (you cream, sender role color, agent role color, tool dim), text
   wrapped, time. Waiting agent: right column with the question, the screen tail and
   clickable options (same targets as the pass). Working agent: live line. `i` writes to the
   selected agent (input shown in the thread's input row); PgUp / PgDn scroll; Esc from Full
   goes to Half. Worker `Req::Thread(agent_id)` every refresh while visible; `Done::Thread`.
   Tests: split heights per size, label colors, waiting column, scroll, keys, hits.
6. **Docs.** README board section, help (F1), footer hints, AGENTS status.
