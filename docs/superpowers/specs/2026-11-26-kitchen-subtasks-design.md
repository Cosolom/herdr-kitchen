# Kitchen: a cook's subtasks (design)

Status: implemented, 2026-11-26 (plan `docs/superpowers/plans/2026-11-26-kitchen-subtasks.md`).
- Visual design: `docs/design/canvas/Subtasks.dc.html`, approved by the author on 2026-11-26.
- Revised after a Codex review on 2026-11-26 (§13).

## 1. Why

Some tasks a cook carries are umbrellas: SEO, SECURE. In the tenant's tracker such a task has
child tasks, sometimes several levels deep. The author wants to see on the board how far an
umbrella has got without opening the tracker:
- a progress bar on the cook's row;
- the subtasks beside the cook's thread, flattened into one list, each with a checkbox, status,
  time spent and close date.

## 2. Goals, non-goals, anti-goals

- **Goals:**
  - read a task's subtask tree from the tenant's tracker without spending tokens;
  - show progress on the brigade row and the list in the thread's right panel;
  - keep the data fresh while the cook is idle.
- **Non-goals:**
  - editing subtasks from the board;
  - subtasks on cards, in history or on the pass;
  - progress for a sous or the chef;
  - kitchen-side tracker adapters;
  - a refresh key.
- **Anti-goals:**
  - kitchen calling tracker APIs itself;
  - subtask data reaching a tenant agent (sous, cook, commis). The data lives in the ledger and
    on the board. The chef may open the board (`board_allowed`), as it may today: it already
    sees every tenant by design;
  - one tenant's script seeing another tenant's task;
  - tracker output left in a tenant repo.

## 3. Approaches (the author picked 1)

1. **A tenant script that kitchen runs** (picked). Deterministic, no tokens, fresh while the
   cook idles. Costs one script per tracker.
2. **The cook pushes a snapshot** (`kitchen subtasks --file`). No scripts, but it spends tokens
   and goes stale when the cook forgets.
3. **Kitchen reads tracker APIs.** Needs adapters and tracker tokens inside kitchen. The base
   spec rules this out: trackers stay in the tenant's own skills.

## 4. Config

Tenant keys in `kitchen.toml`:

```toml
subtasks_cmd = ["bash", "scripts/kitchen-subtasks.sh"]   # argv; runs in the tenant root
subtasks_every = "5m"                                     # optional; default 5m
```

- Without `subtasks_cmd`, the tenant has no subtasks and nothing changes on its rows.
- Config load rejects:
  - an empty `subtasks_cmd`;
  - `subtasks_every` below `1m`. It uses the inspector's duration syntax (`parse_duration`),
    which alone would accept `1s`.
- Config load also rejects duplicate tenant ids. The tenant id keys the stored lists, and today
  `Config::tenant` silently takes the first match.

## 5. The script

### Running it

- **Runner:** its own `OsProcs` instance (the `Procs` trait from `src/inspector/runner.rs`),
  owned by a new `Subtasks` poller in the bus. It is not the inspector's runner, and nothing
  goes into `check_runs`.
  - The inspector's `finished()` looks a result up in `check_runs` before it reads `purpose`,
    so a shared runner would drop or misroute subtask results.
  - The poller numbers its runs itself, in memory.
  - Windows: a bare `bash` resolves on PATH to Git bash, skipping WSL's launcher, as for jobs.
    If no such `bash` is found, the run fails with "bash not found on PATH (Git bash)"; it
    never falls back to the bare name.
- **Timeout:** 60 s, after which the process tree is killed.
  - The deadline is checked on the bus tick, like jobs. While the bus is reconnecting to Herdr
    a run may finish late. That is accepted: the data is display-only.
- **Run directory:** `<home>/.state/subtasks/<run number>/` (stdout, stderr). It is never named
  after the task id and is never inside the tenant repo. It is deleted once the result is
  parsed.
- **Output limit:** stdout is read up to 1 MB. A longer output fails the run.
  - Stderr is kept only as its first line (up to 200 chars) for the error message.
  - Unbounded file growth during the 60 s is the inspector's existing limit too; it is not
    addressed here.

### Inputs

