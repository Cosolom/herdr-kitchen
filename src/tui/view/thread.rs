//! The selected agent's thread under the brigade (canvas `Thread`): a title bar with the
//! size segments, the conversation (newest at the bottom), a waiting agent's question beside
//! it, and the line you write to the agent in.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::ledger::QKind;
use crate::subtasks::SubState;
use crate::thread::Turn;
use crate::tui::app::{
    App, Hits, Input, SideTab, Target, ThreadRow, ThreadSize, side_tabs, subtask_rows,
};
use crate::tui::model::{Model, Node, NodeRole};
use crate::tui::selection::{Page, Row as SelectRow, Viewport};
use crate::tui::theme::{self, BAR_BG, BORDER, DIM, GUIDE, RED, SIDE_BG, SOUS, TEXT, fit, wrap};
use crate::tui::view::input_box::{self, BoxBody};

fn fg(c: Color) -> St {
    St::default().fg(c)
}

fn width(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

/// Label column and time column widths.
const LABEL_W: usize = 12;
const TIME_W: usize = 6;
/// The waiting column beside the conversation, when the panel is at least this wide.
const SIDE_W: u16 = 48;
const SIDE_MIN_TOTAL: u16 = 110;
/// The subtasks tab is this wide (with spent and closed columns) from `TASKS_FULL_MIN` up;
/// below it, `SIDE_W` without them.
const TASKS_W: u16 = 66;
const TASKS_FULL_MIN: u16 = 140;
/// Columns of a subtask row: box, id, status, spent, closed (the title takes the rest).
const SUB_BOX: usize = 5;
const SUB_ID: usize = 11;
const SUB_STATUS: usize = 12;
const SUB_SPENT: usize = 8;
const SUB_CLOSED: usize = 6;

fn sender_color(who: &str) -> Color {
    match who {
        "you" => SOUS,
        "chef" => theme::CHEF,
        "kitchen" => DIM,
        w if w.starts_with("sous") => SOUS,
        _ => theme::COOK,
    }
}

/// Draws the thread: the title bar, the conversation, and the input box at the bottom (the
/// editor while you write to this agent or the chef, else how to start).
pub fn draw(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    if area.height == 0 {
        return;
    }
    f.render_widget(Block::default().style(St::default().bg(SIDE_BG)), area);
    let node = app.selected_node(m);
    let bar = Rect { height: 1, ..area };
    f.render_widget(
        Paragraph::new(title(node.as_ref(), app, m, bar, hits)).style(St::default().bg(BAR_BG)),
        bar,
    );
    if app.toggles.thread == ThreadSize::Hide || area.height < 3 {
        return;
    }
    let (box_title, body) = input_body(node.as_ref(), app);
    // The box takes what it wants; the conversation keeps whatever is left under the bar.
    let h = input_box::height(&body, area.width).min(area.height - 1);
    let input = Rect {
        y: area.bottom() - h,
        height: h,
        ..area
    };
    let rest = Rect {
        y: area.y + 1,
        height: area.height - 1 - h,
        ..area
    };
    input_box::draw(f, input, box_title, body, app.open_stash());
    hits.add(input, Target::WriteBox);
    if rest.height > 0 {
        draw_body(f, rest, node, app, m, hits);
    }
}

fn draw_body(f: &mut Frame, body: Rect, node: Option<Node>, app: &App, m: &Model, hits: &mut Hits) {
    let Some(node) = node else {
        return placeholder(f, body, "nothing selected");
    };
    if node.role == NodeRole::Commis {
        return placeholder(
            f,
            body,
            "a commis works inside its cook's session: select the cook to read it",
        );
    }
    let Some(agent) = node.agent_id else {
        let why = if node.role == NodeRole::Kitchen {
            "no chef yet: i writes to the chef and starts it with your message"
        } else {
            "no agent here (S starts the sous)"
        };
        return placeholder(f, body, why);
    };
    // Beside the conversation: a waiting agent's question (as on the pass) or a cook's
    // subtasks, one at a time; tabs when both are there.
    let tabs = side_tabs(m, &node);
    let view = app.side_view(m, &node);
    let wide = body.width >= TASKS_FULL_MIN;
    let (talk, side) = match view {
        Some(v) if body.width >= SIDE_MIN_TOTAL => {
            let w = if v == SideTab::Tasks && wide {
                TASKS_W
            } else {
                SIDE_W
            };
            let side = Rect {
                x: body.right() - w,
                width: w,
                ..body
            };
            (
                Rect {
                    width: body.width - w,
                    ..body
                },
                Some((side, v)),
            )
        }
        _ => (body, None),
    };
    if let Some((mut side, v)) = side {
        // The tab strip shows only when the agent has subtasks: a plain waiting agent keeps
        // the panel it always had.
        if tabs
            .iter()
            .any(|t| matches!(t, SideTab::Tasks | SideTab::Steps))
            && side.height > 1
        {
            tab_strip(f, Rect { height: 1, ..side }, &tabs, v, &node, m, hits);
            side = Rect {
                y: side.y + 1,
                height: side.height - 1,
                ..side
            };
        }
        match v {
            SideTab::Question => {
                if let Some(r) = m.pass.iter().find(|r| r.agent_id == agent) {
                    waiting(f, side, r.qid, app, m, hits);
                }
            }
            SideTab::Tasks => subtasks(f, side, &node, app, m, hits, wide),
            SideTab::Steps => steps(f, side, &node, m),
        }
    }
    let thread = app.thread.as_ref().filter(|t| t.agent == agent);
    let viewport = Viewport {
        agent,
        area: talk,
        frame: f.area(),
        plain: thread.is_some_and(|t| t.plain.is_some()),
    };
    match thread {
        None => placeholder(f, talk, "reading the thread…"),
        Some(crate::tui::app::ThreadView { plain: Some(p), .. }) => {
            plain_screen(f, viewport, p, app, hits)
        }
        Some(t) if !t.found => placeholder(
            f,
            talk,
            "no session yet: the thread shows up once the agent starts",
        ),
        Some(t) => conversation(f, viewport, &node, &t.rows, app, hits),
    }
}

/// A plain agent's thread (canvas `Thread` prop `plain`): a dim line saying what it is, then
/// the pane's screen as Herdr reads it, its last lines at the bottom.
fn plain_screen(
    f: &mut Frame,
    viewport: Viewport,
    p: &crate::tui::app::PlainScreen,
    app: &App,
    hits: &mut Hits,
) {
    let area = viewport.area;
    if area.height == 0 {
        return;
    }
    let what = format!(
        " plain mode: {} has no kitchen adapter · the pane's screen, as Herdr reads it · tokens and $ unknown",
        p.kind
    );
    f.render_widget(
        Paragraph::new(Line::styled(fit(&what, area.width as usize), fg(DIM))),
        Rect { height: 1, ..area },
    );
    let body = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    if draw_pressed(f, viewport, app, hits) {
        return;
    }
    let lines: Vec<&str> = p.screen.trim_end().lines().collect();
    let shown = &lines[lines.len().saturating_sub(body.height as usize)..];
    let height = shown.len() as u16;
    let mut page = Page::new(viewport, height);
    for line in shown {
        let line = Line::from(vec![
            Span::raw(" "),
            Span::styled(
                fit_left(line, body.width.saturating_sub(1) as usize),
                fg(TEXT),
            ),
        ]);
        page.push(SelectRow {
            line,
            body: 1..2,
            join: "\n",
        });
    }
    draw_page(f, page, hits);
}

fn placeholder(f: &mut Frame, area: Rect, text: &str) {
    f.render_widget(
        Paragraph::new(Line::styled(format!(" {text}"), fg(DIM))),
        Rect {
            height: 1.min(area.height),
            ..area
        },
    );
}

/// ` THREAD ● DC cook security  ACME-2786 · title      $27.65 · ctx 112k │ hide │ half │ full │`
fn title(node: Option<&Node>, app: &App, m: &Model, area: Rect, hits: &mut Hits) -> Line<'static> {
    let mut left = vec![Span::styled(" THREAD ", fg(DIM))];
    if let Some(n) = node {
        let (g, gc) = theme::glyph(n.disp);
        left.push(Span::styled(format!("{g} "), fg(gc)));
        left.extend(theme::chip(n.tenant.as_ref().and_then(|t| m.badges.get(t))));
        left.push(Span::styled(
            format!("{} ", theme::role_tag(n.role)),
            fg(theme::role_color(n.role)),
        ));
        left.push(Span::styled(
            n.name.clone(),
            fg(TEXT).add_modifier(Modifier::BOLD),
        ));
        // A composed name (`<ref or task> <short>`) already leads with the task: no repeat.
        let mut sub = match &n.task_id {
            Some(t) if !n.name.contains(' ') => format!("  {t} · {}", n.title),
            _ => format!("  {}", n.title),
        };
        // Another agent than Claude says which (canvas `Thread` prop `plain`).
        if !n.kind.is_empty() && n.kind != "claude" {
            sub.push_str(&format!(" · {}", n.kind));
        }
        left.push(Span::styled(sub, fg(DIM)));
    }
    let mut right = vec![];
    let mut seg_hits = vec![];
    if let Some(n) = node {
        let ctx = n.ctx_k.map(|k| format!(" · ctx {k}k")).unwrap_or_default();
        right.push(Span::styled(
            format!("{}{ctx}  ", theme::money(n.cost_own)),
            fg(DIM),
        ));
        // Session buttons (canvas `Thread`, 2026-12-20): dim while the agent does not rest; a
        // press then says why.
        let rests = crate::tui::app::busy_why(n.disp).is_none();
        for &k in crate::tui::app::session_keys(n) {
            // A kind without the command dims it too (canvas `Thread` prop `plain`).
            let busy = !rests || crate::tui::app::unsupported_why(n, k).is_some();
            let label = if k == 'C' {
                "⇲ compact"
            } else {
                "↻ restart"
            };
            let x = width(&right);
            right.push(Span::styled("│ ", fg(BORDER)));
            right.push(Span::styled(
                format!("{label} "),
                fg(if busy { DIM } else { TEXT }),
            ));
            right.push(Span::styled(
                k.to_string(),
                fg(if busy { DIM } else { SOUS }),
            ));
            right.push(Span::styled(" │ ", fg(BORDER)));
            seg_hits.push((x, width(&right) - x - 1, Target::Session(k)));
        }
    }
    let seg_x = width(&right);
    let mut segs = vec![Span::styled("│", fg(BORDER))];
    for (s, label) in [
        (ThreadSize::Hide, "hide"),
        (ThreadSize::Half, "half"),
        (ThreadSize::Full, "full"),
    ] {
        let x = seg_x + width(&segs);
        let st = if app.toggles.thread == s {
            fg(SOUS).bg(BORDER)
        } else {
            fg(TEXT)
        };
        segs.push(Span::styled(format!(" {label} "), st));
        segs.push(Span::styled("│", fg(BORDER)));
        seg_hits.push((x, label.len() + 2, Target::ThreadSize(s)));
    }
    right.extend(segs);
    right.push(Span::styled(
        format!("  ⏎ {} ", crate::tui::app::enter_hint(app, m)),
        fg(DIM),
    ));
    let w = area.width as usize;
    let room = w.saturating_sub(width(&right));
    // Cut the left part to what is left; the segments always stay.
    let mut cut = vec![];
    let mut used = 0;
    for s in left {
        let sw = s.content.width();
        if used + sw > room {
            cut.push(Span::styled(
                fit(&s.content, room.saturating_sub(used)),
                s.style,
            ));
            used = room;
            break;
        }
        used += sw;
        cut.push(s);
    }
    let start = used.max(room);
    for (x, sw, t) in seg_hits {
        hits.add(
            Rect {
                x: area.x + (start + x) as u16,
                y: area.y,
                width: sw as u16,
                height: 1,
            },
            t,
        );
    }
    cut.push(Span::raw(" ".repeat(room.saturating_sub(used))));
    cut.extend(right);
    Line::from(cut)
}

