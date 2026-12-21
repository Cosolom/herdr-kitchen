# Acceptance: the ladder's `sous` step (kitchen-lab, 2026-12-05)

Spec `docs/superpowers/specs/2026-12-05-kitchen-sous-reaction-design.md`, plan
`docs/superpowers/plans/2026-12-05-kitchen-sous-reaction.md`.

## Setup

- **Isolation:** Herdr session `kitchen-lab` only, started with a throwaway `KITCHEN_HOME`
  (scratchpad) and the inherited `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`, `HERDR_TAB_ID`,
  `HERDR_WORKSPACE_ID`, `HERDR_ENV`, `KITCHEN_STATE_DIR` removed. The author's session and the
  live home were not touched.
- **The bus:** the startup hook started the release bus; `kitchen shutdown` and
  `ensure --after-maintenance --wait 30` with the dev build replaced it and migrated the lab
  ledger to v12.
- **Tenant `lab`:** a git repo, `agent_cmd = ["claude", "--model", "haiku"]`, autonomy
  `command`. Job `server`, `every 2m`, ladder `{ 1 = "sous", 2 = "escalate" }`; the stub
  `check.sh` emits `backups.heartbeat` with the verdict from a file `./verdict`.
- **The sous:** `kitchen start-sous --tenant lab` (Haiku), skills installed.

## Run

| Step | Result |
|---|---|
| First run (sous blocked on the folder-trust dialog) | `reaction` `fire: sous`, assignment `fix-server` (`human`, event `assigned` `source: ladder`). The prompt failed: `agent_blocked: agent w2:p8 is blocked`. Nothing retried: **finding 1**. |
| Rerun after the fix, sous idle, stub to FAIL | `handed_at` and `told_at` set in the same second; the sous got "Scheduled job `server` in lab is failing; the ladder hands it to you … This is your assignment `fix-server` …". |
| The sous on its own | Read `check.sh` and the run directory, found the check is a stub, hired nobody, ran `kitchen jobs report server/backups.heartbeat --note …` (pass #1). |
| 2nd FAIL | `escalate` fired and joined the open report question #1 (one question on the pass). Inspector: `4 · sous asks`, ladder `1st FAIL sous fired`, `2nd FAIL escalate fired`. Steps out of time order: **finding 2**. |
| Asked to staff `fix-server` (a marked test run) | It refused at first ("writing PASS fakes the check"), then hired cook `fixer` with `--task fix-server` once told it is a pipeline test. The brief carried "only once the fix is live". |
| The cook's `done` (16:32:33 UTC) | `fix_checked_at` 16:32:38; verify run #7 started at once; PASS; streak 0; question #1 closed `recovered`. Inspector log: `18:32 ok verify run #7`. |

## Findings

1. **A blocked sous never heard of the hand-off.** The prompt failed and `handed_at` was
   already set, so the ladder would not fire again. **Fix:** `check_state.told_at` (v12); the
   bus retries every tick, one prompt per job, while the check is bad and not acked (test
   `sous_step_retries_the_prompt_until_the_sous_takes_it`).
2. **The path listed the escalation before the hand-off.** **Fix:** steps sorted by time
   (test `path_steps_follow_time_when_the_ladder_handed_first`).
3. **Not changed, older:** the log's status column runs into the text for a running script
   (`scriptrun #6`).

## Not covered

- **`◐ in work` live:** the sous's open report question outranks it, as designed; covered by
  `fix_cook_at_work_reads_in_work`.
- **A real tenant:** acme's `sentry-sweep` needs `ladder = { 1 = "sous", 2 = "escalate" }` and
  the live install reloaded to v12 (author's call).
