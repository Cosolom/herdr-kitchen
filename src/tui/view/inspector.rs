//! Inspector tab (canvas `Inspector`): tenants with check counts on the left, the selected
//! tenant's jobs (checks expanded under a job with several) in the middle, the selected
//! row's detail on the right (below the table under 100 columns).

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::inspector::envelope::Verdict;
use crate::tui::app::{App, Hits, Target};
use crate::tui::inspector::{self as iv, InspRow};
use crate::tui::model::Model;
use crate::tui::theme::{
    self, AMBER, BORDER, DIM, GREEN, HOLD_BG, HOLD_BORDER, RED, SELECTED_BG, SIDE_BG, SOUS, TEXT,
    fit,
};

/// Below this width the detail moves under the table and tenants become one line.
pub const NARROW: u16 = 100;

fn fg(c: Color) -> St {
    St::default().fg(c)
}

fn verdict_color(v: Option<Verdict>) -> Color {
    match v {
        Some(Verdict::Pass) => GREEN,
        Some(Verdict::Warn | Verdict::Unknown) => AMBER,
        Some(Verdict::Fail) => RED,
        _ => DIM,
    }
}

fn verdict_text(v: Option<Verdict>) -> String {
    v.map_or("—".into(), |v| format!("{} {}", v.glyph(), v.as_str()))
}

/// `7·0·1·0` (✓ ▲ ✕ ?, as the list header says), `—` for a tenant without checks.
fn counts(t: &iv::InspTenant) -> String {
    let c = t.counts;
    if t.worst.is_none() {
        "—".into()
    } else {
        format!("{}·{}·{}·{}", c[0], c[1], c[2], c[3])
    }
}

/// The cream bar a selected tenant or row gets on the left (the canvas's left border).
fn bar(on: bool) -> Span<'static> {
    if on {
        Span::styled("▌", fg(SOUS))
    } else {
        Span::raw(" ")
    }
}

fn width(spans: &[Span]) -> usize {
    spans
        .iter()
        .map(|s| unicode_width::UnicodeWidthStr::width(s.content.as_ref()))
        .sum()
}

fn select(spans: &mut [Span<'static>]) {
    for s in spans.iter_mut().filter(|s| s.style.bg.is_none()) {
        s.style = s.style.bg(SELECTED_BG);
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let tenants = iv::tenants(m);
    if tenants.is_empty() {
        f.render_widget(Paragraph::new(Line::styled(" no tenants", fg(DIM))), area);
        return;
    }
    let rows = app.insp_rows(m);
    let area = match m.insp.holds.all() {
        Some(at) => {
            let [banner, rest] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
            draw_all_held(f, banner, m, at, hits);
            rest
        }
        None => area,
    };
    if app.toggles.insp_tree {
        // The tree of all tenants: no sidebar, no strip (spec 2026-12-04-kitchen-inspector-tree).
        if area.width < NARROW {
            let [table, detail] =
                Layout::vertical([Constraint::Percentage(50), Constraint::Min(4)]).areas(area);
            draw_table(f, table, app, m, &rows, hits);
            draw_detail(f, detail, app, m, &rows, hits);
        } else {
            let side = (area.width * 32 / 100).max(34);
            let [table, detail] =
                Layout::horizontal([Constraint::Min(30), Constraint::Length(side)]).areas(area);
            draw_table(f, table, app, m, &rows, hits);
            draw_detail(f, detail, app, m, &rows, hits);
        }
    } else if area.width < NARROW {
        let [strip, table, detail] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Percentage(50),
            Constraint::Min(4),
        ])
        .areas(area);
        draw_strip(f, strip, app, m, &tenants, hits);
        draw_table(f, table, app, m, &rows, hits);
        draw_detail(f, detail, app, m, &rows, hits);
    } else {
        let side = (area.width * 32 / 100).max(34);
        let [left, table, detail] = Layout::horizontal([
            Constraint::Length(28),
            Constraint::Min(30),
            Constraint::Length(side),
        ])
        .areas(area);
        draw_tenants(f, left, app, m, &tenants, hits);
        draw_table(f, table, app, m, &rows, hits);
        draw_detail(f, detail, app, m, &rows, hits);
    }
}

/// A button's inside, ` label key ` (the label is the second span), and whether it resumes.
#[derive(Clone)]
pub(super) struct Btn {
    inner: Vec<Span<'static>>,
    held: bool,
    filled: bool,
}

impl Btn {
    /// Fill it cream inside a cream frame: the main action (canvas `Pass`, `Send to cook`). The
    /// frame's own cells stay unfilled: a filled cell is a square, the rounded corner is lost.
    pub(super) fn fill(&mut self) {
        self.filled = true;
        for s in &mut self.inner {
            s.style = St::default()
                .fg(theme::BG)
                .bg(SOUS)
                .add_modifier(Modifier::BOLD);
        }
    }

    /// The key in cream, and the label bold for the main action (canvas `Orders`).
    pub(super) fn accent(&mut self, bold: bool) {
        let n = self.inner.len();
        if bold {
            for s in &mut self.inner {
                s.style = s.style.add_modifier(Modifier::BOLD);
            }
        } else if n > 3 {
            self.inner[n - 2].style = self.inner[n - 2].style.fg(SOUS);
        }
    }

    /// As wide as `w` with the frame, its label in the middle: a button in a column.
    pub(super) fn stretch(&mut self, w: usize) {
        let more = w.saturating_sub(self.width());
        let n = self.inner.len();
        self.inner[0].content = " ".repeat(1 + more / 2).into();
        self.inner[n - 1].content = " ".repeat(1 + more - more / 2).into();
    }

    /// Its width with the frame.
    pub(super) fn width(&self) -> usize {
        width(&self.inner) + 2
    }
}

/// A clickable button in a rounded frame three rows tall, like the top bar's segments (canvas
/// `Inspector`, 2026-12-05): ` label key ` between `│`s; amber on the hold color when it
/// resumes.
pub(super) fn button(label: &str, key: &str, held: bool) -> Btn {
    let st = if held {
        St::default().bg(HOLD_BG)
    } else {
        St::default()
    };
    let mut inner = vec![
        Span::styled(" ", st),
        Span::styled(label.to_string(), st.fg(if held { AMBER } else { TEXT })),
    ];
    if !key.is_empty() {
        inner.push(Span::styled(format!(" {key}"), st.fg(DIM)));
    }
    inner.push(Span::styled(" ", st));
    Btn {
        inner,
        held,
        filled: false,
    }
}