/// One conversation row: the label column, `body` padded to `text_w`, the time column.
/// One row of the thread: the label, the body across `text_w` columns, the time. With `bg`
/// (an incoming turn) the text column is painted, with one column of padding each side.
fn talk_row(
    label: &str,
    color: Color,
    body: impl Into<crate::tui::markdown::Row>,
    at: &str,
    text_w: usize,
    bg: Option<Color>,
) -> SelectRow {
    let crate::tui::markdown::Row {
        spans: body,
        join,
        guides,
    } = body.into();
    let body_start = 1 + usize::from(bg.is_some());
    let selectable = body_start + guides..body_start + body.len();
    let used = width(&body);
    let mut spans = vec![Span::styled(
        format!("{:>w$}  ", fit_left(label, LABEL_W), w = LABEL_W),
        fg(color),
    )];
    match bg {
        // An incoming turn: `▌` in the sender's color down its left edge, on its background.
        Some(c) => {
            spans.push(Span::styled("▌", St::default().fg(color).bg(c)));
            spans.extend(body.into_iter().map(|s| {
                if s.style.bg.is_none() {
                    s.patch_style(St::default().bg(c))
                } else {
                    s
                }
            }));
            spans.push(Span::styled(
                " ".repeat(text_w.saturating_sub(used + 1)),
                St::default().bg(c),
            ));
        }
        None => {
            spans.extend(body);
            spans.push(Span::raw(" ".repeat(text_w.saturating_sub(used))));
        }
    }
    spans.push(Span::styled(format!("{at:>w$}", w = TIME_W), fg(GUIDE)));
    SelectRow {
        line: Line::from(spans),
        body: selectable,
        join,
    }
}

