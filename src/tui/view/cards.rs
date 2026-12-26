//! The brigade as cards (canvas `Cards`, `CardsB`, `CardsC`). "All levels": one card per
//! tenant with its cooks and commis nested inside; "one level": a breadcrumb and one card
//! per child of the drilled node.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

use super::table::{status_span, title_of};
use crate::tui::app::{App, Hits, Levels, Style, Target, shown_tree, visible};
use chrono::{DateTime, Local, Utc};
use unicode_width::UnicodeWidthStr;

use crate::tui::model::{Checks, Disp, Model, Node, NodeKey, NodeRole};
use crate::tui::theme::{
    self, DIM, GREEN, QUESTION_BG, RED, SELECTED_BG, SOUS, TEXT, fit, pair, wrap,
};

/// Minimum card width; the grid fits as many as the terminal allows.
pub const CARD_W: u16 = 36;

fn fg(c: Color) -> St {
    St::default().fg(c)
}

fn state_color(n: &Node) -> Color {
    if n.needs_below > 0 {
        return RED;
    }
    match n.role {
        NodeRole::Tenant | NodeRole::Kitchen => DIM,
        // An idle card stays quiet: only its glyph is in Herdr's idle green.
        _ if n.disp == Disp::Idle => DIM,
        _ => theme::glyph(n.disp).1,
    }
}

fn glyph(n: &Node) -> (&'static str, Color) {
    match n.role {
        NodeRole::Tenant | NodeRole::Kitchen => ("○", DIM),
        NodeRole::Inspector => ("◆", theme::INSPECTOR),
        _ => theme::glyph(n.disp),
    }
}

/// Cooks or commis below (the inspector placeholder does not count).
fn has_kids(n: &Node) -> bool {
    n.children.iter().any(|c| c.role != NodeRole::Inspector)
}

/// Style A: `$own / $tree   tok own / tree` on one line.
fn money_line(n: &Node, w: usize) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            fit(
                &pair(&theme::money(n.cost_own), &theme::money(n.cost_tree)),
                w / 2 + 2,
            ),
            fg(TEXT),
        ),
        Span::styled(
            format!(
                "tok {}",
                pair(&theme::tokens(n.tok_own), &theme::tokens(n.tok_tree))
            ),
            fg(DIM),
        ),
    ])
}

/// The status at the right of a card's title (canvas `Cards`: `● 1 waiting`, else the state).
fn status_text(n: &Node) -> (String, Color) {
    if n.needs_below > 0 {
        return (format!("● {} waiting", n.needs_below), RED);
    }
    match n.role {
        NodeRole::Tenant => ("not started".into(), DIM),
        NodeRole::Inspector | NodeRole::Kitchen => (String::new(), DIM),
        _ => {
            let (g, c) = theme::glyph(n.disp);
            (format!("{g} {}", theme::disp_text(n.disp)), c)
        }
    }
}

/// Under the title: the tenant's `about` line, then the task (cream id, dim title) or the
/// tenant's autonomy and counts.
fn subtitle(n: &Node, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    if let Some(a) = &n.about {
        out.push(Line::styled(fit(a, w), fg(DIM)));
    }
    let title = title_of(n);
    match &n.task_id {
        Some(t) => out.push(Line::from(vec![
            Span::styled(format!("{t} "), fg(SOUS)),
            Span::styled(fit(&title, w.saturating_sub(t.width() + 1)), fg(DIM)),
        ])),
        None if !title.is_empty() => out.push(Line::styled(fit(&title, w), fg(DIM))),
        None => {}
    }
    out
}

/// Style B: `$ own $3.10   $ tree $30.75`, then the tokens; a leaf has no tree (`—`).
fn money_grid(n: &Node, w: usize) -> Vec<Line<'static>> {
    let leaf = !has_kids(n);
    let tree = |v: String| if leaf { "—".to_string() } else { v };
    let half = w / 2;
    let cell = |label: &str, v: String, c: Color| -> Vec<Span<'static>> {
        let c = if v == "—" { DIM } else { c };
        vec![
            Span::styled(format!("{label} "), fg(DIM)),
            Span::styled(v, fg(c)),
        ]
    };
    let row = |a: Vec<Span<'static>>, b: Vec<Span<'static>>| {
        let used: usize = a.iter().map(|s| s.content.width()).sum();
        let mut spans = a;
        spans.push(Span::raw(" ".repeat(half.saturating_sub(used).max(1))));
        spans.extend(b);
        Line::from(spans)
    };
    vec![
        row(
            cell("$ own", theme::money(n.cost_own), GREEN),
            cell("$ tree", tree(theme::money(n.cost_tree)), GREEN),
        ),
        row(
            cell("tok own", theme::tokens(n.tok_own), TEXT),
            cell("tok tree", tree(theme::tokens(n.tok_tree)), TEXT),
        ),
    ]
}

