//! A paste that arrives as keys. On Windows crossterm never reports `Event::Paste`: the
//! console hands the board a pasted text as one key press per character, its line breaks as
//! Enter. Read one by one, the first Enter sends the box and the rest of the text lands on
//! the board's hotkeys. The board reads keys in bursts (what is waiting at once, see
//! `runtime`) and takes a burst for a paste when an Enter in it is followed by more of it:
//! nobody types a line break and the next key within a few milliseconds. A burst that ends
//! with its only Enter stays keys (text typed while the board was busy, then ⏎ to send).

use std::time::Duration;

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

/// What a burst of key presses comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Burst {
    Keys(Vec<KeyEvent>),
    Paste(String),
}

/// The text a key press types in a paste, `None` for a key no paste is made of.
fn text_of(k: &KeyEvent) -> Option<char> {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let alt = k.modifiers.contains(KeyModifiers::ALT);
    match k.code {
        // `\r` and `\n` both: the editor folds `\r\n` to one line break.
        KeyCode::Enter if !alt => Some('\r'),
        KeyCode::Char('j') if ctrl && !alt => Some('\n'),
        KeyCode::Char(c @ ('\r' | '\n')) => Some(c),
        KeyCode::Tab if !ctrl && !alt => Some('\t'),
        KeyCode::Char(c) if !ctrl && !alt => Some(c),
        _ => None,
    }
}

fn is_break(c: char) -> bool {
    c == '\r' || c == '\n'
}

/// Windows Terminal's paste keys (Ctrl+Ins, Shift+Ins): the terminal pastes and may let the
/// key through too, into the paste's burst, at times without its modifier. Insert does nothing
/// else on the board.
fn is_paste_key(k: &KeyEvent) -> bool {
    k.code == KeyCode::Insert && !k.modifiers.contains(KeyModifiers::ALT)
}

/// Where the keys come from: the terminal, a script in tests.
pub trait Source {
    fn read(&mut self) -> anyhow::Result<Event>;
    /// Whether an event comes within `gap`.
    fn waiting(&mut self, gap: Duration) -> anyhow::Result<bool>;
}

/// The gap after which a burst of keys ends: a console hands a paste over in chunks, a
/// person types slower.
pub const GAP: Duration = Duration::from_millis(10);

/// What was read at once.
#[derive(Debug, Default, PartialEq)]
pub struct Read {
    pub keys: Vec<KeyEvent>,
    /// The first other event, which ended the burst.
    pub rest: Option<Event>,
    /// The first key was handed to `echo` already.
    pub echoed: bool,
}

/// The key presses waiting at once and the first other event that ended them. Key releases
/// (Windows reports them) are skipped.
///
/// Only keys a paste is made of are waited for (`GAP`). A lone character goes to `echo`
/// before that wait, so a typed letter shows at once; `echo` says whether it took it. If the
/// burst turns out to be a paste, the caller takes the letter back.
pub fn read(
    src: &mut impl Source,
    mut echo: impl FnMut(KeyEvent) -> anyhow::Result<bool>,
) -> anyhow::Result<Read> {
    let mut r = Read::default();
    loop {
        match src.read()? {
            Event::Key(k) if k.kind == KeyEventKind::Press => r.keys.push(k),
            Event::Key(_) => {}
            other => {
                r.rest = Some(other);
                return Ok(r);
            }
        }
        if src.waiting(Duration::ZERO)? {
            continue;
        }
        // Nothing read yet (a key release), or a key that already rules a paste out.
        if r.keys.is_empty()
            || !r
                .keys
                .iter()
                .all(|k| text_of(k).is_some() || is_paste_key(k))
        {
            return Ok(r);
        }
        if let [k] = r.keys[..]
            && !r.echoed
            && is_letter(&k)
        {
            r.echoed = echo(k)?;
        }
        if !src.waiting(GAP)? {
            return Ok(r);
        }
    }
}

/// A character typed alone: no line break, no tab, nothing held but Shift.
fn is_letter(k: &KeyEvent) -> bool {
    matches!(k.code, KeyCode::Char(_)) && text_of(k).is_some_and(|c| !is_break(c))
}

/// Text keys at once that nobody typed: a paste, with a line break in it or not.
const MANY: usize = 64;

/// Text keys at once, a line break among them, that are a paste even with a key in between
/// that no paste is made of.
const SOME: usize = 16;

/// A burst of key presses as keys or as one paste. A key no paste is made of is left out of a
/// paste: read as keys, the text would run as hotkeys, which costs far more than that key.
pub fn classify(keys: Vec<KeyEvent>) -> Burst {
    let text: String = keys.iter().filter_map(text_of).collect();
    let count = text.chars().count();
    let odd = keys
        .iter()
        .any(|k| text_of(k).is_none() && !is_paste_key(k));
    let body = text.trim_end_matches(is_break);
    let breaks = body.contains(is_break) || text[body.len()..].chars().count() > 1;
    if count >= MANY || (breaks && (!odd || count >= SOME)) {
        Burst::Paste(text)
    } else {
        Burst::Keys(keys)
    }
}

