//! The pass (canvas `Pass`): the queue as cards on the left, the selected item on the right:
//! the question in a red frame, what its agent did before it asked, the options and the
//! buttons as frames. Short of rows, the terminal goes first, then the options' frames, then
//! the question's end: an option is always on the screen.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::inspector::envelope::Verdict;
use crate::ledger::{Phase, Purpose, QKind, RunRow};
use crate::tui::app::{App, DraftKey, Hits, Target};
use crate::tui::inspector::clock;
use crate::tui::model::{Model, Node, NodeKey, PassItem, PassRow};
use crate::tui::theme::{
    self, AMBER, BORDER, COOK, DIM, GREEN, PANEL_BG, RED, SELECTED_BG, SIDE_BG, SOUS, TEXT, fit,
};

use super::inspector::{Btn, button, buttons_left};
use super::notice;

fn fg(c: Color) -> St {
    St::default().fg(c)
}

fn find<'a>(n: &'a Node, key: &NodeKey) -> Option<&'a Node> {
    if &n.key == key {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, key))
}

/// A queue card's dot: red, amber for a decision not delivered, a cream `◌` for one on its way.
pub fn dot(r: &PassRow, app: &App) -> Span<'static> {
    if app.sent(r.qid).is_some() {
        Span::styled("◌ ", fg(SOUS))
    } else {
        Span::styled("● ", fg(if r.undelivered { AMBER } else { RED }))
    }
}

/// A decision on its way (canvas `Pass` prop `sent`), in place of the options, the answer line
/// and the buttons: nothing is left to click twice.
fn sent_frame(out: &mut Rows, sent: &crate::tui::app::Sent, asker: Option<&Node>, w: usize) {
    let head = match asker.filter(|_| sent.to_agent) {
        Some(a) => format!("◌ sending to {} {}…", theme::role_tag(a.role), a.name),
        None => "◌ sending…".to_string(),
    };
    let inner = w.saturating_sub(4);
    let mut rows = vec![vec![Span::styled(
        fit(&head, head.width().min(inner)),
        fg(SOUS).add_modifier(Modifier::BOLD),
    )]];
    let mut what = text_rows(&sent.what, inner);
    if what.len() > 3 {
        what.truncate(3);
        what[2] = "…".into();
    }
    rows.extend(what.into_iter().map(|l| vec![Span::styled(l, fg(TEXT))]));
    let hint = if sent.to_agent {
        "waiting for the agent to take it · n next on the pass"
    } else {
        "n next on the pass"
    };
    rows.push(vec![Span::styled(
        fit(hint, hint.width().min(inner)),
        fg(DIM),
    )]);
    framed(out, "", rows, SOUS, PANEL_BG, w, None);
}

/// A card's first line: number, dot, chip, who asks, the task, and on the right the age and a
/// check question's run.
fn card_head(r: &PassRow, n: usize, w: usize, app: &App, m: &Model) -> Line<'static> {
    let mut a = vec![Span::styled(format!("{n} "), fg(DIM)), dot(r, app)];
    a.extend(theme::chip(m.badges.get(&r.tenant)));
    a.extend([
        Span::styled(r.tenant.clone(), fg(SOUS)),
        Span::styled(" › ", fg(DIM)),
    ]);
    let mut end = vec![Span::styled(format!(" {}", r.age), fg(DIM))];
    if let Some((g, c)) = question_run(m, r.qid).map(|q| run_mark(&q)) {
        end.push(Span::styled(format!(" {g}"), fg(c)));
    }
    let width = |v: &[Span]| v.iter().map(|s| s.content.width()).sum::<usize>();
    let room = w.saturating_sub(width(&a) + width(&end));
    // A cook's name starts with its task's number: the id is not said twice.
    let first = r.who.split(' ').next().unwrap_or_default();
    let said = |t: &str| first == t || t.rsplit_once('-').is_some_and(|(_, n)| first == n);
    let task = r
        .task
        .as_deref()
        .filter(|t| !said(t))
        .map(|t| format!(" {t}"))
        .unwrap_or_default();
    let who_w = r.who.width().min(room);
    a.push(Span::styled(fit(&r.who, who_w), fg(COOK)));
    a.push(Span::styled(fit(&task, room - who_w), fg(DIM)));
    a.extend(end);
    Line::from(a)
}

