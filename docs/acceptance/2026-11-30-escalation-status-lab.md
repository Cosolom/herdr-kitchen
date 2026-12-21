# Acceptance: escalation status and the sous's report (kitchen-lab, 2026-11-30)

Spec `docs/superpowers/specs/2026-11-30-kitchen-escalation-status-design.md`, plan
`docs/superpowers/plans/2026-11-30-kitchen-escalation-status.md`.

## Setup

- **Isolation:**
  - Herdr session `kitchen-lab` only. The server was started with a throwaway `KITCHEN_HOME`
    (scratchpad), `HERDR_SESSION=kitchen-lab`, and the inherited `HERDR_SOCKET_PATH`,
    `HERDR_PANE_ID`, `HERDR_TAB_ID`, `HERDR_WORKSPACE_ID`, `HERDR_ENV` and `KITCHEN_STATE_DIR`
    removed.
  - The author's session and the live home were not touched.
- **The bus:** the startup hook started the release bus. `kitchen shutdown` and
  `ensure --after-maintenance --wait 30` with the dev build replaced it. The dev build migrated
  the lab ledger to v7.
- **Tenant `lab`:** a git repo with a stub check, `agent_cmd = ["claude", "--model", "haiku"]`,
  autonomy `command`.
  - The stub `check.sh` writes one envelope whose verdict comes from a file `./verdict`, with
    the message "stub: 3 unacknowledged alert(s) in #lab-alerts, last 2h; the latest says
    'accepted by root'".
  - The job is `flaky`, `every 2m`, `severity = "p2"`, ladder `{ 1 = "escalate", 3 = "page_me" }`.
- **The sous:** `kitchen start-sous --tenant lab` (Haiku). The tenant had no skills yet, so
  `kitchen install-skills --tenant lab` came first, then `/kitchen-sous` was typed into the pane.

## Run

| Step | Result |
|---|---|
| First FAIL with no sous yet | `escalate` fell back to a notification ("no sous to escalate to"), as before. The stub was set to PASS to reset the streak, then to FAIL again. |
| FAIL with the sous running | Pass question #2: `lab › flaky: check \`flaky\` is FAIL 1 time(s) in a row: …`. The inspector (dev board) showed `ESCALATION #2` / `21:21 on the pass` in red, `LINKED ● pass #2`, the ladder `1st FAIL escalate ◀ now`, the sub line `severity p2 · bash check.sh · run 21:21 · 10.0s`, and the message wrapped. |
| `kitchen answer 2 --option 1` | `handed #2 to sous lab`. The sous got the prompt ending with the `kitchen jobs report flaky/flaky --note …` line. |
| The sous on its own | It read `check.sh` and the run directory, then ran `kitchen jobs report flaky/flaky --note … --fix …` without being told twice. Pass question #3: `sous lab on flaky/flaky: <note>\nFix: <fix>`, options ack / ack and assign / assign / free text. It did not ack and did not fix anything. |
| Inspector after the report | `ESCALATION #2`: `on the pass` → `→ sous lab` → `sous: check.sh is a lab stub …` (wrapped, cut with `…` after 4 lines) → `asks you: #3` in red. |
| `kitchen answer 3 --option 2` | `#3: ack; assigned fix-flaky to lab; sous notified`. Ledger: `acked_at` set, assignment `fix-flaky` (human), #3 answered `ack, assigned fix-flaky`. The inspector: `asked #3 → ack, assigned fix-flaky`. |
| The sous with `fix-flaky` | It wrote a brief from the fix text and hired cook #2 `flaky` (Haiku) for `fix-flaky`; the cook finished `done`. |
| Stub back to PASS | `recovered`: #2 and #3 both `closed` with reason `recovered`; the streak reset. |

## Findings

- **The reaction column was cut at a 120-column board.**
  - The table needs about 82 columns besides the tenant list and the detail, so
    STREAK · REACTION (where the stage lives) fell off the right edge. This was already so
    before this change.
  - **Fix:** a tight table now drops SCHEDULE, KIND, LAST and NEXT in that order, never
    STATUS or STREAK · REACTION (test `tight_table_drops_columns_but_keeps_the_reaction`).
  - **Rerun on the lab board:** `flaky  0m  21:29  ✕ FAIL  2 · on the pass`.
- **The sous's note was a paragraph, not "one line".** Haiku wrote several sentences. The
  detail panel wraps it and cuts it at 4 lines; the pass shows it whole. Not changed.
- **Lab only:**
  - `/kitchen-sous` typed through Git Bash became a Windows path (`MSYS_NO_PATHCONV=1` fixed it).
  - The folder-trust dialog of a fresh repo blocks the first agent, as in earlier lab runs.

## Not covered

- **A real acme sous** (the author's emergency-channel case). It needs the live install reloaded
  to v7, which is the author's call.
- **`page_me` after a report.** The ladder's step 3 was not reached in this run; the paging
  logic did not change.