/// The three rows (top frame, labels, bottom frame) of `buttons` placed one space apart from
/// column `x` of the screen, the top row at `y`; each button is a hit target all three rows tall.
pub(super) fn button_rows(
    buttons: Vec<(Btn, Target)>,
    x: u16,
    y: u16,
    hits: &mut Hits,
) -> [Vec<Span<'static>>; 3] {
    let mut rows: [Vec<Span<'static>>; 3] = Default::default();
    let mut x = x;
    for (i, (b, target)) in buttons.into_iter().enumerate() {
        if i > 0 {
            for r in &mut rows {
                r.push(Span::raw(" "));
            }
            x += 1;
        }
        let w = b.width();
        let line = if b.filled {
            fg(SOUS)
        } else {
            fg(if b.held { HOLD_BORDER } else { BORDER })
        };
        hits.add(
            Rect {
                x,
                y,
                width: w as u16,
                height: 3,
            },
            target,
        );
        rows[0].push(Span::styled(format!("╭{}╮", "─".repeat(w - 2)), line));
        rows[1].push(Span::styled("│", line));
        rows[1].extend(b.inner);
        rows[1].push(Span::styled("│", line));
        rows[2].push(Span::styled(format!("╰{}╯", "─".repeat(w - 2)), line));
        x += w as u16;
    }
    rows
}

/// The buttons' width, one space apart.
fn buttons_width(buttons: &[(Btn, Target)]) -> usize {
    buttons
        .iter()
        .map(|(b, _)| b.width() + 1)
        .sum::<usize>()
        .saturating_sub(1)
}

/// Three lines: `left`, cut to fit, on the middle one, and `buttons` flush right (one column
/// spare) with their frames; `y` is the top line's row in `area`.
fn with_buttons(
    mut left: Vec<Span<'static>>,
    buttons: Vec<(Btn, Target)>,
    area: Rect,
    y: u16,
    hits: &mut Hits,
) -> Vec<Line<'static>> {
    let bw = buttons_width(&buttons) + 1;
    let room = (area.width as usize).saturating_sub(bw);
    // Cut the left part to `room`.
    let mut used = 0;
    let mut kept = Vec::new();
    for s in left.drain(..) {
        let w = width(std::slice::from_ref(&s));
        if used + w <= room {
            used += w;
            kept.push(s);
        } else {
            let rest = room.saturating_sub(used);
            if rest > 0 {
                kept.push(Span::styled(fit(&s.content, rest), s.style));
                used = room;
            }
            break;
        }
    }
    kept.push(Span::raw(" ".repeat(room.saturating_sub(used))));
    let pad = Span::raw(" ".repeat(room));
    let [top, mid, bottom] = button_rows(buttons, area.x + room as u16, y, hits);
    let mut out = [vec![pad.clone()], kept, vec![pad]];
    for (o, r) in out.iter_mut().zip([top, mid, bottom]) {
        o.extend(r);
    }
    out.into_iter().map(Line::from).collect()
}

/// Three lines of `buttons` from the left of `area` (after one space); `y` is the top row.
pub(super) fn buttons_left(
    buttons: Vec<(Btn, Target)>,
    area: Rect,
    y: u16,
    hits: &mut Hits,
) -> Vec<Line<'static>> {
    // Buttons that do not fit the width wrap to another three-row line (a check row has four).
    let room = (area.width as usize).saturating_sub(2);
    let mut groups: Vec<Vec<(Btn, Target)>> = vec![Vec::new()];
    for b in buttons {
        let cur = groups.last_mut().expect("one group");
        let w = buttons_width(cur) + usize::from(!cur.is_empty()) + b.0.width();
        if !cur.is_empty() && w > room {
            groups.push(vec![b]);
        } else {
            cur.push(b);
        }
    }
    let mut out = Vec::new();
    for (i, g) in groups.into_iter().enumerate() {
        let rows = button_rows(g, area.x + 1, y + 3 * i as u16, hits);
        out.extend(
            rows.into_iter()
                .map(|r| Line::from(std::iter::once(Span::raw(" ")).chain(r).collect::<Vec<_>>())),
        );
    }
    out
}

/// All checks paused: one amber line above the inspector with its resume button, kept one row
/// tall (` ▶ resume all ` on the line's own fill, no frame).
fn draw_all_held(
    f: &mut Frame,
    area: Rect,
    m: &Model,
    at: chrono::DateTime<chrono::Utc>,
    hits: &mut Hits,
) {
    let label = " ▶ resume all ";
    let lw = width(&[Span::raw(label)]);
    let room = (area.width as usize).saturating_sub(lw + 1);
    let left = format!(
        " ‖ all checks paused at {} · no script runs, no reaction fires · cooks at work finish",
        iv::clock(at, m.now)
    );
    hits.add(
        Rect {
            x: area.x + room as u16,
            y: area.y,
            width: lw as u16,
            height: 1,
        },
        Target::InspPauseAll,
    );
    let line = Line::from(vec![
        Span::styled(fit(&left, room), fg(AMBER).add_modifier(Modifier::BOLD)),
        Span::styled(label, fg(AMBER)),
    ]);
    f.render_widget(Paragraph::new(line).style(St::default().bg(HOLD_BG)), area);
}

/// The canvas tenant row: verdict glyph, chip, name (`id_w` wide), compact counts.
fn tenant_spans(m: &Model, t: &iv::InspTenant, id_w: usize) -> Vec<Span<'static>> {
    let mut spans = if t.held {
        vec![Span::styled("‖ ", fg(AMBER))]
    } else {
        // No checks is nothing wrong: a green ✓ beside `—` (canvas).
        let v = t.worst.unwrap_or(Verdict::Pass);
        vec![Span::styled(
            format!("{} ", v.glyph()),
            fg(verdict_color(Some(v))),
        )]
    };
    spans.extend(theme::chip(m.badges.get(&t.id)));
    spans.push(Span::styled(fit(&t.id, id_w), fg(SOUS)));
    spans.push(Span::styled(counts(t), fg(DIM)));
    if t.error.is_some() {
        spans.push(Span::styled(" !", fg(RED).add_modifier(Modifier::BOLD)));
    }
    spans
}