/// Style C: `$3.10 / $30.75 · — / 4.3M · ◆2 ▲0 ✕2 · 1h 12m · retro …` on one line.
fn inline(n: &Node, w: usize) -> Line<'static> {
    let cost = pair(&theme::money(n.cost_own), &theme::money(n.cost_tree));
    let mut rest = format!(
        " · {}",
        pair(&theme::tokens(n.tok_own), &theme::tokens(n.tok_tree))
    );
    if let Some(c) = &n.checks {
        let [p, wn, f, _] = c.counts;
        rest.push_str(&format!(" · ◆{p} ▲{wn} ✕{f}"));
    }
    if n.role == NodeRole::Cook {
        rest.push_str(&format!(" · {}", n.age));
        if let Some(r) = &n.retro {
            rest.push_str(&format!(" · retro {r}"));
        }
    }
    let cw = cost.width();
    Line::from(vec![
        Span::styled(fit(&cost, cw.min(w)), fg(GREEN)),
        Span::styled(fit(&rest, w.saturating_sub(cw)), fg(DIM)),
    ])
}

/// The budget (sous, tenant) or context (cook) bar across the card: `budget ▓▓░░ 49% of $120`.
fn bar_line(n: &Node, w: usize) -> Option<Line<'static>> {
    let (label, ratio, color, txt) = match n.role {
        NodeRole::Cook => {
            let ctx = n.ctx_k?;
            let w = n.ctx_window_k;
            (
                "ctx",
                theme::ctx_ratio(ctx, w),
                theme::ctx_color(ctx, w),
                format!("{ctx}k / {}k", theme::ctx_scale_k(w)),
            )
        }
        NodeRole::Sous | NodeRole::Tenant | NodeRole::Chef | NodeRole::Kitchen => {
            let (spent, cap) = n.budget?;
            let Some(s) = spent else {
                return Some(Line::styled(format!("budget — of ${cap:.0}"), fg(DIM)));
            };
            let r = if cap > 0.0 { s / cap } else { 0.0 };
            (
                "budget",
                r,
                theme::budget_color(r),
                format!("{:.0}% of ${cap:.0}", r * 100.0),
            )
        }
        _ => return None,
    };
    let bw = w.saturating_sub(label.len() + txt.width() + 2).clamp(4, 40);
    Some(Line::from(vec![
        Span::styled(format!("{label} "), fg(DIM)),
        Span::styled(theme::bar(ratio, bw), fg(color)),
        Span::styled(format!(" {txt}"), fg(DIM)),
    ]))
}

/// `14:00` today, else `11-24`.
fn clock(t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (t, n) = (t.with_timezone(&Local), now.with_timezone(&Local));
    if t.date_naive() == n.date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%m-%d").to_string()
    }
}

/// Style B: `◆ 14  ▲ 1  ✕ 0  next 14:00`; a count is colored only when it is not zero.
fn check_chips(c: &Checks, now: DateTime<Utc>) -> Line<'static> {
    let [p, wn, f, u] = c.counts;
    let lit = |n: u32, color: Color| fg(if n > 0 { color } else { DIM });
    let mut spans = vec![
        Span::styled(format!("◆ {p}"), fg(GREEN)),
        Span::raw("  "),
        Span::styled(format!("▲ {wn}"), lit(wn, theme::AMBER)),
        Span::raw("  "),
        Span::styled(format!("✕ {f}"), lit(f, RED)),
    ];
    if u > 0 {
        spans.extend([
            Span::raw("  "),
            Span::styled(format!("? {u}"), fg(theme::AMBER)),
        ]);
    }
    if let Some(t) = c.next {
        spans.push(Span::styled(format!("  next {}", clock(t, now)), fg(DIM)));
    }
    Line::from(spans)
}

