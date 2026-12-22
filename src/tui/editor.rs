//! The text in an input box: a `ratatui_textarea::TextArea` that word-wraps, with the board's
//! rules for new lines (Shift+Enter, Alt+Enter, Ctrl+J), paste and undo. A long paste goes in
//! as one token, `[Pasted text #N +M lines]`, and comes out whole on send (spec
//! 2026-11-27-kitchen-input-box-design, "A long paste as a token").

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui::widgets::Widget;
use ratatui_textarea::{CursorMove, TextArea, WrapMode};

use super::theme;

/// The box grows to this many text rows; past it the text scrolls inside.
pub const MAX_ROWS: u16 = 8;

/// A paste of this many lines or more goes in as a token.
const PASTE_LINES: usize = 3;
/// A paste of more characters than this goes in as a token.
const PASTE_CHARS: usize = 800;
/// What a token looks like, for drawing it.
const TOKEN_RE: &str = r"\[Pasted text #\d+ \+\d+ (?:lines|chars)\]";

/// What you type in a box. `multiline` says whether a new line stays a new line (a message,
/// a plan comment) or becomes a space (an answer typed into a Claude dialog, an assign).
#[derive(Clone, Debug)]
pub struct Editor {
    ta: TextArea<'static>,
    multiline: bool,
    /// Long pastes: each token as it stands in the box, and the text it stands for.
    pastes: Vec<(String, String)>,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new(false)
    }
}

/// Two editors are equal when they hold the same text with the same newline rule.
impl PartialEq for Editor {
    fn eq(&self, other: &Self) -> bool {
        self.multiline == other.multiline && self.text() == other.text()
    }
}

impl Editor {
    pub fn new(multiline: bool) -> Self {
        let mut ta = TextArea::default();
        ta.set_wrap_mode(WrapMode::Word);
        ta.set_cursor_line_style(Style::default());
        ta.set_cursor_style(Style::default().add_modifier(Modifier::REVERSED));
        // The crate's search highlight draws the tokens.
        if ta.set_search_pattern(TOKEN_RE).is_ok() {
            ta.set_search_style(Style::default().fg(theme::QUEUED).bg(theme::PASTE_BG));
        }
        Self {
            ta,
            multiline,
            pastes: Vec::new(),
        }
    }

    /// An editor holding `text` as it is (no token), the cursor at its end.
    pub fn with_text(multiline: bool, text: &str) -> Self {
        let mut e = Self::new(multiline);
        e.push_end(text);
        e
    }

    /// `s` added at the end as it is (no token), the cursor after it; tokens stay.
    pub fn push_end(&mut self, s: &str) {
        self.ta.move_cursor(CursorMove::Bottom);
        self.ta.move_cursor(CursorMove::End);
        self.insert_plain(s);
    }

    /// The text as sent, each token's paste in its place. A one-line box joins with spaces
    /// whatever made a line break in it (the crate's own shortcuts such as Ctrl+M, a paste),
    /// so an answer never submits a dialog early.
    pub fn text(&self) -> String {
        let sep = if self.multiline { "\n" } else { " " };
        let mut t = self.ta.lines().join(sep);
        for (tok, body) in &self.pastes {
            if t.contains(tok.as_str()) {
                t = t.replacen(tok.as_str(), &body.replace('\n', sep), 1);
            }
        }
        t
    }

    pub fn multiline(&self) -> bool {
        self.multiline
    }

