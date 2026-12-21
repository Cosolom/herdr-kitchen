# Kitchen: an image in the input box, and incoming turns on a background (2026-12-12)

Short design. Approved by the author in chat on 2026-12-12.

## Intent

1. **An image in the thread's input box.** The author pastes screenshots into Claude Code with
   Ctrl+V. On the board the input box takes only text (a bracketed paste), so a screenshot
   cannot reach an agent from kitchen.
2. **Incoming turns stand out.** In the thread the author's own words are told from the
   agent's reply only by the sender's color. Claude Code puts the user's prompt on a grey
   background; the board should do the same.

## Approaches (image)

- **A. Kitchen saves the image:** read the clipboard (`arboard`), save a PNG under
  `.state/images/`, put a marker in the box, send the file path; Claude reads it with Read.
  Works in every box and keeps the image in a draft, but the agent gets a path, not an image.
- **B. Claude Code takes the image itself (picked by the author):** kitchen sends the image
  key to the agent's pane, and Claude Code attaches the clipboard's image as `[Image #N]` in
  its own prompt. The image is native. It is the clipboard at the moment the key is sent.

Within B, the key is sent **at paste time** (the author's pick, my recommendation), not at
send time: what is attached is what was in the clipboard when the author pasted, as in
Claude Code.

## Lab finding (kitchen-lab, 2026-12-12)

Claude Code (Windows) in a Herdr pane, a 64×64 red bitmap in the clipboard:
- `pane.send_keys ctrl+v`: nothing.
- `pane.send_keys alt+v`: `❯ [Image #1]` in the prompt.
- `send_text "what color is this image? one word"` + Enter: the prompt read
  `[Image #1] what color is this image? one word`; Haiku answered `Red`.

So the key kitchen sends is **`alt+v`**.

## Design

### Image

- In the thread's input box (to an agent or the chef), each of these is an image paste:
  - Ctrl+V or Alt+V as a key;
  - an empty bracketed paste (a terminal's paste of a clipboard with no text).
- An image paste sends `alt+v` to the addressee's pane at once. After ~300 ms kitchen reads the
  pane's screen and counts `[Image #N]` in its prompt line:
  - one more than before: the box's bottom border reads `▣ 1 image in the agent's prompt`
    (`▣ 2 images …`);
  - no change: the status line reads `no image in the clipboard` (or the agent's prompt is
    not there: a dialog, a resting shell).
- Sending the box types the text after what the prompt holds (`[Image #1] text`) and presses
  Enter, as now; the count resets.
- Esc keeps the text as a draft, as now; the image stays in the agent's own prompt (a draft
  there). The draft's border says so (`✎ draft · ▣ 1 image in the agent's prompt`).
- Not in the pass answer box, the assign box or the filter. An image paste there is ignored.
- An agent with no live Claude (asleep, starting chef): the image paste is refused in the
  status line (`the agent is not running`).

### Incoming turns

- The canvas `Thread` has drawn this since its first version; the board never did. Every row
  of an incoming turn (`Turn::In`) is drawn on a background across the text column (not the
  label or the time): `you` on `#2a2c3d`, any other sender (chef, sous, bus prompts) on
  `#24263a`, one column of padding on each side. The agent's replies and tool rows have no
  background.

## Non-goals

- No preview of the image on the board.
- ~~No image in answers to pass questions.~~ Since 2026-12-15, see below.
- ~~Kitchen does not read or store the clipboard.~~ Since 2026-12-15 it does, for the boxes
  below only.

## An image in an answer, an assign, a plan comment (2026-12-15)

Asked by the author: an image in the assign box (`A`) and in an answer on the pass (`i`).

- Lab (kitchen-lab, 2026-12-15): Claude Code's dialog field does take `alt+v` once focused
  (`[Image #1] (↓ to select)` under the field; the tool result reads `(Image attached)`). Not
  used: a kitchen question (plan, proposal, escalation) has no pane, an assign goes through
  `kitchen assign` and may be queued, and the dialog path would need the field focused and
  its draft kept across `ctrl+u`. A sandboxed shell sees another clipboard: lab tests that
  touch it run from a shell on the author's desktop.
- One way for those boxes: Ctrl+V / Alt+V / an empty paste saves the clipboard's image as
  `<state>/images/img-<time>.png` (`src/clipboard.rs`, Windows PowerShell `-STA`; a single
  copied image file is taken as it is) and puts `[image: <path>] ` at the cursor (or at the
  end of the addressee's draft if the box closed meanwhile). The agent reads the file with
  Read. Saved images older than 30 days are removed at the next save (7 days, and hourly by
  the bus, since 2026-12-16).
- The bottom box's border lists `ctrl+v image`; the status line says `image saved: <path>`.
  Canvas `Pass`, prop `image = pasted`.
- Lab test `lab_image_path_in_a_dialog_answer`: a red image's path in a dialog answer, the
  agent answers "red".
- ~~The message box keeps `alt+v` into the agent's prompt; the triage and the chef's
  first-message boxes take no image.~~ Since 2026-12-16: one way for every box (below).

## One way for every box (2026-12-16)

Found live: in the message box `alt+v` into the agent's pane read "no image in the clipboard"
while the clipboard held one (the count in Claude's prompt never rose within 3 s), and the
border named `ctrl+v`, which the author's terminal keeps for its own paste (an image-only
clipboard delivers nothing). Asked by the author: the same behaviour everywhere, as in
Claude Code, a reference to a temporary image.

- Every box (message, chef, answer, assign, plan comment, triage) saves the image and puts
  `[image: <path>] ` into the text, as above. The `alt+v` into the pane (`attach_image`, the
  `▣ N images in the agent's prompt` count, a message of an image alone) is gone.
- The key named on every box's border is `alt+v` (Claude Code's own); Ctrl+V still works
  where the terminal lets it through, and so does an empty paste.
- Where they live: `<home>/.state/images/img-<time>.png`, with the rest of the home's state
  (not `%TEMP%`, which Windows cleans only when the user asks). Kept 7 days (was 30): an agent
  reads the image when the text reaches it; a queued or drafted text waits hours. Removed on
  every save and by the bus on start and hourly (`clipboard::prune`). A copied image file is
  used where it is and never removed.
- Lab test `lab_image_paste` now sends a saved image's path in a message.

## Left to the builder

- Reading the prompt line: the last `❯` line above the prompt's bottom rule.
