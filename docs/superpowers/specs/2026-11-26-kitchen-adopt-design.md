# Kitchen: adopting an existing thread as a cook

Status: draft, 2026-11-26.

## Intent

The author often works on an umbrella task in a plain Claude Code session, outside the kitchen.
At some point they want that thread to keep going as a kitchen cook, with the same
conversation. Being a cook means it sits on the pass, shows subtask progress, wakes and resumes,
and counts in budgets. The author does not want to start a fresh session and retell the context.

The author drives this through the chef: "make a cook named X, restore session Y, it works on
task Z". The chain of command stays as it is: **chef → sous → cook**. Both the chef and the
tenant's sous know about the new cook. The sous does the hiring, as it does for every other
cook.

## Goals

- The chef, at the author's request, assigns a task to a tenant together with an existing Claude
  session id and a cook name.
- The sous hires that cook. The cook's pane continues the old conversation
  (`claude --resume <id>`) in a kitchen tab of the tenant workspace, with the cook env.
- The first turn after the resume tells the thread it is now a cook: the kitchen preamble
  (rules, `kitchen done`, `AskUserQuestion`, retro), plus an optional brief from the sous.
- From then on it is an ordinary cook: the pass, the board, wake, subtasks, `done`, budget.

## Non-goals

- Taking over a live pane in place. A pane outside the kitchen has no `KITCHEN_HOME` /
  `KITCHEN_TENANT` env, and the bus does not own it. The thread always moves into a new
  kitchen tab.
- Adopting by the chef or the human directly, bypassing the sous (approach A, rejected).
- Board (TUI) changes. If the board ever needs an "adopted" mark, it goes through the design
  canvas first.
- Searching or listing sessions for the author. The author gives the id.

## Anti-goals (a failure even if it works)

- The same session continued by two processes at once: the histories fork.
- A thread from one tenant's repo becoming a cook of another tenant (isolation).
- The sous resuming a session the author did not name, or under another name.
- The adopted thread's old history counting against today's budget.

## Approaches