fn draw_tenants(
    f: &mut Frame,
    area: Rect,
    app: &App,
    m: &Model,
    tenants: &[iv::InspTenant],
    hits: &mut Hits,
) {
    // The bar and one cell of padding on the left, one cell before the border (canvas).
    let mut lines = vec![Line::styled("  TENANT · ✓ ▲ ✕ ?", fg(DIM))];
    let inner = area.width.saturating_sub(2) as usize;
    // A blank line after the header and between tenants (the canvas's 34px rows) when they
    // all fit that way; else one tenant per line.
    let step: u16 = if 2 * tenants.len() < area.height as usize {
        2
    } else {
        1
    };
    for (i, t) in tenants.iter().enumerate() {
        let y = area.y + step + step * i as u16;
        if y >= area.y + area.height {
            break;
        }
        // The blank line above a row clicks it too.
        hits.add(
            Rect {
                x: area.x,
                y: y + 1 - step,
                width: area.width,
                height: step,
            },
            Target::InspTenant(t.id.clone()),
        );
        if step == 2 {
            lines.push(Line::raw(""));
        }
        let on = app.sel_insp_tenant.as_ref() == Some(&t.id);
        // The name takes the room the bar, glyph, chip and counts leave.
        let rest = width(&tenant_spans(m, t, 0)) + 2;
        let mut spans = vec![bar(on), Span::raw(" ")];
        spans.extend(tenant_spans(m, t, inner.saturating_sub(rest).max(4)));
        spans.push(Span::raw(" "));
        if on {
            select(&mut spans);
        }
        lines.push(Line::from(spans));
    }
    let block = Block::default()
        .borders(Borders::RIGHT)
        .border_style(fg(BORDER))
        .style(St::default().bg(SIDE_BG));
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_strip(
    f: &mut Frame,
    area: Rect,
    app: &App,
    m: &Model,
    tenants: &[iv::InspTenant],
    hits: &mut Hits,
) {
    let mut spans: Vec<Span<'static>> = vec![Span::raw(" ")];
    for t in tenants {
        let x = width(&spans) as u16;
        let mut part = tenant_spans(m, t, t.id.chars().count() + 1);
        part.push(Span::raw("  "));
        let w = width(&part) as u16;
        hits.add(
            Rect {
                x: area.x + x,
                y: area.y,
                width: w,
                height: 1,
            },
            Target::InspTenant(t.id.clone()),
        );
        if app.sel_insp_tenant.as_ref() == Some(&t.id) {
            select(&mut part);
        }
        spans.extend(part);
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

const W: [usize; 6] = [9, 12, 5, 7, 11, 17];

/// The name column: the longest name plus 2, between 12 and 40 (and what the area leaves).
const NAME_MAX: usize = 40;

/// A job or check row's name; `indent` puts it under its tenant in the tree.
fn row_name(rows: &[InspRow], i: usize, indent: &str) -> String {
    let r = &rows[i];
    if iv::is_child(rows, i) {
        format!(
            "{indent}  {} {}",
            if r.last { "└─" } else { "├─" },
            r.check.as_deref().unwrap_or_default()
        )
    } else {
        let caret = match r.fold {
            Some(f) if f.open => '▾',
            Some(_) => '▸',
            None => ' ',
        };
        format!("{indent}{}{caret} {}", r.mark, r.job)
    }
}

/// The tree's indent of a job or check row (none beside one tenant).
fn indent(app: &App) -> &'static str {
    if app.toggles.insp_tree { "  " } else { "" }
}

/// A tenant's row in the tree, its name column cut to `w`: caret, chip, name, then what it
/// holds when folded and its file error. The name is cut before the `K bad` is.
fn head_name(m: &Model, r: &InspRow, h: &iv::Head, w: usize) -> Vec<Span<'static>> {
    let (lead, mut tail) = head_parts(m, r, h, false);
    let mut least = 4;
    if width(&lead) + least + width(&tail) > w {
        // Too tight for the whole count: only what is bad, and the name gives way to it.
        tail = head_parts(m, r, h, true).1;
        least = 2;
    }
    let room = w.saturating_sub(width(&lead) + width(&tail));
    let name = r.tenant.clone();
    let name_w = width(&[Span::raw(name.clone())]);
    let mut spans = lead;
    spans.push(Span::styled(
        fit(&name, room.max(least).min(name_w)),
        fg(SOUS).add_modifier(Modifier::BOLD),
    ));
    spans.extend(tail);
    // Pad, or cut what still does not fit.
    let used = width(&spans);
    if used < w {
        spans.push(Span::raw(" ".repeat(w - used)));
    } else if used > w {
        let mut out = Vec::new();
        let mut left = w;
        for s in spans {
            let sw = width(std::slice::from_ref(&s));
            if sw <= left {
                left -= sw;
                out.push(s);
            } else {
                if left > 0 {
                    out.push(Span::styled(fit(&s.content, left), s.style));
                }
                break;
            }
        }
        spans = out;
    }
    spans
}

/// A tenant row's spans before its name (caret, chip) and after it (folded, file error);
/// `short`: a folded tenant says only `K bad` (or nothing when nothing is bad).
fn head_parts(
    m: &Model,
    r: &InspRow,
    h: &iv::Head,
    short: bool,
) -> (Vec<Span<'static>>, Vec<Span<'static>>) {
    let caret = if h.jobs == 0 {
        ' '
    } else if h.open {
        '▾'
    } else {
        '▸'
    };
    let mut lead = vec![Span::styled(format!(" {caret} "), fg(DIM))];
    lead.extend(theme::chip(m.badges.get(&r.tenant)));
    let mut tail = Vec::new();
    if h.jobs == 0 {
        tail.push(Span::styled("  no checks", fg(DIM)));
    } else if !h.open && short {
        if h.bad > 0 {
            tail.push(Span::styled(format!("  {} bad", h.bad), fg(RED)));
        }
    } else if !h.open {
        let what = if h.checks == 0 {
            "no results yet".to_string()
        } else {
            format!("{} check{}", h.checks, plural(h.checks))
        };
        let bad = if h.bad > 0 {
            format!(" · {} bad", h.bad)
        } else {
            String::new()
        };
        let text = format!("  {} job{} · {what}{bad}", h.jobs, plural(h.jobs));
        tail.push(Span::styled(text, fg(if h.bad > 0 { RED } else { DIM })));
    }
    if h.error.is_some() {
        tail.push(Span::styled("  file error", fg(RED)));
    }
    (lead, tail)
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// What the summary line and the top bar's `all` / `problems` count, from the rows: the
/// verdicts (pass, warn, fail, unknown; an acked bad check in none of them), the checks paused
/// by themselves and the acked ones, and the bad (file errors too). In the tree over every
/// tenant, else the selected one; `None` beside no tenant.
pub(super) fn tally(app: &App, m: &Model) -> Option<Tally> {
    let tenants: Vec<&String> = if app.toggles.insp_tree {
        m.insp_tenants.iter().collect()
    } else {
        vec![app.sel_insp_tenant.as_ref()?]
    };
    let mut out = Tally::default();
    for t in tenants {
        let Some(h) = iv::head(m, t).head else {
            continue;
        };
        for (k, n) in h.counts.iter().enumerate() {
            out.counts[k] += n;
        }
        out.acked += h.acked;
        out.bad += h.bad as u32;
        out.paused += iv::rows(m, t)
            .iter()
            .filter(|r| r.held == Some(iv::HeldBy::Check))
            .count();
    }
    Some(out)
}

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Tally {
    pub counts: [u32; 4],
    pub paused: usize,
    pub acked: u32,
    pub bad: u32,
}

/// The lines above the table: the tenant's (or all tenants') line with its buttons, then the
/// summary line.
fn header(
    app: &App,
    m: &Model,
    rows: &[InspRow],
    area: Rect,
    hits: &mut Hits,
) -> Vec<Line<'static>> {
    let mut spans = vec![Span::raw(" ")];
    let mut buttons = vec![];
    let tl = if app.toggles.insp_tree {
        let heads: Vec<iv::Head> = m
            .insp_tenants
            .iter()
            .filter_map(|t| iv::head(m, t).head)
            .collect();
        let (n, jobs, checks) = (
            heads.len(),
            heads.iter().map(|h| h.jobs).sum::<usize>(),
            heads.iter().map(|h| h.checks).sum::<usize>(),
        );
        spans.push(Span::styled(
            "all tenants  ",
            fg(SOUS).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(
                "{n} tenant{} · {jobs} job{} · {checks} check{}",
                plural(n),
                plural(jobs),
                plural(checks)
            ),
            fg(DIM),
        ));
        // The tenant's pause: only while its row has the focus.
        if let Some(r) = rows.get(app.sel_insp_row).filter(|r| r.head.is_some()) {
            let held = m.insp.holds.tenant(&r.tenant);
            if let Some(at) = held {
                spans.push(Span::styled(
                    format!("  ‖ {} paused at {}", r.tenant, iv::clock(at, m.now)),
                    fg(AMBER),
                ));
            }
            let label = if held.is_some() {
                format!("▶ resume {}", r.tenant)
            } else {
                format!("‖ pause {}", r.tenant)
            };
            buttons.push((button(&label, "P", held.is_some()), Target::InspKey('P')));
        }
        tally(app, m).unwrap_or_default()
    } else {
        let Some(t) = &app.sel_insp_tenant else {
            return Vec::new();
        };
        spans.extend(theme::chip(m.badges.get(t)));
        spans.push(Span::styled(
            format!("{t}  "),
            fg(SOUS).add_modifier(Modifier::BOLD),
        ));
        let held = m.insp.holds.tenant(t);
        if let Some(at) = held {
            spans.push(Span::styled(
                format!("‖ paused at {}  ", iv::clock(at, m.now)),
                fg(AMBER),
            ));
        }
        spans.push(Span::styled(iv::tenant_line(m, t), fg(DIM)));
        let label = if held.is_some() {
            format!("▶ resume {t}")
        } else {
            format!("‖ pause {t}")
        };
        buttons.push((button(&label, "P", held.is_some()), Target::InspKey('P')));
        tally(app, m).unwrap_or_default()
    };
    if m.insp.holds.all().is_none() {
        buttons.push((button("‖ pause all", "", false), Target::InspPauseAll));
    }
    let mut lines = Vec::new();
    // On the tenant line (its middle row) when both fit, else on their own rows under it (as
    // many as they take: a button past the table's edge would take clicks meant for the detail).
    if width(&spans) + buttons_width(&buttons) < area.width as usize {
        lines.extend(with_buttons(spans, buttons, area, area.y, hits));
    } else {
        lines.push(Line::from(spans));
        let mut row: Vec<(Btn, Target)> = Vec::new();
        let mut used = 0;
        for b in buttons {
            let w = b.0.width() + 1;
            if !row.is_empty() && used + w > area.width as usize {
                let y = area.y + lines.len() as u16;
                lines.extend(with_buttons(
                    vec![],
                    std::mem::take(&mut row),
                    area,
                    y,
                    hits,
                ));
                used = 0;
            }
            used += w;
            row.push(b);
        }
        // The summary goes on the last buttons' middle row when its counts fit beside them.
        let room = (area.width as usize).saturating_sub(buttons_width(&row) + 1);
        let beside = summary(
            tl,
            Rect {
                width: room.saturating_sub(1) as u16,
                ..area
            },
        );
        let y = area.y + lines.len() as u16;
        if width(&beside.spans) < room {
            lines.extend(with_buttons(beside.spans, row, area, y, hits));
            return lines;
        }
        lines.extend(with_buttons(vec![], row, area, y, hits));
    }
    lines.push(summary(tl, area));
    lines
}

/// After a folded job's name: `  9 checks`, `  3 checks · 1 bad` (red).
fn folded(r: &InspRow) -> Option<Span<'static>> {
    let f = r.fold.filter(|f| !f.open)?;
    let bad = if f.bad > 0 {
        format!(" · {} bad", f.bad)
    } else {
        String::new()
    };
    Some(Span::styled(
        format!("  {} checks{bad}", f.checks),
        fg(if f.bad > 0 { RED } else { DIM }),
    ))
}

