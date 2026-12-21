# Kitchen inspector: a tree of all tenants (design)

Date: 2026-12-04. Canvas: `Inspector`, prop `mode` (`tenant` | `tree`), `selected = tenant row nova`.
Extends the inspector design (`2026-11-23-kitchen-inspector-design.md`, §11 fold and filter).
Reviewed by Codex on 2026-12-04; its findings are folded in (marked *review*).

## Why

The author watches checks across many tenants. The inspector shows one tenant at a time, so
seeing what is wrong anywhere means clicking through every tenant in the sidebar. The tree puts
every tenant's jobs and checks in one table; `f` (all / problems) then answers "what is wrong
anywhere" at a glance.

## Goals

- One table with every tenant's jobs and checks, tenants on top.
- The existing fold and the `all` / `problems` switch work across tenants.
- The tenant's pause stays reachable, but only from the tenant's own row.

Non-goals: new data, new ledger columns, a bus change; sorting tenants by state; saving the
mode across board restarts.

Anti-goals: a tree that hides a bad check (a folded tenant always says `K bad`); one tenant's
fold, selection or action landing on another tenant's row.

## Approaches

- **A. An `all` row in the sidebar** that switches the table to the tree. Keeps the sidebar.
- **B. A tree mode (`t`)**: the sidebar goes, the table is the tree. **Picked by the author**:
  more room, one place to look.
- **C. Bad checks listed under each tenant in the sidebar.** Cheap, but only problems, not all.

## The design

### Switch

`t` and the top bar's segments `by tenant | tree` (right of the totals, like the brigade's
`all levels | one level`; since 2026-12-05, before that a header button `⊟ tree t`) flip the
inspector tab between the per-tenant view (today) and the tree. The mode lives in the board's memory
until it restarts; the per-tenant view is the default.

### Layout in the tree

- No sidebar (and under 100 columns, no tenant strip); the table takes the left, the detail
  stays on the right (below the table under 100 columns, as today). The all-paused banner stays
  on top as today.
- Header: `all tenants  9 tenants · 16 jobs · 38 checks`, then the tenant's pause
  button (only on a tenant row, below), `‖ pause all`.
- The summary line (bar, counts) and the `all` / `problems` switch count every tenant. Since
  2026-12-05 the switch sits in the top bar after `by tenant | tree`, as segments with their
  counts (`all 38 | problems 3`, the problems count red).

### Which tenants, and their key

The tenants are `m.insp_tenants` in its order (`kitchen.toml` order, the chef home last). The
chef home is there when it has jobs **or a job file entry** (a first `kitchen.toml` jobs section
that does not parse still gets a row) *(review)*. A row's key is the tenant id: `chef` for the
home (commands, folds, pauses use `chef`); its label and chip are what the sidebar draws today
*(review)*.

### What is bad (one count) *(review)*

A tenant's numbers in the tree come from its rows (`inspector::rows`, before fold and filter),
not from `check_state` counts: a paused check's newer verdict and a triage decision live in the
rows only.
- `bad` of a tenant = its rows for which `inspector::bad` holds (FAIL, WARN, UNKNOWN, not
  accepted), counting a job row only when it stands for a single check (a job with several checks
  counts its checks). A job file error counts as one more problem.
- `K bad` on a folded tenant, its visibility under `problems`, its detail's `NEEDS A LOOK`, and
  the summary line's counts in the tree all use this count.
- Its worst verdict (STATUS) is the worst among those rows, in `Verdict`'s order (FAIL >
  UNKNOWN > WARN > PASS), the same order as the per-tenant sidebar.

### Rows

- A tenant row: caret, chip, name (bold cream); STATUS its worst verdict (`✕ FAIL`, `✓ PASS`;
  `—` while it has jobs but no results yet, or no job file; `‖ paused` when held); REACTION its
  bad counts (`1 fail · 1 warn`, red with a fail, amber otherwise; `tenant paused` / `all paused`
  when held).
- Folded: `▸ ACM acme  3 jobs · 6 checks` (`· K bad` in red when any).
  - A tenant with jobs but no results yet: `▸ NOV nova  1 job · no results yet`; it opens, so `r`
    reaches its jobs *(review)*.
  - Without a job file: `HRB harbor  no checks`, no caret.
  - A job file that does not parse: `file error` in red after the name, its jobs (the last ones
    loaded, the scheduler keeps them) under it *(review)*.
- When the name column is too narrow for name plus `K bad`, the name is cut, never the `K bad`
  *(review)*; the same rule for a folded job's `N checks · K bad`.