- **Env:** `KITCHEN_TENANT` and `KITCHEN_TASK` (the cook's `task_id`). `KITCHEN_JOB`,
  `KITCHEN_RUN`, `KITCHEN_OUT` and `KITCHEN_PROD` are not set; the runner gains a way to choose
  its env set per spec.
- **Cwd:** the tenant root.
- **Credentials:** the rest of the environment is the bus's, as it is for jobs and for the
  tenant's own skills. The script reads its tracker credentials from its own config in the
  tenant repo or from env, exactly as the tenant's skills do.

### Output

Stdout is one JSON object:

```json
{"source": "youtrack",
 "items": [
   {"id": "HRB-707", "parent": "HRB-705", "title": "Semantic core", "state": "done",
    "spent_min": 340, "closed": "2026-11-19", "url": "https://yt.example/issue/HRB-707"},
   {"id": "HRB-731", "parent": "HRB-707", "title": "City clusters", "state": "done",
    "spent_min": 125, "closed": "2026-11-19"}
 ]}
```

- **`items`:** every descendant of the task, at any depth, in tracker order.
  - `parent` is the immediate parent's id; for a first-level child it is the root task's id.
  - `id` is unique. The root task itself is not an item.
- **`state`:** one of `done`, `in_progress`, `review`, `blocked`, `open`. The script maps
  tracker states onto these.
- **Optional:** `spent_min` (non-negative integer), `closed` (`YYYY-MM-DD`), `url`, `source`
  (a short label, default "script").
- **Empty list:** `{"items": []}` means the task has no subtasks. It is a success.

### Errors

A run fails on any of:
- a non-zero exit, a start failure, or a timeout;
- invalid JSON or output over 1 MB;
- a missing `id`, `parent`, `title` or `state`;
- an unknown `state`;
- a duplicate `id`, or an item whose `id` is the root task.

The message is short: "exit 1: 401 Unauthorized" or "item HRB-9: unknown state \"wip\"". The
last good list stays. Nothing goes to the pass: this is display data, not a check.

## 6. When it runs

- **What is polled:** the set of unique (tenant, task_id) keys over open, pane-bound agents
  where:
  - `role = cook`;
  - `job IS NULL`, so not the inspector's scheduled cooks (their `task_id` is
    `<job>-MMDD-HHMM`, not a tracker id);
  - `trim(task_id)` is not empty;
  - the tenant has `subtasks_cmd`.

  Two cooks on one task share one key and one poll.
- **When:**
  - a key that newly enters the set is run on the next tick;
  - after that, every `subtasks_every`, counted from the last attempt (success or failure). A
    broken command therefore runs no more often than a working one.
- At most one run per key at a time.
- **Generations:** each key carries a generation that goes up when the key leaves the set. A
  result is written only if its key is still in the set with the generation it started under.
  A run for a closed cook, or for a task id that left and came back, is discarded. A key that
  comes back starts a fresh run.
- **When the key leaves the set:** the stored list stays in the ledger. A running process is
  left to finish or time out, and its result is discarded.
- **Pruning:** once an hour the poller drops lists that are not polled and were last tried
  more than 30 days ago.
- **Run directories:** a new bus clears `.state/subtasks/` at start, since a killed bus leaves
  its run directories behind.

## 7. Ledger

Schema v4, with a migration `v3_to_v4` in `src/ledger/migrate.rs`. Changing `schema.sql` alone
reaches only new ledgers. A test upgrades a filled v3 ledger and keeps its rows.

- **`subtask_lists`:** `tenant`, `task_id` (primary key together), `source`, `ok_at` (last
  success, null until one), `tried_at` (last attempt), `error` (null after any success).
- **`subtasks`:** `tenant`, `task_id`, `idx` (primary key together), `id`, `parent`, `title`,
  `state`, `spent_min`, `closed`, `url`.
- **On success**, one transaction replaces the task's `subtasks` rows and sets `source`,
  `ok_at`, `tried_at`, and `error = null`. An empty list counts as a success.
- **On failure**, the `subtask_lists` row is upserted with `tried_at` and `error`; the rows are
  kept. A first failure therefore already has a row the board can show.
- The board reads rows only for a selected cook's own (tenant, task_id), and only for tenants
  that still have `subtasks_cmd` in the config it loaded.

## 8. Flattening

Kitchen turns the parent links into one list. It runs over the stored rows on the board and
is bounded.

- **Ancestor chain:** each item's ancestors below the root, walked iteratively up `parent`.
  - The walk stops at the root, at an id not in the list (an orphan: no further prefix), at a
    cycle (an id seen twice), or at 16 levels.
  - The prefix is built only for visible rows and cut to the title column's width.
- **Order:** `in_progress`, `blocked`, `review`, `open`, then `done`; tracker order within a
  state. A rule separates the open items from the closed ones.
- **Progress:** done ÷ all items, parents included (canvas: 7/12). The bar and count show only
  for a non-empty list.

## 9. Board

As drawn on the canvas.

- **Brigade table:** a `subtasks` column with a bar plus `7/12`, green when all items are done.
  - The column is shown only when some cook has a non-empty list.
  - Its width comes from the table's actual area, not the terminal's, since the side pass takes
    44 columns at 140 wide. Below about 100 columns it keeps only `7/12`.
