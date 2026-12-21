# Acceptance: cook names, task steps (kitchen-lab, 2026-12-10)

Spec `docs/superpowers/specs/2026-12-10-kitchen-names-and-steps-design.md`, plan
`docs/superpowers/plans/2026-12-10-kitchen-names-and-steps.md`.

## Setup

- **Isolation:**
  - Herdr session `kitchen-lab` with a fresh throwaway `KITCHEN_HOME` (scratchpad),
    `HERDR_SESSION=kitchen-lab`, and the inherited `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`,
    `HERDR_TAB_ID`, `HERDR_WORKSPACE_ID`, `HERDR_ENV`, `KITCHEN_STATE_DIR` removed.
  - The author's session and the live home were not touched.
- The startup hook started the release bus on the lab home. `kitchen shutdown --maintenance` and
  `ensure --after-maintenance` with the dev build replaced it, and the dev build migrated the lab
  ledger to v15.
- **Tenant `lab`:** an empty git repo, autonomy `command`, no sous. Every `spawn` ran as the
  human (`--force`) after a `kitchen assign`.
- **Templates** in `[defaults.step_templates]`:
  - `bugfix`: red test, fix, deploy!, close the task!;
  - `chore`: change, close the task!.

## Run

| Step | Result |
|---|---|
| `kitchen status` | `templates: bugfix (a bug in code), chore (a small change), none`. |
| `spawn --task L-1 --ref LAB-101 --short "Probe Names" --steps bugfix` | `cook #1 LAB-101 probe-names → w2:pC`. Tab `LAB-101 probe-names@lab`. The cook stopped on Claude's folder-trust dialog (a new repo), which reached the pass as `#1 lab › LAB-101 probe-names`; answered in the pane. |
| The cook: `steps done 1`, `steps done 2`, `done` | `done` refused with exit 5, required steps open. |
| The cook: `steps skip 3 --why "lab: nothing to deploy"`, `steps done 4`, `done` | Passed. Ledger `steps`: `3 deploy required skipped "lab: nothing to deploy"`. |
| `spawn --task L-2 --to LAB-101 --ref LAB-102 --short "follow up" --steps bugfix` | `handed L-2 to cook LAB-101 probe-names, named LAB-102 follow-up with it`. Tab renamed `LAB-102 follow-up@lab`. |
| The cook: `steps template chore --why "lab: no code to change"`, `steps add "read the logs" --after 0`, `done 1..3`, `done` | Ledger: template `chore`, why stored. `1 read the logs own`, `2 change`, `3 close the task`, all done. `done` passed at once. |
| `spawn --task L-3 --to LAB-102 --short "board check" --steps bugfix`; the cook: `done 1`, `start 2`, `skip 3 --why`, no `done` | Renamed `L-3 board-check`: no `--ref`, so the task id leads. |
| The board | PROGRESS column: `▰▰▰▱▱▱ 2/4 ·1 skip`. No TASK column. The `steps 2/4` tab beside the thread shows `bugfix 2 of 4`, `[x] 1 red test`, `[~] 2 fix`, `[-] 3 deploy !` with `why: lab: no deploy`, `[ ] 4 close the task !`. |

The cook wrote its summaries in Russian (the user's CLAUDE.md) from the English brief.

## Findings

- **Lab config only:** `agent_cmd` in a `[[tenant]]` table is ignored without an error. The key
  belongs in `[defaults]`, and a tenant takes `cook_cmd`. So the cook ran on the user's default
  model, not on haiku. This is not related to this change.
- **Minor:** the thread header repeats the task id: `cook L-3 board-check  L-3 · third probe`.
  Left as is.

## Not covered

- **A real sous** picking `--ref`, `--short` and `--steps` from its skill, and renaming live
  cooks with `kitchen rename --cook` after the reload.
- **The subtasks script with a ref.** Covered by the unit test `script_gets_the_ref`.
- **The live install.** The reload migrates the live ledger to v15. That is the author's call.
