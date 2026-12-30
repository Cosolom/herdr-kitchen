//! The input box (canvas `Thread`, prop `input`): a rounded frame whose top border says whom
//! you write to and whose bottom border carries the keys. Inside, either the editor (it
//! word-wraps and grows up to `MAX_ROWS`, then scrolls) or an idle hint.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph};

use crate::tui::app::{App, Input};
use crate::tui::editor::Editor;
use crate::tui::model::{Model, Node};
use crate::tui::theme::{self, BORDER, DIM, GUIDE, SOUS};

fn fg(c: Color) -> St {
    St::default().fg(c)
}

/// What the box holds.
pub enum BoxBody<'a> {
    Editing(&'a Editor),
    /// A draft kept with Esc (canvas `Thread`, prop `input = draft kept`): dim, no cursor.
    Draft(&'a Editor),
    Idle(Line<'static>),
}

/// Columns the frame and its padding take from the width.
const CHROME_W: u16 = 4;

/// A closed box shows at most this many rows of its draft.
const DRAFT_ROWS: usize = 3;

/// Rows the box wants at `width`: the text's wrapped rows plus the two borders.
pub fn height(body: &BoxBody, width: u16) -> u16 {
    match body {
        BoxBody::Editing(e) => e.rows(width.saturating_sub(CHROME_W)) + 2,
        BoxBody::Draft(e) => draft_lines(e, width.saturating_sub(CHROME_W)).len() as u16 + 2,
        BoxBody::Idle(_) => 3,
    }
}

/// The draft's first rows, wrapped at `width`, behind a cream `✎`.
fn draft_lines(e: &Editor, width: u16) -> Vec<Line<'static>> {
    let text = format!("✎ {}", e.text());
    let rows: Vec<String> = text
        .lines()
        .flat_map(|l| theme::wrap(l, usize::from(width.max(1))))
        .take(DRAFT_ROWS)
        .collect();
    rows.into_iter()
        .enumerate()
        .map(|(i, r)| match r.strip_prefix("✎ ").filter(|_| i == 0) {
            Some(rest) => Line::from(vec![
                Span::styled("✎ ", fg(SOUS)),
                Span::styled(rest.to_string(), fg(DIM)),
            ]),
            None => Line::styled(r, fg(DIM)),
        })
        .collect()
}

/// `✎ draft · 2 lines · i continue`.
fn draft_hint(e: &Editor) -> Line<'static> {
    let n = e.text().lines().count();
    let mut spans = vec![
        Span::raw(" "),
        Span::styled("✎", fg(SOUS)),
        Span::styled(
            format!(" draft · {n} line{} · ", if n == 1 { "" } else { "s" }),
            fg(GUIDE),
        ),
    ];
    spans.push(Span::styled("i", fg(SOUS)));
    spans.push(Span::styled(" continue ", fg(GUIDE)));
    Line::from(spans)
}

/// `⏎ send · alt+v image · alt+⏎ new line · ←→↑↓ move · esc keep as draft` (one-line boxes
/// leave out the new line). Every box takes an image as a saved file's path.
/// Alt+V, not Ctrl+V: the terminal keeps Ctrl+V for its own paste, which with only an image on
/// the clipboard delivers nothing (seen live, 2026-12-16); Alt+V is Claude Code's key too.
/// Alt+⏎, not Shift+⏎: through Herdr, Shift+⏎ and Ctrl+J arrive as a plain ⏎ (seen in
/// kitchen-lab, 2026-11-28), so a hint naming them would send half a message.
fn hint(multiline: bool, stash: Option<&Editor>) -> Line<'static> {
    let keys: Vec<(&str, &str)> = if multiline {
        vec![
            ("⏎", "send"),
            ("alt+v", "image"),
            ("alt+⏎", "new line"),
            ("←→↑↓", "move"),
            ("ctrl+s", "stash"),
            ("esc", "keep as draft"),
        ]
    } else {
        vec![
            ("⏎", "send"),
            ("alt+v", "image"),
            ("←→", "move"),
            ("ctrl+s", "stash"),
            ("esc", "keep as draft"),
        ]
    };
    let mut spans = vec![Span::raw(" ")];
    // `⇣ stashed · 2 lines · `: text put aside with Ctrl+S, back after the next send.
    if let Some(s) = stash {
        let n = s.text().lines().count();
        spans.push(Span::styled("⇣", fg(SOUS)));
        spans.push(Span::styled(
            format!(" stashed · {n} line{} · ", if n == 1 { "" } else { "s" }),
            fg(GUIDE),
        ));
    }
    for (i, (k, what)) in keys.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ", fg(GUIDE)));
        }
        spans.push(Span::styled(k.to_string(), fg(SOUS)));
        spans.push(Span::styled(format!(" {what}"), fg(GUIDE)));
    }
    spans.push(Span::raw(" "));
    Line::from(spans)
}

