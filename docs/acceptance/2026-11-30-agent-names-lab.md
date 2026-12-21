# Acceptance: agent tab names `<name>@<tenant>` (kitchen-lab, 2026-11-30)

Spec `docs/superpowers/specs/2026-11-30-kitchen-agent-names-design.md`, plan
`docs/superpowers/plans/2026-11-30-kitchen-agent-names.md`.

## Setup

- **Isolation:**
  - Herdr session `kitchen-lab` with a fresh throwaway `KITCHEN_HOME`. The inherited `HERDR_*`
    and `KITCHEN_STATE_DIR` were removed.
  - The author's session and the live home were not touched.
- **Tenant `lab`:** an empty git repo, `agent_cmd = ["claude", "--model", "haiku"]`.
- **Leftovers:** Herdr restored the lab's tabs from earlier runs (`sous`, `sous`, `flaky` in the
  tenant workspace). They belong to no agent in this ledger.

## Run

| Step | Result |
|---|---|
| The release exe (`target\release\kitchen.exe`): `start-sous --tenant lab` | Sous #1 in pane `w2:p6`, tab `w2:t6` labelled `sous` (the old rule). |
| Dev `shutdown`, then `ensure --after-maintenance --wait 30` | `started bus …; opened board …; renamed sous → sous@lab; bus is up`. |
| `herdr tab list`, tenant workspace | `w2:t6 sous@lab`. Pane `w2:p6` unchanged. The leftover tabs `sous`, `sous`, `flaky` were not renamed: they are not live agents of this ledger. |
| Dev `assign` + `spawn --name probe --force` | Cook #2 in `w2:p7`, tab `w2:t7 probe@lab`. |

Herdr's `tab.rename` takes `{tab_id, label}` as the bundled API schema says; the live call
worked on the first try.

## Not covered

- **A tab renamed by hand, then `ensure`.** Covered by `ensure_renames_live_sous_and_cook_tabs`
  (any label other than the rule is renamed).
- **The live install.** It renames the author's tabs on its next `ensure`: at Herdr start or
  after a reload (the author's call).
