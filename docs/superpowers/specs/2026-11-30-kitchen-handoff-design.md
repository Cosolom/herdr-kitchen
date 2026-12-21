# Kitchen: handing a task to a cook already on the topic

Date: 2026-11-30. Status: draft, for the author's approval.

## Why

The sous hires a new cook for every task, even when a cook in the same tenant has just worked
on the same thing. On 2026-11-30 in acme:

- `inspector` moved the /holiday-duty checks into `.kitchen/checks.toml`;
- minutes later `jobs-fedreg-time` (move one job in the same file to 17:00) got a fresh cook,
  `fedreg`.

A new cook costs a cold start and re-reads what the first cook already knows. Two cooks on one
file in the repo root can also overwrite each other.

The author's rule: **any cook that works on the topic may take the task**, busy or already done.

## Goals

- The sous can hand an assigned task to an existing cook of its tenant instead of hiring.
- The ledger, the board, `kitchen done`, costs and the tracker stay right: a cook still has
  exactly one current task.
- A busy cook gets the task after its current one: kitchen queues it, the bus delivers it right
  after the cook's `kitchen done`.

## Non-goals

- Kitchen choosing the cook. "Same topic" is the sous's judgment; the bus stays deterministic.
- Reviving a cook whose tab is closed (that is "adopting a thread", already built).
- The sous doing small tasks itself (option 2 of the discussion; not now).
- A manual "cancel a queued handoff" command.

## Anti-goals

- A cook with two open tasks at once.
- A handoff that bypasses autonomy, the budget or `max_cooks`.
- A handoff across tenants.

## Approaches

1. **Through kitchen: `kitchen spawn --to <cook>` (chosen).** Same gates as hiring; kitchen
   records the task, writes the brief, prompts the cook or queues the prompt.
2. **The sous prompts the cook by hand (`herdr agent prompt`).** Nothing to build, but the
   ledger never learns the second task: `done` closes the wrong one, the board shows the old
   title, autonomy is bypassed. Dropped.
3. **The bus picks the cook by topic.** Topic matching is judgment; the bus is deterministic.
   Dropped.

For a busy cook the author chose **queue until done** over prompting it at once (a prompt at
once leaves the cook with two tasks and an ambiguous `done`).

## Design

### The command

```
kitchen spawn --tenant <t> --task <ID> --title "<short title>" --to <cook> --prompt-file <brief>
```

- `--to <cook>` names a live cook of this tenant by name (the board's name, for example
  `inspector`).
- Not allowed with `--to`: `--name`, `--worktree`, `--model`, `--resume`, `--allow-commis`.
  The cook keeps its name, directory, model and commis setting.
- The caller must be the tenant's sous (or a human with `--force`, as for hiring).

### Gates (refuse with exit 4 and a reason, like hiring)

- The assignment rules of the tenant's autonomy, as for `spawn`:
  - `command`: an unconsumed human assignment for the task;
  - `plan`: an approved plan item whose `name` is this cook (the human sees on the pass that
    an existing cook gets it);
  - `auto`: free.
  The assignment is consumed when the handoff is recorded, queued or not.
- The daily budget, as for hiring.
- The target is a live cook (`closed_at IS NULL`, role `cook`) of the same tenant, with a real
  pane (not `starting:…`).
- Not a scheduled cook (`job` set, `⏲` in the title): it belongs to its job.
- No other handoff already queued for this cook (one at a time).
- `max_cooks` only when the cook is done: giving it a task takes a slot again. A busy cook
  already holds its slot.
- **Context:** refuse when the cook's `ctx_k` is at or above the tenant's retro threshold
  (`retro_ctx_threshold_k`). Such a cook is full; hire a fresh one. *(My call.)*

### Ledger (v6)

A new table:

```
handoffs(id, tenant, agent_id, task_id, title, brief, created_at, delivered_at, dropped_at)
```

- Recorded for every `--to`, busy or not; `brief` is the written brief path.
- Delivery (below) sets `delivered_at`; a cook closed before delivery sets `dropped_at`.

Changes to existing queries:

