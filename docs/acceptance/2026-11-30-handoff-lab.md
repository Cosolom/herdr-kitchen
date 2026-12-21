# Acceptance: handing a task to a live cook (kitchen-lab, 2026-11-30)

Spec `docs/superpowers/specs/2026-11-30-kitchen-handoff-design.md`, plan
`docs/superpowers/plans/2026-11-30-kitchen-handoff.md`.

## Setup

- Herdr session `kitchen-lab` only. Started with a throwaway `KITCHEN_HOME` and
  `KITCHEN_STATE_DIR` (scratchpad), `HERDR_SESSION=kitchen-lab`, and the inherited
  `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`, `HERDR_TAB_ID`, `HERDR_WORKSPACE_ID`, `HERDR_ENV` removed.
  The author's session and the live home were not touched.
- The startup hook started the release bus on the lab home; `kitchen shutdown` and
  `kitchen ensure --after-maintenance` with the dev build (`target\debug\kitchen.exe`) replaced
  it with the dev bus. The dev build migrated the lab ledger to v6.
- Tenant `lab` (an empty git repo), `agent_cmd = ["claude", "--model", "haiku"]`, autonomy
  `command`. No sous: every `spawn` ran as the human (`--force`) after a `kitchen assign`.
- Each brief: "no real work; run `kitchen done --status done`, reply DONE <task>". L-3 and L-5
  also ran `sleep 90` first.

## Run

| Step | Result |
|---|---|
| `spawn --name alpha` for L-1 | Cook #1 in `w2:p3`. It stopped at Claude's folder-trust dialog (a new repo; "No, exit" is the default) and the dialog reached the pass as a raw screen. Answered in the pane. Then `DONE L-1`. |
| `spawn --to alpha` for L-2 (alpha done) | `handed L-2 to cook alpha`. The same session got `Read …1-lab-l-2-….md and follow it.`, ran `kitchen done`, replied `DONE L-2`. `kitchen status`: `alpha L-2 second`. |
| `spawn --to alpha` for L-3, then for L-4 8 s later | L-3 delivered at once. L-4: `handed L-4 to cook alpha (queued: it gets it after its current task)`; status `alpha L-3 long … → next: L-4`. |
| alpha finishes L-3 | `kitchen done` printed the queued note; alpha wrote "the next task L-4 is queued" in its summary and did not start it. The bus: `15:41:06 handoff: L-4 → agent #1`; alpha replied `DONE L-4`. |
| `spawn --to alpha` for L-5 (sleep), queue L-6, close alpha's tab | Bus: `handoff: L-6 dropped, cook #1 closed first`. L-5 canceled (pane gone). The L-6 assignment is unconsumed again. |
| Ledger `tasks` for agent #1 | L-1 … L-5, one row each. Tokens 104 630 + 168 089 + 351 665 + 182 397 + 61 906 = 868 687, the agent's total: per-task, not cumulative. Costs add up to the agent's $0.02. |

The cook wrote its summaries in Russian (the user's CLAUDE.md), with the English brief: the
preamble's language rule (bd55d97) works.

## Findings

- **Direct delivery did not wait for an idle pane.** `spawn --to` a cook that has run
  `kitchen done` delivered at once, even while its pane was still working on the summary. Only
  the bus checked for idle. Fixed in 6895bfa: both paths deliver only to an idle or done pane;
  otherwise the handoff waits for the bus (test
  `a_done_cook_still_writing_its_summary_gets_it_from_the_bus`). The L-3 handoff above went out
  with the old code while the pane showed `done`, so it did not hit the case.
- **Lab only:** the folder-trust dialog of a fresh repo blocks the first cook. Not related to
  this change.

## Not covered

- A real sous choosing `--to` from its skill, and a sous getting the "closed before taking"
  prompt (the lab had no sous; the prompt is covered by `closed_cook_drops_its_handoff`).
- `plan` mode in the lab (covered by `plan_mode_needs_an_item_naming_this_cook`).