/// An acked check's cells in the bar: a dim red after the failures.
const ACKED: Color = Color::Rgb(0x7a, 0x4f, 0x55);

/// The bar's widest and narrowest (narrower: no bar) in cells.
const BAR: usize = 40;
const BAR_MIN: usize = 8;

/// The tenant's verdicts as `w` cells of `█`: FAIL, WARN, UNKNOWN, acked, then PASS; a verdict
/// with any check gets at least one cell, PASS the rest. `counts` is (pass, warn, fail, unknown).
fn verdict_bar(counts: [u32; 4], acked: u32, w: usize) -> Vec<Span<'static>> {
    let total: u32 = counts.iter().sum::<u32>() + acked;
    let cell = |n: u32| {
        if n == 0 {
            0
        } else {
            ((n as f64 / total as f64 * w as f64).round() as usize).max(1)
        }
    };
    let (fail, warn, unk, ack) = (
        cell(counts[2]),
        cell(counts[1]),
        cell(counts[3]),
        cell(acked),
    );
    let pass = w.saturating_sub(fail + warn + unk + ack);
    [
        (fail, RED),
        (warn, AMBER),
        (unk, DIM),
        (ack, ACKED),
        (pass, GREEN),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, c)| Span::styled("█".repeat(n), fg(c)))
    .collect()
}

/// The summary line (canvas `Inspector`, 2026-12-04) over a tally: the bar and the counts (the
/// `all` / `problems` switch is in the top bar); acked checks count apart, dim.
fn summary(tl: Tally, area: Rect) -> Line<'static> {
    let (c, paused) = (tl.counts, tl.paused);
    let total: u32 = c.iter().sum::<u32>() + tl.acked;
    let count = |glyph: &str, n: u32, label: &str, color: Color| {
        vec![
            Span::styled(format!("{glyph} {n} "), fg(if n > 0 { color } else { DIM })),
            Span::styled(format!("{label}  "), fg(DIM)),
        ]
    };
    let mut counts = count("✕", c[2], "fail", RED);
    counts.extend(count("▲", c[1], "warn", AMBER));
    if c[3] > 0 {
        counts.extend(count("?", c[3], "unknown", AMBER));
    }
    counts.extend(count("✓", c[0], "pass", GREEN));
    if tl.acked > 0 {
        counts.extend(count("✕", tl.acked, "acked", DIM));
    }
    if paused > 0 {
        counts.extend(count("‖", paused as u32, "paused", AMBER));
    }
    // The bar takes what the counts leave, up to `BAR`.
    let room = (area.width as usize).saturating_sub(1 + width(&counts) + 2);
    let mut left = vec![Span::raw(" ")];
    if total > 0 && room >= BAR_MIN {
        left.extend(verdict_bar(c, tl.acked, room.min(BAR)));
        left.push(Span::raw("  "));
    }
    left.extend(counts);
    Line::from(left)
}

