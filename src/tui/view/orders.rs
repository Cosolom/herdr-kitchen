//! The orders tab (canvas `Orders`, `OrdersB`, `OrdersC`): the tenants in a strip with `all`
//! first, the open orders as a list in blocks per tenant or as cards in columns by state, and
//! the picked one in full, below or at the right. Rows, order and keys: `tui::orders`.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use unicode_width::UnicodeWidthStr;

use super::inspector::{Btn, button, button_rows, buttons_left};
use super::pass::{Rows, first_card, framed, wrapped};
use super::table::{bar_spans, strip_draw, strip_pack};
use crate::ledger::{Order, OrderState};
use crate::tui::app::{App, Hits, Target, TenantStyle};
use crate::tui::markdown;
use crate::tui::model::{Model, Progress, age};
use crate::tui::orders::{Group, OrderRow, picked, selected, shown, tenants};
use crate::tui::theme::{
    self, AMBER, BLUE, BORDER, DIM, IN_YOU_BG, PANEL_BG, RED, SELECTED_BG, SIDE_BG, SOUS, TEXT, fit,
};

/// Under this width the details go below whatever the switch says.
const RIGHT_MIN: u16 = 120;
/// From this width the details below stand in two columns.
const TWO_COLUMNS: u16 = 100;
/// From this width the buttons of the details below are a column of their own at the right.
const BUTTON_COLUMN: u16 = 120;
/// Between the columns of the details.
const GAP: u16 = 3;
const CARD_MIN: usize = 26;

fn fg(c: Color) -> St {
    St::default().fg(c)
}

fn width(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

/// `s` in at most `w` columns, not padded.
fn cut(s: &str, w: usize) -> String {
    fit(s, s.width().min(w))
}

fn label(g: Group) -> (&'static str, Color) {
    match g {
        Group::You => ("needs you", RED),
        Group::Moving => ("moving", AMBER),
        Group::Waiting => ("waiting on others", DIM),
    }
}

/// An order's words, with how long nothing was heard of it.
fn status(r: &OrderRow) -> String {
    match &r.silent {
        Some(s) => format!("{} · no news {s}", r.what),
        None => r.what.clone(),
    }
}

/// `▰▰▰▱▱▱ 3/7`; empty without a plan.
fn progress(r: &OrderRow) -> Vec<Span<'static>> {
    if r.total == 0 {
        return vec![];
    }
    bar_spans(Progress {
        done: r.done,
        skipped: 0,
        total: r.total,
    })
}

/// The tenant's chip; its id for one the config no longer has.
fn chip(m: &Model, tenant: &str) -> Vec<Span<'static>> {
    if m.badges.contains_key(tenant) {
        theme::chip(m.badges.get(tenant))
    } else {
        vec![Span::styled(format!("{tenant} "), fg(SOUS))]
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let body = strip(f, area, app, m, hits);
    let sel = selected(app, m);
    let right = app.toggles.orders_right && area.width >= RIGHT_MIN;
    let (list, details) = match sel {
        None => (body, None),
        Some(r) if right => {
            let [a, b] =
                Layout::horizontal([Constraint::Percentage(56), Constraint::Min(0)]).areas(body);
            (a, Some((r, b)))
        }
        Some(r) => {
            let [a, b] =
                Layout::vertical([Constraint::Percentage(50), Constraint::Min(0)]).areas(body);
            (a, Some((r, b)))
        }
    };
    if app.toggles.orders_cards {
        draw_cards(f, list, right, app, m, hits);
    } else {
        draw_list(f, list, app, m, hits);
    }
    if let Some((r, area)) = details {
        draw_details(f, area, right, r, app, m, hits);
    }
}

/// The strip and the two switches; the area left under it. A switch is a rounded frame on the
/// strip's own three rows: the gap, the tabs, their rule.
fn strip(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) -> Rect {
    let (cards, right) = (app.toggles.orders_cards, app.toggles.orders_right);
    let switches = [
        [
            ("list", !cards, Target::OrdersCards(false)),
            ("cards", cards, Target::OrdersCards(true)),
        ],
        [
            ("details right", right, Target::OrdersRight(true)),
            ("below", !right, Target::OrdersRight(false)),
        ],
    ];
    // Each ` label `, the frames, a space between the switches and one after them.
    let inside = |s: &[(&str, bool, Target)]| s.iter().map(|(l, ..)| l.width() + 2).sum::<usize>();
    let segs_w = switches.iter().map(|s| inside(s) + 3).sum::<usize>() as u16;
    let with_segs = area.width >= 2 * segs_w;
    let room = if with_segs {
        area.width - segs_w - 1
    } else {
        area.width
    };
    let rest = strip_draw(
        f,
        area,
        strip_pack(strip_tabs(app, m), room),
        hits,
        Target::OrderTenant,
    );
    if with_segs && area.height >= 3 {
        let mut x = area.right() - segs_w;
        for switch in switches {
            let w = inside(&switch);
            let line = fg(BORDER);
            let frame = Rect {
                x,
                y: area.y,
                width: w as u16 + 2,
                height: 3,
            };
            let mut row = vec![Span::styled("│", line)];
            let mut at = x + 1;
            for (l, on, t) in switch {
                let st = if on {
                    fg(SOUS).bg(SELECTED_BG)
                } else {
                    fg(DIM)
                };
                row.push(Span::styled(format!(" {l} "), st));
                let width = l.width() as u16 + 2;
                hits.add(
                    Rect {
                        x: at,
                        width,
                        ..frame
                    },
                    t,
                );
                at += width;
            }
            row.push(Span::styled("│", line));
            let rows = vec![
                Line::styled(format!("╭{}╮", "─".repeat(w)), line),
                Line::from(row),
                Line::styled(format!("╰{}╯", "─".repeat(w)), line),
            ];
            f.render_widget(Paragraph::new(rows), frame);
            x += frame.width + 1;
        }
    }
    rest
}

