---
name: retro
description: >-
  End-of-session retrospective for kitchen development (this repo): write what
  the session learned (decisions, Herdr facts, traps, stale-doc corrections,
  tool tips) into this repo's docs right away, and list process changes
  (AGENTS.md, specs, skills, checks, memory) for the author's approval.
  User-invoked only: /retro.
disable-model-invocation: true
---

# retro: write back what a kitchen development session learned

Adapted from a tenant's `retro` (itself from mattpocock/skills `engineering/retro`). Not
the same as `skills/kitchen-retro`, which kitchen installs into tenants for cooks. Answer the
author in Russian; everything written into files is English.

**Goal:** the next session finds in one search what this one spent tokens discovering, and no
decision the author made lives only in a transcript.

| Kind | What | How |
|---|---|---|
| **Knowledge** | decisions the author made, Herdr / Claude Code facts, traps and dead ends, stale-doc corrections, tool tips, status | write and commit **now**, no confirmation |
| **Process** | anything loaded into every session (`AGENTS.md`, `CLAUDE*.md`), new binding rules in a spec the author has not approved, skill changes under `skills/`, new tests or checks, memory edits | **list and wait for "yes"** |

## 1. Source

- This session: from context. Do not read the transcript.
- After a compaction or for a past session: `rg` the transcript for the topic
  (`~/.claude/projects/W--web-herdr-kitchen/*.jsonl`); never read it whole. The compaction
  summary lists the author's messages: check each one landed somewhere.

## 2. Harvest

Walk the session and list every candidate:

- **Decisions:** every call the author made ("only I set the scope", "UI starts in the design",
  "behave like Herdr across restarts"), with the date and the reason when given.
- **Facts:** how Herdr, Claude Code, ratatui, crossterm or Windows actually behaved, proven by a
  spike, a lab run or a log: ids, events, file formats, paths, versions.
- **Traps and dead ends:** what failed or misled, with the symptom (error text, wrong
  assumption) and the fix. Example: `cargo build` in `C:\Users\you\kitchen-home` (no `Cargo.toml`); the
  release exe locked while the bus or the board runs.
- **Corrections:** a doc statement the session proved wrong or stale (status, "open" items now
  done, a renamed command, a changed key). Fix it in place.
- **Tool tips:** a flag, query or invocation that saved a detour (Codex via stdin, lab session
  env, Artifact canvas publish).
- **Status:** what is done, merged, released, still unverified live, and what is next.

Skip: what only mattered to one commit (it is in the commit message), secrets, anything already
written down (grep first, update instead of duplicating).

## 3. Route

One fact in one place:

| Finding | Goes to |
|---|---|
| decision, why, status, next steps | `docs/private/history/2026-11-origin-and-decisions.md` (§4 decisions, §6 what exists, §8 next) |
| Herdr / Claude Code fact | same file, §5 facts |
| binding behavior the author approved this session | the dated spec or addendum in `docs/private/specs/` it belongs to |
| command, flag, config key, key binding a user needs | the topic's page in `docs/` (`commands.md`, `configuration.md`, `board.md`, `cooks.md`, `inspector.md`); `README.md` only for what kitchen is and how to install it |
| screen, artboard, visual rule | `docs/design/README.md` (and the canvas, through the Artifact tool) |
| plan progress | the plan in `docs/private/plans/` |
| live or lab check result | `docs/private/acceptance/` |
| wasted time from tooling | also a line in `~/docs/papercuts.md` (date · symptom · fix · project) |

- `AGENTS.md` gets only status lines and pointers; a new rule there is a process item.
- A tenant's facts never go here, and nothing from this repo goes into a tenant repo or into
  `C:\Users\you\kitchen-home` (isolation).

## 4. Findability test

For each item write the query a future agent would run (the error text, the key or command
name, the word the author used, Russian included when that is how the author says it) and run
`rg -i '<query>' docs README.md AGENTS.md skills`. No hit → add that word to the entry.

## 5. Process candidates (do not apply)

- **Navigation:** long hunts for a file, command or setting → a pointer in a doc.
- **Tests and checks:** a mistake a test (`FakeHerdr`, `TestBackend`, lab) or clippy lint would
  catch; prefer a test in the owning module.
- **Steering bloat:** `AGENTS.md` / `CLAUDE.md` lines that are stale, duplicated or change
  nothing.
- **Skills:** a `skills/kitchen-*` instruction the session proved wrong or missing (it ships to
  every tenant: say which tenants it affects).
- **Tool economy:** expensive or flaky calls → a script or a narrower query.
- **Memory:** project facts in `~/.claude/projects/W--web-herdr-kitchen/memory/` move into the
  repo; stale entries go.

## 6. Commit

This repo's rules (`AGENTS.md`): commit directly on `main` in the current checkout (a branch or
worktree only when the author asks), only your paths; code changes need a green suite
(docs-only: `cargo test` is not needed). **Do not push**, tag or relink the plugin without the
author's OK.

## 7. Report

1. Table **finding → file** (and the query that finds it).
2. Commit hash, on local `main`, not pushed.
3. Process candidates by severity: what happened (evidence), the proposed change, the exact
   target file, waiting for "yes".