/// The question's first two rows; a multi question reads `☑` before them: several answers.
fn card_text(r: &PassRow, w: usize, m: &Model) -> Vec<String> {
    let q = m.questions.get(&r.qid);
    let multi = q.is_some_and(|q| q.shown_as() == QKind::Multi);
    let text = q.map_or(r.first_line.as_str(), |q| q.text.as_str());
    let text = if multi {
        format!("☑ {text}")
    } else {
        text.to_string()
    };
    let mut rows: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .flat_map(|l| theme::wrap(l, w))
        .collect();
    if rows.len() > 2 {
        rows.truncate(2);
        rows[1] = fit(
            &format!(
                "{} …",
                fit(&rows[1], rows[1].width().min(w.saturating_sub(2)))
            ),
            w,
        );
    }
    rows
}

/// One card of the queue: its head line and at most two rows of text.
struct Card {
    item: PassItem,
    lines: Vec<Line<'static>>,
    /// Its frame when selected.
    color: Color,
    /// Decided, on its way.
    sent: bool,
}

fn card(item: PassItem, w: usize, app: &App, m: &Model) -> Option<Card> {
    Some(match item {
        PassItem::Question(qid) => {
            let i = m.pass.iter().position(|r| r.qid == qid)?;
            let r = &m.pass[i];
            let mut lines = vec![card_head(r, i + 1, w, app, m)];
            lines.extend(
                card_text(r, w, m)
                    .into_iter()
                    .map(|t| Line::styled(t, fg(TEXT))),
            );
            Card {
                item,
                lines,
                color: RED,
                sent: app.sent(qid).is_some(),
            }
        }
        PassItem::Notice(id) => {
            let n = m.notices.iter().find(|n| n.notice.id == id)?;
            Card {
                item,
                lines: notice::card(n, w, app, m),
                color: notice::color(n),
                sent: app.notice_sent(id),
            }
        }
    })
}

/// The first card shown of a queue taller than its room: `top` moved only as far as the
/// selected card needs to be whole on the screen, and back when rows would stay empty.
pub(super) fn first_card(
    heights: &[usize],
    selected: Option<usize>,
    top: usize,
    room: usize,
) -> usize {
    let mut top = top.min(heights.len().saturating_sub(1));
    if let Some(sel) = selected {
        top = top.min(sel);
        while top < sel && heights[top..=sel].iter().sum::<usize>() > room {
            top += 1;
        }
    }
    while top > 0 && heights[top - 1..].iter().sum::<usize>() <= room {
        top -= 1;
    }
    top
}

/// The queue: cards in frames, always. Those that do not fit are scrolled to and counted, so
/// one line more or less never redraws the whole list another way.
fn draw_queue(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let block = Block::default()
        .borders(Borders::RIGHT)
        .border_style(fg(BORDER))
        .style(St::default().bg(SIDE_BG));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let w = inner.width as usize;
    let mut foot: Vec<Line> = vec![];
    if !m.delegated.is_empty() {
        foot.push(Line::styled(
            " sous deciding",
            fg(DIM).add_modifier(Modifier::BOLD),
        ));
        for r in &m.delegated {
            let text = format!(
                "    {} › {} {} · sous deciding",
                r.tenant,
                r.who,
                r.task.as_deref().unwrap_or("")
            );
            foot.push(Line::styled(fit(&text, w), fg(DIM)));
        }
    }
    if m.snoozed > 0 {
        foot.push(Line::styled(format!(" +{} snoozed", m.snoozed), fg(DIM)));
    }
    let put = |f: &mut Frame, y: u16, lines: Vec<Line<'static>>| {
        let h = (lines.len() as u16).min(inner.bottom().saturating_sub(y));
        f.render_widget(
            Paragraph::new(lines),
            Rect {
                y,
                height: h,
                ..inner
            },
        );
        y + h
    };
    let order = " order: tenant priority → age";
    let mut y = put(f, inner.y, vec![Line::styled(fit(order, w), fg(DIM))]);
    if m.pass.is_empty() {
        y = put(f, y, vec![Line::styled(" nothing waits for you", fg(DIM))]);
    }
    let text_w = w.saturating_sub(6);
    let cards: Vec<Card> = m
        .pass_items()
        .into_iter()
        .filter_map(|item| card(item, text_w, app, m))
        .collect();
    let room = usize::from(inner.bottom().saturating_sub(y));
    let heights: Vec<usize> = cards.iter().map(|c| c.lines.len() + 2).collect();
    let whole = heights.iter().sum::<usize>() + foot.len() <= room;
    let selected = |c: &Card| app.pass_at() == Some(c.item);
    // The rows the cards may take: below them the count of those further down, then the foot.
    let list = if whole {
        room
    } else {
        foot.truncate(room / 3);
        room.saturating_sub(foot.len() + 1)
    };
    let top = if whole {
        0
    } else {
        let sel = cards.iter().position(selected);
        first_card(&heights, sel, app.pass_top.get(), list)
    };
    app.pass_top.set(top);
    if top > 0 {
        let up = format!("↑ {top} more ");
        let left = fit(order, w.saturating_sub(up.width()));
        let gap = w.saturating_sub(left.width() + up.width());
        let line = Line::styled(format!("{left}{}{up}", " ".repeat(gap)), fg(DIM));
        put(f, inner.y, vec![line]);
    }
    let start = y;
    let end = y + list as u16;
    let mut below = cards.len() - top;
    for c in cards.into_iter().skip(top) {
        let selected = selected(&c);
        // Whole cards only, but for a first one taller than the list itself.
        let mut h = c.lines.len() as u16 + 2;
        if y + h > end {
            if y > start || y >= end {
                break;
            }
            h = end - y;
        }
        below -= 1;
        let area = Rect {
            x: inner.x + 1,
            y,
            width: inner.width.saturating_sub(2),
            height: h,
        };
        let bg = if selected { SELECTED_BG } else { PANEL_BG };
        let block = Block::default()
            .padding(Padding::horizontal(1))
            .style(St::default().bg(bg))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(fg(if c.sent {
                SOUS
            } else if selected {
                c.color
            } else {
                BORDER
            }));
        let body = block.inner(area);
        f.render_widget(block, area);
        f.render_widget(Paragraph::new(c.lines), body);
        hits.add(
            area,
            match c.item {
                PassItem::Question(q) => Target::PassRow(q),
                PassItem::Notice(n) => Target::NoticeRow(n),
            },
        );
        y += h;
    }
    if !whole {
        let more = match below {
            0 => Line::default(),
            n => Line::styled(format!(" ↓ {n} more"), fg(DIM)),
        };
        y = put(f, end, vec![more]);
    }
    put(f, y, foot);
}