/// `all` and the tenants: the dot rolls up the tenant's orders, the number counts them.
fn strip_tabs(app: &App, m: &Model) -> Vec<(Option<String>, Vec<Span<'static>>, Option<Color>)> {
    let pick = picked(app, m);
    std::iter::once(None)
        .chain(tenants(app, m).into_iter().map(Some))
        .map(|item| {
            let mine: Vec<&OrderRow> = m
                .orders
                .iter()
                .filter(|r| item.as_ref().is_none_or(|t| *t == r.order.tenant))
                .collect();
            let has = |c: Color| mine.iter().any(|r| r.color == c);
            let (dot, dot_color) = if has(RED) {
                ("●", RED)
            } else if has(BLUE) {
                ("●", BLUE)
            } else if mine.iter().any(|r| r.group == Group::Moving) {
                ("●", AMBER)
            } else if mine.is_empty() {
                ("·", DIM)
            } else {
                ("◌", DIM)
            };
            let (name, color) = match &item {
                None => ("all".to_string(), SOUS),
                Some(t) => match m.badges.get(t) {
                    Some(b) if app.toggles.tenant_style == TenantStyle::Full => {
                        (b.title.clone(), b.color)
                    }
                    Some(b) => (b.text.clone(), b.color),
                    None => (t.clone(), SOUS),
                },
            };
            let on = item == pick;
            let ground = |s: St| if on { s.bg(SELECTED_BG) } else { s };
            let weight = if on { Modifier::BOLD } else { Modifier::DIM };
            let mut spans = vec![
                Span::styled(format!(" {dot} "), ground(fg(dot_color))),
                Span::styled(name, ground(fg(color).add_modifier(weight))),
            ];
            if !mine.is_empty() {
                let c = if on { TEXT } else { DIM };
                spans.push(Span::styled(format!(" {}", mine.len()), ground(fg(c))));
            }
            spans.push(Span::styled(" ", ground(St::default())));
            (item, spans, on.then_some(color))
        })
        .collect()
}

/// Closed today, of the picked tenant or all, the last one first.
fn closed<'a>(app: &App, m: &'a Model) -> Vec<&'a Order> {
    let pick = picked(app, m);
    m.orders_closed
        .iter()
        .rev()
        .filter(|o| pick.as_ref().is_none_or(|t| *t == o.tenant))
        .collect()
}

fn closed_line(app: &App, m: &Model) -> String {
    match closed(app, m).len() {
        0 => " nothing closed today".into(),
        n => format!(" ✓ closed today {n}"),
    }
}

const NOTHING: &str = " no open orders · a sous writes down here what you ask it in chat";

fn draw_list(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let w = area.width as usize;
    let rows = shown(app, m);
    let prog_w = if w >= 76 { 12 } else { 0 };
    let status_w = (w * 34 / 100).clamp(8, 40);
    let age_w = 5;
    let title_w = w.saturating_sub(4 + prog_w + status_w + age_w);
    let mut lines: Vec<(Line, Option<i64>)> = vec![];
    if rows.is_empty() {
        lines.push((Line::styled(fit(NOTHING, w), fg(DIM)), None));
    }
    let mut tenant = None;
    for r in &rows {
        let o = &r.order;
        let hue = m.badges.get(&o.tenant).map_or(SOUS, |b| b.color);
        if tenant != Some(&o.tenant) {
            if tenant.is_some() {
                lines.push((Line::raw(""), None));
            }
            tenant = Some(&o.tenant);
            lines.push((block_head(&rows, &o.tenant, hue, w, m), None));
        }
        let on = app.sel_order == Some(o.id);
        let mut spans = vec![if on {
            Span::styled("▌", fg(SOUS))
        } else {
            Span::styled("▎", fg(hue))
        }];
        spans.push(Span::styled(format!(" {} ", r.glyph), fg(r.color)));
        spans.push(Span::styled(fit(&o.title, title_w), fg(TEXT)));
        if prog_w > 0 {
            let p = progress(r);
            let gap = prog_w.saturating_sub(width(&p) + 1);
            spans.push(Span::raw(" "));
            spans.extend(p);
            spans.push(Span::raw(" ".repeat(gap)));
        }
        spans.push(Span::styled(fit(&status(r), status_w), fg(r.color)));
        spans.push(Span::styled(format!("{:>age_w$}", r.age), fg(DIM)));
        let mut line = Line::from(spans);
        if on {
            line = line.patch_style(St::default().bg(SELECTED_BG));
        }
        lines.push((line, Some(o.id)));
    }
    lines.push((Line::raw(""), None));
    lines.push((Line::styled(fit(&closed_line(app, m), w), fg(DIM)), None));

    let room = usize::from(area.height);
    let over = lines.len() > room;
    let list = if over { room.saturating_sub(1) } else { room };
    let sel = lines
        .iter()
        .position(|(_, id)| id.is_some() && *id == app.sel_order);
    let mut top = app.orders_top.get().min(lines.len().saturating_sub(list));
    if let Some(sel) = sel {
        // A block's first row brings its header along.
        let from = if sel > 0 && lines[sel - 1].1.is_none() {
            sel - 1
        } else {
            sel
        };
        top = top.min(from).max((sel + 1).saturating_sub(list));
    }
    app.orders_top.set(top);
    let orders = |l: &[(Line, Option<i64>)]| l.iter().filter(|(_, id)| id.is_some()).count();
    let (above, below) = (
        orders(&lines[..top]),
        orders(&lines[(top + list).min(lines.len())..]),
    );
    let mut out = vec![];
    for (i, (line, id)) in lines.into_iter().skip(top).take(list).enumerate() {
        if let Some(id) = id {
            hits.add(
                Rect {
                    y: area.y + i as u16,
                    height: 1,
                    ..area
                },
                Target::OrderRow(id),
            );
        }
        out.push(line);
    }
    if over && room > 0 {
        out.push(more(above, below, w));
    }
    f.render_widget(Paragraph::new(out), area);
}

