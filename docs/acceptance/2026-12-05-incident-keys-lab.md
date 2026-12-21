# Acceptance: incident keys, an ack holds until something new (kitchen-lab, 2026-12-05)

Spec `docs/superpowers/specs/2026-12-05-kitchen-incident-keys-design.md`, plan
`docs/superpowers/plans/2026-12-05-kitchen-incident-keys.md`.

## Setup

- **Isolation:**
  - Herdr session `kitchen-lab` only. It was started with a throwaway `KITCHEN_HOME`
    (scratchpad), and with the inherited `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`, `HERDR_TAB_ID`,
    `HERDR_WORKSPACE_ID`, `HERDR_ENV` and `KITCHEN_STATE_DIR` removed.
  - The author's session and the live home were not touched.
  - The session was stopped afterwards, as it was found.
- **The bus:**
  - The startup hook started the release bus.
  - `kitchen shutdown` and `ensure --after-maintenance --wait 30` with the dev build replaced
    it, and migrated the lab ledger to v14.
- **Tenant `lab`:**
  - A git repo; `agent_cmd = ["claude", "--model", "haiku"]`; autonomy `command`.
  - The job `alerts`: `every 1h` (runs requested with `kitchen jobs run`), ladder
    `{ 1 = "escalate", 2 = "escalate", 3 = "page_me" }`, the acme `emergency-channel` ladder.
  - The stub `check.sh` emits check `alerts`. Its verdict comes from `./verdict`, and its
    `keys` from `./keys` (one per line).
- **The sous:** `kitchen start-sous --tenant lab`. It only has to exist for the escalation; it
  was never prompted.

## Run

| Step | Result |
|---|---|
| FAIL, keys `[A]` | Pass question #2, `lab › alerts: check \`alerts\` is FAIL 1 time(s) in a row: stub: open alerts A`. `check_state.keys = ["A"]`. |
| `kitchen answer 2 --option 2` (ack) | `ack #2: … stops paging and is still watched`; #2 `answered`. |
| FAIL, keys `[A]` | Silent: streak 2, still acked, no question, `reaction` NULL. |
| FAIL, keys `[A, B]` | A new incident: question #3 (the old #2 stays answered), streak 1, `acked_at` cleared, `keys = ["A","B"]`. Run 3's result has `reaction = escalate`, `new_keys = ["B"]`. Event `new_incident` `{"check":"alerts","keys":["B"],"run":3,…}`. No "recovered". |
| The board (dev, inspector tab) | `1 · on the pass` in red; ladder `1st FAIL escalate ◀ now`; `ESCALATION #3`; log `22:12 ↻ new after ack: B` under `run #3`. |
| `kitchen jobs ack lab/alerts/alerts`, then FAIL, keys `[B]` (A left) | Silent: still acked, keys stay `["A","B"]`, #3 answered by the ack. |

## Findings

None.

## Not covered

- **A WARN with keys, triaged `fail`:** covered by `a_triaged_fail_applies_the_warn_keys`.
- **A verification run with a new key:** covered by `a_new_key_on_a_verify_run_gets_its_ladder`.
- **`keys_full`:** covered by `keys_full_stops_growth_and_new_incidents`.
- **acme live:** the live install must be reloaded to v14, which is the author's call. The
  acme script already sends `keys` (`slack_alerts.py`, commit `b451a547` in
  `acme-docs`, not pushed); a manual run printed both open alerts' `ts`.
