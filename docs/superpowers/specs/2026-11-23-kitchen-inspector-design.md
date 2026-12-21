# Kitchen — inspector: scheduled checks, checkups and routines (design, 2026-11-23)

Replaces §5.7 of `2026-11-20-kitchen-design.md`, which covered only script checks. Approved by
the author in the 2026-11-23 session ("yes" to the three kinds, cooks for agent work, standing
read-only prod access). The visual design is the `Inspector` artboard of the Claude Design canvas
(`docs/design/`).

## 1. Why

The author runs three kinds of recurring work, each tenant its own set and schedule:

- **health checks**: server, disk, logs, backups, webhooks, every few minutes or hours;
- **daily checkups**: nova's `daily-checkup` collects envelopes with a script, then a model
  reads them and acts (Awin in the browser);
- **regular agent tasks**: daily plan and wrap, weekly sprint plan, sprint rollover.

Any plan that needs the author to remember to run them is not a solution (history §2). Today
they run only when the author starts them by hand.

## 2. Prior art: Hermes Agent cron

One concept, a job: schedule (`every 2h`, cron, one-shot), prompt, skills, optional `script`
whose stdout feeds the prompt and can skip the agent (`{"wakeAgent": false}`), a no-agent mode
(script output delivered verbatim, empty means silent), `[SILENT]` replies, failures always
delivered, a failure streak, a 60-second tick under a file lock, a fresh session per run.

Kitchen takes: one job concept, a deterministic script first, the agent only when needed,
silence while green, streaks, a tick with no overlap, a fresh session per agent run. Kitchen
differs: the verdict always comes from the script (never from a model), and agent runs are
cooks in the tenant's brigade, not a separate runner.

## 3. Goals, non-goals, anti-goals

- **Goals:** every tenant's recurring work runs on its own schedule without the author; green
  is silent; red reaches the author through the existing pass and notifications; one tab shows
  every job, its last verdict, its next run and what kitchen did about it.
- **Non-goals:** running while the laptop sleeps (a missed run catches up once on wake);
  remote runners; a cron UI editor (the author edits TOML).
- **Anti-goals:** a model deciding a check is green; an `UNKNOWN` shown as OK; a scheduled agent
  that changes production without asking (beyond the tenant's own documented standing
  exceptions, §7); one tenant's job output reaching another tenant's agent. The chef is the
  author's delegate and sees the pass, escalations included, as it sees every other question.

## 4. Approaches considered

1. **Script checks only (old §5.7)**, agent work left to the author: simplest, but the daily
   checkup and the routines stay manual. Rejected.
2. **A separate scheduled runner, Hermes-style** (fresh headless sessions outside the
   brigade): mirrors Hermes, but bypasses budgets, `max_cooks`, the pass and the thread, and
   adds a second way to run agents. Rejected.
3. **One job concept; the bus runs scripts, agent work is a cook in the tenant's brigade.**
   Chosen: reuses isolation, budgets, slots, the pass, the thread and retro; a scheduled cook
   is visible and can be talked to like any other.

## 5. Jobs

Each tenant's jobs live in its repo, `.kitchen/checks.toml` (or the path in the tenant's
`checks`). Kitchen's own jobs (the chef's) live in the home `kitchen.toml`. The author writes
both; a job is scope the author set (phase-2 spec §5.1), so its cook needs no other assignment.
The author may also have them written (decided 2026-11-27):
- **A tenant's job:** the author tells the chef. The chef records it in `portfolio.md` and
  assigns it to the tenant (`assign --task jobs-<slug> --note`). The sous staffs a cook that
  edits the tenant's file. The chef never writes a tenant repo.
- **A job of the chef's own:** the chef adds it to `kitchen.toml` and checks it with
  `kitchen jobs validate --tenant chef`.

