# Kitchen: an ack holds until something new (incident keys, design, 2026-12-05)

## Why

An ack stops paging a check until its next PASS. Found live: acme `emergency-channel` FAILs
while Slack alerts in a 2 h window are not acknowledged in Slack; the author acked it in
kitchen, and a new Slack alert arriving during that incident would never have reached anyone.
Kitchen does not compare messages, and the message changes every run anyway (it carries the
last alert's time).

The author's choice: the script names what is wrong as keys; a key kitchen has not seen in the
incident lifts the ack and starts a new incident.

## Goals, non-goals

- Goal: an acked check speaks again when its script reports something new, and stays quiet
  while it reports only what was there (or less).
- Goal: scripts without keys behave exactly as today.
- Non-goal: kitchen guessing novelty from messages, diffs or times.
- Non-goal: per-key acks (an ack still covers the whole incident; the keys only decide when a
  new incident starts).
- Anti-goal: a key leaving (an alert acknowledged in Slack, aged out of the window) waking
  anyone.

## Approaches

1. Ack until PASS (today). Misses new alerts. Rejected by the author.
2. Lift the ack when the message changes. Lifts every run on a message with a time in it.
3. **The script gives keys** (chosen): exact, and each script decides what "new" means.

## The envelope

- A new optional field `keys`: an array of strings naming what is wrong, e.g. the Slack `ts` of
  each open alert. Each key at most 200 characters, at most 500 keys per envelope; past either
  limit the envelope's keys are ignored and the run's log says so (`keys ignored: …`).
- Duplicate envelopes of one check: the worst verdict still wins; the keys are the union of
  the check's FAIL, UNKNOWN and WARN envelopes that are not `accept`ed (PASS and N/A keys are
  dropped). The order of the lines changes nothing.
- A result without `keys` (an old script, `missing`, `<job>!run`, a read error) leaves the
  stored keys as they are.

## The state (ledger v14)

The ledger is at v13 (worktrees). v14 adds:

- `check_state.keys` (TEXT, NULL): the keys seen in this incident as a JSON array. NULL means
  "no keyed result yet in this incident"; `[]` is a known empty set.
- `check_results.new_keys` (TEXT, NULL): the keys that started a new incident on that run.

A separate `v13_to_v14` step; the data fills of earlier steps run only when the file passes
through their version. The upgrade test starts from a v13 file with an acked check and a
pending verify and checks both survive. (Codex found that re-running `v11_to_v12` would mark
pending fix tasks checked.)

At most 1000 keys are kept per incident. At the cap, new keys are no longer recorded and no
longer lift the ack; the bus logs `keys_full` once per incident and the inspector's log shows
it. (Dropping old keys would make them "new" again when they return.)

## The rules (react::step, a FAIL or UNKNOWN result with keys)

- `new` = the result's keys minus the stored keys, computed before the stored set grows.
- Stored keys NULL (the first keyed result of this incident, e.g. right after the upgrade or
  when a script starts sending keys): the result's keys become the stored set; nothing is new.
  An incident acked before that keeps its ack (the author acked what was shown then).
- Not acked: the stored set grows; the ladder runs as today.
- Acked and `new` is empty: the stored set grows (a key that left and comes back is not new);
  silent, as today.
- **Acked and `new` is not empty: a new incident.**
  - The old incident ends without a "recovered" notification. Its open sous report question
    closes as `new incident`; its escalation question was answered by the ack.
  - The state starts clean (`CheckState::new`: no `question_id`, `escalated_at`, `cook_id`,
    `handed_at`, `paged_at`, `acked_at`, `triage`), keeps the stored keys plus the result's,
    and the result is applied from streak 0: `since` = now, streak 1, the ladder's first step
    fires (acme: `escalate`, a new pass question).
  - The run's result records `new_keys`; an event `new_incident` {tenant, job, check, run,
    new keys (at most 20)}.
- PASS: recovery as today; the stored keys go with the old state.
- A check the run no longer reports (`forget_gone`): its state and keys go, as today.

### WARN

- A WARN with keys on an acked check does not lift the ack at once: the triage keeps the run's
  keys (`Triage.keys`). Decided `fail`: applied as a FAIL with those keys (the rules above).
  Decided `ok`: a PASS, as today.

### A verification run

- A check that starts a new incident on a verify run gets its ladder as on a normal run (it is
  not the fix that failed). The other bad checks follow the verify rule (no cook, no
  escalation, the "fix did not hold" question), which leaves the re-armed ones out.

### Questions

- The sous report question gets its own key `<tenant>/<job>/<check> report`, so a new
  escalation of the same check never returns an open report question (Codex: insert-or-get on
  one `check_key`).
- A check joining an open escalation (one per bad job run) rewrites the question's text to list
  every check on it with its newest message, and notifies again; `page_after` keeps counting
  from the question's opening. The author never acks a check the text did not show.
- `a` / `kitchen jobs ack` answer only the questions they read before the ack (done
  2026-12-05, `0c0750d`).

## The board (canvas `Inspector`)

- The log of the run that started a new incident: `↻ new after ack: 1712345678.1234, …`
  (at most 3 keys, then `+N`), amber; the inspector loads `new_keys` for the runs it lists.
- The counts follow `acked_at` as today: a re-armed check leaves `acked`, joins `problems`.
- The canvas gets a prop for it before the build.

## acme (other repo, `C:\projects\acme-docs`)

- `scripts/checks/slack_alerts.py`, mode `emergency`: `"keys": [m["ts"] for m in open_]`, the
  whole `open_`, not the `[:8]` the message uses. Mode `payments` may follow.
- The kitchen-sous skill's envelope contract (`templates/`, installed by `install-skills`)
  names `keys`.

## Known limit

- A crash between writing a check's state and firing its reaction loses that reaction (true of
  every reaction today). For a new incident the next run does not re-detect the key; the
  ladder's later steps (acme: the 2nd FAIL's `escalate`) still fire. Not fixed here.

## Changes after implementation (Codex review, 2026-12-05)

- **An acked incident climbs silently.** Before, only `page_me` stopped at an ack; a check
  acked at its 1st FAIL (`notify`) escalated at the 2nd. Now no ladder step fires while the
  check is acked; a new key or a recovery speaks again.
- **A new incident closes the old escalation** if the ack left it open (`ack_check` alone, or a
  "fix did not hold" question opened after the ack) and no other bad check of the job shares
  it. Before, the new escalation could get that question back (insert-or-get by `check_key`).
- **Verification runs:** a check that is not renewed never fires `create_task`, `escalate` or
  `sous` on a verify run, even when a renewed check is in the same run. A triage decided later
  on a verify run judges only the triaged check.
- **The baseline is capped** at 1000 keys like the growth, and reaching the cap fires
  `keys_full`.
- **`WARN → fail`** that starts a new incident marks `new_keys` on the WARN run's result.
- **Migration:** v14 moves open report questions to `<t>/<j>/<c> report`, once. The v9 fill of
  `tasks.reported_at` now runs only when the file passes through v9.
- **Not changed (rulings):** read-modify-write races between CLI commands and the bus (older,
  every command); a check literally named `<x> report`; `keys_full` shown in the inspector
  only when it is the run's only reaction; a checkup that wakes its cook drops `keys ignored`.

## Left to the builder

- Where the union of duplicate envelopes' keys lives (`read_outcome` or `CheckResult`).
- How `Triage.keys` is stored (JSON in the triage column).
- The question-text rewrite's wording (`src/lang.rs`, both languages).
