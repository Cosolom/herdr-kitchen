# The input box — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** every text input of the board except the filter becomes a framed box that word-wraps,
grows up to 8 rows, has a real cursor, takes Shift+Enter / Alt+Enter / Ctrl+J for a new line and
takes a bracketed paste whole.

**Architecture:** a small `Editor` wraps `ratatui_textarea::TextArea` (word wrap, cursor, undo)
and knows whether newlines are allowed. `Input`'s text variants hold an `Editor` instead of a
`String` (the filter keeps its `String`). One drawing function, `input_box::draw`, paints the
rounded frame (title on top, key hint on the bottom) around either the editor or an idle hint.
The thread always ends in that box; any other open box sits above the status line.

**Tech Stack:** Rust, ratatui 0.30 (`ratatui-core` 0.1.2), `ratatui-textarea` 0.9 (new), crossterm
through ratatui.

**Spec:** `docs/superpowers/specs/2026-11-27-kitchen-input-box-design.md`. Canvas: `Thread` and
`ThreadChef` artboards (`docs/design/canvas/Thread.dc.html`, the `input` prop).

## Global Constraints

- Dependency: `ratatui-textarea = "0.9"` (default features: crossterm). No other new crate.
- Wrap: `WrapMode::Word`. Box: up to 8 text rows, then the textarea scrolls vertically.
- New line keys: Shift+Enter, Alt+Enter, Ctrl+J. Enter (no modifier) sends, Esc cancels.
- Undo Ctrl+Z, redo Ctrl+Y (mapped by us; the crate's own Ctrl+U/Ctrl+R stay as they are).
- Newlines allowed: message to an agent, to the chef, plan comment. Flattened to spaces: answer,
  assign. The filter `/` stays a one-line status-line input.
- Frame: rounded; border `BORDER` idle, `SOUS` (cream) while typing; title `DIM`; hint `GUIDE`
  with keys in `SOUS`.
- Titles: `to {role} {name}` (thread), `to the chef` (no chef yet), `answer #{qid}`,
  `assign to {tenant} (TASK [note])`, `comment for plan #{qid}`.
- Hints: multi-line `⏎ send · shift+⏎ new line · ←→↑↓ move · esc cancel`; one-line
  `⏎ send · ←→ move · esc cancel`.
- Mouse stays released while any input is open (`App::wants_mouse`, unchanged).
- Code comments and docs in English.

## Review Focus

- Cyrillic and wide characters: wrapping and the row count use display width, not bytes.
- One long word (a URL) with no spaces still wraps; the box does not run off the right edge.
- A Windows paste brings `\r\n`: it becomes `\n` (or a space), never a stray `\r`.
- A short terminal (thread only a few rows tall): the box clamps to what fits; no panic.
- A message of only newlines or spaces is not sent (Enter does nothing).

---

### Task 1: `Editor`

**Files:**
- Modify: `Cargo.toml` (add `ratatui-textarea = "0.9"`)
- Create: `src/tui/editor.rs`
- Modify: `src/tui/mod.rs` (`pub mod editor;`)

**Interfaces:**
- Produces:
  - `pub struct Editor` — `Clone`, `Debug`, `Default` (one-line, empty); `PartialEq` compares
    `text()` and `multiline` only.
  - `Editor::new(multiline: bool) -> Editor` — `WrapMode::Word`, no cursor-line underline
    (`set_cursor_line_style(Style::default())`), cursor style reversed.
  - `Editor::with_text(multiline: bool, text: &str) -> Editor` (cursor at the end; for tests and
    callers that seed text).
  - `fn text(&self) -> String` — lines joined with `\n`.
  - `fn multiline(&self) -> bool`.
  - `fn key(&mut self, k: KeyEvent)` — everything except plain Enter and Esc (the caller handles
    those): Shift+Enter / Alt+Enter / Ctrl+J insert `\n` (or `' '` when one-line); Ctrl+Z undo;
    Ctrl+Y redo; the rest goes to `TextArea::input`.
  - `fn paste(&mut self, s: &str)` — `\r\n` and `\r` → `\n`; one-line: every `\n` → `' '`;
    then `insert_str`.
  - `fn rows(&self, width: u16) -> u16` — wrapped rows of the text at `width` columns (each
    line through `theme::wrap`, an empty line counts 1), clamped to `1..=MAX_ROWS`.
  - `pub const MAX_ROWS: u16 = 8;`
  - `fn widget(&self) -> impl Widget + '_`.

- [ ] **Step 1: Write the failing tests** (in `editor.rs`, `#[cfg(test)] mod tests`)

```rust
fn k(code: KeyCode, m: KeyModifiers) -> KeyEvent { KeyEvent::new(code, m) }

#[test] fn typing_and_moving_the_cursor_edits_in_the_middle() {
    let mut e = Editor::new(true);
    e.paste("ac");
    e.key(k(KeyCode::Left, KeyModifiers::NONE));
    e.key(k(KeyCode::Char('b'), KeyModifiers::NONE));
    assert_eq!(e.text(), "abc");
}
#[test] fn newline_keys_break_the_line_only_when_multiline() {
    for nl in [k(KeyCode::Enter, KeyModifiers::SHIFT), k(KeyCode::Enter, KeyModifiers::ALT), k(KeyCode::Char('j'), KeyModifiers::CONTROL)] {
        let mut e = Editor::with_text(true, "a");
        e.key(nl); e.paste("b");
        assert_eq!(e.text(), "a\nb");
        let mut e = Editor::with_text(false, "a");
        e.key(nl); e.paste("b");
        assert_eq!(e.text(), "a b");
    }
}
#[test] fn paste_normalizes_windows_newlines() {
    let mut e = Editor::new(true); e.paste("x\r\ny\rz");
    assert_eq!(e.text(), "x\ny\nz");
    let mut e = Editor::new(false); e.paste("x\r\ny");
    assert_eq!(e.text(), "x y");
}
#[test] fn ctrl_z_undoes_and_ctrl_y_redoes() {
    let mut e = Editor::new(true); e.paste("hello");
    e.key(k(KeyCode::Char('z'), KeyModifiers::CONTROL)); assert_eq!(e.text(), "");
    e.key(k(KeyCode::Char('y'), KeyModifiers::CONTROL)); assert_eq!(e.text(), "hello");
}
#[test] fn rows_follow_display_width_and_clamp() {
    assert_eq!(Editor::new(true).rows(40), 1);
    assert_eq!(Editor::with_text(true, &"слово ".repeat(20)).rows(40), 3); // 120 cols of words
    assert_eq!(Editor::with_text(true, &"x".repeat(100)).rows(40), 3);     // one long word
    assert_eq!(Editor::with_text(true, "a\n\nb").rows(40), 3);
    assert_eq!(Editor::with_text(true, &"word ".repeat(400)).rows(40), MAX_ROWS);
}
#[test] fn equal_by_text() {
    assert_eq!(Editor::with_text(false, "a"), Editor::with_text(false, "a"));
    assert_ne!(Editor::with_text(false, "a"), Editor::with_text(false, "b"));
}
```

- [ ] **Step 2: Run, expect a compile failure** — `cargo test --lib tui::editor` → `Editor` not found.
- [ ] **Step 3: Add the dependency and implement `Editor`** as in Interfaces. Convert crossterm's
  `KeyEvent` with `ratatui_textarea::Input::from(k)`; `cargo tree -d` must show one
  `ratatui-core` and one `crossterm`.
- [ ] **Step 4: Run** `cargo test --lib tui::editor` → 6 passed.
- [ ] **Step 5: Commit and push** `feat(tui): an Editor over ratatui-textarea (wrap, cursor, newlines, paste)`.

### Task 2: inputs hold an `Editor`; keys and paste

**Files:**
- Modify: `src/tui/app.rs` (`Input`, `on_input`, the `i`/`A`/`a`/plan-comment constructors,
  new `on_paste`, tests)
- Modify: `src/tui/view/chrome.rs`, `src/tui/view/thread.rs` (only to compile: read
  `editor.text()` where they read `text`; Task 3 redraws them)

**Interfaces:**
- Consumes: `Editor` (Task 1).
- Produces:
  - `Input::Answer { qid: i64, text: Editor }`, `Input::Message { agent: i64, text: Editor }`,
    `Input::Chef(Editor)`, `Input::Assign { tenant: String, text: Editor }`,
    `Input::Comment { qid: i64, text: Editor }`; `Input::Filter(String)` unchanged.
    Multiline: Message, Chef, Comment. One-line: Answer, Assign.
  - `impl Input { pub fn editor(&self) -> Option<&Editor> }` (None for None/Filter/Confirm).
  - `pub fn on_paste(app: &mut App, s: &str)` — into the open editor; the filter appends with
    newlines as spaces; no input open: ignored.

- [ ] **Step 1: Write the failing tests** (app.rs tests; update the existing ones that build
  `Input::… { text: String::new() }` to `Editor::new(…)`)

```rust
#[test] fn enter_sends_a_multiline_message_whole() {
    // app with input Message { agent: 8, text: Editor::with_text(true, "one\ntwo") }
    assert_eq!(on_key(&mut app, &m, key(KeyCode::Enter)), Some(Act::Message { agent: 8, text: "one\ntwo".into() }));
}
#[test] fn shift_enter_does_not_send() {
    // Message input "one": Shift+Enter → None, input still open, text "one\n"
}
#[test] fn an_answer_stays_one_line() {
    // Answer { qid: 1 } with paste "yes\nplease" then Enter → Act::Answer { qid: 1, reply: Reply::Text("yes please") }
}
#[test] fn blank_text_is_not_sent() {
    // Message input "\n \n": Enter → None
}
#[test] fn paste_goes_to_the_open_box_only() {
    // no input: on_paste → app.input stays Input::None
    // Chef(Editor::new(true)): on_paste("a\r\nb") → text "a\nb"
    // Filter("x"): on_paste("y\nz") → Input::Filter("xy z") and app.filter == "xy z"
}
```

- [ ] **Step 2: Run** `cargo test --lib tui::app` → compile errors / failures.
- [ ] **Step 3: Implement.** `on_input`: Confirm as today; Filter keeps its char/backspace code;
  for an editor input: plain Enter → trim, empty → None (box stays open), else the `Act` as
  today (Assign splits task/note as today); Esc → cancel; anything else → `editor.key(k)`.
- [ ] **Step 4: Run** `cargo test` → all pass; `cargo clippy --all-targets` clean.
- [ ] **Step 5: Commit and push** `feat(tui): text inputs edit through Editor; paste lands in the open box`.

### Task 3: the box on screen

**Files:**
- Create: `src/tui/view/input_box.rs`
- Modify: `src/tui/view/mod.rs` (layout: a bottom box row above the status line),
  `src/tui/view/thread.rs` (the thread ends in the box; drop `typing` and the `bool` return),
  `src/tui/view/chrome.rs` (`status_line(app: &App, w: u16)`: an editor input shows
  `app.status`; the filter keeps its tail-cut line), `src/tui/view/tests.rs`

**Interfaces:**
- Consumes: `Input::editor()`, `Editor::rows`, `Editor::widget` (Tasks 1–2).
- Produces:
  - `pub enum BoxBody<'a> { Editing(&'a Editor), Idle(Line<'static>) }`
  - `pub fn height(body: &BoxBody, width: u16) -> u16` — `rows(width - 4) + 2` when editing,
    `3` when idle.
  - `pub fn draw(f: &mut Frame, area: Rect, title: Option<String>, body: BoxBody, multiline: bool)`
    — `Block::bordered().border_type(Rounded)`, horizontal padding 1, title top-left, hint
    `title_bottom` per Global Constraints; border cream while editing.
  - `pub fn in_thread(app: &App) -> bool` (view/mod.rs) — Brigade tab, thread not `Hide`, input
    is `Message` or `Chef`. Otherwise an open editor input draws at the bottom.
- Thread: the box height is `height(..)` clamped to `area.height - 1` (title bar stays); the
  conversation gets the rest. Idle body = today's non-typing hint lines of `input_line`.

- [ ] **Step 1: Write the failing tests** (view/tests.rs; replace
  `thread_input_shows_once_and_keeps_the_caret_in_view`)

```rust
#[test] fn the_thread_box_wraps_and_grows() {
    // thread_app(Half), Message { agent: 7, text: Editor::with_text(true, &format!("{} TAIL-END", "слово ".repeat(60))) }, 160x40
    // text contains "to cook cook7", "shift+⏎ new line", "╭", "╰"; "TAIL-END" appears exactly once;
    // the rows between ╭ and ╰ are > 1 and <= 8
}
#[test] fn an_idle_thread_shows_the_empty_box() {
    // thread_app(Half), no input: a line with "╭" and a line with "i write"
}
#[test] fn an_answer_box_sits_above_the_status_line() {
    // app(Tab::Pass…) with Answer { qid, text: Editor::with_text(false, "green") }, 160x40:
    // "answer #<qid>" on a "╭" line, "green" below it, both above the footer; the status line does not repeat "green"
}
#[test] fn a_hidden_thread_moves_the_box_to_the_bottom() {
    // thread Hide + Message input "hello": "to cook cook7" box drawn, "hello" once
}
#[test] fn a_short_terminal_clamps_the_box() {
    // thread_app(Half), long Message, render 160x12: no panic, "╰" present
}
```

- [ ] **Step 2: Run** `cargo test --lib tui::view` → failures.
- [ ] **Step 3: Implement** as in Interfaces.
- [ ] **Step 4: Run** `cargo test` and `cargo clippy --all-targets` → green.
- [ ] **Step 5: Commit and push** `feat(tui): the input box (rounded frame, wraps, grows to 8 rows)`.

### Task 4: bracketed paste, help, docs

**Files:**
- Modify: `src/tui/runtime.rs` (`EnableBracketedPaste` after mouse capture,
  `DisableBracketedPaste` on exit; `Event::Paste(s) => { on_paste(&mut app, &s); None }`)
- Modify: `src/tui/view/help.rs` (a `write` section: the box keys), `README.md` (the board's
  input box: keys, newline rule, paste)

- [ ] **Step 1:** implement (no unit test: the terminal wiring has none; `on_paste` is tested in Task 2).
- [ ] **Step 2:** `cargo test`, `cargo clippy --all-targets` → green.
- [ ] **Step 3: Commit and push** `feat(tui): bracketed paste; help and README for the input box`.

### Task 5: live check in kitchen-lab

Lab rules from AGENTS.md: throwaway `KITCHEN_HOME`, Herdr env vars removed, session `kitchen-lab`.

- [ ] **Step 1:** build, start the lab server and a board in it; select a lab cook; `i`, type two
  lines (Shift+Enter, then Alt+Enter, then Ctrl+J), Enter.
- [ ] **Step 2:** record which newline keys reached the board (F12 shows mouse only: check by the
  result in the box) and whether Claude got one message with both lines.
- [ ] **Step 3:** if Herdr submitted on the newline: stop and bring it to the author (fixing
  delivery is a design decision).
- [ ] **Step 4:** write `docs/acceptance/2026-11-27-input-box-lab.md`; update AGENTS.md status;
  commit and push.
