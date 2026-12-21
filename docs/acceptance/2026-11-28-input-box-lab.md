# Acceptance: the input box (kitchen-lab, 2026-11-28)

Spec `docs/superpowers/specs/2026-11-27-kitchen-input-box-design.md`, plan
`docs/superpowers/plans/2026-11-27-kitchen-input-box.md`.

## Setup

- Herdr session `kitchen-lab` only, started with a throwaway `KITCHEN_HOME` (scratchpad) and the
  inherited `HERDR_SOCKET_PATH`, `HERDR_PANE_ID`, `HERDR_TAB_ID`, `HERDR_WORKSPACE_ID` and
  `HERDR_ENV` removed. The startup hook opened the bus and a board from the linked release exe
  on that home. The author's session and the live home were not touched.
- Tenant `lab` (an empty git repo); `agent_cmd = ["claude", "--model", "haiku"]`.
- The dev board (`target\debug\kitchen.exe tui`, commit 1556caf) ran in the lab's shell pane.
  Keys were sent with `herdr pane send-keys` / `send-text`. These go through Herdr's own key
  encoding into the pane, the same path a key typed in a Herdr client takes after the client.

## Run

| Step | Result |
|---|---|
| Idle thread on the chef row | The rounded box with `to the chef` and the idle hint. |
| `i`, text, `alt+enter`, text, `alt+enter`, text | The box grew to three rows: the three lines, wrapped, hint on the bottom border. |
| `enter` | The chef (a Haiku Claude in its pane) got **one** message with all three lines and answered `ALPHA BRAVO`. A multi-line `agent.prompt` arrives whole. |
| `shift+enter` | Arrived as a plain Enter: the box sent what it had. |
| `ctrl+j` | Arrived as a plain Enter too: sent. |
| `A` on the tenant row | The assign box opened above the status line, one-line hint (`⏎ send · ←→ move · esc cancel`). |
| `send-text` | Arrives as keystrokes, not as a bracketed paste (so it cannot test paste). |

## Findings

- **Shift+Enter and Ctrl+J are plain Enter through Herdr.** The box would send half a message
  if the hint named them. Fixed: the hint, F1 and the README name `alt+⏎`. Shift+⏎ and Ctrl+J
  still make a new line where the terminal reports them.
- **Typing fast at a chef that is still starting garbles its launch.** The first message rides
  on the typed `claude … '/kitchen-chef <text>'` line in PowerShell. Messages sent before
  Claude was up landed in the shell as continuation lines. This is not new with this change,
  and here it was caused by keys sent in a burst. Not fixed.

## Not covered

- **A real Shift+Enter from the author's terminal through a Herdr client.** The client may
  encode it differently from `send-keys`. If it does, Shift+⏎ makes a new line as well; the
  hint stays `alt+⏎` either way.
- **A real bracketed paste** (Ctrl+V in the terminal). `on_paste` is unit-tested; the terminal
  wiring is not.
- **A multi-line first message to a chef that is not running.** It goes into the launch command
  typed into PowerShell, inside single quotes. PowerShell should keep the newlines in the string,
  but this was not seen.