/// What gives way when the item is taller than the screen.
#[derive(Clone, Copy)]
struct Fit {
    /// Terminal lines shown.
    term: usize,
    /// Options and the answer line without frames.
    compact: bool,
    /// Rows of the question's text shown.
    text: usize,
}

pub fn draw(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(34), Constraint::Percentage(66)]).areas(area);
    draw_queue(f, left, app, m, hits);
    let inner = Rect {
        x: right.x + 1,
        width: right.width.saturating_sub(2),
        ..right
    };
    if let Some(n) = app.notice(m) {
        notice::draw(f, inner, n, app, m, hits);
        return;
    }
    let Some(r) = m.pass.iter().find(|r| Some(r.qid) == app.sel_pass) else {
        return;
    };
    let w = inner.width as usize;
    let height = |d: &Detail| {
        // The buttons' rows are counted by laying them out for nothing.
        d.rows.len() + buttons_left(d.buttons.clone(), inner, 0, &mut Hits::default()).len()
    };
    let room = usize::from(inner.height);
    let whole = Fit {
        term: 8,
        compact: false,
        text: usize::MAX,
    };
    let steps = [
        whole,
        Fit { term: 4, ..whole },
        Fit { term: 0, ..whole },
        Fit {
            term: 0,
            compact: true,
            ..whole
        },
    ];
    let mut d = detail(r, app, m, w, whole);
    for s in steps {
        d = detail(r, app, m, w, s);
        if height(&d) <= room {
            break;
        }
    }
    let over = height(&d).saturating_sub(room);
    if over > 0 {
        d = detail(
            r,
            app,
            m,
            w,
            Fit {
                term: 0,
                compact: true,
                text: d.text_rows.saturating_sub(over).max(2),
            },
        );
    }
    // One entry per screen row (wrapped here, not by the widget), so a row's target is exactly
    // where it is drawn; the rows of one target are one area.
    let mut i = 0;
    while i < d.rows.len() {
        let Some(t) = d.rows[i].1.clone() else {
            i += 1;
            continue;
        };
        let n = d.rows[i..]
            .iter()
            .take_while(|(_, x)| x.as_ref() == Some(&t))
            .count();
        let y = inner.y + i as u16;
        if y < inner.bottom() {
            hits.add(
                Rect {
                    x: inner.x,
                    y,
                    width: inner.width,
                    height: (n as u16).min(inner.bottom() - y),
                },
                t,
            );
        }
        i += n;
    }
    let mut lines: Vec<Line> = d.rows.into_iter().map(|(l, _)| l).collect();
    let y = inner.y + lines.len() as u16;
    if y + 3 <= inner.bottom() {
        lines.extend(
            buttons_left(
                d.buttons,
                Rect {
                    x: inner.x.saturating_sub(1),
                    ..inner
                },
                y,
                hits,
            )
            .into_iter()
            .map(|mut l| {
                // `buttons_left` starts one column in; here the frames stand flush with the rest.
                l.spans.remove(0);
                l
            }),
        );
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// `rows` in a rounded frame `w` wide, on `bg`; `title` on its top border.
pub(super) fn framed(
    out: &mut Rows,
    title: &str,
    rows: Vec<Vec<Span<'static>>>,
    border: Color,
    bg: Color,
    w: usize,
    target: Option<Target>,
) {
    let line = St::default().fg(border).bg(bg);
    let title = if title.is_empty() {
        String::new()
    } else {
        format!(" {title} ")
    };
    let rest = w.saturating_sub(3 + title.width());
    out.push((
        Line::from(vec![
            Span::styled("╭─", line),
            Span::styled(title, line.fg(DIM)),
            Span::styled(format!("{}╮", "─".repeat(rest)), line),
        ]),
        target.clone(),
    ));
    for r in rows {
        let used: usize = r.iter().map(|s| s.content.width()).sum();
        let mut spans = vec![Span::styled("│ ", line)];
        spans.extend(r.into_iter().map(|s| {
            let st = s.style.bg(bg);
            s.style(st)
        }));
        spans.push(Span::styled(" ".repeat(w.saturating_sub(4 + used)), line));
        spans.push(Span::styled(" │", line));
        out.push((Line::from(spans), target.clone()));
    }
    out.push((
        Line::styled(format!("╰{}╯", "─".repeat(w.saturating_sub(2))), line),
        target,
    ));
}

/// A text's screen rows at `w` columns: its own line breaks kept, a list item's next rows
/// under its text.
fn text_rows(text: &str, w: usize) -> Vec<String> {
    let mut out = vec![];
    for l in text.lines() {
        let hang = match l.split_once(' ') {
            Some((mark, _)) if crate::dialog::is_list_item(l) => mark.width() + 1,
            _ => 0,
        };
        for (i, piece) in theme::wrap(l, w.saturating_sub(hang))
            .into_iter()
            .enumerate()
        {
            out.push(if i == 0 {
                piece
            } else {
                format!("{}{piece}", " ".repeat(hang))
            });
        }
    }
    out
}

/// One option: its key, `box` for a multi question, the label and, dim, its description.
pub(super) struct Opt<'a> {
    pub n: u8,
    pub text: &'a str,
    /// A multi question's checkbox.
    pub checked: Option<bool>,
    /// The run-now option's run (`◌ requested`).
    pub note: &'a str,
}