/// ` ↑ 2 more  ↓ 3 more`: orders off the screen.
fn more(above: usize, below: usize, w: usize) -> Line<'static> {
    let mut s = String::new();
    for (arrow, n) in [("↑", above), ("↓", below)] {
        if n > 0 {
            s.push_str(&format!(" {arrow} {n} more "));
        }
    }
    Line::styled(fit(&s, w), fg(DIM))
}

/// A tenant's block header, tinted: the chip and its orders by group.
fn block_head(rows: &[&OrderRow], tenant: &str, hue: Color, w: usize, m: &Model) -> Line<'static> {
    let mut spans = vec![Span::styled("▎", fg(hue)), Span::raw(" ")];
    spans.extend(chip(m, tenant));
    for g in Group::ALL {
        let mine = rows
            .iter()
            .filter(|r| r.order.tenant == tenant && r.group == g);
        let n = mine.count();
        if n > 0 {
            let (glyph, words) = match g {
                Group::You => ("●", "needs you"),
                Group::Moving => ("●", "moving"),
                Group::Waiting => ("◌", "waiting"),
            };
            let text = format!(" {glyph} {n} {words} ");
            spans.push(Span::styled(text, fg(label(g).1)));
        }
    }
    let gap = w.saturating_sub(width(&spans));
    spans.push(Span::raw(" ".repeat(gap)));
    for s in spans.iter_mut().filter(|s| s.style.bg.is_none()) {
        s.style = s.style.bg(theme::tint(hue));
    }
    Line::from(spans)
}

struct Column {
    label: &'static str,
    color: Color,
    group: Option<Group>,
    cards: Vec<(Rows, Option<i64>)>,
}

fn draw_cards(f: &mut Frame, area: Rect, right: bool, app: &App, m: &Model, hits: &mut Hits) {
    let rows = shown(app, m);
    let count = if right { 3 } else { 4 };
    let fit_n = (usize::from(area.width) / CARD_MIN).clamp(1, count);
    // Too narrow for all: the columns from the picked order's on.
    let sel_col = rows
        .iter()
        .find(|r| Some(r.order.id) == app.sel_order)
        .map_or(0, |r| r.group as usize);
    let from = sel_col.min(count - fit_n);
    let areas = Layout::horizontal(vec![Constraint::Ratio(1, fit_n as u32); fit_n]).split(area);
    let w = usize::from(areas.iter().map(|a| a.width).min().unwrap_or(0)).saturating_sub(1);
    let mut columns: Vec<Column> = Group::ALL
        .into_iter()
        .map(|g| Column {
            label: label(g).0,
            color: label(g).1,
            group: Some(g),
            cards: rows
                .iter()
                .filter(|r| r.group == g)
                .map(|r| (card(r, app, m, w), Some(r.order.id)))
                .collect(),
        })
        .collect();
    if !right {
        columns.push(Column {
            label: "closed today",
            color: DIM,
            group: None,
            cards: closed(app, m)
                .into_iter()
                .map(|o| (closed_card(o, m, w), None))
                .collect(),
        });
    }
    for (c, area) in columns.into_iter().skip(from).zip(areas.iter()) {
        draw_column(f, *area, c, app, hits);
    }
}

