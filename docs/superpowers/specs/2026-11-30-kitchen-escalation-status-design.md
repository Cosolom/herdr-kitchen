# Kitchen: escalation status and the sous's report — design

Date: 2026-11-30. Extends the inspector spec (`2026-11-23-kitchen-inspector-design.md` §8).

## Why

Found live on 2026-11-30 (acme, `emergency-channel`):

- The check FAILed, kitchen escalated it (#3), the author answered "to sous".
- The sous investigated within a minute and found a false alarm. It needed two decisions from
  the author: an ack, and a task to fix the check's script.
- It wrote that only in its own thread. The pass showed 0, the inspector still said
  "on the pass: #3" (an answered question), and the author concluded nobody took it.

Two gaps:
1. The inspector does not say where an escalation is.
2. The sous has no way to bring its finding back except the chat.

The kitchen rule is that everything an agent waits on lands on the pass.

## Goals

- The inspector shows each escalation's path: when it was asked, handed to the sous, reported,
  asked again, acked, recovered.
- A sous that finished with a handed check records its finding in one line, visible in the
  inspector.
- If the check is still bad, the report puts a question on the pass with the decisions the
  author can make. Kitchen carries out the chosen one (ack, assign the fix) deterministically.

## Non-goals

- No change to the ladder (one escalation per streak stays).
- No new autonomy rule: the sous still may not ack, and in `command` mode it still may not
  hire without an assignment. The author's answer on the pass is the assignment.
- No free-form chat relay: the sous's thread stays where it is.

## Approaches

1. **Derived status only:** the inspector reads the question and the sous's state. Cheap, but
   it cannot show what the sous concluded and it does not bring decisions back to the pass.
2. **The sous asks with AskUserQuestion:** the question reaches the pass, but the author's
   answer goes back as text. The sous would then have to ack or hire on its own word, which
   kitchen cannot check.
3. **A report command that kitchen owns (picked):** `kitchen jobs report` records the note
   and opens a kitchen check question whose options kitchen executes.

The author asked for both: the status (1) and the report (3). Option 2 is out because kitchen
cannot verify what the sous does with a text answer.

## Design

### The report

```
kitchen jobs report <job>[/<check>] --note "<one line>" [--fix "<what to change>"]
```

- **Who may run it:** only the sous of the job's tenant, from its pane. The check may be named
  without `/<check>` when the job has one check, as for `ack`.
- **What it records:** `check_state.note`, `noted_at`, and an event `check_report`.
- **When it asks:** if the check is still bad (streak > 0) and not acked, kitchen opens a check
  question on the pass, owned by the human. The previous escalation is answered, so the
  per-check uniqueness allows it. The text is `sous <tenant> on <job>/<check>: <note>`, and
  with `--fix` also `Fix: <fix>`.
- **The options:**
  1. `Ack: stop paging, keep watching`.
  2. `Ack and assign the fix to sous`, only with `--fix`. Kitchen acks, adds a human
     assignment `fix-<job>` with the fix as its note (as `kitchen assign --note` does), and
     prompts the sous "assigned".
  3. `Assign the fix, keep watching`, only with `--fix`. As 2, without the ack.
  4. `Run the check now: a PASS closes this` (added 2026-12-03; option 2 without `--fix`).
     Kitchen requests a run of the job, as `kitchen jobs run T/JOB` (a paused job refuses).
     The question stays open: a PASS recovers the check and closes it as `recovered`, a bad
     run leaves it for another answer. Found live: a sous found a FAIL transient by a manual
     rerun, which the ledger never sees, and the only option left was ack.
  5. Free text: goes to the sous as a prompt, as for an escalation.
- **When it does not ask:** if the check recovered or was acked, the note is recorded and no
  question opens.
- The question id is kept in `check_state.report_qid`. Recovery closes it as `recovered`, like
  the escalation.

The prompt that hands an escalation to the sous ends with:

> When you are done, run `kitchen jobs report <job>/<check> --note "..."` (add `--fix "..."` if
> the check or the system needs a change). Do not leave the finding only in this chat.

The kitchen-sous skill gets a section "Escalated checks":
- investigate read-only within this tenant's rules;
- do not fix anything yourself;
- report with `kitchen jobs report`.

### The status in the inspector

The detail panel's `on the pass: #N` line becomes an `escalation` block, newest last. It is
built from the escalation question, `check_state` and the report question:

```
escalation #3
  15:37 on the pass
  15:45 → sous acme
  15:46 sous: false alarm: alerts accepted by root in-channel, the script misses it
  15:46 asks you: #4                      (red while open)
  16:02 ack                               (or: assigned fix-emergency-channel)
```

- A line appears only once its step happened.
- An open question is red. A question the author snoozed shows `snoozed till HH:MM`.
- **The row's REACTION column** shows where the escalation is once it exists: `on the pass`
  (red), `→ sous`, `sous asks` (red), `acked` (dim). Otherwise it shows the ladder word, as
  today.

### Ledger

Schema v7: `check_state` gets `note TEXT`, `noted_at TEXT`, `report_qid INTEGER` and
`handed_at TEXT` (set when the author hands the escalation to the sous; the "→ sous" step). The
migration is additive and idempotent, like v2–v6.

A report while the escalation question is still open (the sous noticed the check itself) closes
that question as `reported` and opens the report question in its place.

### The inspector tab matches the canvas

The author compared the live tab with `Inspector.dc.html` on 2026-11-30: it does not look like
the design. Fixed with this work, since the detail panel is rebuilt anyway.

**Tenant list:**
- order per the canvas: verdict glyph, badge, name, counts;
- the counts are compact `7·0·1·0` (✓ ▲ ✕ ? in the header `TENANT · ✓ ▲ ✕ ?`), so the names
  are no longer cut to 8 characters;
- the selected tenant gets a cream `▌` bar on the left, as the canvas's left border.

**Above the table:** a tenant line: badge, name, `.kitchen/checks.toml · N jobs · N checks`,
and `prod: read (<jobs>)` when any job has it.

**Table:**
- the JOB / CHECK column is as wide as its longest name (plus 2) and at most 40 columns. The
  other columns follow it, not the right edge;
- job names are bold cream, checks plain text;
- the selected row gets the cream `▌` bar as well as the background;
- the reaction column drops the `×`: `2 · escalate`, as on the canvas.

**Detail panel**, in the canvas's order:
1. **Title:** verdict glyph, the check (or job) name in bold cream, then dim `check · job <job>`.
2. **Sub line, dim:**
   - `severity p1 · <command> · run HH:MM · 4.2s`;
   - for a checkup, `skill <skill>`;
   - for a routine, the schedule.
3. **The message,** word-wrapped (at most 4 lines), not cut to one line.
4. **`LAST RUNS`:** one block `█` per run in its verdict color (green, amber, red), a space between blocks, `·` for none; when narrow, the oldest runs drop (canvas `Inspector`).
5. **`REACTION LADDER`:**
   - every step as `1st FAIL  escalate`;
   - reached steps marked `fired`;
   - the current one `◀ now` on the selected background;
   - `3rd or 30m` when `page_after` is set.
6. **`ESCALATION #N`** (above).
7. **`LOG`:**
   - time, a colored status (`FAIL`, `ok`, `→`) and the message;
   - runs carry their worst check message or reason;
   - reactions get their time;
   - a cook's thread replaces the log as today.
8. **`LINKED`:** the cook (`cook <name>` and its state) and the open pass question (`pass #N`
   and its text). The `⏎ <run path>` line stays (a terminal adaptation: Enter opens it).

**Kept as terminal adaptations:**
- the global header with today's totals, instead of the canvas's slogan;
- one-row lines instead of 34 px rows;
- the narrow layout under 100 columns.

## Left to the builder

- The exact wording and colors follow the canvas (`Inspector.dc.html`, the `escalation` prop).
- Where the answer handler for report questions lives: next to `inspector/answer.rs`, keyed
  by the question being a report (`report_qid`), not by its text.
