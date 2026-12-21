# Kitchen — board as one cockpit, and agents across restarts (addendum, 2026-11-22)

Binding addendum to `2026-11-21-kitchen-phase2-design.md`. Approved by the author in the
2026-11-22 session; the visual design is the Claude Design canvas (`docs/design/`, artboards
`Thread`, `ThreadChef`, and the tab and badge changes in `Main`, `Cards`, `Legend`).

## 1. The board is one cockpit

- Every kitchen agent is a row of the brigade (table or cards). Selecting a row opens that
  agent's **thread** below; `t` switches the panel hide / half / full.
- The **chef is the top row**. There is no separate chef chat; talking to the chef is writing
  in its thread. With no chef yet, the first message starts one (see §3).
- The thread shows the agent's conversation from its Claude transcript: incoming turns labeled
  by sender, the agent's answers, one line per tool call, newest at the bottom. A waiting
  agent's question, screen tail and options sit beside it (the same answer targets as the pass).
- **Senders:** every prompt kitchen sends to an agent is logged as a `prompt` event `{agent,
  from, text}` (`Ctx::prompt`): `you` (the human, the board), `chef`, `sous <tenant>`,
  `kitchen` (kitchen's own nudges). A cook's launch prompt is signed by whoever hired it. A
  turn with no logged prompt was typed in the agent's pane by the human: `you`.
- Writing to cooks directly is allowed: it is the human's manual control. Scope rules (§5.1 of
  the phase-2 spec) still hold: the chef only assigns what the human gave it.
- The UI thread never does I/O: the worker reads transcripts incrementally.

## 2. Tenant badges

- Each tenant has a chip: a code of up to three letters on the tenant's color, dark bold text.
- Default code: a short id as is (`market` → `MRK`); one word: its first letter and next two
  consonants (`acme` → `ACM`); two words: the first word's letter and next consonant, then the
  second word's initial (`bot-c` → `BTC`); more: three initials. Defaults never clash (a
  taken code gets a digit). Default color: an 8-color palette by tenant order.
- Override per tenant in `kitchen.toml`: `badge`, `color` (`#rrggbb`).
- Shown on sous / tenant rows and card titles, pass items, history, the thread header.

## 3. Agents behave like Herdr agents across restarts

- Closing the board or the bus loses nothing (the ledger holds the state). Herdr restores panes
  with the same ids and, by default, resumes each pane's Claude session.
- **Asleep:** an agent whose pane is there but has no agent running (no `agent` in the
  snapshot) while the agent has a session id. A fresh cook without a session yet is starting,
  not asleep. The board shows `◌ asleep`.
- **Waking:** any kitchen prompt to an asleep agent first resumes its own session in its own
  pane (`<claude cmd> --resume <session>`; a cook uses its tenant's cook command), waits until
  Herdr sees the agent ready, then sends. `kitchen wake <agent>` does it by hand. Resuming
  sends nothing to the model.
- **The chef (`start-chef`, and the first message from the board):**
  - running → left alone;
  - asleep → its session resumed in its pane;
  - pane gone → its row is closed and a new `chef` tab continues the last chef session;
  - never started → a fresh chef with `/kitchen-chef`; a first message rides along
    (`/kitchen-chef <text>`) and the skill acts on it instead of greeting.
  Only this last case makes the model work on its own.
- `kitchen ensure` (Herdr startup) starts the bus and the board, never agents.
- Known gap: the bus's own prompts (the slot-free nudge to a sous) do not wake an asleep sous,
  because the bus must not block for a resume.

## 4. Retro

- Kitchen installs `kitchen-retro` into each tenant (adapted from the acme tenant's `retro`):
  knowledge (facts, traps, stale-doc fixes, tool tips) is written into the tenant's own docs
  and committed by the repo's rules; process changes are listed for the human; the report is
  recorded with `kitchen retro --file`. A tenant's own retro skill wins.
