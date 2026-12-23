//! Codex's approval menu: `Would you like to run the following command?`, the reason and the
//! command, numbered options, `Press enter to confirm or esc to cancel`. A digit answers it.

use super::DialogOps;
use crate::dialog::{Dialog, Parsed, raw_tail};

pub struct CodexDialog;

const FOOTER: &str = "press enter to confirm or esc to cancel";
const QUESTIONS: [&str; 2] = ["Would you like", "Do you want"];
/// What the menu's first line under its question starts with.
const DETAILS: [&str; 3] = ["Environment:", "Reason:", "$ "];
/// The option after which Codex waits for words in its prompt.
const NO: &str = "No, and tell Codex what to do differently";

impl DialogOps for CodexDialog {
    fn parse(&self, screen: &str) -> Parsed {
        let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
        match menu(&lines) {
            Some(m) => Parsed::Dialog(m.dialog),
            None => Parsed::Raw(raw_tail(screen)),
        }
    }
}

struct Menu {
    dialog: Dialog,
    /// The line of the question.
    top: usize,
}

/// The screen above the menu; `None` when there is no menu on it.
pub fn above<'a>(screen: &'a str) -> Option<Vec<&'a str>> {
    let lines: Vec<&'a str> = screen.lines().map(str::trim_end).collect();
    let top = menu(&lines)?.top;
    let end = lines[..top]
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    Some(lines[..end].to_vec())
}

/// `› 2. label` / `  2. label` → `(2, "label")`.
fn row(line: &str) -> Option<(usize, &str)> {
    let t = line.trim_start();
    let t = t.strip_prefix('›').unwrap_or(t).trim_start();
    let (n, label) = t.split_once(". ")?;
    Some((n.parse().ok()?, label.trim()))
}

/// `Yes, proceed (y)` → `Yes, proceed`: the key hint is the pane's.
fn without_key(label: &str) -> &str {
    match label.strip_suffix(')').and_then(|l| l.rsplit_once(" (")) {
        Some((l, key)) if key.len() <= 3 && key.chars().all(|c| c.is_ascii_alphabetic()) => l,
        _ => label,
    }
}