/// The agent's question in a red-tinted box, wrapped to at most three rows.
fn question_box(q: &str, w: usize) -> Vec<Line<'static>> {
    let inner = w.saturating_sub(2).max(1);
    let mut rows = wrap(&format!("? {q}"), inner);
    if rows.len() > 3 {
        rows.truncate(3);
        rows[2] = fit(&format!("{}…", rows[2]), inner);
    }
    let bg = St::default().bg(QUESTION_BG);
    rows.into_iter()
        .enumerate()
        .map(|(i, r)| {
            let r = fit(&r, inner);
            let mut spans = vec![Span::styled(" ", bg)];
            match r.strip_prefix("? ").filter(|_| i == 0) {
                Some(rest) => spans.extend([
                    Span::styled("? ", bg.fg(RED)),
                    Span::styled(rest.to_string(), bg.fg(TEXT)),
                ]),
                None => spans.push(Span::styled(r, bg.fg(TEXT))),
            }
            spans.push(Span::styled(" ", bg));
            Line::from(spans)
        })
        .collect()
}

/// A cook card's `subtasks ▰▰▰▰▱▱ 7/12` line (canvas `Cards`), or `steps …` when its
/// progress comes from its steps.
fn subtasks_line(n: &Node, m: &Model) -> Option<Line<'static>> {
    let label = if m.subtasks_of(n).is_some_and(|l| !l.items.is_empty()) {
        "subtasks "
    } else {
        "steps "
    };
    let mut spans = vec![Span::styled(label, fg(DIM))];
    spans.extend(super::table::progress_spans(n, m)?);
    Some(Line::from(spans))
}

/// The lines inside one card (without the nested children).
fn body(n: &Node, style: Style, w: usize, m: &Model) -> Vec<Line<'static>> {
    let now = m.now;
    if style == Style::A {
        let task_title = match &n.task_id {
            Some(t) => format!("{t} · {}", title_of(n)),
            None => title_of(n),
        };
        let mut out = vec![Line::styled(fit(&task_title, w), fg(TEXT))];
        out.extend(subtasks_line(n, m));
        out.extend([Line::from(status_span(n, w)), money_line(n, w)]);
        return out;
    }
    let mut out = subtitle(n, w);
    out.extend(subtasks_line(n, m));
    if n.role == NodeRole::Inspector {
        // The checks placeholder: its title is the counts; no money, no bar.
        return out;
    }
    if style == Style::B {
        out.extend(money_grid(n, w));
    } else {
        out.push(inline(n, w));
    }
    out.extend(bar_line(n, w));
    if let Some(c) = n.checks.as_ref().filter(|_| style == Style::B) {
        out.push(check_chips(c, now));
    }
    if let Some(q) = &n.question {
        out.extend(question_box(q, w));
    }
    if style == Style::B && n.role == NodeRole::Cook {
        let foot = [
            Some(n.age.clone()),
            n.retro.as_ref().map(|r| format!("retro {r}")),
        ];
        out.push(Line::styled(
            foot.into_iter().flatten().collect::<Vec<_>>().join(" · "),
            fg(DIM),
        ));
    }
    out
}

/// `s` as is when it fits in `w` columns, else cut with `…`.
fn cut(s: &str, w: usize) -> String {
    if s.width() <= w {
        s.to_string()
    } else {
        fit(s, w)
    }
}