- **A. The chef adopts directly** (`kitchen adopt`, like the inspector's scheduled `hire`). One
  step, works without a sous. The sous learns about the cook only afterwards. **Rejected by the
  author:** the sous must know about each new cook, so the chain of command is kept.
- **B. The chef assigns, the sous hires with `--resume`** (chosen). The session id and cook name
  ride on the assignment row. The sous only confirms the hire and may add a brief. The cost is
  one extra hop, and the cook starts when the sous gets to it.

## Design

### 1. `kitchen assign --session <id> --name <name>`

- New options on `assign`:
  - `--session <id>`, the Claude session to continue;
  - `--name <name>`, the cook name: one lowercase word, the same rule as `spawn --name`.
  - `--name` is required with `--session`.
- Still `require_human_or_chef`. The source stays `human`.
- `--tenant` becomes optional when `--session` is given: the tenant is inferred from the
  session's cwd. If `--tenant` is given and does not match, the command refuses.
- Validation at assign time; any failure refuses with a clear message:
  - the transcript exists: `transcript::find(id, projects_dir)`;
  - its cwd (the first `"cwd"` field in the JSONL) is inside a tenant. That means:
    - inside the tenant's `root`, or
    - in a git worktree whose `git rev-parse --git-common-dir` is the root's.
    - Exactly one tenant must match.
  - no live kitchen agent already has this `session_id`;
  - no Herdr pane in the current snapshot reports this session (`agent_session` kind `id`).
    Otherwise: "session is open in pane P; close it first".
- The assignment row stores `session_id`, `cook_name` and `cwd`. This needs a schema migration:
  three nullable columns on `assignments`, `SCHEMA_VERSION` + 1.
- The sous gets a different prompt:
  > The human assigned {task} to you as an existing thread: session {id}, cook name {name}.
  > Do not fetch the task or write a full brief. Optionally write a short brief (constraints,
  > Knowledge entry points), then run
  > `kitchen spawn --tenant {t} --task {task} --title "..." --resume [--prompt-file <brief>]`.

  If the chef passes `--note` (what the thread works on), it is appended as now.
- Output and the `assigned` event include the session and the name. The output also reminds:
  "close the old thread before the sous hires".

### 2. `kitchen spawn --resume`

- `--resume` is a flag with no value. Session, name and cwd come from the task's unconsumed
  `human` assignment that carries a session. Without such an assignment, spawn refuses.
- `--name` with `--resume` is optional. If given and different from the assignment's, spawn
  refuses.
- `--worktree` with `--resume` is refused: the thread keeps its own cwd.
- `--prompt-file` becomes optional with `--resume`; it stays required without it.
- An unconsumed assignment that carries a session cannot be staffed by a plain `spawn` (refused:
  "task carries session …, use --resume"). This way the sous cannot start a fresh cook on it by
  mistake.
- **Gates.** `max_cooks` and the budget apply. The assignment check accepts the session-carrying
  `human` assignment in every autonomy mode, `plan` and `auto` included. The author named this
  exact thread; there is nothing to plan. That assignment is the one consumed.
- **Just before launch**, spawn repeats the liveness checks from §1 (live agent, Herdr pane).
  The author may not have closed the thread yet.
- **Launch:**
  1. Reserve the agent as now, with `session_id` set at registration.
  2. Write the brief file: the preamble in "adopted" form (§3) plus the optional sous brief.
  3. `tab_create(ws, name, cwd, pane_env)`.
  4. Send `<cook_cmd> [--model m] --resume <id> 'Read <brief> and follow it.'` + enter. The
     prompt is logged as signed by the sous.
     - The lab run (2026-11-26) changed this step. It used to wait for the agent and then type
       the prompt. A start-up dialog (folder trust, "resume from summary") leaves the agent
       blocked, and a typed prompt cannot get past it.
     - Passed as an argument, Claude sends the prompt once the dialog is answered, the same way
       a new cook gets its brief.
  5. Set the metadata, as now.

  If the launch fails, the tab is closed and the reservation is released, as now.
- **Budget baseline.** At hire, write the spend/tokens baseline for the agent:
  `tokens_start` = the transcript's `total_tokens` at that moment. Tokens then count from the
  adoption. Cost needs no baseline, because Claude's cost counter starts over in a new process.
- Event `cook_hired` gains `"resumed": "<session>"`.

### 3. Preamble, adopted form

`templates/cook-preamble.md` gets one line at the top for adopted cooks (a template variable,
empty for normal hires):

> You are continuing your own earlier conversation. From now on you work as a kitchen cook under
> the rules below. Keep the work you already did; do not restart the task.

The "The task" section holds the sous's optional brief. If there is none, it holds the
assignment note or just the task id.

### 4. Skills

- **kitchen-chef:**
  - how to hand over an existing thread: `kitchen assign [--tenant <t>] --task <id|slug>
    --session <id> --name <name> [--note "<what it works on>"]`;
  - ask the author for the task if they did not give one. A slug plus `--note` is fine;
  - tell the author to close the old thread.
  - The chef still never runs `spawn`.
- **kitchen-sous:** a short section "Adopted threads": on such an assignment run `spawn --resume`.
  - No tracker fetch and no full brief. A short brief only if the sous has constraints or
    Knowledge pointers to add.
  - If spawn refuses because the session is still open, tell the human and wait.

## Calls made by Claude (check these)

1. The session and name are stored on the assignment, and the sous passes only `--resume`, never
   the id. This blocks both typos and the sous picking a session.
2. The tenant is inferred from the session's cwd. A worktree counts if it shares the root's git
   dir.
3. Liveness: refuse when a kitchen agent or a Herdr pane has the session. A thread open in a
   plain terminal outside Herdr cannot be detected. The output and the skills remind the author
   to close it.
4. A session-carrying assignment satisfies the gate in every autonomy mode.
5. Tokens count from adoption (baseline at hire). Cost needs no baseline.
6. No new worktree for an adopted cook; it runs in the thread's own cwd.
7. The model is the cook command's default unless the sous passes `--model`.

## Left to the builder

- Exact parsing of the JSONL cwd (first record that has it; Windows path normalisation and case
  for the root comparison).
- Migration mechanics, following the existing `migrate` module.
- Test names and the split between `assign` and `spawn` tests. Use `FakeHerdr`, an in-memory
  ledger and a temp `projects_dir` holding a fake transcript.
- A lab run in `kitchen-lab`: a real session started in a lab tenant, closed, assigned, resumed
  by a sous.