pub(super) fn option(out: &mut Rows, o: Opt, w: usize, compact: bool, target: Option<Target>) {
    let mut lead = vec![Span::styled(
        format!("{}  ", o.n),
        fg(SOUS).add_modifier(Modifier::BOLD),
    )];
    if let Some(on) = o.checked {
        lead.push(Span::styled(
            if on { "[x] " } else { "[ ] " },
            fg(if on { GREEN } else { DIM }),
        ));
    }
    let indent: usize = lead.iter().map(|s| s.content.width()).sum();
    let label_w = o
        .text
        .split_once(" — ")
        .map_or(o.text, |(l, _)| l)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .count();
    let text = if o.note.is_empty() {
        o.text.to_string()
    } else {
        format!("{}  {}", o.text, o.note)
    };
    let inner = if compact { w } else { w.saturating_sub(4) };
    let mut rows = vec![];
    // Characters of the label still to draw: the rest is the description, dim. A row's end
    // stands for the space the wrap took.
    let mut left = label_w;
    for (i, piece) in theme::wrap(&text, inner.saturating_sub(indent))
        .into_iter()
        .enumerate()
    {
        let cut = piece
            .char_indices()
            .nth(left)
            .map_or(piece.len(), |(b, _)| b);
        left = left.saturating_sub(piece.chars().count() + 1);
        let mut row = if i == 0 {
            lead.clone()
        } else {
            vec![Span::raw(" ".repeat(indent))]
        };
        row.push(Span::styled(piece[..cut].to_string(), fg(TEXT)));
        row.push(Span::styled(piece[cut..].to_string(), fg(DIM)));
        rows.push(row);
    }
    if compact {
        out.extend(rows.into_iter().map(|r| (Line::from(r), target.clone())));
        return;
    }
    let border = if o.checked == Some(true) {
        GREEN
    } else if o.text.contains("(Recommended)") {
        SOUS
    } else {
        BORDER
    };
    framed(out, "", rows, border, PANEL_BG, w, target);
}