- **Right panel of the thread:** two tabs.
  - `● question`: only while the agent has a question on the pass (`m.pass` row for its
    agent id, as `thread.rs` finds it today). A red row without such a question (Herdr
    `blocked`) gets no question tab.
  - `tasks 7/12`: when the cook's key has a `subtask_lists` row with items or an error.
  - Selecting an agent opens the question tab if there is one, else tasks. If the question
    goes away while selected, the panel switches to tasks.
  - `s` switches tabs; so does a click on a tab. With neither tab the panel is hidden, as
    today.
- **Tasks tab:**
  - **Header:** the root id, a progress bar, `7 of 12 closed`, the total spent, and the source
    with the age of `ok_at` (`youtrack · 2 min ago`).
  - **Errors:** the latest error, in amber, under the header: `failed 3 min ago: <message>`.
    With no good list yet, the error is all the tab shows.
  - **Columns:** box glyph (`[x]` done, `[~]` in progress, `[?]` review, `[!]` blocked,
    `[ ]` open; each its own color), id, dim parents then title, status, spent (`3h 10m`, `—`
    when absent), closed (`11-18`).
  - **Scrolling:** the list scrolls with the mouse wheel over the panel (hit-tested by area).
    The wheel elsewhere keeps its meaning. Clicks map to the visible rows after scrolling.
  - **Links:** clicking a row opens its `url` in the browser only if it is an absolute `http`
    or `https` URL with a host. It goes to the system opener without a shell. Any other value
    is ignored and the row stays readable.
- **Narrow screens:**
  - Today the side panel needs 110 columns (`SIDE_MIN_TOTAL`). The tasks tab drops the spent
    and closed columns before it cuts titles.
  - Below the threshold the panel is hidden. The brigade column still shows `7/12`, and `s`
    does nothing.
  - Tests at 99, 109 and 140 columns.

## 10. Calls made by Claude (please check)

- The script prints a flat list with `parent` links; kitchen builds the ancestor chains. Scripts
  stay simple and the flattening is tested once, in kitchen.
- Five fixed states. An unknown state fails the run rather than guessing.
- Progress counts parents and children alike (canvas: 7/12).
- No refresh key: a poll every `subtasks_every`, plus one run when a key appears. `s` is the
  only new key.
- A row click opens the url. There is no keyboard focus inside the panel (the canvas footer
  says "click a row").
- Script failures stay on the board and never reach the pass.
- The chef may still open the board and so see subtasks. Sous and cooks cannot.

## 11. First tenant

acme (YouTrack) got the first script on 2026-11-26.
- It is `scripts/kitchen-subtasks.sh` in `acme-docs`: `Subtask` links, GET only, the
  repo's `.env` token.
- It is wired in the live `kitchen.toml`.

nova (ClickUp) is next. Lab tests use a stub script with fixed JSON.

## 12. Tests that pin the risky parts

- **Inspector isolation:** a subtask run and an inspector run finishing on the same tick with
  the same numeric id: each lands in its own place, and `check_runs` is untouched.
- **Which agents are polled:** a scheduled cook (`job` set) and a cook with a blank `task_id`
  are not polled.
- **Generations:**
  - two cooks on one task make one poll;
  - closing one keeps polling for the other;
  - closing both, then a new cook on the same task id, discards the old run's late result.
- **First failure:** a row with an error and no items, and the tab shows it. A later empty
  success clears the error and hides the tab.
- **Bad output:** a duplicate id, the root as an item, an unknown state or 1 MB + 1 byte each
  fails the run and keeps the last good list.
- **Flattening:** a deep chain (1000 levels) and a cycle both stay bounded. An orphan gets no
  prefix.
- **Links:** `file:///…`, `javascript:…` and a relative url are ignored on click.
- **Migration:** a filled v3 ledger upgrades to v4 and keeps its rows.
- **Config:** duplicate tenant ids, an empty `subtasks_cmd` and `subtasks_every = "30s"` are
  each rejected.
- **Windows:** with no Git bash on PATH, a bare `bash` fails clearly.

## 13. Review log

Codex review, 2026-11-26. Confirmed and folded in:

| Finding | Fix |
|---|---|
| Shared runner results are looked up in `check_runs`. | Own runner. |
| Scheduled cooks' task ids are not tracker ids. | `job IS NULL`. |
| Schema v4 needs a migration. | `v3_to_v4`. |
| A first error had nowhere to show. | `tried_at`/`error` row and an error-only tab. |
| Run dir in the tenant repo, named from the task id. | `.state/subtasks/<n>`, deleted after parsing. |
| `url` schemes. | `http(s)` only. |
| Duplicate cooks and reused ids. | Key set and generations. |
| The question tab followed the red color. | `m.pass` row. |
| Canvas orphan HRB-735. | Fixed on the canvas. |
| Duplicate ids and the root as an item. | Rejected. |
| Wheel and narrow widths. | §9. |
| `1s` minimum. | Config check. |
| Env set. | §5. |

Not taken, as they are the inspector's existing behaviour:
- the late timeout while the bus reconnects;
- unbounded stdout growth within 60 s.
