# Image paste and incoming turns Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ctrl+V in the thread's input box attaches the clipboard's image to the agent's own
Claude prompt (`alt+v` into its pane); incoming turns in the thread are drawn on a background.

**Architecture:** The board turns an image key into `Act::Image { agent }`; the worker runs
`commands::agent::attach_image`, which sends `alt+v` and polls the pane's prompt line for one
more `[Image #N]`, and reports the count back (`Done::Images`). The board keeps the count per
agent and shows it on the box's bottom border; a send clears it. The thread view paints
`Turn::In` rows' text column.

**Tech Stack:** Rust, ratatui, crossterm, `FakeHerdr`.

**Spec:** `docs/superpowers/specs/2026-12-12-kitchen-image-paste-design.md` (canvas `Thread`,
prop `input = typing + image | draft + image`).

## Global Constraints

- The key kitchen sends is `alt+v` (`ctrl+v` through Herdr does nothing; lab 2026-12-12).
- Claude Code shows `Pasting…` for over 800 ms: poll the screen every 250 ms for up to 3 s.
- Copy: `▣ 1 image in the agent's prompt`, `▣ 2 images in the agent's prompt`,
  `no image in the clipboard`, `the agent is not running`, hint key `ctrl+v` → `image`.
- Incoming background: `you` `#2a2c3d`, any other sender `#24263a`.
- Only `Input::Message` takes an image; `Input::Chef` refuses (`the chef is not running`),
  every other box ignores the key.

## Review Focus

- An image paste, then Enter with no text: the prompt is submitted (Enter), not refused as
  empty. Test in Task 2 (`message_with_only_an_image_submits_it`) and Task 3.
- Ctrl+V reaching the editor would be taken by `ratatui-textarea` (page down / yank): the key
  is caught before the editor. Test in Task 3.
- An image paste to a resting shell or a dialog (no `❯` prompt line): refused, nothing sent
  but the reads. Test in Task 2.
- A send that fails leaves the image in the agent's prompt; the count is cleared on send
  anyway (the prompt line is the truth next time). Accepted; no test.
- An empty bracketed paste in a box that takes no image: dropped. Test in Task 3.

---

### Task 1: Incoming turns on a background

**Files:**
- Modify: `src/tui/theme.rs` (two colors), `src/tui/view/thread.rs` (`talk_row`, `conversation`)
- Test: `src/tui/view/tests.rs`

**Interfaces:**
- Produces: `theme::IN_YOU_BG: Color = Rgb(0x2a,0x2c,0x3d)`, `theme::IN_BG: Color = Rgb(0x24,0x26,0x3a)`;
  `talk_row(label, color, body, at, text_w, bg: Option<Color>)`.

- [ ] **Step 1: Failing test** `incoming_turns_have_a_background`: a thread with a `you` turn,
  a `sous acme` turn and an agent reply; render; the first text cell of the `you` row has bg
  `IN_YOU_BG`, of the sous row `IN_BG`, of the reply row the default bg; the label cell has
  the default bg.
- [ ] **Step 2:** `cargo test incoming_turns_have_a_background` fails.
- [ ] **Step 3:** `talk_row` takes `bg`; with `Some(c)` the body spans and the padding up to
  `text_w` get `.bg(c)` (one padding column before the body: the body shifts by one, `text_w`
  shrinks by two). `conversation` passes it for `Turn::In`.
- [ ] **Step 4:** test passes; `cargo test` green.
- [ ] **Step 5:** commit `feat(thread): incoming turns on a background, as the canvas`.

### Task 2: `attach_image` and a send with only an image

**Files:**
- Modify: `src/commands/agent.rs`, `src/herdr/fake.rs`
- Test: in `src/commands/agent.rs`

**Interfaces:**
- Produces:
  - `pub fn prompt_images(screen: &str) -> Option<usize>`: the last line whose trimmed start
    is `❯` and the lines after it up to one starting with `─`; counts `[Image #`. `None` when
    there is no `❯` line.
  - `pub fn attach_image(ctx: &Ctx, id: i64, wait: Duration) -> anyhow::Result<usize>`: the
    prompt's image count after the paste.
  - `pub const IMAGE_WAIT: Duration = 3 s`.
  - `message(ctx, id, text)`: empty text → if `prompt_images` of the pane's screen is
    `Some(n > 0)`, `send_keys enter` and log the prompt as `[image]`; else bail `empty message`.
  - `FakeHerdr::after_keys: RefCell<HashMap<(String, String), String>>`: `(pane, key)` →
    the screen `read_visible` returns after that key was sent.