fn stage_color(s: iv::EscStage) -> Color {
    match s {
        iv::EscStage::OnPass | iv::EscStage::SousAsks => RED,
        iv::EscStage::ToSous => AMBER,
        iv::EscStage::InWork | iv::EscStage::Verify => theme::COOK,
        iv::EscStage::Acked => DIM,
    }
}

fn draw_table(f: &mut Frame, area: Rect, app: &App, m: &Model, rows: &[InspRow], hits: &mut Hits) {
    let ind = indent(app);
    let name_width = |i: usize| match &rows[i].head {
        Some(h) => {
            let (lead, tail) = head_parts(m, &rows[i], h, false);
            width(&lead) + width(&[Span::raw(rows[i].tenant.clone())]) + width(&tail)
        }
        None => {
            width(&[Span::raw(row_name(rows, i, ind))])
                + folded(&rows[i]).map_or(0, |s| width(&[s]))
        }
    };
    let longest = (0..rows.len()).map(name_width).max().unwrap_or(0);
    let want = (longest + 2).clamp(12, NAME_MAX);
    // Too tight for every column: drop SCHEDULE, KIND, LAST, NEXT in that order, never STATUS
    // or STREAK · REACTION (the escalation's stage).
    let mut cols = W;
    let least = (longest + 1).clamp(12, NAME_MAX);
    for drop in [1, 0, 2, 3] {
        if least + cols.iter().sum::<usize>() < area.width as usize {
            break;
        }
        cols[drop] = 0;
    }
    let name_w = want.min(
        (area.width as usize)
            .saturating_sub(cols.iter().sum::<usize>() + 1)
            .max(12),
    );
    let head = [
        ("JOB / CHECK", name_w),
        ("KIND", cols[0]),
        ("SCHEDULE", cols[1]),
        ("LAST", cols[2]),
        ("NEXT", cols[3]),
        ("STATUS", cols[4]),
        ("STREAK · REACTION", cols[5]),
    ];
    let mut lines = header(app, m, rows, area, hits);
    let top = lines.len() as u16 + 1;
    lines.push(Line::styled(
        format!(
            " {}",
            head.iter().map(|(s, w)| fit(s, *w)).collect::<String>()
        ),
        fg(DIM),
    ));
    let height = area.height.saturating_sub(top) as usize;
    let skip = app.sel_insp_row.saturating_sub(height.saturating_sub(1));
    for (i, r) in rows.iter().enumerate().skip(skip).take(height) {
        let y = area.y + top + (i - skip) as u16;
        let key = iv::key_of(rows, i);
        let on = i == app.sel_insp_row;
        hits.add(
            Rect {
                x: area.x,
                y,
                width: area.width,
                height: 1,
            },
            Target::InspRow(key.clone()),
        );
        if let Some(h) = &r.head {
            // A tenant's row: the bar and its caret fold it.
            if h.jobs > 0 {
                hits.add(
                    Rect {
                        x: area.x,
                        y,
                        width: 3,
                        height: 1,
                    },
                    Target::InspFold(key),
                );
            }
            lines.push(head_line(m, r, h, name_w, cols, on));
            continue;
        }
        if r.fold.is_some() {
            // The bar, the mark and the caret (after the tree's indent): a click there folds or
            // opens the job.
            hits.add(
                Rect {
                    x: area.x + ind.len() as u16,
                    y,
                    width: 3,
                    height: 1,
                },
                Target::InspFold(key),
            );
        }
        let child = iv::is_child(rows, i);
        let name = row_name(rows, i, ind);
        let text = if r.accepted { DIM } else { TEXT };
        let status = if r.accepted {
            "accepted".to_string()
        } else {
            verdict_text(r.verdict)
        };
        let what = r
            .stage
            .map(|s| s.word().to_string())
            .or_else(|| r.reaction.clone());
        let streak = if r.streak > 0 || r.stage.is_some() {
            format!(
                "{}{}",
                r.streak,
                what.map(|x| format!(" · {x}")).unwrap_or_default()
            )
        } else {
            String::new()
        };
        let mut streak_color = r
            .stage
            .map_or(if r.streak > 0 { RED } else { DIM }, stage_color);
        // An acked incident keeps its verdict, dimmed: paging stopped, nobody needs to look.
        let mut status_color = if r.accepted || iv::acked(r) {
            DIM
        } else {
            verdict_color(r.verdict)
        };
        let (mut status, mut streak) = (status, streak);
        // A pause shows instead of the verdict (canvas `Inspector`, prop `pause`): a held check
        // still has a verdict, silent; under a held job, tenant or all, it is the last one.
        match (r.held, child) {
            (Some(iv::HeldBy::Check), _) => {
                streak = format!("{} · silent", r.verdict.map_or("—", |v| v.as_str()));
                (status, status_color, streak_color) = ("‖ paused".into(), AMBER, DIM);
            }
            (Some(_), true) => (status_color, streak_color) = (DIM, DIM),
            (Some(h), false) => {
                streak = match h {
                    iv::HeldBy::Tenant => format!("{} paused", r.tenant),
                    iv::HeldBy::All => "all paused".into(),
                    _ => streak,
                };
                (status, status_color, streak_color) = ("‖ paused".into(), AMBER, DIM);
            }
            (None, _) => {
                // A WARN being triaged says who decides; an ok says who found it fine.
                if let Some((word, c)) = r.triage.as_ref().and_then(iv::triage_word) {
                    (streak, streak_color) = (word, log_color(c));
                }
            }
        }
        // A run waiting for a cook the gates refused: red on the job's row (canvas `Inspector`,
        // prop `warn = cook not hired`).
        if r.held.is_none() && r.not_hired.is_some() && !child {
            (streak, streak_color) = ("◌ cook not hired".to_string(), RED);
        } else if r.held.is_none() && r.mark == '●' && !child {
            // A run in progress (canvas `Inspector`, prop `run = started`, 2026-12-07): the last
            // verdict waits in the reaction column, dimmed into the run's color, until it ends.
            let was = r
                .verdict
                .filter(|v| matches!(v, Verdict::Fail | Verdict::Warn | Verdict::Unknown));
            status = "● running".into();
            streak = was.map_or("in work".into(), |v| {
                format!("in work · {} {}", v.glyph(), v.as_str().to_lowercase())
            });
            (status_color, streak_color) = (theme::WORKING, theme::WORKING);
        }
        let (kind, sched, last, next) = if child {
            (String::new(), String::new(), String::new(), String::new())
        } else {
            (
                r.kind.clone(),
                r.schedule.clone(),
                r.last_run.clone(),
                r.request.map_or(r.next.clone(), |q| q.next().into()),
            )
        };
        let next_color = if r.request.is_some() && !child {
            SOUS
        } else {
            DIM
        };
        let name_style = if child || r.accepted {
            fg(text)
        } else {
            fg(SOUS).add_modifier(Modifier::BOLD)
        };
        // A folded job's count goes after its name, inside the name column; a long name is cut
        // before the count is (it says how many are bad).
        let (name_span, count) = match folded(r) {
            Some(c) => {
                let cw = width(std::slice::from_ref(&c));
                let nw = width(&[Span::raw(name.clone())]);
                if nw + cw <= name_w {
                    (
                        Span::styled(name.clone(), name_style),
                        Some(Span::styled(fit(&c.content, name_w - nw), c.style)),
                    )
                } else if name_w >= cw + 6 {
                    (Span::styled(fit(&name, name_w - cw), name_style), Some(c))
                } else if let Some(s) = r
                    .fold
                    .filter(|f| f.bad > 0)
                    .map(|f| format!("  {} bad", f.bad))
                {
                    // Too tight for the whole count: only what is bad.
                    let sw = s.chars().count();
                    (
                        Span::styled(fit(&name, name_w.saturating_sub(sw).max(2)), name_style),
                        Some(Span::styled(s, fg(RED))),
                    )
                } else {
                    (Span::styled(fit(&name, name_w), name_style), None)
                }
            }
            None => (Span::styled(fit(&name, name_w), name_style), None),
        };
        let mut spans = vec![bar(on), name_span];
        spans.extend(count);
        spans.extend([
            Span::styled(fit(&kind, cols[0]), fg(DIM)),
            Span::styled(fit(&sched, cols[1]), fg(DIM)),
            Span::styled(fit(&last, cols[2]), fg(DIM)),
            Span::styled(fit(&next, cols[3]), fg(next_color)),
            Span::styled(fit(&status, cols[4]), fg(status_color)),
            Span::styled(fit(&streak, cols[5]), fg(streak_color)),
        ]);
        if on {
            select(&mut spans);
        }
        lines.push(Line::from(spans));
    }
    if rows.is_empty() && app.toggles.insp_tree && app.toggles.insp_problems {
        let pass: u32 = m
            .insp_tenants
            .iter()
            .filter_map(|t| iv::head(m, t).head)
            .map(|h| h.counts[0])
            .sum();
        lines.push(Line::from(vec![
            Span::styled(
                format!(" ✓ nothing to look at in any tenant · {pass} checks pass · "),
                fg(GREEN),
            ),
            Span::styled("f shows all", fg(DIM)),
        ]));
    } else if rows.is_empty() && app.toggles.insp_tree {
        lines.push(Line::styled(" no tenants", fg(DIM)));
    } else if rows.is_empty() && app.toggles.insp_problems {
        let t = app.sel_insp_tenant.as_deref().unwrap_or_default();
        let pass = m.insp.counts(t)[0];
        lines.push(Line::from(vec![
            Span::styled(
                format!(" ✓ nothing to look at in {t} · {pass} checks pass · "),
                fg(GREEN),
            ),
            Span::styled("f shows all", fg(DIM)),
        ]));
    } else if rows.is_empty() {
        lines.push(Line::styled(
            " no jobs: write .kitchen/checks.toml in the tenant root",
            fg(DIM),
        ));
    }
    f.render_widget(Paragraph::new(lines), area);
}