/// Children nested in a card: cooks and their commis, one line each, with guides (canvas
/// `Cards`): `├ ● seo HRB-705 ▰▰▰▰▱▱ 7/12 $18.40`, each with the key of the node it shows.
/// The name and task give way first; the bar goes when even they do not fit.
fn nested(n: &Node, sel: Option<&NodeKey>, w: usize, m: &Model) -> Vec<(Line<'static>, NodeKey)> {
    fn walk(
        n: &Node,
        prefix: &str,
        sel: Option<&NodeKey>,
        w: usize,
        m: &Model,
        out: &mut Vec<(Line<'static>, NodeKey)>,
    ) {
        let kids: Vec<&Node> = n
            .children
            .iter()
            .filter(|c| c.role != NodeRole::Inspector)
            .collect();
        for (i, c) in kids.iter().enumerate() {
            let last = i + 1 == kids.len();
            let (g, gc) = glyph(c);
            let head = format!("{prefix}{}", if last { "└ " } else { "├ " });
            let rc = fg(theme::role_color(c.role));
            // A name that leads with the task number says it already; an older one gets the id.
            let id = c.task_id.as_deref().filter(|_| !c.name.contains(' '));
            let text = [Some(c.name.as_str()), id]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let money = format!(" {}", theme::money(c.cost_tree));
            let room = w.saturating_sub(head.width() + 2);
            let mut bar = super::table::progress_spans(c, m).unwrap_or_default();
            let bar_w = |b: &[Span]| -> usize {
                b.iter().map(|s| s.content.width()).sum::<usize>() + usize::from(!b.is_empty())
            };
            if room < bar_w(&bar) + money.width() + 8 {
                bar.clear();
            }
            let text_w = room.saturating_sub(bar_w(&bar) + money.width());
            let mut spans = vec![
                Span::styled(head, fg(theme::GUIDE)),
                Span::styled(format!("{g} "), fg(gc)),
                Span::styled(cut(&text, text_w), rc),
            ];
            if !bar.is_empty() {
                spans.push(Span::raw(" "));
                spans.extend(bar);
            }
            spans.push(Span::styled(money, rc));
            if sel == Some(&c.key) {
                for s in &mut spans {
                    s.style = s.style.bg(SELECTED_BG);
                }
            }
            out.push((Line::from(spans), c.key.clone()));
            let next = format!("{prefix}{}", if last { "  " } else { "│ " });
            walk(c, &next, sel, w, m, out);
        }
    }
    let mut out = vec![];
    walk(n, "", sel, w, m, &mut out);
    out
}

fn card(f: &mut Frame, area: Rect, n: &Node, app: &App, m: &Model, nest: bool, hits: &mut Hits) {
    let style = app.toggles.style;
    let border = match style {
        Style::A | Style::B => theme::role_color(n.role),
        Style::C => state_color(n),
    };
    let (g, gc) = glyph(n);
    let selected = app.sel_brigade.as_ref() == Some(&n.key);
    let mut title = vec![Span::raw(" "), Span::styled(format!("{g} "), fg(gc))];
    let chip = match n.role {
        NodeRole::Sous | NodeRole::Tenant => {
            theme::chip(n.tenant.as_ref().and_then(|t| m.badges.get(t)))
        }
        _ => vec![],
    };
    let rc = theme::role_color(n.role);
    let tag = theme::role_tag(n.role);
    match style {
        // One sous per tenant: a tenant card's title is its chip alone.
        _ if !chip.is_empty() => title.extend(chip),
        Style::A => title.extend([
            Span::styled(n.name.clone(), fg(TEXT).add_modifier(Modifier::BOLD)),
            Span::styled(format!(" · {tag} "), fg(rc)),
        ]),
        // As in the canvas: the name cream for a sous, the role a tag (filled in B).
        Style::B | Style::C => {
            let name = if matches!(n.role, NodeRole::Sous | NodeRole::Tenant | NodeRole::Chef) {
                SOUS
            } else {
                TEXT
            };
            title.push(Span::styled(
                format!("{} ", n.name),
                fg(name).add_modifier(Modifier::BOLD),
            ));
            title.push(if style == Style::B {
                Span::styled(
                    format!(" {tag} "),
                    fg(theme::BG).bg(rc).add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(format!("{tag} "), fg(rc))
            });
        }
    }
    // The selected card gets a thick cream frame: easy to find at a glance in any style.
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(if selected {
            BorderType::Thick
        } else {
            BorderType::Plain
        })
        .border_style(if selected {
            fg(theme::SOUS).add_modifier(Modifier::BOLD)
        } else {
            fg(border)
        })
        .title(Line::from(title));
    if style != Style::A {
        let (txt, c) = status_text(n);
        if !txt.is_empty() {
            block = block.title_top(Line::styled(format!(" {txt} "), fg(c)).right_aligned());
        }
    }
    let waiting = n.disp == Disp::Waiting || n.needs_below > 0;
    if selected {
        block = block.style(St::default().bg(SELECTED_BG));
    } else if style == Style::C && waiting {
        block = block.style(St::default().bg(QUESTION_BG));
    }
    let inner = block.inner(area);
    let w = inner.width as usize;
    let mut lines = body(n, style, w, m);
    hits.add(area, Target::Row(n.key.clone()));
    if nest {
        for (line, key) in nested(n, app.sel_brigade.as_ref(), w, m) {
            let y = inner.y + lines.len() as u16;
            if y < inner.bottom() {
                hits.add(
                    Rect {
                        x: inner.x,
                        y,
                        width: inner.width,
                        height: 1,
                    },
                    Target::Row(key),
                );
            }
            lines.push(line);
        }
    } else {
        let kids = n
            .children
            .iter()
            .filter(|c| c.role != NodeRole::Inspector)
            .count();
        if kids > 0 {
            lines.push(Line::styled(format!("{kids} below · ⏎ open"), fg(DIM)));
        }
    }
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
}

fn card_height(n: &Node, app: &App, m: &Model, nest: bool, w: usize) -> u16 {
    let mut h = body(n, app.toggles.style, w, m).len();
    if nest {
        h += nested(n, None, w, m).len();
    } else if n.children.iter().any(|c| c.role != NodeRole::Inspector) {
        h += 1;
    }
    h as u16 + 2
}

fn find<'a>(n: &'a Node, key: &NodeKey) -> Option<&'a Node> {
    if &n.key == key {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, key))
}

