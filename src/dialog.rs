//! Parse a blocked Claude Code screen into a question for the pass.
//!
//! Two shapes are recognised: an `AskUserQuestion` dialog (`☐ Title`, body,
//! numbered options, "Enter to select" footer) and a numbered permission prompt
//! ("Do you want to proceed?" + numbered options). Anything else is `Raw`.

use unicode_width::UnicodeWidthStr;

/// A question the human can answer by pressing an option number.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dialog {
    pub title: String,
    pub body: String,
    /// Selectable answers, in order: answer N is sent as key `N`. Claude lists
    /// "Type something." and "Chat about this" after the real options, so
    /// dropping them keeps the numbering intact.
    pub options: Vec<String>,
    /// The number of the "Type something." option, when the dialog offers free text.
    pub type_option: Option<u8>,
    /// The free-text field is focused with a draft in it (footer `enter to submit`): digits
    /// type into the draft, so an answer first leaves the field (`up`) or clears it.
    pub editing: bool,
    /// Screen rows that draft takes.
    pub draft_rows: usize,
    /// Empty rows between that draft and the key hints beyond the one always there: new lines
    /// at the draft's end (or the cursor wrapped onto a row of its own).
    pub draft_breaks: usize,
    /// A multiSelect AskUserQuestion: each row a checkbox (`[ ]` / `[✔]`), a digit toggles
    /// its row without moving the cursor, an unnumbered `Submit` row sends the checked ones.
    pub multi: bool,
    /// Rows checked now (option numbers, the free-text row included): multi only.
    pub checked: Vec<u8>,
    /// The row under the cursor (`❯`); the Submit row counts as `submit_row`.
    pub cursor: Option<u8>,
    /// The Submit row's place below the numbered rows (their count + 1): multi only.
    pub submit_row: Option<u8>,
    /// Text typed into a multi dialog's free-text row (shown in place of `Type something`).
    pub typed: Option<String>,
    /// The Submit step after a multi-question dialog's last tab, every tab answered: option 1
    /// sends the answers and asks nothing new.
    pub ready_to_submit: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    Dialog(Dialog),
    /// Last lines of an unrecognised blocked screen.
    Raw(String),
}

const RAW_LINES: usize = 30;

/// One line describing a raw blocked screen: the last line asking something,
/// else the last meaningful line (separators and key-hint footers skipped).
pub fn raw_summary(text: &str) -> String {
    let meaningful: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !is_separator(l) && !is_footer(l))
        .collect();
    meaningful
        .iter()
        .rev()
        .find(|l| l.contains('?'))
        .or_else(|| meaningful.last())
        .map_or_else(|| "blocked".to_string(), |l| l.to_string())
}

pub fn parse(screen: &str) -> Parsed {
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    match parse_dialog(&lines) {
        Some(d) => Parsed::Dialog(d),
        None => Parsed::Raw(last_lines(&lines, RAW_LINES)),
    }
}

/// A screen no dialog parser reads: its last lines, as a raw question keeps them.
pub fn raw_tail(screen: &str) -> String {
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    last_lines(&lines, RAW_LINES)
}

fn last_lines(lines: &[&str], n: usize) -> String {
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// `"❯ 2. label"` / `"  2. label"` → `(2, "label")`.
fn option_line(line: &str) -> Option<(u8, &str)> {
    let t = line.trim_start();
    let t = t.strip_prefix('❯').map(str::trim_start).unwrap_or(t);
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 2 {
        return None;
    }
    let n: u8 = t[..digits].parse().ok()?;
    let label = t[digits..].strip_prefix(". ")?.trim();
    (!label.is_empty()).then_some((n, label))
}

fn is_separator(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| matches!(c, '─' | '╌' | '━' | '-'))
}

/// Claude Code writes the key hints as `Enter to select` or, in later versions, `enter to select`.
fn is_footer(line: &str) -> bool {
    let l = line.to_lowercase();
    ["enter to select", "esc to cancel", "enter to confirm"]
        .iter()
        .any(|f| l.contains(f))
}

fn is_select_footer(line: &str) -> bool {
    line.to_lowercase().contains("enter to select") || is_editing_footer(line)
}