fn draw_column(f: &mut Frame, area: Rect, c: Column, app: &App, hits: &mut Hits) {
    let head = Line::from(vec![
        Span::styled(format!(" {} ", c.label), fg(c.color)),
        Span::styled(c.cards.len().to_string(), fg(DIM)),
    ]);
    f.render_widget(
        Paragraph::new(head),
        Rect {
            height: 1.min(area.height),
            ..area
        },
    );
    let room = usize::from(area.height).saturating_sub(1);
    let heights: Vec<usize> = c.cards.iter().map(|(r, _)| r.len()).collect();
    let over = heights.iter().sum::<usize>() > room;
    let list = if over { room.saturating_sub(1) } else { room };
    let sel = c
        .cards
        .iter()
        .position(|(_, id)| id.is_some() && *id == app.sel_order);
    let top = match sel {
        Some(_) if c.group.is_some() => {
            let top = first_card(&heights, sel, app.orders_top.get(), list);
            app.orders_top.set(top);
            top
        }
        _ => 0,
    };
    let mut y = 0;
    let mut drawn = 0;
    for (rows, id) in c.cards.into_iter().skip(top) {
        // Whole cards only, but for one taller than the column.
        if y + rows.len() > list && drawn > 0 {
            break;
        }
        let h = rows.len().min(list.saturating_sub(y));
        let at = Rect {
            y: area.y + 1 + y as u16,
            height: h as u16,
            ..area
        };
        let lines: Vec<Line> = rows.into_iter().map(|(l, _)| l).collect();
        f.render_widget(Paragraph::new(lines), at);
        if let Some(id) = id {
            hits.add(at, Target::OrderRow(id));
        }
        y += h;
        drawn += 1;
    }
    if over && room > 0 {
        let at = Rect {
            y: area.bottom() - 1,
            height: 1,
            ..area
        };
        let line = more(top, heights.len() - top - drawn, area.width as usize);
        f.render_widget(Paragraph::new(line), at);
    }
}

/// A card's first row: the chip, the state, the age at the right.
fn card_head(
    m: &Model,
    tenant: &str,
    state: Span<'static>,
    age: &str,
    inner: usize,
) -> Vec<Span<'static>> {
    let mut head = chip(m, tenant);
    let room = inner.saturating_sub(width(&head) + age.width() + 1);
    head.push(Span::styled(fit(&state.content, room), state.style));
    head.push(Span::styled(format!(" {age}"), fg(DIM)));
    head
}

/// A title in at most two rows.
fn card_title(title: &str, inner: usize) -> Vec<String> {
    let mut rows = theme::wrap(title, inner);
    if rows.len() > 2 {
        rows.truncate(2);
        rows[1] = format!("{} …", cut(&rows[1], inner.saturating_sub(2)));
    }
    rows
}

fn card(r: &OrderRow, app: &App, m: &Model, w: usize) -> Rows {
    let inner = w.saturating_sub(4);
    let on = app.sel_order == Some(r.order.id);
    let state = Span::styled(format!("{} {}", r.glyph, status(r)), fg(r.color));
    let mut rows = vec![card_head(m, &r.order.tenant, state, &r.age, inner)];
    rows.extend(
        card_title(&r.order.title, inner)
            .into_iter()
            .map(|t| vec![Span::styled(t, fg(TEXT))]),
    );
    if r.total > 0 {
        rows.push(progress(r));
    }
    let mut out = vec![];
    let (border, bg) = if on {
        (SOUS, SELECTED_BG)
    } else {
        (BORDER, PANEL_BG)
    };
    framed(&mut out, "", rows, border, bg, w, None);
    out
}

fn closed_card(o: &Order, m: &Model, w: usize) -> Rows {
    let inner = w.saturating_sub(4);
    let at = age(o.closed_at.as_deref().unwrap_or_default(), m.now);
    let state = Span::styled("✓ closed", fg(DIM));
    let mut rows = vec![card_head(m, &o.tenant, state, &at, inner)];
    rows.extend(
        card_title(&o.title, inner)
            .into_iter()
            .map(|t| vec![Span::styled(t, fg(DIM))]),
    );
    let mut out = vec![];
    framed(&mut out, "", rows, BORDER, theme::BG, w, None);
    out
}

/// When something was, by the human's clock.
fn clock(at: &str, m: &Model) -> String {
    chrono::DateTime::parse_from_rfc3339(at).map_or_else(
        |_| "?".into(),
        |t| crate::tui::inspector::clock(t.with_timezone(&chrono::Utc), m.now),
    )
}

/// The tenant and the title with the state after it (`below`), or the state and the title under
/// it (at the right), as the canvas has them. A long title or state wraps.
fn heading(r: &OrderRow, m: &Model, w: usize, below: bool) -> Rows {
    let lead = chip(m, &r.order.tenant);
    let lead_w = width(&lead);
    let title = (r.order.title.clone(), fg(SOUS).add_modifier(Modifier::BOLD));
    let state = (format!("{} {}", r.glyph, status(r)), fg(r.color));
    if below && lead_w + title.0.width() + 2 + state.0.width() <= w {
        let mut head = lead;
        head.push(Span::styled(title.0, title.1));
        head.push(Span::styled(format!("  {}", state.0), state.1));
        return vec![(Line::from(head), None)];
    }
    let (first, second) = if below {
        (title, state)
    } else {
        (state, title)
    };
    let mut out: Rows = vec![];
    for (i, piece) in theme::wrap(&first.0, w.saturating_sub(lead_w))
        .into_iter()
        .enumerate()
    {
        let mut row = if i == 0 {
            lead.clone()
        } else {
            vec![Span::raw(" ".repeat(lead_w))]
        };
        row.push(Span::styled(piece, first.1));
        out.push((Line::from(row), None));
    }
    // Below, the state stands under the title; at the right the title takes the whole width.
    let indent = below.then(|| Span::raw(" ".repeat(lead_w)));
    wrapped(&mut out, indent, &second.0, second.1, w, None);
    out
}