```toml
[defaults]
timeout = "5m"
ladder = { 1 = "sous", 2 = "escalate", 3 = "page_me" }   # the default when unset (2026-12-06; before: 1 = "notify")

[[job]]                       # check: a script, no model
id = "server"
command = ["bash", "scripts/checks/server.sh"]   # argv, cwd = tenant root
schedule = "every 15m"
severity = "p1"
ladder = { 1 = "create_task", 2 = "escalate", 3 = "page_me" }
page_after = "30m"            # an escalation unanswered this long pages too

[[job]]                       # checkup: a script, then a cook reads its envelopes
id = "daily-checkup"
# nova's collector: its home in the run dir; no-prod mode unless prod is approved
command = ["bash", "-c", '''export CHECKUP_HOME="$KITCHEN_OUT"; [ "$KITCHEN_PROD" = read ] || export CHECKUP_NO_PROD=1; exec bash .claude/skills/daily-checkup/scripts/collect.sh all''']
schedule = "0 9 * * *"
skill = "daily-checkup"
wake = "always"               # "on_fail" (default): a cook only if something is not PASS
prod = "read"                 # standing read-only prod access, see §7

[[job]]                       # routine: a cook with a skill, no script
id = "daily-wrap"
skill = "daily-wrap"
prompt = "Evening wrap for today."
schedule = "0 19 * * 1-5"
```

- **Kind follows the fields:** `command` → check; `command` + `skill` → checkup; `skill` or
  `prompt` without `command` → routine.
- **Ids:** a job id starts with a letter or digit, then `[a-z0-9._-]`. `chef` is not a valid
  tenant id (it names the chef's jobs). Jobs in the home `kitchen.toml` may not have `command`.
- **Schedule:** `every <n>m|h|d` or a five-field cron in local time. Optional
  `enabled = false`. A cron that can never match (`0 0 31 4 *`) is refused. A local time
  skipped by a clock change runs at the first minute after it; a repeated hour runs once.
  Changing a job's schedule recomputes its next run.
- **`catch_up`** (default `true`): after the laptop slept or the bus was down, a job that
  missed runs runs once; missed runs are never replayed one by one.
- **No overlap:** a job still running when it is due again is skipped and logged.
- **Reload:** the bus re-reads a changed file on its next tick. A file that does not parse
  shows its error on the tenant's inspector row and keeps the last good jobs (while the bus
  runs; after a restart with a broken file the tenant has no jobs and shows the error).

## 6. Running

The bus checks jobs on its tick (10 s) and starts them as child processes it polls; it never
blocks on a job. Chef jobs are tenant `chef` in the ledger.

**Script.**
- Runs with cwd = tenant root, the job's `timeout`, and env `KITCHEN_TENANT`, `KITCHEN_JOB`,
  `KITCHEN_RUN`, `KITCHEN_OUT` (a run directory), `KITCHEN_PROD` (`read`, else removed from
  the inherited environment).
- On Windows a bare program name (`bash`) is looked up on PATH in order, as a shell does,
  skipping WSL's `bash.exe` launchers in System32 and WindowsApps: Windows' own search tries
  System32 first, and WSL bash sees neither `KITCHEN_*` nor Windows paths (found live).
- Timeout kills the whole process tree (`taskkill /T /F` on Windows, the process group on
  Unix), not only the shell.
