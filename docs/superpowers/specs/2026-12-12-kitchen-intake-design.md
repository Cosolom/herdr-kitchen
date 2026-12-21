# Assigning something that is not a task id (intake)

Status: approved by the author in chat, 2026-12-12.

## Why

The author assigns from the board (`A`) or through the chef, and often pastes a link (a Slack
thread, a Sentry issue) or a phrase instead of a task number. Today the first word becomes the
task id: a Slack URL became nova's task id and its cook's name
(`https://ppls-inc.slack.com/... openai-key-alert`). The sous could not fix it: `spawn` needs
an assignment with exactly that id, so it could not hire under a tracker number it created.
A URL as a task id also breaks the branch `kitchen/<task>`, worktree paths and brief files.

## What

`kitchen assign` (the board's `A` and the chef's CLI alike) reads the task word:

1. **A task id**: letters, digits, `_` `.` `-`, with a `-` inside (`ABC-123`, `logs-cleanup`).
   As today.
2. **A bare number** (`123`): the tracker number in the tenant's standard prefix. With the
   tenant's new optional `task_prefix = "ACME"` it becomes `ACME-123` and goes on as a task id.
   Without one, it is intake (below) and the sous finds the full id.
3. **Anything else** (a URL, a phrase): **intake**. The whole text (task word and note) is the
   description; the task id is `intake-<N>` (N: one more than the tenant's highest intake id
   in assignments and tasks). The sous is prompted: this is not a task id; find out what it is
   (open the link with the tools it has), create a tracker task per the repo's rules (no
   tracker: a short slug), then hire with `spawn --task intake-N --ref <NEW-ID> --short ...`
   or hand it to a live cook with `--to`. The assignment is the human's yes: no `propose`.

With `--session` (adopting a thread) a bare number expands the same way; intake is refused
(the cook's name needs a real id): pass a task id or a slug.

`spawn` (hire or `--to`) refuses an `intake-*` task without `--ref`: the cook is named after
the tracker number, never `intake-N`.

The board's assign box title reads `assign to T (TASK, number, link or text)`.
Skills: the sous skill gets an "Intake" paragraph; the chef skill says to pass a link or text
as given, without inventing a slug.

## Not

- No ledger migration; the intake id is an ordinary task id.
- Kitchen does not open links itself.
- No re-keying of a task: the tracker number travels as `ref`.

## Approaches considered

- **Intake id + `--ref`** (picked): no new ledger state, reuses `ref` naming.
- Re-key the assignment to the new tracker id (`spawn --from intake-N`): cleaner ids, more
  machinery and a new failure mode.
- Skill text only: the URL stays the task id and keeps breaking branches and paths.

## Calls Claude made

- `task_prefix` as a tenant field; unset means the sous resolves the number.
- An id must contain `-`: a single word (`fix`) is a phrase, so `fix the alert` is intake.
- The live `kitchen.toml` gets `task_prefix` only after the reload (the release refuses
  unknown fields).