    /// One key, except plain Enter and Esc: the caller sends or cancels on those.
    pub fn key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let newline = match k.code {
            KeyCode::Enter => k
                .modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT),
            KeyCode::Char('j') => ctrl,
            _ => false,
        };
        if newline {
            if self.multiline {
                self.ta.insert_newline();
            } else {
                self.ta.insert_char(' ');
            }
            return;
        }
        if self.token_key(k) {
            return;
        }
        self.plain_key(k, ctrl);
        self.snap_out_of_token();
    }

    /// A key that meets a token at the cursor: Backspace at its end and Delete at its start
    /// take it whole, Left and Right step over it. False for any other key.
    fn token_key(&mut self, k: KeyEvent) -> bool {
        if k.modifiers.contains(KeyModifiers::SHIFT) {
            return false;
        }
        let (row, col) = (self.ta.cursor().0, self.ta.cursor().1);
        let spans = self.spans(row);
        let at_end = spans.iter().find(|s| s.1 == col).copied();
        let at_start = spans.iter().find(|s| s.0 == col).copied();
        match (k.code, at_end, at_start) {
            (KeyCode::Backspace, Some((a, b)), _) => {
                self.jump(row, a);
                self.ta.delete_str(b - a);
            }
            (KeyCode::Delete, _, Some((a, b))) => {
                self.ta.delete_str(b - a);
            }
            (KeyCode::Left, Some((a, _)), _) => self.jump(row, a),
            (KeyCode::Right, _, Some((_, b))) => self.jump(row, b),
            _ => return false,
        }
        true
    }

    /// The cursor never rests inside a token: a move that lands there goes to its end.
    fn snap_out_of_token(&mut self) {
        let (row, col) = (self.ta.cursor().0, self.ta.cursor().1);
        if let Some(&(_, b)) = self.spans(row).iter().find(|s| s.0 < col && col < s.1) {
            self.jump(row, b);
        }
    }

    /// The tokens on line `row` as character columns `[start, end)`.
    fn spans(&self, row: usize) -> Vec<(usize, usize)> {
        let Some(line) = self.ta.lines().get(row) else {
            return Vec::new();
        };
        let col = |byte: usize| line[..byte].chars().count();
        self.pastes
            .iter()
            .flat_map(|(tok, _)| {
                line.match_indices(tok.as_str())
                    .map(|(i, m)| (col(i), col(i) + m.chars().count()))
            })
            .collect()
    }

    fn jump(&mut self, row: usize, col: usize) {
        let n = |v: usize| u16::try_from(v).unwrap_or(u16::MAX);
        self.ta.move_cursor(CursorMove::Jump(n(row), n(col)));
    }

    fn plain_key(&mut self, k: KeyEvent, ctrl: bool) {
        match k.code {
            KeyCode::Char('z') if ctrl => {
                self.ta.undo();
            }
            KeyCode::Char('y') if ctrl => {
                self.ta.redo();
            }
            // The crate binds word deletion to Alt only; terminals and editors use Ctrl.
            KeyCode::Delete if ctrl => {
                self.ta.delete_next_word();
            }
            KeyCode::Backspace if ctrl => {
                self.ta.delete_word();
            }
            _ => {
                self.ta.input(ratatui_textarea::Input::from(k));
            }
        }
    }

    /// A paste arrives whole: Windows newlines become `\n`. A long one goes in as a token
    /// (`PASTE_LINES`, `PASTE_CHARS`); a short one as text, a one-line box's with spaces.
    pub fn paste(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        let lines = s.lines().count();
        let chars = s.chars().count();
        if lines < PASTE_LINES && chars <= PASTE_CHARS {
            self.insert_plain(&s);
            return;
        }
        let n = self.pastes.len() + 1;
        let tok = if lines > 1 {
            format!("[Pasted text #{n} +{lines} lines]")
        } else {
            format!("[Pasted text #{n} +{chars} chars]")
        };
        self.ta.insert_str(&tok);
        self.pastes.push((tok, s));
    }

    /// `s` at the cursor as text: Windows newlines become `\n`, a one-line box gets spaces.
    fn insert_plain(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        let s = if self.multiline {
            s
        } else {
            s.replace('\n', " ")
        };
        self.ta.insert_str(s);
    }

    /// Rows the text takes wrapped at `width` columns, from 1 to `MAX_ROWS`.
    pub fn rows(&self, width: u16) -> u16 {
        let w = usize::from(width.max(1));
        let n: usize = self
            .ta
            .lines()
            .iter()
            .map(|l| theme::wrap(l, w).len().max(1))
            .sum();
        u16::try_from(n).unwrap_or(u16::MAX).clamp(1, MAX_ROWS)
    }

    pub fn widget(&self) -> impl Widget + '_ {
        &self.ta
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn k(code: KeyCode, m: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, m)
    }

    #[test]
    fn typing_and_moving_the_cursor_edits_in_the_middle() {
        let mut e = Editor::new(true);
        e.paste("ac");
        e.key(k(KeyCode::Left, KeyModifiers::NONE));
        e.key(k(KeyCode::Char('b'), KeyModifiers::NONE));
        assert_eq!(e.text(), "abc");
    }

    #[test]
    fn newline_keys_break_the_line_only_when_multiline() {
        for nl in [
            k(KeyCode::Enter, KeyModifiers::SHIFT),
            k(KeyCode::Enter, KeyModifiers::ALT),
            k(KeyCode::Char('j'), KeyModifiers::CONTROL),
        ] {
            let mut e = Editor::with_text(true, "a");
            e.key(nl);
            e.paste("b");
            assert_eq!(e.text(), "a\nb", "{nl:?}");
            let mut e = Editor::with_text(false, "a");
            e.key(nl);
            e.paste("b");
            assert_eq!(e.text(), "a b", "{nl:?}");
        }
    }

    #[test]
    fn a_one_line_box_never_holds_a_newline() {
        // The crate's own shortcut: Ctrl+M inserts a newline.
        let mut e = Editor::with_text(false, "a");
        e.key(k(KeyCode::Char('m'), KeyModifiers::CONTROL));
        e.paste("b");
        assert_eq!(e.text(), "a b");
    }

    #[test]
    fn paste_normalizes_windows_newlines() {
        let mut e = Editor::new(true);
        e.paste("x\r\ny");
        e.paste("\rz");
        assert_eq!(e.text(), "x\ny\nz");
        let mut e = Editor::new(false);
        e.paste("x\r\ny");
        assert_eq!(e.text(), "x y");
    }

    fn lines(n: usize) -> String {
        (1..=n)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// What the box shows: its lines as typed, tokens and all.
    fn shown(e: &Editor) -> String {
        e.ta.lines().join("\n")
    }

    #[test]
    fn a_long_paste_goes_in_as_a_token_and_comes_out_whole() {
        let mut e = Editor::new(true);
        e.paste("see ");
        e.paste(&lines(16));
        e.paste(" why?");
        assert_eq!(shown(&e), "see [Pasted text #1 +16 lines] why?");
        assert_eq!(e.text(), format!("see {} why?", lines(16)));
        // A second one counts on; a short paste stays text.
        let nl = k(KeyCode::Enter, KeyModifiers::ALT);
        e.key(nl);
        e.paste(&"x".repeat(900));
        e.key(nl);
        e.paste("a\nb");
        assert_eq!(
            shown(&e),
            "see [Pasted text #1 +16 lines] why?\n[Pasted text #2 +900 chars]\na\nb"
        );
        assert_eq!(e.rows(80), 4);
    }

    #[test]
    fn a_one_line_box_sends_a_long_paste_on_one_line() {
        let mut e = Editor::new(false);
        e.paste(&lines(3));
        assert_eq!(shown(&e), "[Pasted text #1 +3 lines]");
        assert_eq!(e.text(), "line 1 line 2 line 3");
    }

    #[test]
    fn a_token_goes_whole_and_the_cursor_steps_over_it() {
        let none = KeyModifiers::NONE;
        for del in [
            k(KeyCode::Backspace, none),
            k(KeyCode::Backspace, KeyModifiers::CONTROL),
        ] {
            let mut e = Editor::new(true);
            e.paste("a ");
            e.paste(&lines(5));
            e.key(del);
            assert_eq!(e.text(), "a ", "{del:?}");
        }
        for del in [
            k(KeyCode::Delete, none),
            k(KeyCode::Delete, KeyModifiers::CONTROL),
        ] {
            let mut e = Editor::new(true);
            e.paste(&lines(5));
            e.paste(" b");
            e.key(k(KeyCode::Home, none));
            e.key(del);
            assert_eq!(e.text(), " b", "{del:?}");
        }
        // Left over the token, type, Right over it, type.
        let mut e = Editor::new(true);
        e.paste(&lines(5));
        e.key(k(KeyCode::Left, none));
        e.key(k(KeyCode::Char('<'), none));
        e.key(k(KeyCode::Right, none));
        e.key(k(KeyCode::Char('>'), none));
        assert_eq!(shown(&e), "<[Pasted text #1 +5 lines]>");
        assert_eq!(e.text(), format!("<{}>", lines(5)));
        // A move that lands inside it goes to its end.
        let mut e = Editor::new(true);
        e.paste("abcdefgh\n");
        e.paste(&lines(5));
        e.key(k(KeyCode::Up, none));
        e.key(k(KeyCode::End, none));
        e.key(k(KeyCode::Down, none));
        e.key(k(KeyCode::Char('!'), none));
        assert_eq!(shown(&e), "abcdefgh\n[Pasted text #1 +5 lines]!");
    }

    #[test]
    fn with_text_and_push_end_never_make_a_token() {
        let mut e = Editor::with_text(true, &lines(5));
        assert_eq!(shown(&e), lines(5));
        let mut d = Editor::new(true);
        d.paste(&lines(5));
        d.push_end(" [image: x.png]");
        assert_eq!(shown(&d), "[Pasted text #1 +5 lines] [image: x.png]");
        e.push_end("!");
        assert_eq!(e.text(), format!("{}!", lines(5)));
    }

    #[test]
    fn ctrl_delete_and_ctrl_backspace_delete_a_word() {
        let mut e = Editor::with_text(true, "one two three");
        e.key(k(KeyCode::Char('a'), KeyModifiers::CONTROL));
        e.key(k(KeyCode::Delete, KeyModifiers::CONTROL));
        assert_eq!(e.text(), " two three");
        let mut e = Editor::with_text(true, "one two three");
        e.key(k(KeyCode::Backspace, KeyModifiers::CONTROL));
        assert_eq!(e.text(), "one two ");
    }

    #[test]
    fn ctrl_z_undoes_and_ctrl_y_redoes() {
        let mut e = Editor::new(true);
        e.paste("hello");
        e.key(k(KeyCode::Char('z'), KeyModifiers::CONTROL));
        assert_eq!(e.text(), "");
        e.key(k(KeyCode::Char('y'), KeyModifiers::CONTROL));
        assert_eq!(e.text(), "hello");
    }

    #[test]
    fn rows_follow_display_width_and_clamp() {
        assert_eq!(Editor::new(true).rows(40), 1);
        // Twenty five-letter Cyrillic words: six fit in 40 columns, so four rows.
        assert_eq!(Editor::with_text(true, &"слово ".repeat(20)).rows(40), 4);
        // One long word with no spaces still wraps.
        assert_eq!(Editor::with_text(true, &"x".repeat(100)).rows(40), 3);
        assert_eq!(Editor::with_text(true, "a\n\nb").rows(40), 3);
        assert_eq!(
            Editor::with_text(true, &"word ".repeat(400)).rows(40),
            MAX_ROWS
        );
    }

    #[test]
    fn equal_by_text() {
        assert_eq!(Editor::with_text(false, "a"), Editor::with_text(false, "a"));
        assert_ne!(Editor::with_text(false, "a"), Editor::with_text(false, "b"));
    }
}
