# Kitchen: a WARN is triaged (design, 2026-12-02)

Canvas: `Inspector`, prop `warn` (`docs/design/canvas/Inspector.dc.html`).

## Why

A `WARN` used to notify once and then stay on the board. Nobody said whether it needed
anything. Found live: `acme/sentry-sweep` showed `▲ WARN` for three runs in a row. Its checkup
cook had written, deep in its thread, that the WARN was stage noise and needed nothing. The
author could not tell from the inspector whether to act.

A WARN is now a question with two answers. **ok**: nothing to do, this run counts as PASS.
**fail**: it needs a fix, and the job's ladder starts as for a FAIL. The script's WARN stays in
the run's log; the decision is recorded beside it with who made it and why.

## Rules

- **Who decides:**
  - a checkup job whose WARN run wakes its cook: the cook. Its brief lists the WARN checks
    and the command.
  - every other job (and a verification run): the tenant's sous. The bus prompts it once
    per run with the run's WARN checks.
  - a checkup whose cook the gates refuse (daily budget spent, no free slot; 2026-12-05): the
    sous, at once, instead of waiting an hour for a cook that may never come. Its triage then
    names the sous, and the cook's brief, if it is hired later, leaves those checks out. The
    board shows the refusal in red: the job row `◌ cook not hired`, the TRIAGE path
    `◌ cook not hired: <why>`, and the top bar `● budget spent: <tenant>` for a tenant over
    its daily budget (canvas `Inspector`, prop `warn = cook not hired`). Found live: nova's
    `sentry-sweep` WARN waited for a cook queued on a spent budget.
- **The command:** `kitchen jobs triage <job>/<check> ok|fail --why "..."`.
  - A sous names a check of its own tenant.
  - A cook names a check of its own job, in its own tenant.
  - The human and the chef name `<tenant>/<job>/<check>`.
  - `--why` is required: it is what the board shows.
- **Applying a decision:** the bus applies it on its next tick, through the ladder, as if the
  script had said PASS (ok) or FAIL (fail).
  - ok: a streak ends (recovered).
  - fail: the streak climbs and the ladder fires (`create_task` hires a cook whose brief
    carries the reason).
- **Scope of ok:** one run only. The next WARN is triaged again. A WARN that keeps coming back
  means the script needs a fix, and whoever triages should say so.
- **Nobody decides in 1 h:** the bus opens a pass question for the check: "ok: nothing to do"
  / "fail: it needs a fix". It is filed under the sous, else the cook, else the chef. Without
  any agent the bus only notifies. Answering it is a decision by the human.
- **A later run settles a waiting triage:**
  - PASS or FAIL from the script ends the triage and closes its question;
  - another WARN keeps the triage that is still waiting (no second prompt);
  - a WARN after a decided triage starts a new one.
- **Paused or accepted:** a paused check (`holds`) or an accepted result starts no triage. A
  triage waiting when its check is paused keeps waiting and does not go to the pass.
- **No notification on WARN:** the old one-time WARN notification is gone. The pass question
  notifies, as every pass question does.

## Ledger (v11)

`check_state.triage`: JSON, `NULL` when there is no triage. Fields:

| Field | What |
|---|---|
| `run` | the WARN run |
| `since` | when the WARN came |
| `to` | `cook` / `sous` |
| `qid` | the pass question, once it is opened |
| `decision` | `ok` / `fail` |
| `by` | who decided: `sous`, `cook #15`, `you`, `chef` |
| `why` | the reason given |
| `at` | when the decision came |
| `applied` | the bus applied it |

## Board (canvas `Inspector`, prop `warn`)

- **Row, waiting:** `▲ WARN`; REACTION `triage · cook at work` / `triage · → sous` (amber),
  or `triage · on the pass` (red).
- **Row, decided:**
  - ok: `✓ PASS`, REACTION `WARN → ok · <by>`;
  - fail: `✕ FAIL`, then the ladder as usual.
- **Ladder:** a `WARN · triage: ok / fail` step on top, lit while the triage waits.
- **TRIAGE section:** first a note (what it waits for; ok: this run counts as PASS, fail: the
  ladder starts), then the path:
  - `▲ WARN from the script`;
  - `→ cook` / `→ sous`;
  - `asks you: #N` after 1 h;
  - the decision with its reason.
- **Buttons on a waiting WARN:** `[✓ ok o] [✕ fail x]`. The board asks for the reason in the
  input box.
- **Header:** `verdicts: scripts · a WARN is triaged: ok or fail · green is silent`.
