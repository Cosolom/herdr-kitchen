# Acceptance: agent settings (kitchen-lab, 2026-11-30)

Spec `docs/superpowers/specs/2026-11-30-kitchen-agent-settings-design.md`, plan
`docs/superpowers/plans/2026-11-30-kitchen-agent-settings.md`.

## Setup

- Herdr session `kitchen-lab` only. Started with a throwaway `KITCHEN_HOME` **and**
  `KITCHEN_STATE_DIR` (scratchpad), `HERDR_SESSION=kitchen-lab`, and the inherited
  `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`, `HERDR_TAB_ID`, `HERDR_WORKSPACE_ID`, `HERDR_ENV` removed.
  The author's session and the live home were not touched.
- `agent_cmd = ["claude", "--model", "haiku"]`, no `agent_settings` (so the default).
- Tenants: `lab` (an empty git repo) and `own` (an empty git repo whose
  `.claude/settings.local.json` sets `outputStyle = "Explanatory"`).
- The dev build (`target\debug\kitchen.exe`, commit 8d2d78b) ran `start-chef`,
  `start-sous --tenant lab`, `start-sous --tenant own` and `wake`. Claude Code 2.1.332.

## Run

| Step | Result |
|---|---|
| `start-chef` | Typed `claude --model haiku --settings '<state>\agent-settings\7abcaf3ca4fc0c28.json' "/kitchen-chef"`; the file holds `{"outputStyle": "Concise"}`. `/output-style` in the chef: **Concise**. |
| `start-sous --tenant lab` | The same file on the line. `/output-style`: **Concise**. |
| `start-sous --tenant own` | `claude --model haiku "/kitchen-sous"`, no flag. `/output-style`: **Explanatory**, the project's own. |
| `/exit` in the chef, `kitchen wake 1` | Resumed its session; `/output-style`: **Concise**. |
| Lab Herdr server stopped and started again | Herdr restored the chef and the sous itself. `/output-style`: **default** in both; the sous also came back on the default model, not Haiku. |

(The sous answered "Unknown command: /kitchen-sous": the lab repos had no kitchen skills
installed. Not related to this change.)

## Findings

- **Herdr's own restore drops kitchen's flags.** After a Herdr restart, agents come back
  through Herdr's native `claude --resume`, without `--settings` and without other flags from
  `agent_cmd` (`--model`). This was true before this change for `--model`. Documented in the
  README; not fixed. A fix needs either a Herdr hook for the restore command or kitchen
  re-launching restored agents.

## Not covered

- A cook's launch in a lab worktree (unit-tested: a worktree with its own style gets no flag).
- The board's own launches (they call the same functions; the board reads the config at start).
