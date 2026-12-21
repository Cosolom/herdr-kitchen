# Kitchen — pausing checks at four levels (design, 2026-12-01)

Approved by the author on 2026-12-01 from the canvas (`Inspector.dc.html`, prop `pause`).

## Why

The author wants a button to stop checks:
- **all of them:** "I am updating prod, stop everything";
- **one check:** "CWT is under maintenance, leave me alone, keep checking the rest".

Today only a job can be paused (`p`, `kitchen jobs pause <tenant>/<job>`), from the keyboard.

## Levels

| Level | Where | What stops |
|---|---|---|
| all | inspector button `‖ pause all` (mouse only, no key) | every tenant and the chef: no script runs, no reaction fires |
| tenant | button at the tenant line, `P` | the same, for one tenant |
| job | detail button, `p` on a job row (as today) | the job's script does not run; its checks keep their last verdicts |
| check | detail button, `p` on a check row | the job still runs it; the result is recorded and shown, but climbs nothing |

"Climbs nothing" means none of these fire: `notify`, WARN, `create_task`, `run_runbook`,
`escalate`, `page_me`, a repeated page, or recovery. The check's streak and escalation are
left as they were. On resume the streak continues where it stopped, which keeps an open
escalation tied to it, so it is still closed on recovery.

### Under an all or tenant pause

- Cooks at work finish.
- Open escalations stay on the pass.
- A run that was already running when the pause began records its results, as if its checks
  were paused.
- Queued job runs and run requests are dropped, as for a paused job.
- A queued `create_task` cook waits.
- Repeated pages stop.

### Resume

- Every level is a separate switch.
- Resuming all or a tenant does not resume a job or check paused on its own.
- The chef's jobs fall under "all".

## Storage

Ledger v8 adds the table `holds(tenant, job, check_id, at)`:

| Row | Means |
|---|---|
| `tenant = '*'` | all paused |
| `job = ''`, `check_id = ''` | a tenant paused |
| all three columns set | one check paused |

A job pause stays in `jobs.paused`.

The migration is additive (`CREATE TABLE IF NOT EXISTS`). The live ledger migrates on reload,
which is the author's call.

## CLI

```
kitchen jobs pause|resume --all
kitchen jobs pause|resume <tenant> | <tenant>/<job> | <tenant>/<job>/<check>
```

- Only the human or the chef may run them; agents are refused, as today.
- `kitchen jobs` lists the holds.

## TUI (terminal adaptation of the canvas)

- **Tenant line** above the table, on the right: `[‖ pause <tenant> P]` and `[‖ pause all]`.
  When paused they read `[▶ resume …]` in amber. A tenant pause adds `‖ paused at HH:MM`.
- **All paused:** an amber line at the top of the inspector:
  `‖ all checks paused at HH:MM · no script runs, no reaction fires · cooks at work finish`
  `[▶ resume all]`.
- **Tenant list:** a paused tenant shows `‖` in amber instead of its verdict glyph.
- **Rows:**
  - a paused job, or one under an all or tenant pause, shows `‖ paused` in STATUS;
  - a job under an all or tenant pause also gets `all paused` or `<tenant> paused` in
    STREAK · REACTION;
  - a paused check shows `‖ paused`, with `<verdict> · silent` in STREAK · REACTION.
- **Detail:** a line of buttons under the subtitle, also clickable:
  - a job: `[↻ run now r] [‖ pause job p]`;
  - a check: `[‖ pause check p] [ack a]`.

  The message says what the pause means for the selected row.
- **Footer and help:**
  - `p pause / resume job or check`;
  - `P pause / resume tenant`;
  - the mouse line names the buttons.

## Approaches considered

- **Chosen: a `holds` table plus the existing `jobs.paused`.** Each level is its own switch,
  and resume restores exactly what the author paused one by one.
- **Pause every job of the tenant or kitchen (bulk `jobs.paused`):** no schema change, but
  resuming all would also resume jobs the author had paused on their own. Rejected.
- **A check pause as `accept`:** that lives in the tenant's `checks.toml`, which the author
  edits, and it hides only one verdict. Rejected.