- [ ] **Step 1: Failing tests:**
  - `prompt_images_counts_the_prompt_line`: `❯ [Image #1] [Image #2] hi\n───` → `Some(2)`;
    `❯ \n───` → `Some(0)`; an `[Image #1]` in the transcript above the prompt is not counted;
    no `❯` → `None`.
  - `attach_image_sends_alt_v_and_counts`: screen `❯ \n───`, after `alt+v` `❯ [Image #1]\n───`
    → `Ok(1)`, calls contain `send_keys p1 alt+v`.
  - `attach_image_without_an_image_in_the_clipboard`: the screen never changes → error
    `no image in the clipboard` (wait 0).
  - `attach_image_refuses_without_a_prompt`: no `❯` line → error naming `not running`, no
    `send_keys`.
  - `message_with_only_an_image_submits_it`: screen `❯ [Image #1]\n───`, `message(ctx, id, "")`
    → `send_keys p1 enter`, no `agent_prompt`; with `❯ \n───` → error `empty message`.
- [ ] **Step 2:** they fail.
- [ ] **Step 3:** implement. A commis is refused as in `message`; an asleep agent
  (`asleep == Some(true)`) or a gone pane: `the agent is not running`.
- [ ] **Step 4:** pass; `cargo test` green.
- [ ] **Step 5:** commit `feat(agent): attach the clipboard's image to an agent's prompt`.

### Task 3: The board: image key, count, hint

**Files:**
- Modify: `src/tui/app.rs`, `src/tui/runtime.rs`, `src/tui/view/input_box.rs`,
  `src/tui/view/thread.rs`, `src/tui/view/help.rs`
- Test: `src/tui/app.rs` tests, `src/tui/view/tests.rs`, `src/tui/runtime.rs` tests

**Interfaces:**
- Consumes: `agent::attach_image`, `agent::IMAGE_WAIT`.
- Produces: `Act::Image { agent: i64 }`; `Done::Images { agent: i64, n: usize }`;
  `App::images: HashMap<i64, usize>` with `pub fn images_of(&self, agent: i64) -> usize`;
  `on_paste(app, s) -> Option<Act>`; `input_box::draw(f, area, title, body, images: Option<usize>)`
  (`None`: the box takes no image).

- [ ] **Step 1: Failing tests:**
  - `ctrl_v_in_a_message_box_attaches_an_image`: open `Input::Message { agent: 8 }` with
    `hi`; Ctrl+V → `Some(Act::Image { agent: 8 })`, the box still open with `hi`; Alt+V the same.
  - `an_empty_paste_is_an_image_paste`: `on_paste(app, "")` in a message box →
    `Some(Act::Image { agent: 8 })`; in an answer box → `None`, text unchanged.
  - `ctrl_v_elsewhere`: in `Input::Chef` → `None`, status `the chef is not running`; in an
    answer box → `None`.
  - `enter_with_only_an_image_sends`: `app.images = {8: 1}`, empty message box, Enter →
    `Some(Act::Message { agent: 8, text: "" })`; the count for 8 is cleared; without an
    image Enter keeps the box open (as now).
  - `the_box_counts_images` (view): images 1 → bottom border contains
    `▣ 1 image in the agent's prompt`; 2 → `2 images`; a draft with 1 image shows it too; the
    hint contains `ctrl+v image`.
  - `worker_reports_images` (runtime): `execute`-path for `Act::Image` on `FakeHerdr` with
    `after_keys` → `Done::Images { agent, n: 1 }`.
- [ ] **Step 2:** they fail.
- [ ] **Step 3:** implement:
  - `on_input` checks `KeyCode::Char('v')` with CONTROL or ALT before the editor.
  - The worker handles `Req::Act(Act::Image { agent })` itself (`attach_image(ctx, agent,
    IMAGE_WAIT)`): `Ok(n)` → `Done::Images`, `Err` → `Done::Err`. The UI sets
    `app.images[agent] = n` and the status `▣ N image(s) in the agent's prompt`.
  - `execute(Act::Image)` bails (`handled by the worker`), like `Quit`.
  - `keep_unsent` ignores `Act::Image`.
  - The thread passes `Some(app.images_of(agent))` for a message box or an agent's draft,
    `None` otherwise; other callers pass `None`.
  - F1 help: `ctrl+v image into the agent's prompt`.
- [ ] **Step 4:** pass; `cargo test`, `cargo clippy --all-targets` clean.
- [ ] **Step 5:** commit `feat(board): ctrl+v puts the clipboard's image into the agent's prompt`.

### Task 4: Lab test and docs

**Files:**
- Modify: `tests/lab.rs`, `README.md`, `AGENTS.md`
- Create: `docs/acceptance/2026-12-12-image-paste-lab.md`

- [ ] **Step 1:** `lab_image_paste` (ignored): a red bitmap into the clipboard (PowerShell
  `System.Windows.Forms.Clipboard::SetImage`), a lab Claude, `attach_image` → `Ok(1)`,
  `message(ctx, id, "what color is this image? one word")`, the screen shows `Red` within 60 s.
- [ ] **Step 2:** run it: `HERDR_SESSION=kitchen-lab cargo test --test lab lab_image_paste -- --ignored --test-threads=1`.
- [ ] **Step 3:** README (input box keys), AGENTS.md status entry, acceptance log.
- [ ] **Step 4:** commit `docs: image paste, lab run`.