/// The heading, the author's words on their own ground, and what goes on (or the answer).
fn story(r: &OrderRow, m: &Model, w: usize, below: bool) -> Rows {
    let o = &r.order;
    let mut out = heading(r, m, w, below);
    let text =
        |s: &str, w: usize| -> Vec<String> { s.lines().flat_map(|l| theme::wrap(l, w)).collect() };
    let caption = |s: &str| (Line::styled(cut(s, w), fg(DIM)), None);

    let mut said = format!("YOU WROTE · {} · #{}", clock(&o.created_at, m), o.id);
    if let Some(t) = &o.task_id {
        said.push_str(&format!(" · {t}"));
    }
    out.push((Line::raw(""), None));
    out.push(caption(&said));
    // Half a row of the ground above and below the words.
    let edge = |c: &str| (Line::styled(c.repeat(w), fg(IN_YOU_BG)), None);
    out.push(edge("▄"));
    for l in text(&o.said, w.saturating_sub(4)) {
        let l = fit(&format!("  {l}"), w);
        out.push((Line::styled(l, fg(TEXT).bg(IN_YOU_BG)), None));
    }
    out.push(edge("▀"));

    let plain = |s: &str| -> Vec<Line<'static>> {
        text(s, w)
            .into_iter()
            .map(|l| Line::styled(l, fg(TEXT)))
            .collect()
    };
    let (label, rows) = match (&o.answer, &o.now) {
        (Some(a), _) if o.state == OrderState::Ready => (
            "THE ANSWER",
            markdown::render_cached(a, w, fg(TEXT))
                .iter()
                .map(|r| Line::from(r.spans.clone()))
                .collect(),
        ),
        (_, Some(n)) => ("NOW", plain(n)),
        _ => ("NOW", vec![Line::styled(cut(&status(r), w), fg(DIM))]),
    };
    out.push(caption(label));
    out.extend(rows.into_iter().map(|l| (l, None)));
    out
}

fn plan(r: &OrderRow, w: usize) -> Rows {
    if r.total == 0 {
        return vec![];
    }
    let mut head = vec![Span::styled("PLAN  ", fg(DIM))];
    head.extend(progress(r));
    let mut out: Rows = vec![(Line::from(head), None)];
    for p in &r.order.parts {
        let (glyph, color, text) = match (p.done, r.busy.contains(&p.n)) {
            (true, _) => ("✓", DIM, DIM),
            (_, true) => ("●", AMBER, TEXT),
            _ => ("○", DIM, TEXT),
        };
        let who = match &p.task_id {
            Some(t) => t.clone(),
            None if p.done => String::new(),
            None => "not started".into(),
        };
        let who = cut(&who, w / 3);
        let title = w.saturating_sub(4 + who.width());
        out.push((
            Line::from(vec![
                Span::styled(format!("{glyph}  "), fg(color)),
                Span::styled(fit(&p.title, title), fg(text)),
                Span::styled(format!(" {who}"), fg(color)),
            ]),
            None,
        ));
    }
    out
}

/// The log's last lines, in at most `max` rows with its label.
fn log(r: &OrderRow, m: &Model, w: usize, max: usize) -> Rows {
    let mut out: Rows = vec![];
    for (at, text) in &r.order.log {
        let at = format!("{}  ", clock(at, m));
        let text = text.lines().next().unwrap_or_default();
        out.push((
            Line::from(vec![
                Span::styled(at.clone(), fg(DIM)),
                Span::styled(cut(text, w.saturating_sub(at.width())), fg(TEXT)),
            ]),
            None,
        ));
    }
    let skip = out.len().saturating_sub(max.saturating_sub(1));
    out.drain(..skip);
    if !out.is_empty() {
        out.insert(0, (Line::styled("LOG", fg(DIM)), None));
    }
    out
}