pub fn draw(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let Some(tree) = shown_tree(app, m) else {
        f.render_widget(
            Paragraph::new(Line::styled(" nothing matches the filter", fg(DIM))),
            area,
        );
        return;
    };
    let [top, grid] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
    let (cards, nest): (Vec<Node>, bool) = match app.toggles.levels {
        Levels::All | Levels::Tenants => {
            // The chef (the tree's root) is this line, not a card: selectable with ↑ from the
            // top row or a click, lit like a selected table row.
            let (g, gc) = glyph(&tree);
            let on = app.sel_brigade.as_ref() == Some(&tree.key);
            let mut spans = vec![
                Span::styled(if on { "▌" } else { " " }, fg(theme::SOUS)),
                Span::styled(format!("{g} "), fg(gc)),
                Span::styled(
                    format!("{} · {}  ", tree.name, theme::role_tag(tree.role)),
                    fg(theme::CHEF).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{}  ", theme::money(tree.cost_tree)), fg(TEXT)),
                Span::styled(format!("tok {}  ", theme::tokens(tree.tok_tree)), fg(DIM)),
                status_span(&tree, 14),
            ];
            if on {
                for s in &mut spans {
                    s.style = s.style.bg(SELECTED_BG);
                }
            }
            hits.add(top, crate::tui::app::Target::Row(tree.key.clone()));
            f.render_widget(Paragraph::new(Line::from(spans)), top);
            (tree.children.clone(), true)
        }
        Levels::One => {
            let mut crumbs = vec![tree.name.clone()];
            crumbs.extend(
                app.drill
                    .iter()
                    .filter_map(|k| find(&tree, k))
                    .map(|n| n.name.clone()),
            );
            let line = Line::from(vec![
                Span::styled(
                    format!(" {}", crumbs.join(" › ")),
                    fg(theme::SOUS).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    if app.drill.is_empty() {
                        ""
                    } else {
                        "   esc up"
                    },
                    fg(DIM),
                ),
            ]);
            f.render_widget(Paragraph::new(line), top);
            let rows = visible(app, m);
            let kids = rows
                .iter()
                .filter_map(|r| find(&tree, &r.node.key))
                .cloned()
                .collect();
            (kids, false)
        }
    };
    let cols = (grid.width / CARD_W).max(1) as usize;
    app.grid_cols.set(cols);
    let card_w = grid.width / cols as u16;
    let sel_idx = cards
        .iter()
        .position(|c| {
            app.sel_brigade
                .as_ref()
                .is_some_and(|k| find(c, k).is_some())
        })
        .unwrap_or(0);
    let rows: Vec<&[Node]> = cards.chunks(cols).collect();
    let heights: Vec<u16> = rows
        .iter()
        .map(|chunk| {
            chunk
                .iter()
                .map(|c| card_height(c, app, m, nest, card_w.saturating_sub(2) as usize))
                .max()
                .unwrap_or(3)
        })
        .collect();
    // The fewest rows to skip from the top to bring `row`'s bottom on screen: when everything
    // fits, nothing is hidden.
    let least = |row: usize| {
        let mut skip = 0;
        while skip < row
            && heights[skip..=row].iter().map(|&h| h as u32).sum::<u32>() > grid.height as u32
        {
            skip += 1;
        }
        skip
    };
    let sel_row = sel_idx / cols;
    let max = rows.len().checked_sub(1).map_or(0, least);
    let mut skip = app.brigade_top.get().min(max);
    if app.brigade_follows() {
        skip = skip.clamp(least(sel_row), sel_row);
    }
    app.brigade_top.set(skip);
    app.brigade_max.set(max);
    let mut y = grid.y;
    for (chunk, &h) in rows.iter().zip(&heights).skip(skip) {
        if y >= grid.bottom() {
            break;
        }
        let h = h.min(grid.bottom() - y);
        for (i, c) in chunk.iter().enumerate() {
            let r = Rect {
                x: grid.x + i as u16 * card_w,
                y,
                width: card_w,
                height: h,
            };
            card(f, r, c, app, m, nest, hits);
        }
        y += h;
    }
}