/// An AskUserQuestion whose free-text field is focused: `enter to submit · ctrl+g to edit`.
fn is_editing_footer(line: &str) -> bool {
    line.to_lowercase().contains("enter to submit")
}

/// The line above an AskUserQuestion's text.
enum Header {
    /// One question: `☐ Title`, or `Ask · Title` (Claude 2.1.339).
    Title { title: String },
    /// Several questions: `← ☐ a ☒ b … ✔ Submit →`, or `Ask  a ✔   b   Submit` (2.1.339).
    Tabs,
}

fn ask_header(line: &str) -> Option<Header> {
    let t = line.trim();
    if t.starts_with('☐') || t.starts_with('☒') {
        let title = t.trim_start_matches(['☐', '☒']).trim().to_string();
        return Some(Header::Title { title });
    }
    if t.starts_with('←') && (t.contains('☐') || t.contains('☒')) {
        return Some(Header::Tabs);
    }
    if let Some(title) = t.strip_prefix("Ask ·") {
        return Some(Header::Title {
            title: title.trim().to_string(),
        });
    }
    (t.starts_with("Ask  ") && t.ends_with("Submit")).then_some(Header::Tabs)
}

/// Whether a dialog's tab bar shows every question answered (`☒ a`, or `a ✔` in 2.1.339).
fn all_tabs_answered(bar: &str) -> bool {
    let t = bar.trim();
    if t.starts_with('←') {
        return t.contains('☒') && !t.contains('☐');
    }
    let Some(tabs) = t
        .strip_prefix("Ask  ")
        .and_then(|t| t.strip_suffix("Submit"))
    else {
        return false;
    };
    let mut tabs = tabs
        .split("  ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .peekable();
    tabs.peek().is_some() && tabs.all(|t| t.ends_with('✔'))
}

struct Entry {
    n: u8,
    label: String,
    extra: Vec<String>,
    /// `Some` for a multiSelect row: checked or not.
    checked: Option<bool>,
}

/// `"[ ] alpha"` → `(Some(false), "alpha")`, `"[✔] alpha"` → `(Some(true), "alpha")`.
fn checkbox(label: &str) -> (Option<bool>, &str) {
    let Some(rest) = label.strip_prefix('[') else {
        return (None, label);
    };
    let Some((mark, tail)) = rest.split_once(']') else {
        return (None, label);
    };
    let on = match mark.trim() {
        "" => false,
        "✔" | "✓" | "x" | "X" | "×" => true,
        _ => return (None, label),
    };
    (Some(on), tail.trim_start())
}

fn parse_dialog(lines: &[&str]) -> Option<Dialog> {
    let first = lines
        .iter()
        .rposition(|l| matches!(option_line(l), Some((1, _))))?;
    let mut entries: Vec<Entry> = Vec::new();
    let mut footer = None;
    let mut focused = None;
    let mut submit_focused = false;
    // Empty rows right above the footer.
    let mut empty = 0usize;
    for line in &lines[first..] {
        if is_footer(line) {
            footer = Some(*line);
            break;
        }
        if line.trim().is_empty() {
            empty += 1;
            continue;
        }
        empty = 0;
        if is_separator(line) {
            continue;
        }
        let bare = line.trim().trim_start_matches('❯').trim();
        if matches!(bare, "Submit" | "Next") && entries.last().is_some_and(|e| e.checked.is_some())
        {
            // A multiSelect dialog's Submit row (`Next` on a tab before the last): no
            // number, under the options.
            submit_focused = line.trim_start().starts_with('❯');
            continue;
        }
        match option_line(line) {
            Some((n, label)) if n as usize == entries.len() + 1 => {
                if line.trim_start().starts_with('❯') {
                    focused = Some(n);
                }
                let (checked, label) = checkbox(label);
                entries.push(Entry {
                    n,
                    label: label.to_string(),
                    extra: vec![],
                    checked,
                })
            }
            _ => entries.last_mut()?.extra.push(line.trim().to_string()),
        }
    }
    if entries.len() < 2 {
        return None;
    }
    let multi = entries.iter().all(|e| e.checked.is_some());
    let before = &lines[..first];

    // AskUserQuestion: a title or tab bar above the options and the "Enter to select" footer
    // (a multiSelect one reads `space to toggle` or `enter to confirm`).
    if let Some(ti) = before.iter().rposition(|l| ask_header(l).is_some())
        && (multi || footer.is_some_and(is_select_footer))
    {
        if multi {
            return Some(multi_dialog(
                lines,
                before,
                ti,
                entries,
                focused,
                submit_focused,
            ));
        }
        let submit_step = entries.first().is_some_and(|e| e.label == "Submit answers");
        let (title, mut body) = if submit_step {
            // After the last tab: the answers given, then Submit / Cancel.
            let answers: Vec<String> = question_lines(before, ti)
                .filter(|l| !l.is_empty())
                .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect();
            ("Submit answers?".to_string(), answers.join("\n"))
        } else {
            ask_text(lines, before, ti)
        };
        // In the field's editing state the focused row is the free-text field with a draft.
        let draft_row = footer.filter(|f| is_editing_footer(f)).and(focused);
        let mut options = Vec::new();
        let mut type_option = None;
        let mut draft_rows = 0;
        for e in entries {
            if Some(e.n) == draft_row {
                type_option = Some(e.n);
                if !e.label.starts_with("Type something") {
                    draft_rows = 1 + e.extra.len();
                    let draft =
                        std::iter::once(e.label.as_str()).chain(e.extra.iter().map(String::as_str));
                    let note = format!("{DRAFT_NOTE}{}", draft.collect::<Vec<_>>().join(" "));
                    body = if body.is_empty() {
                        note
                    } else {
                        format!("{body}\n{note}")
                    };
                }
            } else if e.label.starts_with("Type something") {
                type_option = Some(e.n);
            } else if e.label.starts_with("Chat about this") {
                // Leaves the dialog for a chat; never offered on the pass.
            } else if e.extra.is_empty() {
                options.push(e.label);
            } else {
                options.push(format!("{} — {}", e.label, e.extra.join(" ")));
            }
        }
        return (options.len() >= 2 || type_option.is_some()).then_some(Dialog {
            title,
            body,
            options,
            type_option,
            editing: draft_row.is_some(),
            draft_rows,
            draft_breaks: if draft_rows > 0 {
                empty.saturating_sub(1)
            } else {
                0
            },
            ready_to_submit: submit_step && all_tabs_answered(before[ti]),
            ..Default::default()
        });
    }

    // Numbered prompt (permissions): a question line ending with '?' right above option 1.
    let qi = before.iter().rposition(|l| !l.trim().is_empty())?;
    let title = before[qi].trim();
    if !title.ends_with('?') {
        return None;
    }
    let start = before[..qi]
        .iter()
        .rposition(|l| l.trim().starts_with('─'))
        .map_or(0, |i| i + 1);
    let body = before[start..qi]
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !is_separator(l))
        .collect::<Vec<_>>()
        .join("\n");
    let options = entries
        .into_iter()
        .map(|e| {
            if e.extra.is_empty() {
                e.label
            } else {
                format!("{} {}", e.label, e.extra.join(" "))
            }
        })
        .collect();
    Some(Dialog {
        title: title.to_string(),
        body,
        options,
        ..Default::default()
    })
}