/// The answer line: a click or `i` opens the box; a draft kept with Esc shows.
pub(super) fn answer_line(
    out: &mut Rows,
    app: &App,
    key: &DraftKey,
    hint: &str,
    w: usize,
    compact: bool,
) {
    let draft = app.draft(key).map(|e| e.text());
    let (text, color) = match &draft {
        Some(d) => (format!("✎ {}", d.lines().next().unwrap_or_default()), SOUS),
        None => (hint.to_string(), DIM),
    };
    let text_w = w.saturating_sub(if compact { 3 } else { 7 });
    let row = vec![
        Span::styled("i  ", fg(SOUS).add_modifier(Modifier::BOLD)),
        Span::styled(fit(&text, text_w), fg(color)),
    ];
    let target = Some(Target::PassKey('i'));
    if compact {
        out.push((Line::from(row), target));
    } else {
        framed(out, "", vec![row], BORDER, theme::BG, w, target);
    }
}

/// The selected item: its rows, the buttons under them, and how many rows its text takes.
struct Detail {
    rows: Rows,
    buttons: Vec<(Btn, Target)>,
    text_rows: usize,
}

/// Wrap `text` into rows of `style`, the first after `lead` and the rest indented as wide.
pub(super) fn wrapped(
    out: &mut Rows,
    lead: Option<Span<'static>>,
    text: &str,
    style: St,
    w: usize,
    target: Option<Target>,
) {
    let indent = lead.as_ref().map_or(0, |l| l.content.width());
    for (i, piece) in theme::wrap(text, w.saturating_sub(indent))
        .into_iter()
        .enumerate()
    {
        let head = match (&lead, i) {
            (Some(l), 0) => l.clone(),
            _ => Span::raw(" ".repeat(indent)),
        };
        out.push((
            Line::from(vec![head, Span::styled(piece, style)]),
            target.clone(),
        ));
    }
}

pub(super) type Rows = Vec<(Line<'static>, Option<Target>)>;

/// Where a check question's job is since the question was asked (canvas `Pass`, prop `run`).
enum QRun<'a> {
    /// `kitchen jobs run` (or the run-now option) waits for the bus's next tick.
    Requested,
    Running(&'a RunRow),
    /// The newest run since the question, ended, with its check's message.
    Done(&'a RunRow, Option<&'a str>),
}

/// The run of the job a check question (an escalation or a sous report) is about: requested,
/// running, or the newest one started since the question was asked. Any run counts, a
/// scheduled one too: its verdict is as much news.
fn question_run<'a>(m: &'a Model, qid: i64) -> Option<QRun<'a>> {
    let q = m.questions.get(&qid).filter(|q| q.kind == QKind::Check)?;
    let s = m
        .insp
        .states
        .iter()
        .find(|s| s.question_id == Some(qid) || s.report_qid == Some(qid))?;
    if m.insp
        .jobs
        .iter()
        .any(|j| j.tenant == s.tenant && j.id == s.job && j.run_requested)
    {
        return Some(QRun::Requested);
    }
    let asked = chrono::DateTime::parse_from_rfc3339(&q.asked_at)
        .ok()?
        .with_timezone(&chrono::Utc);
    let r = m
        .insp
        .runs
        .get(&(s.tenant.clone(), s.job.clone()))?
        .iter()
        .find(|r| {
            r.started_at >= asked
                && matches!(r.purpose, Purpose::Script | Purpose::Agent)
                && r.phase != Phase::Skipped
        })?;
    Some(match r.phase {
        Phase::Queued | Phase::Script | Phase::Agent => QRun::Running(r),
        _ => {
            let msg = m.insp.results.get(&r.id).and_then(|rs| {
                let mine = rs.iter().find(|(c, ..)| c.check == s.check);
                mine.or_else(|| rs.iter().find(|(c, ..)| c.verdict != Verdict::Pass))
                    .map(|(c, ..)| c.message.as_str())
            });
            QRun::Done(r, msg.filter(|m| !m.is_empty()))
        }
    })
}

/// The glyph and color of a question's run: the queue row's mark.
fn run_mark(r: &QRun) -> (&'static str, Color) {
    match r {
        QRun::Requested => ("◌", SOUS),
        QRun::Running(_) => ("●", theme::WORKING),
        QRun::Done(r, _) => verdict_mark(r.verdict),
    }
}

fn verdict_mark(v: Option<Verdict>) -> (&'static str, Color) {
    match v {
        Some(Verdict::Pass) | Some(Verdict::NA) => ("✓", GREEN),
        Some(Verdict::Warn) => ("▲", AMBER),
        Some(Verdict::Fail) => ("✕", RED),
        _ => ("?", DIM),
    }
}