/// `stash`: the open box's text put aside with Ctrl+S.
pub fn draw(
    f: &mut Frame,
    area: Rect,
    title: Option<String>,
    body: BoxBody,
    stash: Option<&Editor>,
) {
    if area.height < 2 {
        return;
    }
    let editing = matches!(body, BoxBody::Editing(_));
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(fg(if editing { SOUS } else { BORDER }))
        .padding(Padding::horizontal(1));
    if let Some(t) = title {
        block = block.title(Line::styled(format!(" {t} "), fg(DIM)));
    }
    match &body {
        BoxBody::Editing(e) => block = block.title_bottom(hint(e.multiline(), stash)),
        BoxBody::Draft(e) => block = block.title_bottom(draft_hint(e)),
        BoxBody::Idle(_) => {}
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    match body {
        BoxBody::Editing(e) => f.render_widget(e.widget(), inner),
        BoxBody::Draft(e) => f.render_widget(Paragraph::new(draft_lines(e, inner.width)), inner),
        BoxBody::Idle(line) => f.render_widget(Paragraph::new(line), inner),
    }
}

/// The title of a box drawn at the bottom of the screen (the thread names its own).
pub fn bottom_title(app: &App, m: &Model) -> Option<String> {
    match &app.input {
        Input::Answer { qid, .. } => Some(format!("answer #{qid}")),
        Input::Notice { id, .. } => Some(format!("answer notice #{id}")),
        Input::Message { agent, .. } => Some(
            match app
                .selected_node(m)
                .filter(|n| n.agent_id == Some(*agent))
                .or_else(|| {
                    let all = &m.tree.children;
                    all.iter().find(|n| n.agent_id == Some(*agent)).cloned()
                }) {
                Some(n) => to(&n),
                None => "message".into(),
            },
        ),
        Input::Chef(_) => Some("to the chef (starts it)".into()),
        Input::Assign { tenant, .. } => {
            Some(format!("assign to {tenant} (TASK, number, link or text)"))
        }
        Input::Comment { qid, .. } => Some(format!("comment for plan #{qid}")),
        Input::Triage {
            tenant,
            job,
            check,
            ok,
            ..
        } => Some(format!(
            "why {}: {tenant}/{job}/{check}",
            if *ok { "ok" } else { "fail" }
        )),
        Input::None | Input::Filter(_) | Input::Confirm(_) => None,
    }
}

/// `to cook security`: whom a message goes to.
pub fn to(n: &Node) -> String {
    format!("to {} {}", theme::role_tag(n.role), n.name)
}

/// The open box draws in the thread: the brigade tab with the thread showing, writing to an
/// agent or the chef. Any other open box draws above the status line.
pub fn in_thread(app: &App) -> bool {
    app.toggles.tab == crate::tui::app::Tab::Brigade
        && app.toggles.thread != crate::tui::app::ThreadSize::Hide
        && matches!(app.input, Input::Message { .. } | Input::Chef(_))
}