/// The lines under an AskUserQuestion header, without their `│` bar; rules left out.
fn question_lines<'a>(before: &'a [&'a str], ti: usize) -> impl Iterator<Item = &'a str> {
    before[ti + 1..]
        .iter()
        .map(|l| l.trim().trim_start_matches('│').trim())
        .filter(|l| !is_separator(l))
}

/// The question text under an AskUserQuestion header: `(title, body)`. Under a tab bar the
/// question's first line is the title.
fn ask_text(screen: &[&str], before: &[&str], ti: usize) -> (String, String) {
    let text = unwrap_lines(screen, before, ti);
    match ask_header(before[ti]) {
        Some(Header::Title { title }) => (title, text),
        _ => match text.split_once('\n') {
            Some((title, body)) => (title.to_string(), body.trim_start_matches('\n').to_string()),
            None => (text, String::new()),
        },
    }
}

/// Columns Claude Code leaves free at the right of a wrapped question, and a little slack.
const WRAP_MARGIN: usize = 6;

/// The question as its agent wrote it: a line the terminal wrapped is joined with the next, a
/// line break of the agent's own (a list, a paragraph) is kept. The screen does not say which
/// is which, so a break counts as the terminal's only where the next word had no room left.
fn unwrap_lines(screen: &[&str], before: &[&str], ti: usize) -> String {
    let pane = screen.iter().map(|l| l.width()).max().unwrap_or(0);
    let room = pane.saturating_sub(WRAP_MARGIN);
    let mut out = String::new();
    // The width of the screen line above; 0 after an empty one.
    let mut above = 0;
    for raw in &before[ti + 1..] {
        let line = raw.trim().trim_start_matches('│').trim();
        if is_separator(line) {
            continue;
        }
        if line.is_empty() {
            if above > 0 {
                out.push('\n');
            }
            above = 0;
            continue;
        }
        let word = line.split_whitespace().next().map_or(0, |w| w.width());
        if above > 0 && !is_list_item(line) && above + 1 + word > room {
            out.push(' ');
        } else if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
        above = raw.width();
    }
    out.trim().to_string()
}

/// `• item`, `- item`, `1. item`: starts a line of its own.
pub fn is_list_item(line: &str) -> bool {
    ["• ", "- ", "* ", "– ", "— "]
        .iter()
        .any(|m| line.starts_with(m))
        || {
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            (1..=2).contains(&digits) && [". ", ") "].iter().any(|m| line[digits..].starts_with(m))
        }
}

/// Whether two texts are the same but for white space: where a text is broken depends on the
/// pane's width, and a long word may be cut in two.
pub fn same_text(a: &str, b: &str) -> bool {
    let bare = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    bare(a) == bare(b)
}

/// The start of the line a draft in the dialog's text field adds to the body.
const DRAFT_NOTE: &str = "✎ typed, not sent: ";

/// `text` without the note of a draft.
pub fn without_draft(text: &str) -> String {
    text.lines()
        .filter(|l| !l.starts_with(DRAFT_NOTE))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the screen shows above its dialog (the agent's last work): the dialog itself is on
/// the pass already. A screen with no dialog comes back whole.
pub fn above_dialog(screen: &str) -> Vec<&str> {
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    if parse_dialog(&lines).is_none() {
        return lines;
    }
    let first = lines
        .iter()
        .rposition(|l| matches!(option_line(l), Some((1, _))))
        .unwrap_or(0);
    let top = lines[..first]
        .iter()
        .rposition(|l| ask_header(l).is_some())
        .unwrap_or(first);
    let end = lines[..top]
        .iter()
        .rposition(|l| l.trim().starts_with('─'))
        .unwrap_or(if top < first { top } else { 0 });
    let end = lines[..end]
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .map_or(0, |i| i + 1);
    lines[..end].to_vec()
}

/// A multiSelect AskUserQuestion. Its last row is the free-text one: `Type something`
/// until text is typed into it, then the text.
fn multi_dialog(
    screen: &[&str],
    before: &[&str],
    ti: usize,
    entries: Vec<Entry>,
    focused: Option<u8>,
    submit_focused: bool,
) -> Dialog {
    let (title, body) = ask_text(screen, before, ti);
    let submit_row = entries.len() as u8 + 1;
    let checked = entries
        .iter()
        .filter(|e| e.checked == Some(true))
        .map(|e| e.n)
        .collect();
    let last = entries.len();
    let mut options = Vec::new();
    let mut type_option = None;
    let mut typed = None;
    for (i, e) in entries.into_iter().enumerate() {
        if i + 1 == last {
            type_option = Some(e.n);
            if !e.label.starts_with("Type something") {
                let all = std::iter::once(e.label).chain(e.extra).collect::<Vec<_>>();
                typed = Some(all.join(" "));
            }
        } else if e.extra.is_empty() {
            options.push(e.label);
        } else {
            options.push(format!("{} — {}", e.label, e.extra.join(" ")));
        }
    }
    Dialog {
        title,
        body,
        options,
        type_option,
        multi: true,
        checked,
        cursor: if submit_focused {
            Some(submit_row)
        } else {
            focused
        },
        submit_row: Some(submit_row),
        typed,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ask_dialog() {
        let Parsed::Dialog(d) = parse(include_str!("../tests/fixtures/dialog_ask.txt")) else {
            panic!("expected a dialog");
        };
        assert_eq!(d.title, "Цвет");
        assert_eq!(d.body, "Выберите цвет");
        assert_eq!(
            d.options,
            vec![
                "red (красный) — Красный цвет".to_string(),
                "blue (синий) — Синий цвет".to_string()
            ]
        );
        assert_eq!(d.type_option, Some(3));
    }

    /// A multi-question AskUserQuestion: a tab bar (`← ☐ a ☒ b … ✔ Submit →`) instead of
    /// one `☐ Title`; the question is the text under it.
    #[test]
    fn parses_a_tabbed_ask_dialog() {
        let Parsed::Dialog(d) = parse(include_str!("../tests/fixtures/dialog_tabs_3.txt")) else {
            panic!("expected a dialog");
        };
        assert_eq!(
            d.title,
            "«Clients Google Workspace» для info@estates-mail.es — какой тенант?"
        );
        assert_eq!(d.body, "");
        assert_eq!(d.options.len(), 2, "{:?}", d.options);
        assert!(
            d.options[0].starts_with("clientco.com (Recommended) — Тенант"),
            "{:?}",
            d.options
        );
        assert_eq!(d.type_option, Some(3));
    }

    fn dialog(fixture: &str) -> Dialog {
        match parse(fixture) {
            Parsed::Dialog(d) => d,
            Parsed::Raw(r) => panic!("expected a dialog, got raw:\n{r}"),
        }
    }

    /// Claude Code 2.1.339: an `Ask · Title` header, the question under it behind `│`,
    /// wrapped over two lines; "Type something else" instead of "Type something.".
    #[test]
    fn parses_an_ask_dialog_of_claude_2_1_339() {
        let d = dialog(include_str!("../tests/fixtures/dialog_ask_v2.txt"));
        assert_eq!(d.title, "Вопрос");
        assert_eq!(
            d.body,
            "Ваше сообщение обрезано: текст вопроса после `question \\` не передан. Что делаем?"
        );
        assert_eq!(d.options.len(), 3, "{:?}", d.options);
        assert!(
            d.options[0].starts_with("Ввести текст вручную — Напишите нужный вопрос"),
            "{:?}",
            d.options
        );
        assert_eq!(d.type_option, Some(4));
    }

    /// A later Claude Code writes the footer in lower case: `enter to select · esc to cancel`.
    #[test]
    fn parses_an_ask_dialog_with_a_lower_case_footer() {
        let d = dialog(include_str!("../tests/fixtures/dialog_ask_v3.txt"));
        assert_eq!(d.title, "Prod SSH");
        assert!(d.body.starts_with("ACME-3609 (баны CrowdSec"), "{}", d.body);
        assert!(
            d.body.ends_with("Ничего не меняю. Разрешаешь?"),
            "{}",
            d.body
        );
        assert_eq!(d.options.len(), 3, "{:?}", d.options);
        assert_eq!(
            d.options[1],
            "Только duser — Без cscli: только staff-view.json и nginx-логи, происхождение бана определю по ним"
        );
        assert_eq!(d.type_option, Some(4));
    }

    /// The agent's own line breaks stay (paragraphs, a list); a line the pane wrapped is joined.
    #[test]
    fn keeps_the_line_breaks_of_a_question() {
        let d = dialog(include_str!(
            "../tests/fixtures/dialog_tabs_v3_multiline.txt"
        ));
        assert_eq!(d.title, "Отправить Адаму в личку это сообщение?");
        assert_eq!(
            d.body,
            "Adam, recap from today:\n\
             • Storefront: not ready yet, I'll show it to the team at the end of today and collect feedback. My estimate is next week.\n\
             • Payments: I'm asking for a gateway (urgent).\n\
             • Ads: starting onboarding with the agency (8% fee). No ads from personal accounts."
        );
        assert_eq!(d.options.len(), 3, "{:?}", d.options);
    }

    #[test]
    fn an_empty_line_inside_the_body_stays() {
        let s = include_str!("../tests/fixtures/dialog_tabs_v3_multiline.txt")
            .replace(" Ask  Адаму   Андрею   Submit", " Ask · Адаму");
        let d = dialog(&s);
        assert_eq!(d.title, "Адаму");
        assert!(
            d.body.starts_with(
                "Отправить Адаму в личку это сообщение?\n\nAdam, recap from today:\n• "
            ),
            "{}",
            d.body
        );
    }

    #[test]
    fn what_is_above_a_dialog_is_the_agents_work() {
        let above = above_dialog(include_str!(
            "../tests/fixtures/dialog_tabs_v3_multiline.txt"
        ));
        assert_eq!(
            above,
            [
                "● Черновики готовы, отправляю на согласование.",
                "",
                "› slack drafts: 2 ready"
            ]
        );
        assert_eq!(
            above_dialog("› grep\n● done"),
            ["› grep", "● done"],
            "no dialog: all of it"
        );
    }

    /// The free-text row holds a draft that was never sent (its Enter became a new line):
    /// the footer reads `enter to submit`, the focused row is the draft. The draft is the
    /// free-text option, not an answer; digits would type into it.
    #[test]
    fn parses_a_dialog_with_a_draft_in_its_text_field() {
        let d = dialog(include_str!("../tests/fixtures/dialog_editing.txt"));
        assert_eq!(d.title, "Выберите цвет");
        assert_eq!(d.options, vec!["red — Красный", "blue — Синий"]);
        assert_eq!(d.type_option, Some(3));
        assert!(d.editing);
        assert_eq!(
            d.body,
            "✎ typed, not sent: надо исследовать почему на проде dev пакеты и разобраться. такого по хорошему быть не должно 33"
        );
        assert!(!dialog(include_str!("../tests/fixtures/dialog_tabs_v2_1.txt")).editing);
    }

    /// Claude Code 2.1.339's multi-question dialog: a tab bar `Ask  a ✔   b   Submit`.
    #[test]
    fn parses_a_tabbed_ask_dialog_of_claude_2_1_339() {
        let d = dialog(include_str!("../tests/fixtures/dialog_tabs_v2_1.txt"));
        assert_eq!(
            d.title,
            "Срочные заказы с UPS 2nd Day уходят Ground через правило 169, это длинный текст \
             который должен перенестись на вторую строку в узком окне. Что делаем?"
        );
        assert_eq!(d.body, "");
        assert_eq!(d.options.len(), 2, "{:?}", d.options);
        assert_eq!(d.type_option, Some(3));
        let d = dialog(include_str!("../tests/fixtures/dialog_tabs_v2_2.txt"));
        assert_eq!(d.title, "Кто логинится в CRM?");
        assert_eq!(
            d.options,
            vec![
                "Я — Вход в CRM выполняет пользователь (вы).",
                "Ты — Вход в CRM выполняет Claude (ассистент)."
            ]
        );
    }

    /// After the last tab: the answers and Submit / Cancel. It is a question too, or the
    /// bus takes the waiting pane for a lost answer and revives the last tab.
    #[test]
    fn parses_the_submit_step_of_a_tabbed_dialog() {
        let d = dialog(include_str!("../tests/fixtures/dialog_tabs_v2_submit.txt"));
        assert_eq!(d.title, "Submit answers?");
        assert_eq!(d.body, "Пункт 5: Оставить\nCRM вход: Ты");
        assert_eq!(d.options, vec!["Submit answers", "Cancel"]);
        assert_eq!(d.type_option, None);
    }

    /// A multiSelect AskUserQuestion: `[ ]` / `[✔]` before each label, an unnumbered
    /// `Submit` row under the options, the footer `space to toggle` (no `enter to select`).
    #[test]
    fn parses_a_multi_select_dialog() {
        let d = dialog(include_str!("../tests/fixtures/dialog_multi.txt"));
        assert!(d.multi);
        assert_eq!(d.title, "Bugs");
        assert_eq!(d.body, "Which to file?");
        assert_eq!(
            d.options,
            vec!["alpha — first", "beta — second", "gamma — third"]
        );
        assert_eq!(d.type_option, Some(4));
        assert_eq!(d.checked, Vec::<u8>::new());
        assert_eq!(d.cursor, Some(1));
        assert_eq!(d.submit_row, Some(5));

        let d = dialog(include_str!("../tests/fixtures/dialog_multi_checked.txt"));
        assert_eq!(d.checked, vec![1, 3]);
        assert_eq!(d.options[2], "gamma — third");
    }

    /// Typed text sits in the free-text row, checked; the cursor on it, then on Submit.
    #[test]
    fn parses_a_multi_select_dialog_with_text_and_submit_focused() {
        let d = dialog(include_str!("../tests/fixtures/dialog_multi_typed.txt"));
        assert!(d.multi);
        assert_eq!(d.options.len(), 3, "{:?}", d.options);
        assert_eq!(d.type_option, Some(4));
        assert_eq!(d.checked, vec![1, 4]);
        assert_eq!(d.cursor, Some(4));
        assert_eq!(d.typed.as_deref(), Some("delta free"));
        assert!(
            !d.editing,
            "digits toggle here; the text field is not a single-select draft"
        );

        let d = dialog(include_str!("../tests/fixtures/dialog_multi_submit.txt"));
        assert_eq!(d.cursor, Some(5));
        assert_eq!(d.submit_row, Some(5));
        assert_eq!(d.options.len(), 3, "{:?}", d.options);
    }

    /// A multiSelect tab of a tabbed dialog: its Submit row reads `Next`.
    #[test]
    fn parses_a_multi_select_tab_whose_submit_row_is_next() {
        let d = dialog(include_str!("../tests/fixtures/dialog_multi_tabs.txt"));
        assert!(d.multi);
        assert_eq!(d.title, "Какие баги заводить?");
        assert_eq!(
            d.options,
            vec!["alpha — Заводим баг alpha", "beta — Заводим баг beta"]
        );
        assert_eq!(d.type_option, Some(3));
        assert_eq!(d.typed, None);
        assert_eq!((d.cursor, d.submit_row), (Some(4), Some(4)));
    }

    #[test]
    fn a_single_select_dialog_is_not_multi() {
        let d = dialog(include_str!("../tests/fixtures/dialog_ask_v2.txt"));
        assert!(!d.multi);
        assert_eq!(d.submit_row, None);
    }

    #[test]
    fn parses_permission_prompt_as_dialog() {
        let Parsed::Dialog(d) = parse(include_str!("../tests/fixtures/permission_prompt.txt"))
        else {
            panic!("expected a dialog");
        };
        assert_eq!(d.title, "Do you want to proceed?");
        assert!(
            d.body.contains("echo kitchen-probe > probe.txt"),
            "{}",
            d.body
        );
        assert_eq!(d.options.len(), 4);
        assert_eq!(d.options[0], "Yes");
        assert_eq!(
            d.options[1],
            r"Yes, and always allow access to C:\example\lab-cwd from this project"
        );
        assert_eq!(d.options[3], "No");
        assert_eq!(d.type_option, None);
    }

    #[test]
    fn trust_prompt_is_raw() {
        let Parsed::Raw(text) = parse(include_str!("../tests/fixtures/trust_prompt.txt")) else {
            panic!("expected raw");
        };
        assert!(text.contains("trust"), "{text}");
    }

    #[test]
    fn garbage_screen_is_raw() {
        assert_eq!(parse(""), Parsed::Raw(String::new()));
        assert!(matches!(parse("\u{1b}[31m???"), Parsed::Raw(_)));
        assert!(matches!(parse("1. lonely option\n"), Parsed::Raw(_)));
    }

    #[test]
    fn raw_summary_prefers_the_question_line() {
        let s = raw_summary(include_str!("../tests/fixtures/trust_prompt.txt"));
        assert!(
            s.starts_with("Quick safety check: Is this a project"),
            "{s}"
        );
        assert_eq!(
            raw_summary("output\nWaiting for input\n───\nEsc to cancel\n"),
            "Waiting for input"
        );
        assert_eq!(raw_summary(""), "blocked");
    }

    #[test]
    fn raw_keeps_last_30_lines() {
        let screen: String = (1..=50).map(|i| format!("line {i}\n")).collect();
        let Parsed::Raw(text) = parse(&screen) else {
            panic!()
        };
        assert_eq!(text.lines().count(), 30);
        assert!(text.starts_with("line 21"));
    }
}