/// The run strip under a check question's text: a colored bar, the run's state and, after a
/// bad verdict, the check's message.
fn run_strip(out: &mut Rows, r: &QRun, now: chrono::DateTime<chrono::Utc>, w: usize) {
    let (glyph, color) = run_mark(r);
    let (head, msg) = match r {
        QRun::Requested => (
            format!("{glyph} run requested · the bus starts it within 10s · a PASS closes this"),
            None,
        ),
        QRun::Running(r) => (
            format!(
                "{glyph} run #{} running since {} · a PASS closes this",
                r.id,
                clock(r.started_at, now)
            ),
            None,
        ),
        QRun::Done(r, msg) => {
            let v = r.verdict.map_or("UNKNOWN", |v| v.as_str());
            let at = clock(r.ended_at.unwrap_or(r.started_at), now);
            let tail = if r.verdict == Some(Verdict::Pass) {
                "recovered"
            } else {
                "the question stays: ack it, or fix and run again"
            };
            (format!("{glyph} run #{} {v} {at} · {tail}", r.id), *msg)
        }
    };
    let bar = || Some(Span::styled("▎ ", fg(color)));
    wrapped(out, bar(), &head, fg(color), w, None);
    if let Some(m) = msg {
        wrapped(out, bar(), m, fg(DIM), w, None);
    }
    out.push((Line::raw(""), None));
}

/// Who asks, from the chef down, and the task; its node while the agent lives. `who` names a
/// closed one.
pub(super) fn crumbs<'a>(
    out: &mut Rows,
    m: &'a Model,
    tenant: &str,
    agent: i64,
    who: Option<&str>,
    w: usize,
) -> Option<&'a Node> {
    let plain = |l: Line<'static>| (l, None);
    let asker = find(&m.tree, &NodeKey::Agent(agent));
    let sous = m
        .tree
        .children
        .iter()
        .find(|t| t.tenant.as_deref() == Some(tenant));
    let sep = || Span::styled(" › ", fg(DIM));
    let mut crumbs = vec![
        Span::styled(format!("chef {}", m.tree.name), fg(theme::CHEF)),
        sep(),
    ];
    crumbs.extend(theme::chip(m.badges.get(tenant)));
    if let Some(s) = sous {
        crumbs.push(Span::styled(format!("sous {}", s.name), fg(SOUS)));
    }
    if let Some(a) = asker
        && sous.is_none_or(|s| s.key != a.key)
    {
        crumbs.push(sep());
        crumbs.push(Span::styled(
            format!("{} {}", theme::role_tag(a.role), a.name),
            fg(theme::role_color(a.role)),
        ));
    }
    if let (None, Some(who)) = (asker, who) {
        crumbs.push(sep());
        crumbs.push(Span::styled(format!("{who} (closed)"), fg(DIM)));
    }
    // The task beside the names where it fits, else under them.
    let task = asker.and_then(|a| a.task_id.as_ref().map(|t| format!("{t} · {}", a.title)));
    let used: usize = crumbs.iter().map(|s| s.content.width()).sum();
    match task {
        Some(t) if used + 2 + t.width() <= w => {
            crumbs.push(Span::styled(format!("  {t}"), fg(DIM)));
            out.push(plain(Line::from(crumbs)));
        }
        t => {
            out.push(plain(Line::from(crumbs)));
            if let Some(t) = t {
                wrapped(out, None, &t, fg(DIM), w, None);
            }
        }
    }
    asker
}