- **`active_cooks`:** a cook counts while it has an open task (`EXISTS ... ended_at IS NULL`),
  not "has no finished task". Today a cook with one finished task would never count again.
- **Per-task cost and tokens:** `finish_task` and `cancel_open_task` record the agent's
  cumulative cost and tokens. With several tasks per agent they must record the part of this
  task: cumulative minus what the agent's earlier tasks recorded.
- **Retro per task:** `retro_recorded` is keyed by the agent's current task, so a retro for
  task 1 does not excuse task 2. The context peak stays session-wide; the context gate above
  keeps a second task from starting over the threshold.

### Delivery

When the cook is done (state `done`, no open task) at the time of `--to`, `spawn` delivers at
once. Otherwise the bus delivers on the first tick after the cook's `kitchen done` at which its
pane is idle (not still writing its summary). Delivery, in one ledger transaction plus the
Herdr calls:

1. Create the task row for the cook, set `agents.task_id` and `agents.title` (the state follows
   Herdr's status, as for every agent).
2. Set the tab title to `<task> · <name>` (`report_metadata`, as `spawn` does).
3. Prompt the cook, signed by the sous: `Read <brief> and follow it.` (logged as a `prompt`
   event, as a hire's launch prompt).
4. Set `delivered_at`; log `task_handed` (agent, task, queued or not).

The board, subtasks, the pass (a question carries the asker's task) and `kitchen done` all read
`agents.task_id`, so they follow the new task with no further change.

A queued handoff whose cook's tab closes first is dropped: `dropped_at` set, the assignment is
returned (unconsumed), and the sous gets a prompt: "<cook> closed before taking <task>; the
assignment is back, hire or hand it again."

### The brief

The same kitchen preamble (`templates/cook-preamble.md`) with a continuing line instead of the
adopted one:

> You are still cook `<name>`. Your previous task is closed; do not reopen it. This is your next
> task. What you learned about this repository still holds; re-read only what this task needs.

The rules (asking, scope, commis, finishing, retro, language) apply unchanged. The sous's brief
can be short: the cook already knows the topic.

### Sous skill and kitchen's messages

- **`skills/kitchen-sous/SKILL.md`, "Staffing a task":** before hiring, look at your live cooks
  (`kitchen status`), busy or done. If one works on the same topic (the same files, the same
  subsystem, a follow-up of its task), hand the task to it with `--to` and a short brief. Hire
  only when no cook fits.
- **"While cooks work", after `done`:** do not close a done cook's tab at once when more work on
  its topic is likely (an open related task, a follow-up the human mentioned). Close it when its
  topic is finished or its context is near the retro threshold. *(My call: no timer; the sous
  judges.)*
- **`kitchen assign`'s message to the sous** (`src/commands/assign.rs`): "hire a cook with
  `kitchen spawn ...`, or hand it with `--to <cook>` to a cook already on this topic".
- `kitchen status` shows a cook's queued handoff (`→ next: <task>`), so the sous does not queue
  a second one.

### Board

No new UI in this change. The cook's row shows its current task as now; a queued next task
shows only in `kitchen status`. If the author wants it on the board, that is a design change
first (canvas), later.

## Testing

TDD with `FakeHerdr` and the in-memory ledger:

- `--to` a done cook: a task row, the agent's task and title updated, the prompt sent, the
  assignment consumed, `max_cooks` applied.
- `--to` a busy cook: queued, no prompt; the bus tick after `done` delivers it once.
- Refusals: other tenant, closed cook, scheduled cook, a second queued handoff, context over the
  threshold, no assignment in `command` mode, a plan item naming another cook, the forbidden
  flags.
- A queued handoff whose cook closes: dropped, the assignment back, the sous prompted.
- `active_cooks` with a cook on its second task; per-task cost and tokens; retro per task.
- Migration v5 → v6.
- A lab run in `kitchen-lab`: a cook finishes, the sous hands it a second task, the cook does it
  and runs `done`; then the same with the cook busy.

## Left to the builder

- The exact wording of kitchen's messages and of `kitchen status`.
- Whether delivery shares code with `spawn`'s launch prompt path (it should).