- Envelopes, first found wins: `$KITCHEN_OUT/envs.jsonl`; a stdout line `envelopes: <path>`
  naming a file inside the tenant root or the run directory (nova's collector prints this);
  JSON lines on stdout. Kitchen copies what it read to `$KITCHEN_OUT/envs.jsonl`, so the run
  directory always holds them. Fields (nova's `daily-checkup` format): `check`, `verdict`
  (`PASS`, `WARN`, `FAIL`, `UNKNOWN`, `N/A`), `collected_at`, `metrics`, `evidence`, optional
  `message`, optional `keys` (2026-12-05, spec `2026-12-05-kitchen-incident-keys-design.md`).
- One job may emit many checks; a check id appearing twice in one run counts once (its worst
  verdict). The job's verdict is the worst of them; a job whose checks are all `N/A` is `N/A`.
- **UNKNOWN, never OK:** non-zero exit, timeout, no envelopes, unparseable output, stdout cut
  at its 1 MiB limit, or a check listed in the job's optional `expects` that is missing, all
  give `UNKNOWN` with the reason. Run failures are reported on a job-level check named
  `<job>!run`, which a later clean run (exit 0, envelopes read) turns `PASS`.
- **A check the job stops reporting is gone** (2026-12-03): after a clean run, a check of the
  job that the run did not report and `expects` does not name loses its state (event
  `check_gone`). Its report and triage questions close as `check gone`, and so does its
  escalation once no bad check of the job points at it. This happens before a verification
  run is judged, so a fix that removes a check is not "fix did not hold". Found live: a fix
  cook dropped a non-store site from `sites-smoke`, and its check stayed FAIL for good.
  A check the clean run reports `N/A` while its state is still bad (streak, a non-PASS verdict,
  a question or a triage) is gone the same way; a clean `N/A` stays quiet. Found live: the
  acme sous made the script report BFI `N/A`, and BFI's acked FAIL stayed.
- **Where output lives:** the run directory is in the tenant repo, `.kitchen/runs/<job>/<run>/`
  (envelopes, stdout, stderr; a runbook writes into `runbook/` inside it; the tenant
  gitignores it, kitchen prunes finished runs older than 14 days unless an escalation is still
  open on them). The ledger keeps only metadata: per check the verdict, the one-line message,
  the streak, and the run's path. The chef's `kitchen report` gets counts, never messages; on
  the pass the chef sees escalations like any question (§3).
- **Bus restart:** a run left `running` by a previous bus becomes `UNKNOWN` "bus restarted".

**Agent (checkup, routine).**
- The bus hires the cook itself, through the same spawn path a sous uses, as a child of the
  tenant's sous: the job is the assignment. A checkup cook is hired only when `wake` says so.
- Brief: the job's `prompt`, then `/<skill>`, the run directory and envelope path, and the prod
  line (§7). The preamble says it is a scheduled run: no retro, finish with `kitchen done`.
- `max_cooks` and the daily budget apply. No free slot or no budget → the job shows `queued`
  and starts when a slot frees; budget gone → it waits for tomorrow and says so. This holds
  for every hire: a routine, a checkup's cook, a `create_task` cook. A queued run keeps its
  job busy (no overlap); a run still queued after 24 hours ends as a `FAIL` of the job.
- The bus never takes a tenant's last free slot: it is kept for the sous, who would otherwise
  be refused (`kitchen spawn`: "tenant is at max_cooks") while scheduled cooks fill the
  tenant. Exception (2026-12-01): with `max_cooks = 1` the one slot is shared, first come.
- The job's work ends when the cook's task ends (`kitchen done`), not when its tab closes. A
  checkup keeps its script's verdict; the cook's `failed` adds a job-level `FAIL`. Scheduled
  cooks finishing `done` send no notification (green is silent). `canceled` (2026-12-07:
  nothing needed doing) is a clean run, a `PASS` of `<job>!run` that recovers an earlier
  `FAIL`, once the run left no check bad (every WARN triaged `ok`, no FAIL or UNKNOWN);
  otherwise `<job>!run` FAILs with `cook canceled with orders FAIL, ads WARN not triaged still
  open`. Found live: nova `sentry-sweep` and `partner-applications` read `FAIL: cook canceled`
  after a cook found nothing to do.
- If the tenant's workspace is missing, kitchen creates it as `start-sous` does.
- The cook's questions go to the pass; its thread is readable from the inspector.
- Chef jobs in the home `kitchen.toml` are prompts to the chef (`skill`/`prompt`, no
  `command`), sent from `kitchen` like any kitchen prompt (they wake an asleep chef), by a
  child process the bus polls (`kitchen jobs deliver --run <id>`), one at a time.

## 7. Prod access

- `prod = "read"` on a job is the author's standing permission to read production (SSH, read-
  only DB, logs) for that job, without asking each time. Kitchen passes `KITCHEN_PROD=read`
  to the script and a line to the cook: "Read-only production access is approved for this
  scheduled run. Any change to production, ads, payments or data still needs an
  AskUserQuestion, unless this tenant's own skill documents a standing exception for it."
- No `prod` → `KITCHEN_PROD` removed from the environment. Kitchen does not know a tenant's
  own switch: the job's `command` maps it (nova: `CHECKUP_NO_PROD=1` unless
  `KITCHEN_PROD=read`, §5 example; prod checks then `UNKNOWN`).