- A tenant starts open when it has anything bad (above), else folded. `Space`, `←` / `→` or a
  click on the caret flips it; the choice sticks per tenant, as a job's does. The click target is
  where the caret is drawn (a job's caret in the tree is two columns to the right) *(review)*.
- Under an open tenant: its job and check rows as today, indented two columns; jobs fold as
  today.

### Row identity *(review)*

Every row has a key: `Tenant(t)`, `Job(t, job)`, `Check(t, job, check)` (a check under its
job). A job with one check is a `Job` row that also names its check (as today: `p` and `r` act on
the job, `a` and triage on the check).
- "Is this a check under its job" compares tenant and job, never the job name alone (two tenants
  may both have a job `server`). The same for the `└─` of a job's last check, and the fold state
  (`(tenant, job)`, as today, plus `tenant` for a tenant's fold).
- The selection is kept as a key, not an index. After every model refresh, fold, `f` or `t`,
  the index is found again from the key. If the key's row is no longer shown, the selection moves
  to its job's row, else its tenant's row, else the first row. This holds in the per-tenant view
  too.
- Mouse targets carry the key (`InspRow`, `InspFold`), so a click and a double click act on the
  row that was drawn under the pointer, even if the list changed between them.

### Problems (`f`)

A tenant with nothing bad (above) is gone; under the rest, the rule of §11 (only bad checks and
the jobs above them). Nothing bad anywhere: `✓ nothing to look at in any tenant · N checks pass ·
f shows all`; then the selection is empty, the detail says `select a job`, and row keys do
nothing.

### Focus on a tenant row

- The header gets `‖ pause <tenant> P` (`▶ resume <tenant>` when the tenant has its own pause);
  `P` pauses or resumes the tenant's own pause, as today.
- The detail is the tenant's summary:
  - title the name, kind `tenant`; the sub line its `tenant_line` (file · jobs · checks · prod,
    or the file error in red);
  - a message: `2 of 21 checks need a look.` / `All 21 checks pass. Kitchen stays silent.` /
    `1 job, no results yet: r runs it now.` / `No checks yet: a .kitchen/checks.toml in the repo
    adds them.`;
  - held by its own pause: `Tenant nova paused at 14:02: nothing runs. Resume with P.`; held by
    the all pause: `All checks paused at 14:02: resume them with ▶ resume all above.` (P would
    only add the tenant's own pause) *(review)*;
  - `CHECKS · WORST FIRST`: one block per check, in the order FAIL, UNKNOWN, WARN, PASS; when they
    do not fit, the head is kept and the tail ends `+N` *(review)*;
  - `NEEDS A LOOK`, a line per bad row (`✕ FAIL  backups.heartbeat · job server`), or `JOBS`, a
    line per job when nothing is bad;
  - the button `‖ pause <tenant> P`.
- `r`, `p`, `a`, `o`, `x`, `⏎` on a tenant row do nothing; the status line says `select a job or
  check`.

### Focus on a job or check

No tenant button in the header; `P` does nothing and the status line says `select a tenant row
to pause it`. The rest works as today (the row knows its tenant). A row held by its tenant's
pause says `Tenant nova paused at 14:02: nothing runs. Resume it on the tenant's row (P).` in the
tree (today's `Resume with the button above` in the per-tenant view) *(review)*.

### Keys

`↑↓` rows; `←` / `→` fold / open the selected tenant or job (in the per-tenant view they still
step through tenants); `Space` fold; `f`, `r`, `p`, `a`, `o`, `x`, `⏎` as above; `t` switches
mode. The footer and the `F1` help name `t` and say `P` acts on a tenant row in the tree.

### Switching keeps the place *(review)*

- Into the tree: the selected row stays selected; its tenant and its job open if they were
  folded (by hand or by default).
- Back to the per-tenant view: the sidebar's tenant becomes the selected row's tenant; a job or
  check stays selected; from a tenant row, the selection goes to that tenant's first row.
- After `f`, the selection follows the rule in Row identity.

## Constraints

- Pure view-model code in `src/tui/inspector.rs`, drawn in `src/tui/view/inspector.rs`, keys
  in `src/tui/app.rs`; TDD with the existing `insp_model` fixtures.
- No ledger or bus change, no live-ledger migration: a board reload is enough.

## Acceptance cases *(review)*

- Two tenants each with a job `server`: one with several checks and an escalation, the other
  with one check and a run request. Folding, selecting, `p`, `r`, `a` and a double click each act
  on the right tenant's row.
- A paused check whose newest run is FAIL while its stored state is PASS: its tenant stays under
  `problems` and says `1 bad` when folded.
- A tenant whose only job has no results yet: it opens, and `r` on its job requests a run.
- A tenant whose job file does not parse: it stays under `problems`, with `file error`.
- `f` while a green tenant's row is selected: the selection moves to a shown row, the header has
  no button of the hidden tenant.

## Left to the builder

- How a tenant row is represented in the row list (a variant, or a field on `InspRow`).
- Exact column widths and cuts at narrow widths, following §11 and the per-tenant table.
