# Acceptance: an image in the input box (kitchen-lab, 2026-12-12)

Spec `docs/superpowers/specs/2026-12-12-kitchen-image-paste-design.md`, plan
`docs/superpowers/plans/2026-12-12-kitchen-image-paste.md`.

## Setup

- Herdr session `kitchen-lab`, workspace `lab-probe`, Claude Code (Haiku) in a lab tab.
- A 64×64 red bitmap put into the Windows clipboard with PowerShell
  (`System.Windows.Forms.Clipboard::SetImage`).

## Run

| Step | Result |
|---|---|
| `herdr pane send-keys <pane> ctrl+v` | Nothing in Claude's prompt. |
| `herdr pane send-keys <pane> alt+v` | `Pasting…` for about a second, then `❯ [Image #1]`. |
| `send-text` + Enter | `[Image #1] what color is this image? one word` → `Red`. |
| `alt+v`, then `herdr agent prompt` (what `kitchen msg` uses) | `[Image #2]describe the image color …` → `Red`, the image kept. |
| `lab_image_paste`: `attach_image` then `message` | `attach_image` → 1; the answer "red", in the language the lab user's global CLAUDE.md asks for. Passes. |

## Findings

- The key is `alt+v`; `ctrl+v` sent through Herdr does nothing.
- Claude Code takes most of a second to take the image: `attach_image` polls for 3 s.
- The answer can sit above a screenful of blank rows: the lab test reads the scrollback
  (`pane read --lines 80`), not the visible screen.

## Not covered

- What the author's terminal sends the board for Ctrl+V with only an image in the clipboard
  (a Ctrl+V key, an empty paste, or nothing). The board takes the first two; if it is nothing,
  Alt+V in the box still works.
- The board's box itself was not driven in the lab (unit tests cover the key, the count and
  the border).