/// `▸ 3 calls · PowerShell ×2 · Read · last: README.md`.
fn folded_run(run: &[ThreadRow], text_w: usize) -> Vec<Span<'static>> {
    let mut names: Vec<(&str, usize)> = vec![];
    for r in run {
        let name = r.text.split(" · ").next().unwrap_or("");
        match names.iter_mut().find(|(n, _)| *n == name) {
            Some((_, c)) => *c += 1,
            None => names.push((name, 1)),
        }
    }
    let counts: Vec<String> = names
        .iter()
        .map(|(n, c)| {
            if *c > 1 {
                format!("{n} ×{c}")
            } else {
                n.to_string()
            }
        })
        .collect();
    let head = format!("▸ {} calls · {}", run.len(), counts.join(" · "));
    let last = run
        .last()
        .and_then(|r| r.text.split_once(" · "))
        .map(|(_, a)| format!(" · last: {a}"))
        .unwrap_or_default();
    let head_w = head.width().min(text_w);
    vec![
        Span::styled(fit_left(&head, text_w), fg(DIM)),
        Span::styled(fit_left(&last, text_w - head_w), fg(GUIDE)),
    ]
}

/// A row of the conversation: drawn, or a said turn's `k`-th row, drawn only if it shows
/// (a thread holds hundreds of turns; the pane shows a screenful).
enum Pending<'a> {
    Ready(SelectRow),
    Turn {
        r: &'a ThreadRow,
        k: usize,
        label: &'a str,
        color: Color,
        bg: Option<Color>,
        body: std::rc::Rc<Vec<crate::tui::markdown::Row>>,
    },
}

impl From<SelectRow> for Pending<'_> {
    fn from(line: SelectRow) -> Self {
        Pending::Ready(line)
    }
}