/// A log line for a burst that holds an Enter and a key no paste is made of, and where in the
/// burst that key was. Key codes only, never text.
pub fn odd_keys(keys: &[KeyEvent]) -> Option<String> {
    let enter = keys.iter().any(|k| k.code == KeyCode::Enter);
    let odd: Vec<String> = keys
        .iter()
        .enumerate()
        .filter(|(_, k)| text_of(k).is_none())
        .map(|(i, k)| format!("{:?}+{:?} at {i}", k.modifiers, k.code))
        .collect();
    (enter && !odd.is_empty() && keys.len() > 1).then(|| {
        format!(
            "board: a burst of {} keys with Enter; other keys: {}",
            keys.len(),
            odd.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn odd_keys_name_codes_not_text() {
        let mut keys = typed("secret\r");
        keys.push(key(KeyCode::Esc));
        let line = odd_keys(&keys).unwrap();
        assert!(line.contains("Esc") && !line.contains("secret"), "{line}");
        assert_eq!(odd_keys(&typed("ok\r")), None);
        assert_eq!(odd_keys(&[key(KeyCode::Esc)]), None);
    }

    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn typed(s: &str) -> Vec<KeyEvent> {
        s.chars()
            .map(|c| match c {
                '\r' => key(KeyCode::Enter),
                '\t' => key(KeyCode::Tab),
                c => key(KeyCode::Char(c)),
            })
            .collect()
    }

    /// Keys in chunks: those of one chunk wait at once, the next chunk comes within the gap.
    struct Script {
        chunks: std::collections::VecDeque<std::collections::VecDeque<Event>>,
        /// The gaps waited in full or in part (not the look at what is there already).
        waits: usize,
    }

    impl Script {
        fn new(chunks: Vec<Vec<KeyEvent>>) -> Self {
            let chunks = chunks
                .into_iter()
                .map(|c| c.into_iter().map(Event::Key).collect())
                .collect();
            Script { chunks, waits: 0 }
        }
    }

    impl Source for Script {
        fn read(&mut self) -> anyhow::Result<Event> {
            Ok(self.chunks.front_mut().unwrap().pop_front().unwrap())
        }
        fn waiting(&mut self, gap: Duration) -> anyhow::Result<bool> {
            if self.chunks.front().is_some_and(|c| !c.is_empty()) {
                return Ok(true);
            }
            if gap.is_zero() {
                return Ok(false);
            }
            self.waits += 1;
            self.chunks.pop_front();
            Ok(!self.chunks.is_empty())
        }
    }

    /// Reads a burst with an `echo` that takes every key: what was read, and the keys echoed.
    fn read_all(s: &mut Script) -> (Read, Vec<KeyEvent>) {
        let mut echoed = Vec::new();
        let r = read(s, |k| {
            echoed.push(k);
            Ok(true)
        })
        .unwrap();
        (r, echoed)
    }

    #[test]
    fn a_lone_letter_is_echoed_before_the_gap() {
        let mut s = Script::new(vec![typed("a")]);
        let mut waited_before = None;
        let r = read(&mut s, |_| {
            waited_before = Some(());
            Ok(true)
        })
        .unwrap();
        assert_eq!(waited_before, Some(()), "echoed");
        assert!(r.echoed);
        assert_eq!(r.keys, typed("a"), "the key stays in the burst");
        // Refused by the caller (no box is open): an ordinary key.
        let mut s = Script::new(vec![typed("a")]);
        assert!(!read(&mut s, |_| Ok(false)).unwrap().echoed);
    }

    #[test]
    fn a_paste_in_chunks_is_still_one_paste_after_an_echo() {
        let mut s = Script::new(vec![typed("a"), typed("b\rc"), typed("\rd")]);
        let (r, echoed) = read_all(&mut s);
        assert_eq!(echoed, typed("a"), "only the first key, once");
        assert_eq!(classify(r.keys), Burst::Paste("ab\rc\rd".into()));
    }

    #[test]
    fn keys_waiting_together_and_an_enter_are_not_echoed() {
        for text in ["ab", "\r", "\t"] {
            let (r, echoed) = read_all(&mut Script::new(vec![typed(text)]));
            assert!(echoed.is_empty() && !r.echoed, "{text:?}");
        }
    }

    #[test]
    fn a_key_no_paste_is_made_of_is_not_waited_after() {
        for code in [KeyCode::Down, KeyCode::Esc, KeyCode::Backspace] {
            let mut s = Script::new(vec![vec![key(code)]]);
            let (r, _) = read_all(&mut s);
            assert_eq!((r.keys, s.waits), (vec![key(code)], 0), "{code:?}");
        }
        // A key release alone is nothing to wait after either.
        let mut up = key(KeyCode::Char('a'));
        up.kind = KeyEventKind::Release;
        let mut s = Script::new(vec![vec![up]]);
        assert_eq!((read_all(&mut s).0, s.waits), (Read::default(), 0));
        // The terminal's paste key: its text may follow.
        let ins = KeyEvent::new(KeyCode::Insert, KeyModifiers::SHIFT);
        let mut s = Script::new(vec![vec![ins], typed("a\rb")]);
        assert_eq!(
            classify(read_all(&mut s).0.keys),
            Burst::Paste("a\rb".into())
        );
    }

    #[test]
    fn a_line_break_inside_a_burst_makes_it_a_paste() {
        assert_eq!(
            classify(typed("Нік,\r\rдякую!")),
            Burst::Paste("Нік,\r\rдякую!".into())
        );
        assert_eq!(classify(typed("a\rb\r")), Burst::Paste("a\rb\r".into()));
    }

    #[test]
    fn ctrl_j_and_a_newline_char_are_line_breaks_too() {
        let mut keys = typed("a\r");
        keys.push(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
        keys.extend(typed("b"));
        assert_eq!(classify(keys), Burst::Paste("a\r\nb".into()));
    }

    #[test]
    fn text_then_its_only_enter_stays_keys() {
        let keys = typed("ok\r");
        assert_eq!(classify(keys.clone()), Burst::Keys(keys));
        let one = typed("\r");
        assert_eq!(classify(one.clone()), Burst::Keys(one));
        let plain = typed("abc");
        assert_eq!(classify(plain.clone()), Burst::Keys(plain));
    }

    #[test]
    fn two_trailing_line_breaks_are_a_paste() {
        assert_eq!(classify(typed("ok\r\r")), Burst::Paste("ok\r\r".into()));
    }

    #[test]
    fn the_paste_hotkey_inside_the_burst_does_not_make_it_keys() {
        // Windows Terminal pastes on Ctrl+Ins (or Shift+Ins) and lets the key through too:
        // found live, the pasted text's line break sent the box.
        // It may come with no modifier: found live, the text ran as hotkeys and its `q` closed
        // the board.
        for m in [
            KeyModifiers::CONTROL,
            KeyModifiers::SHIFT,
            KeyModifiers::NONE,
        ] {
            let mut keys = vec![KeyEvent::new(KeyCode::Insert, m)];
            keys.extend(typed("a\rb"));
            assert_eq!(classify(keys), Burst::Paste("a\rb".into()));
            let mut after = typed("a\rb");
            after.push(KeyEvent::new(KeyCode::Insert, m));
            assert_eq!(classify(after), Burst::Paste("a\rb".into()));
        }
        // Alone, or with no line break in the text: keys, as before.
        let one = vec![
            KeyEvent::new(KeyCode::Insert, KeyModifiers::CONTROL),
            key(KeyCode::Char('x')),
        ];
        assert_eq!(classify(one.clone()), Burst::Keys(one));
    }

    #[test]
    fn a_stray_key_does_not_turn_a_pasted_text_into_hotkeys() {
        // Found live twice: a 2000-key paste with one Insert, then one Backspace in it ran as
        // hotkeys; its first line was sent and its `q` closed the board.
        let text = "first line of it\rquit, then\rmore";
        for stray in [KeyCode::Backspace, KeyCode::Insert, KeyCode::Esc] {
            for at in [0, 5, text.len()] {
                let mut keys = typed(text);
                keys.insert(at, key(stray));
                assert_eq!(
                    classify(keys),
                    Burst::Paste(text.into()),
                    "{stray:?} at {at}"
                );
            }
        }
    }

    #[test]
    fn a_long_burst_is_a_paste_without_a_line_break_too() {
        let long = "q".repeat(MANY);
        assert_eq!(classify(typed(&long)), Burst::Paste(long.clone()));
        let sent = format!("{long}\r");
        assert_eq!(classify(typed(&sent)), Burst::Paste(sent));
        let short = typed(&"q".repeat(MANY - 1));
        assert_eq!(classify(short.clone()), Burst::Keys(short));
    }

    #[test]
    fn a_burst_with_a_control_key_stays_keys() {
        let mut keys = typed("a\rb");
        keys.push(key(KeyCode::Esc));
        assert_eq!(classify(keys.clone()), Burst::Keys(keys));
        let alt = vec![
            KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT),
            key(KeyCode::Char('x')),
        ];
        assert_eq!(classify(alt.clone()), Burst::Keys(alt));
    }
}