- Writes are never standing from kitchen: a cook asks through the pass. Standing exceptions the
  tenant's own skill already documents (nova approves pending Awin partner applications) stay
  the tenant's rule, decided by the author 2026-11-23.

## 8. Reactions

Per check of a job (state is keyed by tenant, job and check: two jobs may emit the same check
id without sharing an incident), on consecutive non-PASS runs (`FAIL` and `UNKNOWN` count;
`WARN` is triaged, ok or fail, see `2026-12-02-kitchen-warn-triage-design.md`; `N/A` is ignored):

| Reaction | Effect |
|---|---|
| `notify` | Herdr notification |
| `create_task` | the bus hires a cook (as for agent jobs) with the envelopes, to investigate; one per streak and one per job at a time |
| `run_runbook` | run the job's `runbook` command (read-only), its output attached to the run; once per run |
| `escalate` | open a pass question owned by the tenant's sous, with the envelopes' messages; one open per job |
| `page_me` | urgent notification, repeated every 10 minutes until `a` (ack) or recovery |
| `sous` | hand the job's bad checks to the tenant's sous with a `fix-<job>` assignment, no question; the fix cook's `done` runs a verification run (2026-12-05, `2026-12-05-kitchen-sous-reaction-design.md`) |

- The ladder step is the streak count; the highest step reached keeps firing only for
  `page_me`. `page_after` pages an escalation left unanswered that long after it was opened.
  A `create_task` that found no slot is queued like any hire (§6), not dropped.
- **Per job run, not per check** (2026-12-01, after acme's `sites-smoke` hired three cooks
  for one run with five failing sites). The streak still climbs per check, and `notify`,
  `page_me` and WARN stay per check. `create_task`, `run_runbook` and `escalate` concern the
  job: however many checks of one run reach them, the run fires each at most once.
  - `create_task` hires one cook whose brief lists every bad check of the job, with its
    streak. While a `create_task` cook of the job is queued or at work, no second one is
    hired, even for checks that fail later. A queued cook is briefed with the checks bad when
    it is hired. If all of them have recovered, its run ends `N/A`.
  - `escalate` opens one pass question that lists the job's bad checks without an escalation.
    While that question is open, a check of the job reaching `escalate` joins it instead of
    opening another.
  - The answer covers every check on the question. Ack acks them all, from the pass, `a` or
    `kitchen jobs ack`; `a` and `kitchen jobs ack` also answer the check's open escalation and
    sous report questions `ack` (2026-12-05: before, they stayed on the pass). A hand-off names
    them all to the sous. `page_after` pages once per
    question.
  - A check joining an open escalation rewrites its text to list every check on it with its
    newest message, and notifies again (2026-12-05). A sous report question has its own key
    (`<tenant>/<job>/<check> report`).
  - **An ack holds until something new** (2026-12-05, spec
    `2026-12-05-kitchen-incident-keys-design.md`): when the script names what is wrong as
    `keys`, a key the incident has not seen lifts the ack and starts a new incident (a clean
    state, the ladder from its first step, the old report question closed `new incident`, no
    "recovered"). Without keys an ack holds until the next PASS.
- **Recovery** (PASS after a streak): a notification "recovered", paging stops, the streak
  resets. The escalation question is closed as `recovered` once no bad check is left on it.