/// A run of tool calls some of which have an output (canvas `Thread` prop `tools = output`).
/// Two or more fold as any run; open, the run has a head line that folds it, and each call
/// with an output its own `▸` / `▾`: a click shows the output under it.
fn run_with_outputs(
    run: &[ThreadRow],
    app: &App,
    text_w: usize,
    out: &mut Vec<(Pending, Option<Target>)>,
) {
    use crate::tui::app::tool_run_key;
    let mut push = |label: &str, body: Vec<Span<'static>>, at: &str, target: Option<Target>| {
        out.push((
            talk_row(label, GUIDE, body, at, text_w, None).into(),
            target,
        ));
    };
    let many = run.len() > 1;
    if many {
        let key = tool_run_key(&run[0]);
        let open = app.tool_run_open(&key);
        let target = Some(Target::ToolRun(key));
        if !open {
            let at = run.last().map_or("", |t| t.at.as_str());
            return push("tool", folded_run(run, text_w), at, target);
        }
        let head = format!("▾ {} calls", run.len());
        push(
            "tool",
            vec![Span::styled(fit_left(&head, text_w), fg(DIM))],
            &run[0].at,
            target,
        );
    }
    let indent = if many { "  " } else { "" };
    for t in run {
        let key = tool_run_key(t);
        let shown = t.detail.as_ref().filter(|_| app.tool_outs.contains(&key));
        let mark = match (&t.detail, shown) {
            (None, _) => "  ",
            (_, None) => "▸ ",
            _ => "▾ ",
        };
        let target = t.detail.as_ref().map(|_| Target::ToolOutput(key));
        let text = format!("{indent}{mark}{}", t.text);
        push(
            if many { "" } else { "tool" },
            vec![Span::styled(fit_left(&text, text_w), fg(DIM))],
            &t.at,
            target.clone(),
        );
        for l in shown.into_iter().flat_map(|d| d.lines()) {
            let line = format!("{indent}  │ {l}");
            push(
                "",
                vec![Span::styled(fit_left(&line, text_w), fg(GUIDE))],
                "",
                target.clone(),
            );
        }
    }
}

/// The conversation, newest at the bottom, `scroll` lines up from the newest. A turn keeps
/// its lines and draws its markdown; a blank row opens where the speaker changes (tool calls
/// belong to the agent's turn); a run of tool calls folds to one row a click unfolds.
fn conversation(
    f: &mut Frame,
    viewport: Viewport,
    node: &Node,
    rows: &[ThreadRow],
    app: &App,
    hits: &mut Hits,
) {
    if draw_pressed(f, viewport, app, hits) {
        return;
    }
    let area = viewport.area;
    let text_w = (area.width as usize)
        .saturating_sub(LABEL_W + 2 + TIME_W)
        .max(10);
    let mut out: Vec<(Pending, Option<Target>)> = vec![];
    let mut prev: Option<String> = None;
    let mut i = 0;
    while i < rows.len() {
        let r = &rows[i];
        let speaker = match r.turn {
            Turn::In => r.who.clone().unwrap_or_else(|| "you".into()),
            Turn::Out | Turn::Tool => String::new(),
        };
        // A gap where the speaker changes, and between two incoming turns in a row: two of
        // your messages would read as one block.
        if prev.as_ref().is_some_and(|p| {
            *p != speaker || (r.turn == Turn::In && i > 0 && rows[i - 1].turn == Turn::In)
        }) {
            out.push((
                SelectRow {
                    line: Line::default(),
                    body: 0..0,
                    join: "\n",
                }
                .into(),
                None,
            ));
        }
        prev = Some(speaker);
        if r.turn == Turn::Tool {
            let end = rows[i..]
                .iter()
                .position(|r| r.turn != Turn::Tool)
                .map_or(rows.len(), |n| i + n);
            let run = &rows[i..end];
            let one = |text: String| vec![Span::styled(fit_left(&text, text_w), fg(DIM))];
            if run.iter().any(|t| t.detail.is_some()) {
                run_with_outputs(run, app, text_w, &mut out);
            } else if run.len() == 1 {
                out.push((
                    talk_row("tool", GUIDE, one(r.text.clone()), &r.at, text_w, None).into(),
                    None,
                ));
            } else {
                let key = crate::tui::app::tool_run_key(r);
                let target = Some(Target::ToolRun(key.clone()));
                if app.tool_run_open(&key) {
                    for (k, t) in run.iter().enumerate() {
                        let mark = if k == 0 { "▾ " } else { "  " };
                        let label = if k == 0 { "tool" } else { "" };
                        out.push((
                            talk_row(
                                label,
                                GUIDE,
                                one(format!("{mark}{}", t.text)),
                                &t.at,
                                text_w,
                                None,
                            )
                            .into(),
                            target.clone(),
                        ));
                    }
                } else {
                    let at = run.last().map_or("", |t| t.at.as_str());
                    out.push((
                        talk_row("tool", GUIDE, folded_run(run, text_w), at, text_w, None).into(),
                        target,
                    ));
                }
            }
            i = end;
            continue;
        }
        let (label, color, bg) = match r.turn {
            Turn::In => {
                let who = r.who.as_deref().unwrap_or("you");
                let c = sender_color(who);
                let bg = if who == "you" {
                    theme::IN_YOU_BG
                } else {
                    theme::IN_BG
                };
                (who, c, Some(bg))
            }
            _ => (node.name.as_str(), theme::role_color(node.role), None),
        };
        // An incoming turn sits on its background with a column of padding on each side.
        let body_w = if bg.is_some() {
            text_w.saturating_sub(2).max(1)
        } else {
            text_w
        };
        let body = crate::tui::markdown::render_cached(&r.text, body_w, fg(TEXT));
        for k in 0..body.len().max(1) {
            out.push((
                Pending::Turn {
                    r,
                    k,
                    label,
                    color,
                    bg,
                    body: body.clone(),
                },
                None,
            ));
        }
        i += 1;
    }
    if node.disp == crate::tui::model::Disp::Working && scroll_is_newest(app) {
        out.push((
            talk_row(
                "",
                GUIDE,
                vec![Span::styled("● working", fg(theme::WORKING))],
                "",
                text_w,
                None,
            )
            .into(),
            None,
        ));
    }
    if out.is_empty() {
        return placeholder(f, area, "nothing said yet");
    }
    let h = area.height as usize;
    // Scrolled up at most until the oldest line sits at the top.
    let max_scroll = out.len().saturating_sub(h);
    app.thread_max.set(Some(max_scroll));
    hits.add(area, Target::ThreadText);
    let end = out.len() - app.thread_scroll.min(max_scroll);
    let start = end.saturating_sub(h);
    // Bottom-aligned: the newest line sits right above the input line.
    let pad = h.saturating_sub(end - start) as u16;
    let mut page = Page::new(viewport, area.height - pad);
    for (k, (pending, target)) in out.drain(start..end).enumerate() {
        let (line, target) = match pending {
            Pending::Ready(line) => (line, target),
            Pending::Turn {
                r,
                k,
                label,
                color,
                bg,
                body,
            } => {
                let piece = body.get(k).cloned().unwrap_or_default();
                let (label, at) = if k == 0 {
                    (label, r.at.as_str())
                } else {
                    ("", "")
                };
                // A double click on any of its lines copies the turn as written.
                (
                    talk_row(label, color, piece, at, text_w, bg),
                    Some(Target::Turn(r.text.as_str().into())),
                )
            }
        };
        if let Some(t) = target {
            hits.add(
                Rect {
                    y: area.y + pad + k as u16,
                    height: 1,
                    ..area
                },
                t,
            );
        }
        page.push(line);
    }
    draw_page(f, page, hits);
}

