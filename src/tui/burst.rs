//! A paste that arrives as keys. On Windows crossterm never reports `Event::Paste`: the
//! console hands the board a pasted text as one key press per character, its line breaks as
//! Enter. Read one by one, the first Enter sends the box and the rest of the text lands on
//! the board's hotkeys. The board reads keys in bursts (what is waiting at once, see
//! `runtime`) and takes a burst for a paste when an Enter in it is followed by more of it:
//! nobody types a line break and the next key within a few milliseconds. A burst that ends
//! with its only Enter stays keys (text typed while the board was busy, then ⏎ to send).

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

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
/// key through too, into the paste's burst.
fn is_paste_key(k: &KeyEvent) -> bool {
    k.code == KeyCode::Insert
        && k.modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::SHIFT)
}

/// A burst of key presses as keys or as one paste.
pub fn classify(keys: Vec<KeyEvent>) -> Burst {
    let text: Option<String> = keys
        .iter()
        .filter(|k| !is_paste_key(k))
        .map(text_of)
        .collect();
    let Some(text) = text else {
        return Burst::Keys(keys);
    };
    let body = text.trim_end_matches(is_break);
    if body.contains(is_break)
        || (body.len() < text.len() && text[body.len()..].chars().count() > 1)
    {
        Burst::Paste(text)
    } else {
        Burst::Keys(keys)
    }
}

/// A log line for a burst read as keys that holds an Enter and a key no paste is made of:
/// what may have been a paste the board did not take for one. Key codes only, never text.
pub fn odd_keys(keys: &[KeyEvent]) -> Option<String> {
    let enter = keys.iter().any(|k| k.code == KeyCode::Enter);
    let odd: Vec<String> = keys
        .iter()
        .filter(|k| text_of(k).is_none())
        .map(|k| format!("{:?}+{:?}", k.modifiers, k.code))
        .collect();
    (enter && !odd.is_empty() && keys.len() > 1).then(|| {
        format!(
            "board: a burst of {} keys with Enter read as keys; other keys: {}",
            keys.len(),
            odd.join(" ")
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
        for m in [KeyModifiers::CONTROL, KeyModifiers::SHIFT] {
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