- **Verification run** (2026-12-02). Found live: acme `security-audit` FAILed at 08:05, its
  `create_task` cook fixed the cause (ACME-3318) and finished, and the job showed FAIL until the
  next day's run; nobody confirmed the fix.
  - When the job's fix cook ends `kitchen done --status done` (a `create_task` cook, or a
    checkup's cook whose script verdict was FAIL/UNKNOWN), and the job has a command and a
    check still bad, the bus requests a run of the job at once (`jobs.verify_requested`, taken
    with the run request). That run is a verification run (`check_runs.verify`, `verify run`
    in the log) of the job's own command, with the usual envelope handling and ladder.
  - PASS: recovery as above.
  - Still bad: no cook (`create_task` stays off for the streak; a verification run never wakes
    a checkup's cook) and no `escalate`. One pass question "fix did not hold" lists the bad
    envelopes, with the escalation's options (hand it to the sous, or ack); it replaces the
    job's open escalation, which closes as `fix did not hold`. Without a sous: a notification.
  - `kitchen jobs verify <job>` (the tenant's sous, its own tenant only) or `<tenant>/<job>`
    (the human, the chef) requests one by hand, e.g. after a `fix-<job>` cook the sous staffed.
    It never changes a schedule, pauses or acks.
  - Events: `verify_requested`, `fix_failed`.
- **A FAIL always has a next step** (2026-12-06). Found live: nova's checkup FAILed three
  checks, the default ladder's first step was `notify` (a log line), so neither the pass nor the
  sous saw them for a day; the inspector offered only `ack`, and `r` worked on a check row
  without a button.
  - **Default ladder** `{ 1 = "sous", 2 = "escalate", 3 = "page_me" }` (was `1 = "notify"`).
    A tenant without a sous gets the notification `sous` already falls back to. Jobs and
    `[defaults]` with their own `ladder` are unchanged.
  - **Hand to the sous by hand:** `kitchen jobs hand T/JOB[/CHECK]` (human, chef), the
    inspector's `s` / `[→ sous]` on a failing check (or a job with one). The same path as the
    `sous` step (`inspector::sous::hand_by`): `handed_at`, the `fix-<job>` assignment, a
    prompt saying who handed it ("the author / the chef hands it to you"), events `reaction`
    and `assigned` with `by`. Refused when nothing there fails, it is acked or already with
    the sous, or the tenant has no sous. The button shows only while it can hand something.
  - **Run from a check row:** `[↻ run job r]` (a check has no run of its own); it shows
    `◌ requested` like the job's. Buttons that do not fit the detail's width wrap to another
    row. Canvas `Inspector`, prop `escalation = you → sous`.
- **After the hand-off** (2026-11-30): the sous reports back with `kitchen jobs report`, and the
  inspector shows the escalation's path. See `2026-11-30-kitchen-escalation-status-design.md`.
- **Known gaps:** `accept = { "awin.activity" = "UNKNOWN" }` on a job marks a verdict the author
  knows a check returns every day (nova's Awin API is 403 on its plan). It is shown dimmed with
  the reason and does not climb; any other verdict of that check still does, and so does an
  `UNKNOWN` kitchen made up because the check was missing or the run failed.
- Agent jobs: a cook that ends `failed`, or a routine that could not start for a day, counts as
  a FAIL of the job.

## 9. Ledger

- `job_files`: tenant, path, file error (a tenant can have an error before it has any job).
- `jobs`: tenant, id, kind, schedule, paused, next_due, last_run, last_verdict.
- `check_runs`: run id, tenant, job, purpose, started, ended, exit, phase (queued, script,
  agent, done, skipped), script verdict, verdict, reason, path, cook agent id.
- `check_results`: run id, job, check, verdict, message, accepted, streak, reaction fired.
- `check_state`: tenant, job, check, streak, escalation question and when it opened, cook,
  last page, ack.
- Escalations are `check` questions with their own uniqueness (one open per tenant, job and
  check, keyed by the first check on it; the bus keeps one open per job, see §8); dialog
  questions keep theirs. A `check` question is never revived as a dialog.
- Events: `job_run`, `job_skipped`, `reaction`, `ack`, `pause`, `resume`.

## 10. CLI

`kitchen jobs list [--tenant]`, `kitchen jobs run <tenant>/<job>`, `kitchen jobs pause|resume
<tenant>/<job>`, `kitchen jobs ack <tenant>/<job>/<check>` (`<tenant>/<check>` when only one
job has that check), `kitchen jobs hand <tenant>/<job>[/<check>]` (2026-12-06, §8),
`kitchen jobs validate --tenant <id>` (parses the file, prints the next
five runs per job).

## 11. Board

The inspector tab (artboard `Inspector`):

- **Tenants** on the left: badge, worst verdict glyph, counts PASS · WARN · FAIL · UNKNOWN, a
  file error mark. The tab's count in the header is the number of checks not PASS or N/A.
- **Jobs** of the selected tenant: job, kind, schedule, last, next, verdict, streak and the
  reaction it reached. A job with several checks expands to one row per check. Paused `‖`,
  running `●`, queued `◌`.
- **Detail** of the selected job or check: message, metrics, evidence; the ladder with the
  reached step lit; a strip of the last runs' verdicts; the log (runs, reactions, acks); linked
  cook and pass question. For an agent job the cook's thread replaces evidence.
- **Keys:** `r` run now, `p` pause / resume, `a` ack (stop paging), `⏎` open the run directory
  in Herdr (a pane in the tenant workspace), `Esc` up. Mouse as on the other tabs.
- **Run now** (2026-12-02, canvas prop `run`): `r` sets a request the bus takes on its next
  tick (10 s). Until then the job row's NEXT reads `◌ now` (`◌ after` when a run of the job is
  at work; the request waits for it), the button `[◌ requested r]`, the log's first line
  `◌ requested · starts within 10s` (or `after run #N`), all cream; the status line says the
  same. A paused job, tenant or all refuses the request (`T/J is paused: resume it first`, red)
  instead of the bus dropping it silently; `kitchen jobs verify` likewise.
- **Fold, filter, summary** (2026-12-04, canvas prop `view`):
  - A job with several checks starts folded when none needs a look (FAIL, WARN, UNKNOWN, not
    accepted): `▸ storefront  9 checks`; otherwise open, `▾`. `Space` (or a click on the
    caret) folds or opens it; on a check it folds the check's job. A hand choice holds for the
    session.
  - Under the tenant line: a bar of `█` cells (FAIL red, WARN amber, UNKNOWN, PASS green;
    failures first, a non-zero verdict gets at least one cell; up to 40 cells, what the
    column leaves), the counts `✕ 1 fail · ▲ 0 warn · ✓ 54 pass` (`?` and `‖ paused` only
    when non-zero), and the switch `[all N] [problems K]` flush right.
  - `f` (or the switch) shows only the rows that need a look and the jobs above them; with
    none, `✓ nothing to look at in T · N checks pass`. The selection stays on its row.
- **Brigade:** the sous row and card show the tenant's counts (phase-2 spec §7); a
  scheduled cook carries a `⏲` mark and the job id.

## 12. First tenant and order

1. nova's `daily-checkup` as a checkup (`prod = "read"`), then its frequent checks split out of
   `collect.sh` as check jobs if the author wants them more often than daily.
2. acme: `daily-plan`, `daily-wrap` as routines.
3. The chef's weekly drift (§5.8) as a chef job.

## 13. Calls made by Claude (please check)

1. The bus hires scheduled cooks itself instead of prompting the sous: no model in the loop,
   and an asleep sous is no obstacle. The sous sees them in its brigade.
2. Run output stays in the tenant repo (`.kitchen/runs/`), the ledger keeps metadata only.
3. `UNKNOWN` climbs the ladder like `FAIL`; `WARN` is triaged into ok or fail (2026-12-02).
4. Scheduled cooks skip retro.
5. Missed runs catch up once by default.
6. `accept` for checks known to be `UNKNOWN` (nova `awin.activity`), or they would page daily.
7. `.kitchen/checks.toml` (TOML like the rest of kitchen), not the `checks.yaml` the old canvas
   showed.

Settled by the author after the Codex review (2026-11-23): the chef sees escalations on the
pass in full; nova's standing Awin exception stays; kitchen reads nova's `envelopes: <path>`
line instead of changing nova's collector.