fn draw_pressed(f: &mut Frame, viewport: Viewport, app: &App, hits: &mut Hits) -> bool {
    hits.thread = app
        .thread_drag
        .as_ref()
        .and_then(|drag| drag.draw_frozen(viewport, f));
    hits.thread.is_some()
}

fn draw_page(f: &mut Frame, page: Page, hits: &mut Hits) {
    page.draw(f);
    hits.thread = Some(std::rc::Rc::new(page));
}

fn scroll_is_newest(app: &App) -> bool {
    app.thread_scroll == 0
}

/// `label` cut to `w` columns (no padding; the caller right-aligns it).
fn fit_left(s: &str, w: usize) -> String {
    if s.width() <= w {
        s.to_string()
    } else {
        fit(s, w)
    }
}

/// `│ ● question │ tasks 7/12 │      s switches`: one clickable segment per tab.
fn tab_strip(
    f: &mut Frame,
    area: Rect,
    tabs: &[SideTab],
    view: SideTab,
    node: &Node,
    m: &Model,
    hits: &mut Hits,
) {
    let mut spans = vec![Span::styled("│", fg(BORDER))];
    for &t in tabs {
        let on = t == view;
        let base = if on { fg(SOUS).bg(BORDER) } else { fg(DIM) };
        let mut seg = vec![Span::styled(" ", base)];
        match t {
            SideTab::Question => {
                seg.push(Span::styled("● ", base.fg(RED)));
                seg.push(Span::styled("question", base));
            }
            SideTab::Tasks => {
                let (done, total) = m
                    .subtasks_of(node)
                    .map(|l| crate::subtasks::progress(&l.items))
                    .unwrap_or_default();
                seg.push(Span::styled("tasks ", base));
                seg.push(Span::styled(
                    format!("{done}/{total}"),
                    base.fg(if on { theme::GREEN } else { DIM }),
                ));
            }
            SideTab::Steps => {
                let l = m.steps_of(node);
                let total = l.map_or(0, |l| l.items.len());
                let done = l.map_or(0, |l| {
                    l.items
                        .iter()
                        .filter(|s| s.state == "done" || s.state == "skipped")
                        .count()
                });
                seg.push(Span::styled("steps ", base));
                seg.push(Span::styled(
                    format!("{done}/{total}"),
                    base.fg(if on { theme::GREEN } else { DIM }),
                ));
            }
        }
        seg.push(Span::styled(" ", base));
        let x = area.x + width(&spans) as u16;
        hits.add(
            Rect {
                x,
                y: area.y,
                width: width(&seg) as u16,
                height: 1,
            },
            Target::SideTab(t),
        );
        spans.extend(seg);
        spans.push(Span::styled("│", fg(BORDER)));
    }
    if tabs.len() > 1 {
        spans.push(Span::styled("  s switches", fg(GUIDE)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// `3h 10m` from minutes.
fn hm(min: u64) -> String {
    format!("{}h {:02}m", min / 60, min % 60)
}

/// How long ago, from the board's clock: `2 min ago`, `3 h ago`, `2 d ago`.
fn ago(t: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Utc>) -> String {
    let m = (now - t).num_minutes().max(0);
    match m {
        0..60 => format!("{m} min ago"),
        60..1440 => format!("{} h ago", m / 60),
        _ => format!("{} d ago", m / 1440),
    }
}

fn state_color(s: SubState) -> Color {
    match s {
        SubState::InProgress => theme::BLUE,
        SubState::Blocked => RED,
        SubState::Review => theme::AMBER,
        SubState::Open => DIM,
        SubState::Done => theme::GREEN,
    }
}

/// A cook's subtasks: progress and source, the latest error, then the flat list (open
/// first, a rule, closed below). The list scrolls with the wheel; a row click opens its link.
fn subtasks(
    f: &mut Frame,
    area: Rect,
    node: &Node,
    app: &App,
    m: &Model,
    hits: &mut Hits,
    wide: bool,
) {
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_style(fg(BORDER));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(list) = m.subtasks_of(node) else {
        return;
    };
    let w = inner.width.saturating_sub(1) as usize;
    let mut head: Vec<Line<'static>> = vec![];
    if !list.items.is_empty() {
        let (done, total) = crate::subtasks::progress(&list.items);
        let filled = (done * 10) / total.max(1);
        let spent: u64 = list
            .items
            .iter()
            .filter_map(|i| i.spent_min)
            .map(u64::from)
            .sum();
        let mut spans = vec![
            Span::styled(
                format!(" {} ", node.task_id.clone().unwrap_or_default()),
                fg(DIM),
            ),
            Span::styled("▰".repeat(filled), fg(theme::GREEN)),
            Span::styled("▱".repeat(10 - filled), fg(GUIDE)),
            Span::styled(format!(" {done} of {total} closed"), fg(theme::GREEN)),
        ];
        if spent > 0 {
            spans.push(Span::styled(format!(" · {} spent", hm(spent)), fg(DIM)));
        }
        if let Some(ok) = list.ok_at {
            spans.push(Span::styled(
                format!(" · {} · {}", list.source, ago(ok, m.now)),
                fg(GUIDE),
            ));
        }
        head.push(cut_line(spans, w));
    }
    if let Some(err) = &list.error {
        let when = ago(list.tried_at, m.now);
        head.push(Line::styled(
            fit(&format!(" failed {when}: {err}"), w),
            fg(theme::AMBER),
        ));
    }
    let title_w = w.saturating_sub(
        SUB_BOX + SUB_ID + SUB_STATUS + if wide { SUB_SPENT + SUB_CLOSED } else { 0 } + 1,
    );
    if !list.items.is_empty() {
        let mut cols = format!(
            "{}{}{}{}",
            " ".repeat(SUB_BOX),
            fit("ID", SUB_ID),
            fit("SUBTASK", title_w),
            fit("STATUS", SUB_STATUS)
        );
        if wide {
            cols.push_str(&format!(
                "{:>a$}{:>b$}",
                "SPENT",
                "CLOSED",
                a = SUB_SPENT - 1,
                b = SUB_CLOSED + 1
            ));
        }
        head.push(Line::styled(cols, fg(DIM)));
    }
    let head_h = (head.len() as u16).min(inner.height);
    f.render_widget(
        Paragraph::new(head),
        Rect {
            height: head_h,
            ..inner
        },
    );
    let body = Rect {
        y: inner.y + head_h,
        height: inner.height - head_h,
        ..inner
    };
    if body.height == 0 || list.items.is_empty() {
        return;
    }
    // Rows plus the rule before the first closed item; `None` marks the rule.
    let rows = subtask_rows(m, node);
    let mut lines: Vec<(Line<'static>, Option<usize>)> = vec![];
    for (i, r) in rows.iter().enumerate() {
        let it = &list.items[r.idx];
        if it.state == SubState::Done
            && i > 0
            && list.items[rows[i - 1].idx].state != SubState::Done
        {
            lines.push((
                Line::styled(format!(" {}", "┄".repeat(w.saturating_sub(1))), fg(GUIDE)),
                None,
            ));
        }
        let done = it.state == SubState::Done;
        let prefix = if r.path.is_empty() {
            String::new()
        } else {
            format!("{} › ", r.path.join(" › "))
        };
        // Each text cell keeps one blank column before the next.
        let tw = title_w.saturating_sub(1);
        // Parents take at most half the cell, so the title always shows.
        let pw = prefix.width().min(tw / 2);
        let mut spans = vec![
            Span::styled(format!(" {} ", it.state.glyph()), fg(state_color(it.state))),
            Span::styled(
                format!("{} ", fit(&it.id, SUB_ID - 1)),
                fg(if done { GUIDE } else { DIM }),
            ),
            Span::styled(fit(&prefix, pw), fg(GUIDE)),
            Span::styled(
                format!("{} ", fit(&it.title, tw - pw)),
                fg(if done { DIM } else { TEXT }),
            ),
            Span::styled(fit(it.state.label(), SUB_STATUS), fg(state_color(it.state))),
        ];
        if wide {
            let spent = it
                .spent_min
                .map(|s| hm(u64::from(s)))
                .unwrap_or_else(|| "—".into());
            let closed = it
                .closed
                .as_deref()
                .map(|c| c.get(5..10).unwrap_or(c).to_string())
                .unwrap_or_default();
            spans.push(Span::styled(
                format!(
                    "{spent:>a$}{closed:>b$}",
                    a = SUB_SPENT - 1,
                    b = SUB_CLOSED + 1
                ),
                fg(DIM),
            ));
        }
        lines.push((Line::from(spans), Some(i)));
    }
    let max_scroll = lines.len().saturating_sub(body.height as usize);
    app.sub_max.set(max_scroll);
    let skip = app.sub_scroll.min(max_scroll);
    hits.add(body, Target::SubtaskList);
    let shown: Vec<_> = lines
        .into_iter()
        .skip(skip)
        .take(body.height as usize)
        .collect();
    for (k, (_, row)) in shown.iter().enumerate() {
        if let Some(i) = row {
            hits.add(
                Rect {
                    x: inner.x,
                    y: body.y + k as u16,
                    width: inner.width,
                    height: 1,
                },
                Target::SubtaskRow(*i),
            );
        }
    }
    f.render_widget(
        Paragraph::new(shown.into_iter().map(|(l, _)| l).collect::<Vec<_>>()),
        body,
    );
}

/// A cook's steps (canvas `Subtasks`, `steps`): the template, a switch's reason, then one
/// row per step: `[x] 2 fix`, `!` on a required one, `· own` on the cook's own, a skip's
/// `why:` under it.
fn steps(f: &mut Frame, area: Rect, node: &Node, m: &Model) {
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_style(fg(BORDER));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(list) = m.steps_of(node) else { return };
    let w = inner.width.saturating_sub(1) as usize;
    let mut lines: Vec<Line<'static>> = vec![];
    let done = list
        .items
        .iter()
        .filter(|s| s.state == "done" || s.state == "skipped")
        .count();
    let total = list.items.len();
    let filled = (done * 10) / total.max(1);
    let tpl = list.template.clone().unwrap_or_else(|| "own plan".into());
    lines.push(cut_line(
        vec![
            Span::styled(format!(" {tpl} "), fg(DIM)),
            Span::styled("▰".repeat(filled), fg(theme::GREEN)),
            Span::styled("▱".repeat(10 - filled), fg(GUIDE)),
            Span::styled(format!(" {done} of {total}"), fg(theme::GREEN)),
        ],
        w,
    ));
    if let Some(why) = &list.why {
        lines.push(Line::styled(
            fit(&format!(" ↻ {tpl}, switched by the cook"), w),
            fg(theme::AMBER),
        ));
        lines.push(Line::styled(fit(&format!("   why: {why}"), w), fg(DIM)));
    }
    lines.push(Line::raw(""));
    let fin = |s: &crate::ledger::Step| s.state == "done" || s.state == "skipped";
    for (i, s) in list.items.iter().enumerate() {
        let prev = i
            .checked_sub(1)
            .and_then(|p| list.items[p].group.as_deref());
        let next = list.items.get(i + 1).and_then(|n| n.group.as_deref());
        let group = s.group.as_deref();
        // A split step's own steps sit under an unnumbered line with its title and count
        // (canvas `Subtasks`, 2026-12-16).
        if let Some(g) = group.filter(|g| prev != Some(*g)) {
            let mine: Vec<_> = list
                .items
                .iter()
                .filter(|x| x.group.as_deref() == Some(g))
                .collect();
            let n = mine.iter().filter(|x| fin(x)).count();
            let c = if n == mine.len() {
                theme::GREEN
            } else if mine.iter().any(|x| x.state != "open") {
                theme::WORKING
            } else {
                DIM
            };
            lines.push(cut_line(
                vec![
                    Span::styled(" ▾ ", fg(c)),
                    Span::styled(g.to_string(), fg(theme::SOUS)),
                    Span::styled(format!(" {n} of {}", mine.len()), fg(c)),
                ],
                w,
            ));
        }
        let (b, c) = match s.state.as_str() {
            "done" => ("[x]", theme::GREEN),
            "in progress" => ("[~]", theme::WORKING),
            "skipped" => ("[-]", theme::AMBER),
            _ => ("[ ]", DIM),
        };
        let text_c = if fin(s) { DIM } else { TEXT };
        let mut spans = vec![
            Span::styled(format!(" {b} "), fg(c)),
            Span::styled(format!("{} ", s.idx), fg(DIM)),
        ];
        if group.is_some() {
            spans.push(Span::styled(
                if next == group { "├ " } else { "└ " },
                fg(GUIDE),
            ));
        }
        spans.push(Span::styled(s.title.clone(), fg(text_c)));
        if s.required {
            spans.push(Span::styled(" !", fg(RED)));
        } else if s.own && group.is_none() {
            spans.push(Span::styled(" · own", fg(GUIDE)));
        }
        if s.split {
            spans.push(Span::styled(" ⇣ split", fg(theme::AMBER)));
        }
        lines.push(cut_line(spans, w));
        if let Some(why) = &s.why {
            lines.push(Line::styled(fit(&format!("       why: {why}"), w), fg(DIM)));
        }
        if s.split {
            let hint = format!(
                "       split it first: kitchen steps split {} \"…\" \"…\"",
                s.idx
            );
            lines.push(Line::styled(fit(&hint, w), fg(theme::AMBER)));
        }
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// `spans` cut to `w` columns.
fn cut_line(spans: Vec<Span<'static>>, w: usize) -> Line<'static> {
    let mut out = vec![];
    let mut used = 0;
    for s in spans {
        let sw = s.content.width();
        if used + sw > w {
            out.push(Span::styled(fit(&s.content, w - used), s.style));
            break;
        }
        used += sw;
        out.push(s);
    }
    Line::from(out)
}

/// The question a waiting agent asked: text, its last screen lines, clickable options.
fn waiting(f: &mut Frame, area: Rect, qid: i64, app: &App, m: &Model, hits: &mut Hits) {
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_style(fg(BORDER));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let w = inner.width.saturating_sub(1) as usize;
    let mut rows: Vec<(Line<'static>, Option<Target>)> = vec![(
        Line::from(vec![
            Span::styled(" ● waiting for you", fg(RED).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  #{qid} on the pass"), fg(DIM)),
        ]),
        None,
    )];
    let Some(q) = m.questions.get(&qid) else {
        return;
    };
    for piece in q.text.lines().flat_map(|l| wrap(l, w)) {
        rows.push((Line::styled(format!(" {piece}"), fg(SOUS)), None));
    }
    if let Some((sq, screen)) = &app.screen
        && *sq == qid
    {
        rows.push((Line::raw(""), None));
        for l in screen
            .lines()
            .rev()
            .take(5)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            rows.push((Line::styled(fit(&format!(" │ {l}"), w + 1), fg(DIM)), None));
        }
    }
    rows.push((Line::raw(""), None));
    // Answered, the answer back undelivered: kitchen's options, as on the pass (their digits
    // are the pass's: 1 resend, 2 the sous, 3 drop).
    if let Some(s) = app.sent(qid) {
        // Decided, on its way: no option to click twice (canvas `Pass` prop `sent`).
        let head = fg(SOUS).add_modifier(Modifier::BOLD);
        rows.push((Line::styled(" ◌ sending…", head), None));
        for piece in s.what.lines().flat_map(|l| wrap(l, w)).take(3) {
            rows.push((Line::styled(format!(" {piece}"), fg(TEXT)), None));
        }
    } else if q.kind == QKind::Ask && q.status == crate::ledger::QStatus::DeliveryFailed {
        let kept = format!("your answer: {}", q.answer.as_deref().unwrap_or("—"));
        for piece in wrap(&kept, w) {
            rows.push((Line::styled(format!(" {piece}"), fg(DIM)), None));
        }
        for (i, o) in ["Resend to the agent", "Hand it to the sous", "Drop it"]
            .into_iter()
            .enumerate()
        {
            rows.push((
                Line::from(vec![
                    Span::styled(
                        format!(" {}  ", i + 1),
                        fg(SOUS).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(o, fg(TEXT)),
                ]),
                Some(Target::PassOption {
                    qid,
                    n: i as u8 + 1,
                }),
            ));
        }
        rows.push((Line::styled(" click or a: on the pass", fg(DIM)), None));
    } else {
        match q.shown_as() {
            QKind::Dialog | QKind::Multi | QKind::Check | QKind::Proposal | QKind::Ask => {
                // A multi question's options are checkboxes: a click toggles, ⏎ on the pass sends.
                let on = (q.shown_as() == QKind::Multi).then(|| app.multi_checked(qid));
                for (i, o) in q.options.iter().enumerate() {
                    let target = Some(Target::PassOption {
                        qid,
                        n: i as u8 + 1,
                    });
                    let o = match &on {
                        Some(on) if on.contains(&(i as u8 + 1)) => format!("[x] {o}"),
                        Some(_) => format!("[ ] {o}"),
                        None => o.clone(),
                    };
                    for (j, piece) in wrap(&o, w.saturating_sub(4)).into_iter().enumerate() {
                        let key = if j == 0 {
                            format!(" {}  ", i + 1)
                        } else {
                            "    ".into()
                        };
                        rows.push((
                            Line::from(vec![
                                Span::styled(key, fg(SOUS).add_modifier(Modifier::BOLD)),
                                Span::styled(piece, fg(TEXT)),
                            ]),
                            target.clone(),
                        ));
                    }
                }
                let hint = if on.is_some() {
                    " several answers: click toggles · a: send on the pass"
                } else {
                    " click or a: answer on the pass"
                };
                rows.push((Line::styled(hint, fg(DIM)), None));
            }
            QKind::Plan => rows.push((
                Line::styled(" a staffing plan: a opens it on the pass", fg(DIM)),
                None,
            )),
            QKind::Raw => rows.push((
                Line::styled(" not a dialog: ⏎ opens the agent in herdr", fg(DIM)),
                None,
            )),
        }
    }
    for (i, (_, t)) in rows.iter().enumerate() {
        let y = inner.y + i as u16;
        if let Some(t) = t
            && y < inner.bottom()
        {
            hits.add(
                Rect {
                    x: inner.x,
                    y,
                    width: inner.width,
                    height: 1,
                },
                t.clone(),
            );
        }
    }
    f.render_widget(
        Paragraph::new(rows.into_iter().map(|(l, _)| l).collect::<Vec<_>>()),
        inner,
    );
}

/// The draft kept for writing to `n`: to its agent, or to the chef from the top row.
pub fn draft_of<'a>(n: &Node, app: &'a App) -> Option<&'a crate::tui::editor::Editor> {
    use crate::tui::app::DraftKey;
    match n.agent_id {
        Some(a) if n.role != NodeRole::Commis => app.draft(&DraftKey::Message(a)),
        None if n.role == NodeRole::Kitchen => app.draft(&DraftKey::Chef),
        _ => None,
    }
}

/// The input box's title and body: the editor while you write to this agent or the chef,
/// else how to start.
fn input_body<'a>(node: Option<&Node>, app: &'a App) -> (Option<String>, BoxBody<'a>) {
    let Some(n) = node else {
        return (None, BoxBody::Idle(Line::raw("")));
    };
    let to = input_box::to(n);
    let idle = |s: String| BoxBody::Idle(Line::styled(s, fg(GUIDE)));
    let draft = draft_of(n, app);
    match &app.input {
        Input::Message { agent, text } if Some(*agent) == n.agent_id => {
            (Some(to), BoxBody::Editing(text))
        }
        Input::Chef(text) if n.role == NodeRole::Kitchen => {
            (Some("to the chef".into()), BoxBody::Editing(text))
        }
        _ if draft.is_some() => {
            let title = if n.role == NodeRole::Kitchen {
                "to the chef".into()
            } else {
                to
            };
            (
                Some(title),
                draft.map_or(BoxBody::Idle(Line::raw("")), BoxBody::Draft),
            )
        }
        _ if n.disp == crate::tui::model::Disp::Asleep => (
            Some(to.clone()),
            idle(format!(
                "asleep · i write {to}: it wakes with its own session first"
            )),
        ),
        _ if n.agent_id.is_some() && n.role != NodeRole::Commis => (
            Some(to),
            idle("i write · PgUp PgDn scroll · t size · f tool calls · ⏎ open in herdr".into()),
        ),
        _ if n.role == NodeRole::Kitchen => (
            Some("to the chef".into()),
            idle("no chef yet · i write to the chef: it starts with your message".into()),
        ),
        _ => (None, BoxBody::Idle(Line::raw(""))),
    }
}
