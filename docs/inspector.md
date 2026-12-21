# Scheduled checks (the inspector)

Each tenant's recurring work lives in its repo, `.kitchen/checks.toml` (or the tenant's
`checks = "path"`); the chef's in `kitchen.toml` as `[[job]]` tables (prompts only). The bus
runs them on its tick; see [`docs/examples/checks.toml`](docs/examples/checks.toml).

**Through the chef:** tell the chef what to run and when ("check X in nova every morning").
- A tenant's job goes to its sous as a task, and a cook edits that repo's `checks.toml`.
- A job of the chef's own goes into `kitchen.toml`.

- **Three kinds**, from the fields: `command` → a check (a script, no model); `command` +
  `skill`/`prompt` → a checkup (the script, then a cook reads its envelopes when something is
  not PASS, or always with `wake = "always"`); `skill`/`prompt` only → a routine (a cook).
- **Schedules:** `every 15m|2h|1d` or five-field cron in local time. A job missed while the
  laptop slept runs once on wake (`catch_up = false` skips it); a job still running is skipped.
- **Verdicts come from the script only:** envelopes (JSON lines with `check`, `verdict`
  `PASS|WARN|FAIL|UNKNOWN|N/A`, `message`, …) in `$KITCHEN_OUT/envs.jsonl`, or a stdout line
  `envelopes: <path>`, or stdout JSON lines. A non-zero exit, a timeout (the whole process tree
  is killed), no envelopes or a missing `expects` check is `UNKNOWN`, never OK.
- **Incident keys** (optional `keys`: strings naming what is wrong, e.g. the ids of open
  alerts; each at most 200 characters, at most 500 per envelope): an ack holds while the
  script reports only keys its incident has seen; a new key lifts the ack and starts a new
  incident (a new pass question; the inspector's log reads `↻ new after ack: …`). A key that
  leaves wakes nobody. Without `keys` an ack holds until the next PASS.
- **Windows:** `command = ["bash", …]` runs the first `bash` on PATH (Git bash), never WSL's
  `bash.exe` launcher in System32 or WindowsApps.
- **Ladder** per check: consecutive FAIL/UNKNOWN runs step through `notify`, `create_task` (a
  cook investigates), `run_runbook`, `escalate` (a question on the pass: hand it to the sous or
  ack it), `sous` (no question: the sous gets the checks and the assignment `fix-<job>`; the
  inspector reads `→ sous`, then `◐ in work` while a `fix-<job>` cook works, and that cook's
  `done` runs the check at once), `page_me` (every 10 minutes until ack). PASS recovers and
  closes the escalation. The default (no `ladder` in the job or `[defaults]`, since
  2026-12-06) is `{ 1 = "sous", 2 = "escalate", 3 = "page_me" }`: the sous first, the author on
  the second FAIL in a row; a tenant without a sous gets a notification instead. In the
  inspector `s` / `[→ sous]` hands a failing check (or a job's) to the sous at once, whatever
  the ladder (`kitchen jobs hand`); on a check row `r` / `[↻ run job]` runs its job.
  A WARN is triaged:
  - who decides: the checkup's cook (its brief lists the WARN checks), else the sous (the bus
    prompts it); nobody within an hour, the human on the pass;
  - `ok`: this run counts as PASS, for this run only;
  - `fail`: the ladder starts as for a FAIL.

  The inspector shows who decides, the decision and why; `o` / `x` decide from the board. `accept = { "check" = "UNKNOWN" }` marks a verdict the author expects daily.
  - `create_task`, `run_runbook`, `escalate` and `sous` fire once per job run, however many checks
    failed. One bad run with five failing checks gets one cook, whose brief lists all five, and
    one pass question that lists them; ack or hand-off covers every check on it.
  - No second cook is hired while the job's cook is queued or at work. No second question is
    opened while the job's escalation is open: a check failing later joins it.
  - **Verification run:** when the job's fix cook (`create_task`, or a checkup's cook on a bad
    run) ends with `kitchen done --status done`, the bus runs the job's command at once, not
    at the next scheduled time. Its results count like any run's and it shows as
    `verify run` in the inspector's log. PASS recovers as usual (streak reset, "recovered",
    the escalation closed). Still FAIL/UNKNOWN: no new cook in this streak, and a pass
    question "fix did not hold" with the bad envelopes (hand it to the sous, or ack) replaces
    the job's open escalation. A verification run never wakes a checkup's cook.
    `kitchen jobs verify` asks for one by hand.
- **Scheduled cooks** are hired by the bus under the tenant's sous, need no assignment, skip
  the retro, keep `max_cooks` and the budget (no slot → queued; a day queued → FAIL). They
  never take the tenant's last free slot, which is the sous's, unless `max_cooks = 1`. Each is
  named after its job, and its task title says the kind: `scheduled checkup`. A done one stays
  open, its summary readable, until the next run
  of its job hires a cook: then kitchen closes it, so a job keeps one tab.
- **Prod:** `prod = "read"` is standing read-only production access for that job
  (`KITCHEN_PROD=read` for the script, a line in the cook's brief); writes still ask.
- **Output** stays in the tenant repo, `.kitchen/runs/<job>/<run>/` (gitignore it; pruned after
  14 days); the ledger keeps verdicts and one-line messages.