/// A tenant's row in the tree: its name column, then STATUS its worst verdict (or its pause)
/// and REACTION its bad counts (or what pauses it); the job columns stay empty.
fn head_line(
    m: &Model,
    r: &InspRow,
    h: &iv::Head,
    name_w: usize,
    cols: [usize; 6],
    on: bool,
) -> Line<'static> {
    let (status, status_color, react, react_color) = match r.held {
        Some(iv::HeldBy::All) => ("‖ paused".to_string(), AMBER, "all paused".to_string(), DIM),
        Some(_) => (
            "‖ paused".to_string(),
            AMBER,
            "tenant paused".to_string(),
            DIM,
        ),
        None => {
            let status = if h.checks == 0 {
                "—".to_string()
            } else {
                verdict_text(h.worst)
            };
            let c = h.counts;
            let bads: Vec<String> = [(c[2], "fail"), (c[3], "unknown"), (c[1], "warn")]
                .into_iter()
                .filter(|(n, _)| *n > 0)
                .map(|(n, w)| format!("{n} {w}"))
                .collect();
            let rc = if c[2] > 0 { RED } else { AMBER };
            (
                status,
                if h.checks == 0 {
                    DIM
                } else {
                    verdict_color(h.worst)
                },
                bads.join(" · "),
                rc,
            )
        }
    };
    let mut spans = vec![bar(on)];
    spans.extend(head_name(m, r, h, name_w));
    spans.push(Span::raw(" ".repeat(cols[..4].iter().sum())));
    spans.push(Span::styled(fit(&status, cols[4]), fg(status_color)));
    spans.push(Span::styled(fit(&react, cols[5]), fg(react_color)));
    if on {
        select(&mut spans);
    }
    Line::from(spans)
}

/// The selected row's buttons: a job `[↻ run now r] [→ sous s] [‖ pause job p]`, a check
/// under its job `[↻ run job r] [→ sous s] [‖ pause check p] [ack a]` (a check has no run of
/// its own); `→ sous` only while it can hand something; the resume forms when held at that
/// level; `[◌ requested r]` in cream while a run waits for the bus.
fn detail_buttons(r: &InspRow, child: bool) -> Vec<(Btn, Target)> {
    let run = |label: &str| -> (Btn, Target) {
        let b = match r.request {
            Some(_) => {
                let mut b = button("◌ requested", "r", false);
                b.inner[1].style = fg(SOUS);
                b
            }
            None => button(label, "r", false),
        };
        (b, Target::InspKey('r'))
    };
    let run_label = if child { "↻ run job" } else { "↻ run now" };
    if r.triage.as_ref().is_some_and(|t| t.waiting()) && r.held.is_none() {
        // A WARN waiting for its decision: ok / fail first (canvas `Inspector`, prop `warn`). A
        // job's only check is the job's row: there `p` pauses the job.
        let pause = if child {
            "‖ pause check"
        } else {
            "‖ pause job"
        };
        return vec![
            (button("✓ ok", "o", false), Target::InspKey('o')),
            (button("✕ fail", "x", false), Target::InspKey('x')),
            run(run_label),
            (button(pause, "p", false), Target::InspKey('p')),
        ];
    }
    let mut out = vec![run(run_label)];
    if r.handable {
        out.push((button("→ sous", "s", false), Target::InspKey('s')));
    }
    if child {
        let held = r.held == Some(iv::HeldBy::Check);
        let label = if held {
            "▶ resume check"
        } else {
            "‖ pause check"
        };
        out.push((button(label, "p", held), Target::InspKey('p')));
        out.push((button("ack", "a", false), Target::InspKey('a')));
    } else {
        let label = if r.paused {
            "▶ resume job"
        } else {
            "‖ pause job"
        };
        out.push((button(label, "p", r.paused), Target::InspKey('p')));
    }
    out
}