fn menu(lines: &[&str]) -> Option<Menu> {
    let last_text = |upto: usize| lines[..upto].iter().rposition(|l| !l.trim().is_empty());
    let footer = last_text(lines.len())?;
    if lines[footer].trim().to_lowercase() != FOOTER {
        return None;
    }
    // The options are the unbroken block right above the footer; the command above them may
    // hold numbered lines of its own.
    let last = last_text(footer)?;
    let first = lines[..last]
        .iter()
        .rposition(|l| l.trim().is_empty())
        .map_or(0, |i| i + 1);
    let mut options: Vec<String> = vec![];
    for line in &lines[first..=last] {
        match row(line) {
            Some((n, label)) if n == options.len() + 1 => options.push(label.to_string()),
            // A long option wraps.
            _ => {
                let o = options.last_mut()?;
                o.push(' ');
                o.push_str(line.trim());
            }
        }
    }
    let options: Vec<String> = options.iter().map(|o| without_key(o).to_string()).collect();
    let asks = |i: &usize| {
        let l = lines[*i].trim_start();
        QUESTIONS.iter().any(|q| l.starts_with(q))
    };
    // The menu's own question is followed by its details; the command may hold a line that
    // reads like one, and taking that would hide the command's start.
    let details = |i: &usize| {
        lines[i + 1..first]
            .iter()
            .map(|l| l.trim_start())
            .find(|l| !l.is_empty())
            .is_some_and(|l| DETAILS.iter().any(|d| l.starts_with(d)))
    };
    let top = (0..first)
        .rev()
        .find(|i| asks(i) && details(i))
        .or_else(|| (0..first).rev().find(asks))?;
    let body: Vec<&str> = lines[top + 1..first]
        .iter()
        .map(|l| l.strip_prefix("  ").unwrap_or(l))
        .collect();
    Some(Menu {
        dialog: Dialog {
            title: lines[top].trim().to_string(),
            body: body.join("\n").trim_matches('\n').to_string(),
            type_option: options.iter().position(|o| o == NO).map(|i| i as u8 + 1),
            options,
            ..Default::default()
        },
        top,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const APPROVAL: &str = include_str!("../../tests/fixtures/codex_approval_1.txt");

    fn dialog(screen: &str) -> Dialog {
        match CodexDialog.parse(screen) {
            Parsed::Dialog(d) => d,
            Parsed::Raw(r) => panic!("raw: {r}"),
        }
    }

    #[test]
    fn the_approval_menu_is_a_dialog() {
        let d = dialog(APPROVAL);
        assert_eq!(d.title, "Would you like to run the following command?");
        assert_eq!(
            d.body,
            "Environment: local\n\nReason: Allow this kitchen command to run outside the sandbox after the shell launcher failed its ACL check?\n\n$ kitchen register --role sous"
        );
        assert_eq!(
            d.options,
            [
                "Yes, proceed",
                "Yes, and don't ask again for commands that start with `kitchen register --role sous`",
                "No, and tell Codex what to do differently"
            ]
        );
        assert_eq!(d.type_option, Some(3));
        assert!(!d.multi && !d.editing);
    }

    #[test]
    fn a_command_with_numbered_lines_is_not_an_option() {
        let s = APPROVAL.replace(
            "$ kitchen register --role sous\n",
            "$ cat <<X\n  1. foo\n  2. bar\n\n  3. baz\n  X\n",
        );
        let d = dialog(&s);
        assert_eq!(d.options.len(), 3);
        assert_eq!(d.options[0], "Yes, proceed");
        assert!(
            d.body.ends_with("$ cat <<X\n1. foo\n2. bar\n\n3. baz\nX"),
            "{}",
            d.body
        );
    }

    /// Else the pass would show only the command's tail, and the human approve it unseen.
    #[test]
    fn a_question_inside_the_command_does_not_hide_its_start() {
        let s = APPROVAL.replace(
            "$ kitchen register --role sous\n",
            "$ rm -rf build && cat <<X\n  Do you want tea?\n  X\n",
        );
        let d = dialog(&s);
        assert_eq!(d.title, "Would you like to run the following command?");
        assert!(d.body.contains("$ rm -rf build"), "{}", d.body);
        // Nor does what the agent said before the menu become its question.
        let s = format!("• Do you want me to go on?\n\n  Do you want it?\n\n  Yes.\n{APPROVAL}");
        assert_eq!(dialog(&s), dialog(APPROVAL));
    }

    #[test]
    fn a_wrapped_option_is_joined() {
        let s = APPROVAL.replace(
            "commands that start with `kitchen register --role sous` (p)",
            "commands that\n     start with `kitchen register --role sous` (p)",
        );
        assert_eq!(dialog(&s).options, dialog(APPROVAL).options);
    }

    #[test]
    fn the_trust_prompt_stays_raw() {
        for s in [
            "  Do you trust the contents of this directory?\n\n› 1. Yes, continue\n  2. No, quit\n\n  Press enter to continue",
            "› hello\n\n  ? for shortcuts",
            "",
            "  Press enter to confirm or esc to cancel",
            // Its question scrolled off the captured lines: a part of a command is no question.
            "  more\n\n› 1. Yes, proceed (y)\n  2. No (esc)\n\n  Press enter to confirm or esc to cancel",
        ] {
            assert!(matches!(CodexDialog.parse(s), Parsed::Raw(_)), "{s}");
        }
    }

    fn question(screen: &str) -> crate::ledger::Question {
        let l = crate::ledger::Ledger::open_memory().unwrap();
        let a = l
            .register_agent(crate::ledger::NewAgent {
                pane_id: "p1".into(),
                name: "seo".into(),
                ..Default::default()
            })
            .unwrap();
        let id = l
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &CodexDialog.parse(screen),
            ))
            .unwrap();
        l.question(id).unwrap().unwrap()
    }

    #[test]
    fn another_command_is_another_dialog() {
        let q = question(APPROVAL);
        assert!(CodexDialog.still(APPROVAL, &q));
        let other = APPROVAL.replace("$ kitchen register --role sous", "$ rm -rf build");
        assert!(!CodexDialog.still(&other, &q));
        // The same menu in a narrower pane.
        let narrow = APPROVAL.replace("outside the sandbox after", "outside the\n  sandbox after");
        assert!(CodexDialog.still(&narrow, &q));
    }

    #[test]
    fn above_the_menu_is_what_the_agent_did() {
        let above = above(APPROVAL).unwrap();
        assert_eq!(
            above.last().unwrap().trim(),
            "▸ 2 tool calls · Running kitchen register --role sous"
        );
        assert_eq!(super::above("› hi"), None);
    }
}
