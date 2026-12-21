# Kitchen: the sous proposes a cook (design)

Date: 2026-12-09. Status: approved by the author in chat ("1-2").

## Problem

In `command` autonomy a sous may hire a cook only for a task the human assigned (`kitchen
assign`, `A` in the board, the chef). When the author writes to a sous directly ("look at
X"), there is no assignment: the sous either does the work itself, which its skill forbids,
or asks the author to press `A` and waits. Found live: acme's sous could not staff a task the
author gave it in chat, while market's cook had been assigned through the chef.

The author wants the sous to judge the task itself: a few-minute job it does on the spot;
anything bigger it proposes for a cook and asks.

## Design

### `kitchen propose` (sous only)

```
kitchen propose --task <ID> --title "<short title>" --why "<one line: why a cook>"
```

- Caller: the tenant's live sous (from its pane), any autonomy mode.
- Puts a question of kind `proposal` on the pass, owned by the human, `agent_id` = the sous.
  Text: `sous <tenant> proposes a cook: <ID> <title> — <why>` (in the tenant's language).
- Options (in the tenant's language):
  1. hire a cook;
  2. do it yourself;
  3. not needed.
  The option after them takes free text for the sous.
- The proposal (`task`, `title`, `why`) is kept as JSON in the question's `raw` column (a
  `raw` question's column holds its screen; a proposal has none). No ledger migration.
- An open proposal for the same tenant and task is returned instead of a second one.
- Event `proposed`.

### The answer

Answered on the pass like a dialog (digits, a click, `i` for text), or `kitchen answer
<qid> --option N | --text`. Kitchen carries it out; nothing is typed into the sous's pane.

1. **hire**: `kitchen assign <tenant> <ID> --note "<title> — <why>"` as the human (a `human`
   assignment; the sous gets the usual "assigned" prompt and hires).
2. **do it yourself**: the sous is prompted "The human says: do <ID> yourself."
3. **not needed**: the sous is prompted "The human says: <ID> is not needed; drop it."
4. **text**: the sous is prompted with the human's words.

"Let sous decide" (`s`) does not apply to a proposal: the sous is the asker.

### On the board

A proposal is drawn like an escalation question: its text, numbered options, `i` to type.
No new layout, so no canvas change. The pass's terminal-lines block is not read for it.

### The sous skill

- A task the human gives in chat: if it takes a few minutes (look something up, answer,
  a one-line change), do it yourself. Otherwise make sure it has a tracker task (create one
  with the tracker skill when the repo's rules call for it) and run `kitchen propose`; hire
  only after the "assigned" message.
- "Never do task work yourself" becomes "never do more than a few minutes of task work
  yourself unless the human says so".
- In `auto` mode the sous needs no proposal; in `plan` mode it puts the task in a staffing
  plan (the gate there wants a `plan` assignment, not the `human` one "hire" gives).

## Not in scope

- A board key to propose for a sous: the sous proposes; the human answers.
- Budget or `max_cooks` checks at propose time: `kitchen spawn` checks them when hiring.

## Addendum 2026-12-11: proposing an existing thread

Found live: the human asked acme's sous to bring back a cook (resume its session); the sous
could only ask the human to run `kitchen assign --session` in a terminal, since `assign`
refuses agent panes and `propose` carried no session.

- `kitchen propose ... --session <id> --short "<2-4 words>" [--ref <number>]`: the proposal
  keeps them in `raw` (older proposals without them still read).
- Checked when filed, so the human is never asked about a thread that cannot be hired:
  `--short` and `--ref` as in `assign`; the session's transcript is found; its cwd belongs to
  the sous's own tenant (isolation: never another tenant's thread); not already assigned.
- The question text adds `(existing thread <id>, cook <name>)`.
- "Hire a cook" runs `assign --session` for it (a session assignment; the sous is told to
  `spawn --resume`). The assignment comes before marking the answer: a refused hire (the old
  thread still open) leaves the question on the pass to answer again.