fn draw_detail(f: &mut Frame, area: Rect, app: &App, m: &Model, rows: &[InspRow], hits: &mut Hits) {
    let w = area.width.saturating_sub(3) as usize;
    let block = Block::default()
        .borders(Borders::LEFT | Borders::TOP)
        .border_style(fg(BORDER));
    let Some(r) = rows.get(app.sel_insp_row) else {
        f.render_widget(
            Paragraph::new(Line::styled(" select a job", fg(DIM))).block(block),
            area,
        );
        return;
    };
    if r.head.is_some() {
        draw_tenant_detail(f, area, m, r, block, hits);
        return;
    }
    let child = iv::is_child(rows, app.sel_insp_row);
    let d = iv::detail(m, r, child, app.toggles.insp_tree);
    let (glyph, glyph_color) = if r.held.is_some() {
        ("‖", AMBER)
    } else {
        (
            d.verdict.map_or("·", |v| v.glyph()),
            verdict_color(d.verdict),
        )
    };
    let mut lines = vec![Line::from(vec![
        Span::styled(format!(" {glyph} "), fg(glyph_color)),
        Span::styled(d.title.clone(), fg(SOUS).add_modifier(Modifier::BOLD)),
        Span::styled(format!("  {}", d.kind_line), fg(DIM)),
    ])];
    for l in wrap(&d.sub, w, 2) {
        lines.push(Line::styled(format!(" {l}"), fg(DIM)));
    }
    if let Some(run) = &d.running {
        for l in wrap(run, w, 2) {
            lines.push(Line::styled(format!(" {l}"), fg(theme::WORKING)));
        }
    }
    // Inside the block: one column of border on the left, one row on top.
    let inner = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    };
    let y = area.y + 1 + lines.len() as u16;
    lines.extend(buttons_left(detail_buttons(r, child), inner, y, hits));
    if let Some(e) = &d.error {
        lines.push(Line::styled(fit(&format!(" job file: {e}"), w), fg(RED)));
    }
    for l in wrap(&d.message, w, 4) {
        lines.push(Line::styled(format!(" {l}"), fg(TEXT)));
    }
    if let Some(t) = &d.triage {
        section(&mut lines, "TRIAGE");
        for l in wrap(&t.note, w, 3) {
            lines.push(Line::styled(format!(" {l}"), fg(AMBER)));
        }
        for (at, text, c) in &t.steps {
            for (i, l) in wrap(text, w.saturating_sub(7), 3).into_iter().enumerate() {
                let lead = if i == 0 {
                    fit(&format!(" {at}"), 7)
                } else {
                    " ".repeat(7)
                };
                lines.push(Line::from(vec![
                    Span::styled(lead, fg(DIM)),
                    Span::styled(l, fg(log_color(*c))),
                ]));
            }
        }
    }
    section(&mut lines, "LAST RUNS");
    let mut strip = strip_spans(&d.strip, w);
    if d.running.is_some()
        && let Some(last) = strip.last_mut()
    {
        // The run in progress: its own cell, in the working color, until it has a verdict.
        *last = Span::styled("█", fg(theme::WORKING));
    }
    lines.push(Line::from(strip));
    if !d.ladder.is_empty() {
        section(&mut lines, "REACTION LADDER");
        for s in &d.ladder {
            let mark = if s.now {
                ("◀ now", SOUS)
            } else if s.acked {
                ("acked", DIM)
            } else if s.fired {
                ("fired", DIM)
            } else {
                ("", DIM)
            };
            let mut spans = vec![
                Span::styled(fit(&format!(" {}", s.when), 15), fg(DIM)),
                Span::styled(
                    fit(&s.reaction, w.saturating_sub(22).max(12)),
                    fg(reaction_color(&s.reaction)),
                ),
                Span::styled(mark.0, fg(mark.1)),
            ];
            if s.now {
                for sp in &mut spans {
                    sp.style = sp.style.bg(SELECTED_BG);
                }
            }
            lines.push(Line::from(spans));
        }
    }
    if let Some((id, steps)) = &d.escalation {
        let title = id.map_or("WITH THE SOUS".to_string(), |id| {
            format!("ESCALATION #{id}")
        });
        section(&mut lines, &title);
        for s in steps {
            let color = if s.open {
                RED
            } else if s.text.starts_with("sous:") {
                TEXT
            } else {
                DIM
            };
            let at =
                s.at.with_timezone(&chrono::Local)
                    .format("%H:%M")
                    .to_string();
            for (i, l) in wrap(&s.text, w.saturating_sub(7), 4)
                .into_iter()
                .enumerate()
            {
                let lead = if i == 0 {
                    format!(" {at} ")
                } else {
                    " ".repeat(7)
                };
                lines.push(Line::from(vec![
                    Span::styled(lead, fg(DIM)),
                    Span::styled(l, fg(color)),
                ]));
            }
        }
    }
    // What follows the log: kept on screen, the log gets the room left.
    let mut tail: Vec<Line> = Vec::new();
    if !d.linked.is_empty() {
        tail.push(Line::styled(" LINKED", fg(DIM)));
        for (rf, text, open) in &d.linked {
            let dot = if *open { RED } else { theme::COOK };
            tail.push(Line::from(vec![
                Span::styled(" ● ", fg(dot)),
                Span::styled(format!("{rf}  "), fg(DIM)),
                Span::styled(
                    fit(text, w.saturating_sub(rf.chars().count() + 5)),
                    fg(TEXT),
                ),
            ]));
        }
    }
    if let Some(p) = &d.run_path {
        tail.push(Line::styled(fit(&format!(" ⏎ {p}"), w), fg(DIM)));
    }
    let room =
        |lines: &Vec<Line>| (area.height as usize).saturating_sub(lines.len() + tail.len() + 2);
    let thread = app.thread.as_ref().filter(|t| Some(t.agent) == d.cook);
    match (d.cook, thread) {
        (Some(c), Some(t)) => {
            section(&mut lines, &format!("COOK #{c} · THREAD"));
            let skip = t.rows.len().saturating_sub(room(&lines));
            for row in t.rows.iter().skip(skip) {
                let lead = match row.turn {
                    crate::thread::Turn::In => format!("› {}: ", row.who.as_deref().unwrap_or("")),
                    crate::thread::Turn::Tool => "· ".into(),
                    _ => "  ".into(),
                };
                lines.push(Line::styled(
                    fit(&format!(" {lead}{}", row.text), w),
                    fg(TEXT),
                ));
            }
        }
        _ => {
            section(&mut lines, "LOG");
            let n = room(&lines);
            for l in d.log.iter().take(n) {
                let color = log_color(l.color);
                let text_color = match l.color {
                    iv::LogColor::Request => SOUS,
                    iv::LogColor::Renewed => AMBER,
                    _ => TEXT,
                };
                lines.push(Line::from(vec![
                    Span::styled(fit(&format!(" {}", l.at), 7), fg(DIM)),
                    Span::styled(fit(&l.status, 7), fg(color)),
                    Span::styled(fit(&l.text, w.saturating_sub(14)), fg(text_color)),
                ]));
            }
        }
    }
    lines.extend(tail);
    f.render_widget(Paragraph::new(lines).block(block), area);
}

