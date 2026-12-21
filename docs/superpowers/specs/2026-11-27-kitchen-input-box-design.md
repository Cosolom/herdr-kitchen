# Kitchen — the input box (design, 2026-11-27)

## Why

The board's text inputs were one line, append-only: a long message to an agent or the chef ran
off the right edge, the caret with it, and the author could not see what they typed. The
author asked for an input like Claude Code's: text wraps, the box grows, you can move the
cursor and edit, Shift+Enter makes a new line, a paste lands whole.

## Goals

- Every text input of the board except the filter is a box that word-wraps and grows.
- A real cursor: ←→↑↓, Home/End, Ctrl+←→ by word, Delete, Backspace, Ctrl+Z/Y.
- Multi-line messages to agents, the chef and plan comments.
- A paste arrives as one piece and never sends on its own newlines.

Non-goals: the filter `/` stays a one-line status-line input; no mouse editing inside the box
(the board keeps letting the mouse go while a box is open, so the terminal selects text).

Anti-goal: a newline must never send half a message, nor submit a Claude dialog early.

## Approaches

1. **`ratatui-textarea` 0.9** (ratatui org; built on `ratatui-core` 0.1, which ratatui 0.30
   uses; `WrapMode::Word`; cursor, undo, Unicode width). Little code of our own; we map keys
   and draw the frame. **Picked by the author.**
2. Our own editor (a string, a cursor index, wrapping through `theme::wrap`). Full control, no
   dependency, but ~300 lines that repeat what the crate has already tested. Dropped.

(`tui-textarea` 0.7 targets ratatui 0.29 and scrolls long lines sideways: ruled out.)

## The design (as approved)

- **Look:** a rounded frame. The top border says whom you write to (`to cook security`,
  `to the chef`, `answer #12`, `assign to acme (TASK [note])`, `comment for plan #7`); the
  bottom border carries the key hint (`⏎ send · shift+⏎ new line · esc cancel`). The box grows
  upward with the text, up to 8 text rows; past that it scrolls vertically.
- **Where:** a message to an agent or the chef (`i`) replaces the thread's write line at the
  bottom of the thread, taking rows from the conversation. An answer (`a`), assign (`A`), plan
  comment, and any box while the thread is hidden or on another tab sit above the status line.
- **New line:** Shift+Enter, with Alt+Enter and Ctrl+J as fallbacks (terminals do not always
  report Shift+Enter). **Amended 2026-11-28 after the lab run:** through Herdr, Shift+Enter and
  Ctrl+J arrive as a plain Enter and send, so the hint and docs name Alt+Enter; the other two
  still work where the terminal reports them. Allowed in messages to agents and the chef and in plan comments. In an
  answer and in assign, newlines become spaces: an answer is typed into a Claude dialog, where
  Enter would submit it.
- **Keys:** Enter sends, Esc cancels (drops the text), the rest goes to the textarea.
- **Paste:** the board enables bracketed paste; `Event::Paste` inserts into the open box
  (newlines kept or turned into spaces by the rule above); with no box open a paste is ignored.
  - On Windows crossterm never reports `Event::Paste`: a paste reaches the board as one key
    press per character, its line breaks as Enter (2026-12-15). The board reads keys in
    bursts (each next key within 10 ms, `runtime::read_burst`) and takes a burst of plain text
    keys for a paste when a line break in it is followed by more of it (`tui::burst`); a burst
    that ends with its only Enter stays keys. Found live: a pasted letter sent its first line
    to the sous, the rest landed on the board's hotkeys. Lab test `lab_paste_into_the_board`.

## Drafts (2026-12-12)

Found live: a question reached the pass while the author was writing to an agent; answering
it needed the box closed, and Esc threw the text away.

- Esc closes a box and keeps its text as a draft for its addressee (`app::DraftKey`: the agent,
  the chef, an answer's question, an assign's tenant, a plan comment, a triage); an emptied box
  drops it. Opening a box for the same addressee (`i`, a click on the closed box, `A`, …)
  brings the draft back, the cursor at its end. A send drops it.
- A send that fails (`Done::Failed`) puts its text back as the draft, unless a newer draft or
  an open box for that addressee is there; the status line says so.
- The closed thread box shows the draft dim behind a cream `✎` (at most 3 rows), the bottom
  border `✎ draft · N lines · i continue`; the agent's brigade row has `✎` after its name.
  The open box's hint reads `esc keep as draft`. Canvas `Thread`, prop `input = draft kept`.
- Since 2026-12-20 drafts, stashes and the open box's text outlive the board: written to
  `<state>/drafts.json` as they change (`tui::drafts`; a reload closes the pane, so not on
  quit), read back on start; the open box's text comes back as its addressee's draft. Kept as
  sent: a paste token comes back as its text. Found live: a reload lost a parked message.
- The mouse stays the terminal's while a box is open (text selection, commit `26dcd8d`), so a
  click outside the box does not park it: Esc does.

## Stash (2026-12-15)

Asked by the author: a long message half written, and another reply has to reach the thread
first. As Claude Code's own prompt does:

- Ctrl+S in a box puts its text aside (`App::stashes`, per `DraftKey`) and leaves the box
  empty and open. Ctrl+S on an empty box takes the stash back; on text with a stash, swaps them.
- The next send from that box brings the stash back: into the same box for a message or the
  chef (the addressee stays), else as the addressee's draft (an answered question, an assign).
- A send that fails while the box holds the returned stash stashes the failed text in turn.
- Esc keeps both: the box's text as the draft, the stash as it is.
- The open box's bottom border starts with `⇣ stashed · N lines ·` (cream `⇣`) and lists
  `ctrl+s stash`. Canvas `Thread`, prop `input = typing + stash`. In memory only, like drafts.

## A long paste as a token (2026-12-20)

Asked by the author: a big paste filled the box, as Claude Code's own prompt does not. Canvas
`Thread`, prop `input = typing + paste`.

- A paste (`Event::Paste`, or a burst read as one, `tui::burst`) with more than two lines or
  over 800 characters goes into the box as one token: `[Pasted text #N +M lines]` (M its
  lines), or `[Pasted text #N +C chars]` for one long line. The editor keeps the text by N
  (`Editor::pastes`); N counts per box from 1. A shorter paste goes in as text.
- The token is one unit: the cursor steps over it (Left, Right; a move that lands inside it
  goes to its end), Backspace and Ctrl+Backspace at its end, Delete and Ctrl+Delete at its
  start take it whole. Typing beside it keeps it. A token broken anyway (undo half way) is
  plain text from then on.
- `Editor::text` (what is sent, kept as a failed send, counted as empty or not) puts each
  token's text back in its place; a one-line box joins the paste's lines with spaces.
- Drafts and the stash keep the editor, tokens and texts with it. A failed send comes back as
  the full text (no token). An image path added to a draft keeps the draft's tokens.
- The box draws the token in cream on a lighter fill (`theme::PASTE_BG`).
- Not covered: a one-line paste on Windows without a line break arrives as keys
  (`tui::burst`) and stays typed text.

## Left to the builder

- Exact colors of frame and hint (from the theme: frame `BORDER`, title `DIM`, hint `GUIDE`).
- How the 8-row cap shares space with a short thread.

## To check live (kitchen-lab)

- A multi-line message through `agent.prompt` arrives in Claude as one message. If Herdr
  submits on a newline, fix delivery before release.
- What Herdr reports for Shift+Enter, Alt+Enter and Ctrl+J (F12 shows raw keys? it shows mouse
  events; add keys if needed).