fn draw_details(
    f: &mut Frame,
    area: Rect,
    right: bool,
    r: &OrderRow,
    app: &App,
    m: &Model,
    hits: &mut Hits,
) {
    let side = if right { Borders::LEFT } else { Borders::TOP };
    let block = Block::default()
        .borders(side)
        .border_style(fg(BORDER))
        .style(St::default().bg(SIDE_BG));
    let inner = block.inner(area);
    f.render_widget(block, area);
    // Two columns at the sides, and a row on top where there are rows to spare.
    let top = u16::from(inner.height >= 16);
    let inner = Rect {
        x: inner.x + 2,
        y: inner.y + top,
        width: inner.width.saturating_sub(4),
        height: inner.height - top,
    };
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    hits.add(inner, Target::OrderBody);

    // The buttons, or what becoming a task means.
    let note = |w: usize| -> Rows {
        let mut rows = vec![vec![Span::styled(
            cut("◌ becoming a task…", w.saturating_sub(4)),
            fg(SOUS).add_modifier(Modifier::BOLD),
        )]];
        let text = "The sous finds or makes a tracker task. The order leaves the board once it \
                    has the number. u takes it back.";
        rows.extend(
            theme::wrap(text, w.saturating_sub(4))
                .into_iter()
                .map(|l| vec![Span::styled(l, fg(TEXT))]),
        );
        let mut out = vec![];
        framed(&mut out, "", rows, SOUS, PANEL_BG, w, None);
        out
    };
    let buttons: Vec<(Btn, Target)> = [
        ("✓ close", '⏎'),
        ("→ to a task, off the board", 't'),
        ("write to the sous", 'i'),
        ("open thread", 'o'),
    ]
    .into_iter()
    .map(|(label, key)| {
        let mut b = button(label, &key.to_string(), false);
        if key == '⏎' && r.order.state == OrderState::Ready {
            b.fill();
        } else {
            b.accent(key == '⏎');
        }
        (b, Target::OrderKey(key))
    })
    .collect();

    // Below and wide enough: the buttons are a column at the right, one over the other.
    let column_w = buttons.iter().map(|(b, _)| b.width()).max().unwrap_or(0) as u16;
    let column = !right && area.width >= BUTTON_COLUMN && inner.height >= 3 * buttons.len() as u16;
    let inner = if column {
        let at = Rect {
            x: inner.right() - column_w,
            width: column_w,
            ..inner
        };
        let rows: Vec<Line> = if r.order.converting {
            let rows = note(usize::from(column_w));
            rows.into_iter().map(|(l, _)| l).collect()
        } else {
            let mut rows = vec![];
            for (mut b, t) in buttons.clone() {
                b.stretch(usize::from(column_w));
                let y = at.y + rows.len() as u16;
                rows.extend(button_rows(vec![(b, t)], at.x, y, hits).map(Line::from));
            }
            rows
        };
        f.render_widget(Paragraph::new(rows), at);
        Rect {
            width: inner.width - column_w - GAP,
            ..inner
        }
    } else {
        inner
    };
    let w = usize::from(inner.width);
    let flush = Rect {
        x: inner.x - 1,
        width: inner.width + 1,
        ..inner
    };
    let under = |hits: &mut Hits, y: u16| -> Vec<Line<'static>> {
        if column {
            return vec![];
        }
        if r.order.converting {
            return note(w).into_iter().map(|(l, _)| l).collect();
        }
        buttons_left(buttons.clone(), flush, y, hits)
            .into_iter()
            .map(|mut l| {
                // `buttons_left` starts one column in; here the frames stand flush.
                l.spans.remove(0);
                l
            })
            .collect()
    };
    let under_h = under(&mut Hits::default(), 0).len() as u16;
    // Too low for the buttons and a few rows of text: the text stays, the keys work.
    let under_h = if inner.height >= under_h + 4 {
        under_h
    } else {
        0
    };
    let text = Rect {
        height: inner.height - under_h,
        ..inner
    };
    let room = usize::from(text.height);

    let half = Rect {
        width: text.width * 58 / 100,
        ..text
    };
    let beside = Rect {
        x: half.right() + GAP,
        width: text.width.saturating_sub(half.width + GAP),
        ..text
    };
    let beside_w = usize::from(beside.width);
    let mut aside = plan(r, beside_w);
    let two = !right && area.width >= TWO_COLUMNS && aside.len() + 4 <= room;
    let (main, rows) = if two {
        if !aside.is_empty() {
            aside.push((Line::raw(""), None));
        }
        let left = room - aside.len();
        aside.extend(log(r, m, beside_w, left));
        let lines: Vec<Line> = aside.into_iter().map(|(l, _)| l).collect();
        f.render_widget(Paragraph::new(lines), beside);
        (half, story(r, m, usize::from(half.width), true))
    } else {
        let mut rows = story(r, m, w, !right);
        for more in [plan(r, w), log(r, m, w, usize::MAX)] {
            if !more.is_empty() {
                rows.push((Line::raw(""), None));
                rows.extend(more);
            }
        }
        (text, rows)
    };
    let over = rows.len() > room;
    let shown = if over {
        room.saturating_sub(1).max(1)
    } else {
        room
    };
    let max = rows.len().saturating_sub(shown);
    app.order_max.set(max);
    let from = app.order_scroll().min(max);
    let mut lines: Vec<Line> = rows
        .into_iter()
        .skip(from)
        .take(shown)
        .map(|(l, _)| l)
        .collect();
    if over && room > 1 {
        let hint = if from < max {
            format!("↓ {} more rows · PgDn or the wheel", max - from)
        } else {
            "↑ PgUp or the wheel".into()
        };
        lines.push(Line::styled(cut(&hint, usize::from(main.width)), fg(DIM)));
    }
    f.render_widget(Paragraph::new(lines), main);
    if under_h > 0 {
        let at = Rect {
            y: text.bottom(),
            height: under_h,
            ..inner
        };
        f.render_widget(Paragraph::new(under(hits, at.y)), at);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    use super::super::tests::{bg_at, fg_at, lines, render, render_hits, spot, text};
    use super::*;
    use crate::ledger::Part;
    use crate::tui::app::{Act, on_mouse};
    use crate::tui::model::build_model;
    use crate::tui::orders::tests::{app, order, with};

    /// acme: 1 waits on Sam, 2 is a plan 3/7; nova: 3 has its answer. One closed today.
    fn model() -> Model {
        let mut big = order(2, "acme", OrderState::Working);
        big.task_id = Some("ACME-9".into());
        big.now = Some("the core is live".into());
        big.parts = (1..=7)
            .map(|n| Part {
                n,
                title: format!("part number {n}"),
                task_id: (n == 4).then(|| "ACME-12".into()),
                done: n <= 3,
            })
            .collect();
        let mut ready = order(3, "nova", OrderState::Ready);
        ready.answer = Some("It is **cheaper** there".into());
        let mut i = with(vec![order(1, "acme", OrderState::Waiting), big, ready]);
        let mut shut = order(4, "acme", OrderState::Ready);
        shut.closed_at = Some("2026-11-21T10:30:00+00:00".into());
        i.orders_closed = vec![shut];
        build_model(&i, true, None)
    }

    #[test]
    fn the_list_has_a_block_per_tenant_those_that_need_you_first() {
        let m = model();
        let b = render(&app(&m), &m, 160, 40);
        let t = text(&b);
        assert!(lines(&b)[1].contains("orders 3"), "{t}");
        assert_eq!(fg_at(&b, "orders 3", "3"), Some(BLUE), "{t}");
        assert!(t.contains("● all 3"), "{t}");
        let y = |needle: &str| spot(&b, needle, needle).1;
        assert!(y("● 1 needs you") < y("● 1 moving"), "{t}");
        assert!(y("Order number 2") < y("Order number 1"), "{t}");
        assert!(t.contains("▰▰▰▱▱▱ 3/7"), "{t}");
        assert!(t.contains("waiting on Sam"), "{t}");
        assert!(t.contains("closed today 1"), "{t}");
    }

    #[test]
    fn details_tell_the_words_the_answer_the_plan_and_the_log() {
        let m = model();
        let mut a = app(&m);
        let t = text(&render(&a, &m, 160, 40));
        for want in ["please do thing 3", "It is cheaper there", "written down"] {
            assert!(t.contains(want), "{want}\n{t}");
        }
        a.sel_order = Some(2);
        for (right, w) in [(false, 160), (true, 160), (true, 100)] {
            a.toggles.orders_right = right;
            let b = render(&a, &m, w, 50);
            let t = text(&b);
            for want in [
                "please do thing 2",
                "the core is live",
                "part number 7",
                "ACME-12",
            ] {
                assert!(t.contains(want), "{want} {right} {w}\n{t}");
            }
            let (x, y) = spot(&b, "YOU WROTE", "YOU WROTE");
            let list = spot(&b, "closed today", "closed today").1;
            // Under 120 columns they are below whatever the switch says.
            assert_eq!(x > 60 && y < list, right && w >= RIGHT_MIN, "{t}");
        }
    }

    /// Canvas `Orders`, details below: the words, the plan, then the buttons as a column.
    #[test]
    fn details_below_stand_in_three_columns() {
        let m = model();
        let mut a = app(&m);
        a.sel_order = Some(2);
        let (b, h) = render_hits(&a, &m, 160, 50);
        let t = text(&b);
        let words = spot(&b, "YOU WROTE", "YOU WROTE");
        let plan = spot(&b, "PLAN", "PLAN");
        let log = spot(&b, "LOG", "LOG");
        assert!(words.0 < plan.0 && plan.0 == log.0 && plan.1 < log.1, "{t}");
        // One over the other, each as wide as the column.
        let keys = [
            "✓ close ⏎",
            "off the board t",
            "write to the sous i",
            "open thread o",
        ];
        let at: Vec<(u16, u16)> = keys.iter().map(|k| spot(&b, k, k)).collect();
        assert!(at.windows(2).all(|p| p[1].1 == p[0].1 + 3), "{at:?}\n{t}");
        assert!(at.iter().all(|p| p.0 > plan.0 + 20), "{at:?}\n{t}");
        assert_eq!(h.at(156, at[3].1), Some(&Target::OrderKey('o')), "{t}");
        // The title first, its state after it; the words on their own ground.
        let title = lines(&b)
            .into_iter()
            .rfind(|l| l.contains("Order number 2"))
            .unwrap();
        assert!(title.find("number 2") < title.find("●"), "{title}");
        assert_eq!(bg_at(&b, "please do thing 2", "please"), Some(IN_YOU_BG));
        assert_eq!(bg_at(&b, "YOU WROTE", "YOU"), Some(SIDE_BG));
        // Too low for the column: the buttons go under the text or away, nothing overlaps.
        let t = text(&render(&a, &m, 160, 24));
        assert!(t.contains("YOU WROTE"), "{t}");
    }

    #[test]
    fn the_switches_are_framed_on_the_strips_own_rows() {
        let m = model();
        let a = app(&m);
        let (b, h) = render_hits(&a, &m, 160, 40);
        let ls = lines(&b);
        let (x, y) = spot(&b, "│ list  cards │", "│ list");
        assert_eq!(y, spot(&b, "● all 3", "all").1, "on the tabs' row");
        assert!(ls[y as usize].contains("│ list  cards │ │ details right  below │"));
        assert!(
            ls[y as usize - 1].contains("╭─────────────╮ ╭"),
            "{}",
            text(&b)
        );
        assert!(
            ls[y as usize + 1].contains("╰─────────────╯"),
            "{}",
            text(&b)
        );
        assert_eq!(h.at(x + 9, y - 1), Some(&Target::OrdersCards(true)));
        assert_eq!(bg_at(&b, "│ list  cards │", "list"), Some(SELECTED_BG));
        // No room beside the tabs: the keys still work.
        assert!(!text(&render(&a, &m, 70, 40)).contains("│ list"));
    }

    #[test]
    fn cards_stand_in_columns() {
        let m = model();
        let mut a = app(&m);
        a.toggles.orders_cards = true;
        let t = text(&render(&a, &m, 160, 50));
        for want in [
            "needs you 1",
            "moving 1",
            "waiting on others 1",
            "closed today 1",
        ] {
            assert!(t.contains(want), "{want}\n{t}");
        }
        a.toggles.orders_right = true;
        let t = text(&render(&a, &m, 160, 50));
        assert!(!t.contains("closed today"), "{t}");
        assert!(t.contains("waiting on others 1"), "{t}");
    }

    fn click(a: &mut App, m: &Model, needle: &str) -> Option<Act> {
        let (b, h) = render_hits(a, m, 160, 50);
        let (column, row) = spot(&b, needle, needle);
        let ev = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        on_mouse(a, m, &h, ev, Instant::now())
    }

    #[test]
    fn clicks_pick_switch_and_act() {
        let m = model();
        let mut a = app(&m);
        assert_eq!(click(&mut a, &m, "Order number 1"), None);
        assert_eq!(a.sel_order, Some(1));
        assert_eq!(click(&mut a, &m, "✓ close ⏎"), Some(Act::OrderClose(1)));
        assert_eq!(click(&mut a, &m, "→ to a task"), Some(Act::OrderToTask(1)));
        click(&mut a, &m, " cards ");
        assert!(a.toggles.orders_cards);
        click(&mut a, &m, "details right");
        assert!(a.toggles.orders_right);
        click(&mut a, &m, "NOV 1");
        assert_eq!(a.toggles.orders_pick.as_deref(), Some("nova"));
        assert_eq!(a.sel_order, Some(3));
        assert!(!text(&render(&a, &m, 160, 50)).contains("Order number 1"));
    }

    #[test]
    fn an_order_becoming_a_task_says_so_in_place_of_the_buttons() {
        let mut o = order(1, "acme", OrderState::New);
        o.converting = true;
        let m = build_model(&with(vec![o]), true, None);
        let t = text(&render(&app(&m), &m, 160, 40));
        assert!(t.contains("◌ becoming a task…"), "{t}");
        assert!(!t.contains("✓ close"), "{t}");
    }

    #[test]
    fn a_long_list_scrolls_after_the_selection() {
        let o = (1..=40).map(|i| order(i, "acme", OrderState::New));
        let m = build_model(&with(o.collect()), true, None);
        let mut a = app(&m);
        for cards in [false, true] {
            a.toggles.orders_cards = cards;
            for id in [1, 20, 40, 3] {
                a.sel_order = Some(id);
                let (b, h) = render_hits(&a, &m, 140, 40);
                let title = format!("Order number {id} ");
                let (x, y) = spot(&b, &title, &title);
                assert_eq!(h.at(x, y), Some(&Target::OrderRow(id)), "{}", text(&b));
                assert!(text(&b).contains("more"), "{}", text(&b));
            }
        }
    }

    #[test]
    fn a_long_answer_scrolls() {
        let mut o = order(1, "acme", OrderState::Ready);
        let body: Vec<String> = (1..=90).map(|n| format!("- line {n} of it")).collect();
        o.answer = Some(body.join("\n"));
        let m = build_model(&with(vec![o]), true, None);
        let mut a = app(&m);
        let t = text(&render(&a, &m, 140, 40));
        assert!(
            t.contains("line 1 of it") && !t.contains("line 90 of it"),
            "{t}"
        );
        a.scroll_order(false, 500);
        let t = text(&render(&a, &m, 140, 40));
        assert!(t.contains("line 90 of it") && t.contains("✓ close"), "{t}");
    }

    /// Writes `target/orders-*.svg`: the tab to look at beside the canvas.
    #[test]
    #[ignore = "writes target/orders-*.svg to look at"]
    fn orders_shots() {
        let m = model();
        let mut a = app(&m);
        let root = env!("CARGO_MANIFEST_DIR");
        for (name, right, sel) in [("below", false, 2), ("ready", false, 3), ("right", true, 2)] {
            a.toggles.orders_right = right;
            a.sel_order = Some(sel);
            let svg = super::super::shots::svg(&render(&a, &m, 170, 44));
            std::fs::write(format!("{root}/target/orders-{name}.svg"), svg).unwrap();
        }
    }

    #[test]
    fn every_size_draws() {
        let mut long = order(1, "acme", OrderState::Ready);
        long.title = "Очень длинное название заказа про картинки 猫 ".repeat(6);
        long.said = "слово ".repeat(200);
        long.answer = Some(format!("# Ответ\n\n{}", "| а | б |\n".repeat(5)));
        let mut plan = order(2, "gone", OrderState::Waiting);
        plan.parts = (1..=30)
            .map(|n| Part {
                n,
                title: "часть ".repeat(20),
                task_id: Some("ACME-1000000000000000000000".into()),
                done: false,
            })
            .collect();
        let empty = build_model(&with(vec![]), true, None);
        let full = build_model(&with(vec![long, plan]), true, None);
        for m in [&empty, &full] {
            for (cards, right) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut a = app(m);
                a.toggles.orders_cards = cards;
                a.toggles.orders_right = right;
                for sel in [Some(1), Some(2)] {
                    a.sel_order = sel;
                    a.sync(m);
                    for w in [20, 27, 40, 79, 100, 120, 200] {
                        for h in [6, 9, 14, 24, 60] {
                            render(&a, m, w, h);
                        }
                    }
                }
            }
        }
        assert!(text(&render(&app(&empty), &empty, 120, 30)).contains("no open orders"));
    }
}