/// A tenant row's detail in the tree: its line, its pause button, a message, its checks worst
/// first, and what needs a look (or its jobs when nothing does).
fn draw_tenant_detail(
    f: &mut Frame,
    area: Rect,
    m: &Model,
    r: &InspRow,
    block: Block<'static>,
    hits: &mut Hits,
) {
    let w = area.width.saturating_sub(3) as usize;
    let d = iv::tenant_detail(m, r);
    let h = r.head.as_ref().expect("a tenant row");
    let (glyph, color) = if d.held {
        ("‖", AMBER)
    } else if h.checks == 0 {
        ("·", DIM)
    } else {
        (h.worst.map_or("·", |v| v.glyph()), verdict_color(h.worst))
    };
    let mut lines = vec![Line::from(vec![
        Span::styled(format!(" {glyph} "), fg(color)),
        Span::styled(d.title.clone(), fg(SOUS).add_modifier(Modifier::BOLD)),
        Span::styled("  tenant", fg(DIM)),
    ])];
    let sub_color = if h.error.is_some() { RED } else { DIM };
    for l in wrap(&d.sub, w, 2) {
        lines.push(Line::styled(format!(" {l}"), fg(sub_color)));
    }
    let inner = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    };
    let y = area.y + 1 + lines.len() as u16;
    let own = m.insp.holds.tenant(&r.tenant).is_some();
    let label = if own {
        format!("▶ resume {}", r.tenant)
    } else {
        format!("‖ pause {}", r.tenant)
    };
    lines.extend(buttons_left(
        vec![(button(&label, "P", own), Target::InspKey('P'))],
        inner,
        y,
        hits,
    ));
    let msg_color = if d.held {
        AMBER
    } else if d.needs.is_empty() {
        DIM
    } else {
        TEXT
    };
    for l in wrap(&d.message, w, 3) {
        lines.push(Line::styled(format!(" {l}"), fg(msg_color)));
    }
    if !d.strip.is_empty() {
        section(&mut lines, "CHECKS · WORST FIRST");
        lines.push(Line::from(worst_first(&d.strip, w)));
    }
    let room = (area.height as usize).saturating_sub(lines.len() + 3);
    if !d.needs.is_empty() || d.error.is_some() {
        section(&mut lines, "NEEDS A LOOK");
        if let Some(e) = &d.error {
            lines.push(Line::from(vec![
                Span::styled(" ✕ file error  ", fg(RED)),
                Span::styled(fit(e, w.saturating_sub(15)), fg(TEXT)),
            ]));
        }
        for (v, text) in d.needs.iter().take(room) {
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {}  ", verdict_text(Some(*v))),
                    fg(verdict_color(Some(*v))),
                ),
                Span::styled(fit(text, w.saturating_sub(9)), fg(TEXT)),
            ]));
        }
    } else if !d.jobs.is_empty() {
        section(&mut lines, "JOBS");
        for j in d.jobs.iter().take(room) {
            lines.push(Line::styled(fit(&format!(" {j}"), w), fg(DIM)));
        }
    }
    f.render_widget(Paragraph::new(lines).block(block), area);
}

/// Verdicts as blocks, worst first, within `w` columns: the head is kept, the tail that does
/// not fit becomes `+N` (a FAIL is never the block cut off).
pub(super) fn worst_first(strip: &[Verdict], w: usize) -> Vec<Span<'static>> {
    let mut strip = strip.to_vec();
    strip.sort_by(|a, b| b.cmp(a));
    // ` █ █ █`: n blocks take 2n columns.
    let fits = w / 2;
    let (shown, more) = if strip.len() <= fits {
        (strip.len(), 0)
    } else {
        // The most blocks that leave room for ` +N` (N the rest).
        let n = (0..fits)
            .rev()
            .find(|&n| 2 * n + format!(" +{}", strip.len() - n).len() <= w)
            .unwrap_or(0);
        (n, strip.len() - n)
    };
    let mut spans = vec![Span::raw(" ")];
    for (i, v) in strip[..shown].iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled("█", fg(verdict_color(Some(*v)))));
    }
    if more > 0 {
        spans.push(Span::styled(format!(" +{more}"), fg(DIM)));
    }
    spans
}

/// The last runs as in the canvas: one block per run in its verdict color, a gap between
/// blocks (`·` for a run without a verdict). Within `w` columns, the oldest runs drop first.
pub(super) fn strip_spans(strip: &[Option<Verdict>], w: usize) -> Vec<Span<'static>> {
    let fits = w / 2;
    let mut spans = vec![Span::raw(" ")];
    for (i, v) in strip[strip.len().saturating_sub(fits)..].iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            if v.is_some() { "█" } else { "·" },
            fg(verdict_color(*v)),
        ));
    }
    spans
}

fn section(lines: &mut Vec<Line<'static>>, title: &str) {
    lines.push(Line::styled(format!(" {title}"), fg(DIM)));
}

/// `s` word-wrapped to `w`, at most `max` lines, the last one ending `…` when cut.
fn wrap(s: &str, w: usize, max: usize) -> Vec<String> {
    let mut out = theme::wrap(s, w);
    if out.len() > max {
        out.truncate(max);
        let last = out.last_mut().expect("max > 0");
        *last = fit(&format!("{last} …"), w).trim_end().to_string();
    }
    out
}

fn log_color(c: iv::LogColor) -> Color {
    match c {
        iv::LogColor::Fail => RED,
        iv::LogColor::Warn | iv::LogColor::Reaction | iv::LogColor::Renewed => AMBER,
        iv::LogColor::Ok => GREEN,
        iv::LogColor::Dim => DIM,
        iv::LogColor::Request => SOUS,
        iv::LogColor::Cook => theme::COOK,
    }
}

/// The canvas's reaction colors.
fn reaction_color(r: &str) -> Color {
    match r {
        "create_task" => theme::COOK,
        "run_runbook" => TEXT,
        "escalate" => AMBER,
        "page_me" => RED,
        "sous" => SOUS,
        _ => DIM,
    }
}
