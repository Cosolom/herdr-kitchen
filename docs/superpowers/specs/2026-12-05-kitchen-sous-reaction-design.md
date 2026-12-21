# Kitchen: the `sous` reaction — a failing check goes to the sous first

Date: 2026-12-05. Extends the inspector spec (`2026-11-23-kitchen-inspector-design.md` §8) and
the escalation status spec (`2026-11-30-kitchen-escalation-status-design.md`).

## Why

Found live on 2026-12-05 (acme, `sentry-sweep`, ladder `{1 = "notify", 2 = "escalate"}`):

- 09:00 the script gave WARN; the checkup's cook found a real defect (SHOP-4F2: a transient
  Authorize.net error on a subscription renewal fails the order and cancels the subscription),
  triaged it `fail` and finished.
- The 1st FAIL fired `notify` only. Nothing reached the sous or the pass; the inspector showed
  `1 · notify` and nobody took the defect.

The author's model of a failing check:

1. The sous takes it into work; the inspector says it is in work.
2. When the fix is done, the check runs again.
3. If it keeps failing (several FAILs in a row), it goes to the human.

Today the human comes first: `escalate` asks the author, who hands it to the sous; a fix the
sous staffs (`fix-<job>`) is checked only by a manual `kitchen jobs verify`.

## Goals

- A ladder step that hands the job's bad checks to the tenant's sous without the author.
- The hand-off is the sous's assignment: it may hire the fix cook in any autonomy mode.
- The inspector shows the check in work: handed to the sous, then the fix cook at work.
- The fix cook's `kitchen done --status done` runs the job's command at once (a verification
  run), as for a `create_task` cook.
- Further FAILs climb the ladder as before: the author sets where the human comes in
  (`2 = "escalate"`, `3 = "page_me"`).

## Non-goals

- No change to `notify`, `create_task`, `escalate`, `page_me` or their order rules.
- No change to the triage of a WARN.
- Kitchen does not deploy. Whether a fix is live is the cook's call, made by the tenant's rules.

## Anti-goals

- A fix that is not live yet must not be verified: a false "fix did not hold" on the pass, or a
  false recovery, is worse than a late check.
- No second hand-off per streak: the sous gets one prompt, not one per run.

## Approaches

1. **A new reaction `sous` (picked).** Does what the author's "to sous" answer does, plus the
   `fix-<job>` assignment; the fix cook's `done` triggers the verification run.
2. **`create_task` as is.** It already hires a fix cook and verifies on `done`, but the bus hires
   the cook directly: no sous, no tracker task, no tenant judgement. Out.
3. **`escalate` with the author handing over.** That is today's flow: the human decides first,
   which is what the author does not want. Out.

When the verification runs, the author picked **on the fix cook's `done`** (not on a separate
"fixed" report from the sous): the cook calls `done` only once its fix is deployed and checked,
and the cook's brief says so.

## Design

### Config

`ladder = { 1 = "sous", 2 = "escalate", 3 = "page_me" }`. `sous` is valid at any step. acme's
`sentry-sweep` would take `{1 = "sous", 2 = "escalate"}` (the tenant's `checks.toml`, the
author's change).

### Firing

- Per job run, like `create_task` and `escalate`: however many checks of one run reach `sous`,
  one hand-off. The hand-off lists every bad check of the job that is not handed yet.
- Once per streak per check: a check already handed (`handed_at` set) is not handed again.
  While the hand-off stands, a check of the job reaching `sous` joins it (its `handed_at` is
  set, the sous is prompted with the new check only).
- No live sous: as `escalate` without a sous (a notification naming the checks, event
  `reaction` with `fallback: "no sous"`).

### What the hand-off does

1. Sets `handed_at` on each handed check (the same field the author's "to sous" sets).
2. Adds the assignment `fix-<job>` for the tenant, unless one is already pending. The ladder is
   the author's word, written in `checks.toml`, so the assignment takes the source the tenant's
   autonomy needs to hire (`gates::assignment_source`: `human` in `command`, `plan` in `plan`;
   none needed in `auto`), as the report's "assign the fix" adds a `human` one today. Event
   `assigned` with `source: "ladder"`.
3. Prompts the sous (in the tenant's language), with: the checks and their messages, the run
   directory, that this is an assignment (`fix-<job>`), to staff it within the tenant's rules
   (tracker task, a cook with `--task fix-<job>`, or decide it needs no fix), and to bring its
   finding back with `kitchen jobs report` if it does not staff a fix (false alarm, needs the
   author). Event `reaction` (`fire: "sous"`).
4. A sous that refuses the prompt (blocked on a dialog, found in the lab) is told on a later
   tick: `check_state.told_at` stays unset until the prompt goes through, and the bus retries
   every tick, one prompt per job, while the check is still bad and not acked (event
   `sous_told`). Earlier hand-offs count as told after the upgrade.

### The fix cook

- A cook whose task is `fix-<job>` is the job's fix cook (the task id is the link; the sous's
  prompt names it).
- Its brief gets one kitchen line (preamble): the task fixes job `<job>`'s checks; run
  `kitchen done --status done` only once the fix is live (deployed where the check looks) and
  checked; kitchen then runs the check at once. Not live yet: say what is left and do not call
  `done`; a fix that cannot go live ends `--status failed` with the reason.

### Verification

- When a `fix-<job>` cook's task ends `done` and the job has a command and a check still bad
  (streak > 0), the bus requests a verification run (`request_verify`, event
  `verify_requested` with the task), once per finished task.
- Its result is handled as today (inspector spec §8): PASS recovers; still bad gives the
  "fix did not hold" question to the author, no new cook, no `escalate`.
- A `fix-<job>` task ending `failed` or the cook closed without `done`: no verification; the
  sous hears of it through "Cooks finished" as today, and the ladder keeps climbing on the
  scheduled runs.

### Further runs while in work

Scheduled runs go on. A FAIL climbs the ladder: `2 = "escalate"` puts the question on the pass
while the sous still works (the author asked: several FAILs in a row go to the human). A PASS
recovers the check as today, whatever the cook is doing.

### The inspector

- New stage **in work**, between "→ sous" and "on the pass" in urgency:
  - `→ sous`: handed, no `fix-<job>` cook at work yet;
  - `◐ in work · <cook>`: a live `fix-<job>` cook of the tenant has not ended its task.
- The STREAK · REACTION column reads `1 · → sous`, `1 · in work`.
- The escalation path gains its steps: `→ sous (ladder)`, `cook <name> at work`,
  `cook <name> done → verify run #N`.
- The ladder line for `sous` reads `1st FAIL  sous`.
- The canvas (`Inspector`) is updated first and shown to the author.

### Ledger

- `check_state` keeps `handed_at` as is. A hand-off by the ladder is told from the author's by
  its event (`reaction` `fire: "sous"` vs `answer`); the path may show `(ladder)`.
- Verification "once per finished task" needs a marker on the task (a column, e.g.
  `tasks.verify_requested_at`): ledger v12. The builder picks the shape.

## Left to the builder

- Exact wording of the sous prompt and the brief line (both languages, `src/lang.rs`).
- How the inspector finds the live `fix-<job>` cook (from the model's agents and tasks).
- Tests: `FakeHerdr` + in-memory ledger for the firing rules, the assignment, the prompt, the
  verify request and the stages; a `kitchen-lab` run before calling it done.