fn detail(r: &PassRow, app: &App, m: &Model, w: usize, fit_to: Fit) -> Detail {
    let plain = |l: Line<'static>| (l, None);
    let mut out: Rows = vec![];
    let asker = crumbs(&mut out, m, &r.tenant, r.agent_id, None, w);
    if let Some(a) = asker {
        let ctx = a.ctx_k.map(|k| format!(" · ctx {k}k")).unwrap_or_default();
        let money = theme::pair(&theme::money(a.cost_own), &theme::money(a.cost_tree));
        wrapped(
            &mut out,
            None,
            &format!("asked {} ago · {money}{}", r.age, ctx),
            fg(DIM),
            w,
            None,
        );
    }
    let mut buttons: Vec<(Btn, Target)> = vec![];
    let mut press = |label: &str, key: char| {
        buttons.push((button(label, &key.to_string(), false), Target::PassKey(key)))
    };
    let Some(q) = m.questions.get(&r.qid) else {
        return Detail {
            rows: out,
            buttons,
            text_rows: 0,
        };
    };
    if r.undelivered {
        let text = format!("{} · decided, not delivered to the sous", q.text);
        wrapped(
            &mut out,
            None,
            &text,
            fg(AMBER).add_modifier(Modifier::BOLD),
            w,
            None,
        );
        match app.sent(r.qid) {
            Some(s) => sent_frame(&mut out, s, asker, w),
            None => out.push(plain(Line::styled("⏎ resend the decision", fg(DIM)))),
        }
        return Detail {
            rows: out,
            buttons,
            text_rows: 0,
        };
    }
    let mut text = text_rows(&q.text, w.saturating_sub(4));
    let text_n = text.len();
    if text_n > fit_to.text {
        text.truncate(fit_to.text.saturating_sub(1));
        text.push(format!(
            "… {} more lines · o opens it in herdr",
            text_n - text.len()
        ));
    }
    framed(
        &mut out,
        "",
        text.into_iter()
            .map(|l| vec![Span::styled(l, fg(SOUS))])
            .collect(),
        RED,
        SELECTED_BG,
        w,
        None,
    );
    let run = question_run(m, r.qid);
    if let Some(run) = &run {
        run_strip(&mut out, run, m.now, w);
    }
    // An `ask` whose answer came back undelivered (canvas `Pass` prop `ask`): why, the answer
    // kept, and kitchen's options instead of the agent's (answered already).
    let sent = app.sent(r.qid);
    if q.kind == QKind::Ask && q.status == crate::ledger::QStatus::DeliveryFailed && sent.is_none()
    {
        let (glyph, color, head, tail) = match q.raw.as_deref() {
            Some(crate::bus::ASK_UNKNOWN) => (
                "◌",
                AMBER,
                "may have been delivered: the send was cut off",
                " · look at the agent's thread before you resend",
            ),
            Some(crate::bus::ASK_CLOSED) => {
                ("✕", RED, "answer not delivered: the agent closed", "")
            }
            _ => (
                "✕",
                RED,
                "answer not delivered: the agent moved to another task",
                "",
            ),
        };
        wrapped(
            &mut out,
            None,
            &format!("{glyph} {head}"),
            fg(color),
            w,
            None,
        );
        let kept = format!("your answer: {}{tail}", q.answer.as_deref().unwrap_or("—"));
        wrapped(&mut out, None, &kept, fg(DIM), w, None);
        out.push(plain(Line::raw("")));
        let answerable = !r.delegated;
        for (i, o) in ["Resend to the agent", "Hand it to the sous", "Drop it"]
            .into_iter()
            .enumerate()
        {
            let n = i as u8 + 1;
            let target = answerable.then_some(Target::PassOption { qid: r.qid, n });
            option(
                &mut out,
                Opt {
                    n,
                    text: o,
                    checked: None,
                    note: "",
                },
                w,
                fit_to.compact,
                target,
            );
        }
        if r.delegated {
            out.push(plain(Line::styled("with the sous", fg(DIM))));
        }
        press("Open in herdr", 'o');
        press("Snooze 30m", 'z');
        return Detail {
            rows: out,
            buttons,
            text_rows: text_n,
        };
    }
    // What the agent did before it asked. Terminal lines are cut, not wrapped: they are a
    // picture of the screen.
    if let Some((qid, screen)) = &app.screen
        && *qid == r.qid
        && q.kind != QKind::Raw
        && fit_to.term > 0
    {
        let above = crate::agent::above_dialog(screen);
        let end = above
            .iter()
            .rposition(|l| !l.trim().is_empty())
            .map_or(0, |i| i + 1);
        let last = &above[end.saturating_sub(fit_to.term)..end];
        let rows: Vec<_> = last
            .iter()
            .skip_while(|l| l.trim().is_empty())
            .map(|l| vec![Span::styled(fit(l, w.saturating_sub(4)), fg(DIM))])
            .collect();
        if !rows.is_empty() {
            framed(
                &mut out,
                "terminal · last lines",
                rows,
                BORDER,
                theme::BG,
                w,
                None,
            );
        }
    }
    if let Some(s) = sent {
        sent_frame(&mut out, s, asker, w);
        return Detail {
            rows: out,
            buttons,
            text_rows: text_n,
        };
    }
    let screen_line = |l: &str| plain(Line::styled(fit(&format!("│ {l}"), w), fg(DIM)));
    match q.shown_as() {
        QKind::Raw => {
            for l in q
                .raw
                .as_deref()
                .unwrap_or_default()
                .lines()
                .rev()
                .take(12)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                out.push(screen_line(l));
            }
            out.push(plain(Line::raw("")));
            wrapped(
                &mut out,
                None,
                "not a dialog: answer it in Herdr: o open · z snooze",
                fg(AMBER),
                w,
                None,
            );
            press("Open in herdr", 'o');
            press("Snooze 30m", 'z');
        }
        QKind::Dialog | QKind::Check | QKind::Proposal | QKind::Ask => {
            let answerable = !r.delegated;
            for (i, o) in q.options.iter().enumerate() {
                let n = i as u8 + 1;
                let target = answerable.then_some(Target::PassOption { qid: r.qid, n });
                // The run-now option says when its run is on the way.
                let note = match &run {
                    Some(QRun::Requested) if crate::inspector::answer::is_run_now(o) => {
                        "◌ requested"
                    }
                    Some(QRun::Running(_)) if crate::inspector::answer::is_run_now(o) => {
                        "● running"
                    }
                    _ => "",
                };
                option(
                    &mut out,
                    Opt {
                        n,
                        text: o,
                        checked: None,
                        note,
                    },
                    w,
                    fit_to.compact,
                    target,
                );
            }
            if q.type_option.is_some() && answerable {
                answer_line(
                    &mut out,
                    app,
                    &DraftKey::Answer(r.qid),
                    "type your own answer",
                    w,
                    fit_to.compact,
                );
            }
            if r.delegated {
                out.push(plain(Line::styled("with the sous", fg(DIM))));
            }
            press("Open in herdr", 'o');
            // The sous asks a proposal: it cannot decide it.
            if answerable
                && q.kind != QKind::Proposal
                && (!q.options.is_empty() || q.kind == QKind::Ask)
            {
                press("Let sous decide", 's');
            }
            press("Snooze 30m", 'z');
        }
        QKind::Multi => {
            // Checkboxes: toggled on the board, sent together (canvas `Pass` prop `multi`).
            let answerable = !r.delegated;
            let on = app.multi_checked(r.qid);
            for (i, o) in q.options.iter().enumerate() {
                let n = i as u8 + 1;
                let target = answerable.then_some(Target::PassOption { qid: r.qid, n });
                option(
                    &mut out,
                    Opt {
                        n,
                        text: o,
                        checked: Some(on.contains(&n)),
                        note: "",
                    },
                    w,
                    fit_to.compact,
                    target,
                );
            }
            if q.type_option.is_some() && answerable {
                answer_line(
                    &mut out,
                    app,
                    &DraftKey::Answer(r.qid),
                    "add a text: it goes with the checked ones",
                    w,
                    fit_to.compact,
                );
            }
            if r.delegated {
                out.push(plain(Line::styled("with the sous", fg(DIM))));
            } else {
                let hint = "several answers · 1-9 or click toggle · ⏎ send checked";
                wrapped(&mut out, None, hint, fg(DIM), w, None);
                press(&format!("Send {} checked", on.len()), '⏎');
            }
            press("Open in herdr", 'o');
            if answerable {
                press("Let sous decide", 's');
            }
            press("Snooze 30m", 'z');
            // The send button comes first; it stands out once there is something to send.
            if answerable
                && !on.is_empty()
                && let Some((send, _)) = buttons.first_mut()
            {
                send.fill();
            }
        }
        QKind::Plan => {
            let unchecked = app.plan_unchecked.get(&r.qid);
            for it in m
                .plan_items
                .get(&r.qid)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let on = unchecked.is_none_or(|u| !u.contains(&it.idx));
                let model = it
                    .model
                    .as_ref()
                    .map(|m| format!(" ({m})"))
                    .unwrap_or_default();
                let head = format!(
                    "{} {}{model}",
                    it.idx,
                    crate::plan::item_label(&it.task_id, &it.name)
                );
                let tail = format!(
                    "  {}{}",
                    it.title.clone().unwrap_or_default(),
                    it.note
                        .as_ref()
                        .map(|n| format!(" — {n}"))
                        .unwrap_or_default()
                );
                // One row per item: the tail is cut to the width.
                let tail_w = w.saturating_sub(4 + head.width());
                out.push((
                    Line::from(vec![
                        Span::styled(
                            if on { "[x] " } else { "[ ] " },
                            fg(if on { theme::GREEN } else { DIM }),
                        ),
                        Span::styled(head, fg(TEXT)),
                        Span::styled(fit(&tail, tail_w), fg(DIM)),
                    ]),
                    Some(Target::PlanItem {
                        qid: r.qid,
                        idx: it.idx,
                    }),
                ));
            }
            out.push(plain(Line::raw("")));
            let hint = "1-9 or click toggle · space all · ⏎ approve checked · e return with comment · x reject · z snooze";
            wrapped(&mut out, None, hint, fg(DIM), w, None);
        }
    }
    Detail {
        rows: out,
        buttons,
        text_rows: text_n,
    }
}
