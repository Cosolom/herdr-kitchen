//! The board settings (`,`; canvas `Settings`): a box over the screen with the strip's
//! tenant style, the brigade table's columns and the tenants' order. Edited in the dialog, applied on ⏎ (spec
//! 2026-12-14-kitchen-tenant-strip).

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::tui::app::{Col, Hits, SetAt, Settings, Target, TenantStyle};
use crate::tui::model::{Badge, Model};
use crate::tui::theme::{self, BORDER, DIM, GUIDE, PANEL_BG, SELECTED_BG, SOUS, TEXT};

fn fg(c: ratatui::style::Color) -> St {
    St::default().fg(c)
}

/// One line of the dialog with the clickable pieces on it (x from the line's start).
struct Row {
    line: Vec<Span<'static>>,
    hits: Vec<(u16, u16, Target)>,
    bg: Option<ratatui::style::Color>,
}

impl Row {
    fn new(line: Vec<Span<'static>>) -> Self {
        Self {
            line,
            hits: vec![],
            bg: None,
        }
    }

    fn width(&self) -> u16 {
        self.line.iter().map(|s| s.width() as u16).sum()
    }

    /// Appends `spans` as one click target.
    fn push(&mut self, spans: Vec<Span<'static>>, t: Option<Target>) {
        let x = self.width();
        let w: u16 = spans.iter().map(|s| s.width() as u16).sum();
        if let Some(t) = t {
            self.hits.push((x, w, t));
        }
        self.line.extend(spans);
    }
}

/// A tenant's chip in the given style: its letters, or its title on the chip.
fn chip(m: &Model, t: &str, style: TenantStyle) -> Vec<Span<'static>> {
    let b = m.badges.get(t).map(|b| match style {
        TenantStyle::Short => b.clone(),
        TenantStyle::Full => Badge {
            text: b.title.clone(),
            ..b.clone()
        },
    });
    let c = theme::chip(b.as_ref());
    if c.is_empty() {
        vec![Span::styled(format!("{t} "), fg(SOUS))]
    } else {
        c
    }
}

pub fn draw(f: &mut Frame, area: Rect, m: &Model, s: &Settings, hits: &mut Hits) {
    let mut rows: Vec<Row> = vec![];
    let head = |t: &str| Span::styled(t.to_string(), fg(DIM).add_modifier(Modifier::BOLD));
    rows.push(Row::new(vec![head("TENANTS IN THE STRIP")]));
    // Each style with its look: the first two tenants of the order.
    for (style, label) in [(TenantStyle::Short, "short"), (TenantStyle::Full, "full")] {
        let on = s.style == style;
        let at = on && s.at == SetAt::Style;
        let mut r = Row::new(vec![Span::styled(if at { "▌" } else { " " }, fg(SOUS))]);
        let mark = Span::styled(
            format!("{} {label:<6}", if on { "◉" } else { "○" }),
            fg(if on { SOUS } else { DIM }),
        );
        let mut look = vec![mark, Span::raw(" ")];
        for (i, t) in s.order.iter().take(2).enumerate() {
            if i > 0 {
                look.push(Span::styled("│ ", fg(BORDER)));
            }
            look.push(Span::styled("● ", fg(theme::WORKING)));
            look.extend(chip(m, t, style));
        }
        r.push(look, Some(Target::SetStyle(style)));
        rows.push(r);
    }
    rows.push(Row::new(vec![]));
    let inner_w = 66u16.min(area.width.saturating_sub(6));
    let header = |title: &'static str, keys: Vec<Span<'static>>| {
        let kw: usize = keys.iter().map(|s| s.width()).sum();
        let mut line = vec![
            head(title),
            Span::raw(" ".repeat((inner_w as usize).saturating_sub(title.len() + kw))),
        ];
        line.extend(keys);
        Row::new(line)
    };
    // The brigade table's columns (2026-12-15; top bar segments before): a checkbox each, the
    // cursor's on the selection's background.
    rows.push(header(
        "COLUMNS IN THE TABLE",
        vec![
            Span::styled("space", fg(SOUS)),
            Span::styled(" show / hide", fg(DIM)),
        ],
    ));
    let in_cols = matches!(s.at, SetAt::Col(_));
    let mut r = Row::new(vec![Span::styled(
        if in_cols { "▌" } else { " " },
        fg(SOUS),
    )]);
    for (i, c) in Col::ALL.into_iter().enumerate() {
        if i > 0 {
            r.push(vec![Span::raw("  ")], None);
        }
        let on = s.cols.shows(c);
        let mut box_ = vec![
            Span::styled(
                if on { "[x] " } else { "[ ] " },
                fg(if on { SOUS } else { DIM }),
            ),
            Span::styled(c.label(), fg(if on { TEXT } else { DIM })),
        ];
        if s.at == SetAt::Col(c) {
            box_ = box_
                .into_iter()
                .map(|sp| sp.patch_style(St::default().bg(SELECTED_BG)))
                .collect();
        }
        r.push(box_, Some(Target::SetCol(c)));
    }
    rows.push(r);
    rows.push(Row::new(vec![]));
    rows.push(header(
        "ORDER OF TENANTS",
        vec![Span::styled("shift+↑↓ move", fg(DIM))],
    ));
    let n = s.order.len();
    for (i, t) in s.order.iter().enumerate() {
        let at = s.at == SetAt::Order(i);
        let mut r = Row::new(vec![Span::styled(if at { "▌" } else { " " }, fg(SOUS))]);
        let title = m.badges.get(t).map_or(t.clone(), |b| b.title.clone());
        let mut name = vec![Span::styled(format!("{:>2}  ", i + 1), fg(DIM))];
        name.extend(chip(m, t, TenantStyle::Short));
        name.push(Span::styled(title.clone(), fg(SOUS)));
        if title != *t {
            name.push(Span::styled(format!(" {t}"), fg(DIM)));
        }
        let group = m.group_of(t).unwrap_or("").to_string();
        let used: usize = name.iter().map(|s| s.width()).sum::<usize>() + 1;
        // The group, then `  ↑ ↓` (5 columns) at the right edge.
        let pad = (inner_w as usize).saturating_sub(used + 12 + 5);
        name.push(Span::raw(" ".repeat(pad)));
        name.push(Span::styled(
            format!("{:<12}", theme::fit(&group, 12)),
            fg(DIM),
        ));
        r.push(name, Some(Target::SetRow(i)));
        let arrow =
            |on: bool, a: &str| Span::styled(a.to_string(), fg(if on { SOUS } else { GUIDE }));
        r.push(vec![Span::raw("  ")], None);
        r.push(vec![arrow(i > 0, "↑")], Some(Target::SetMove(i, true)));
        r.push(vec![Span::raw(" ")], None);
        r.push(vec![arrow(i + 1 < n, "↓")], Some(Target::SetMove(i, false)));
        r.bg = at.then_some(SELECTED_BG);
        rows.push(r);
    }
    rows.push(Row::new(vec![]));
    let note = "the chef stays first · new tenants go last";
    let mut foot = Row::new(vec![Span::styled(note, fg(DIM))]);
    let buttons = "[esc cancel]  [⏎ save]";
    foot.push(
        vec![Span::raw(" ".repeat(
            (inner_w as usize).saturating_sub(note.width() + buttons.width()),
        ))],
        None,
    );
    foot.push(
        vec![Span::styled("[esc cancel]", fg(TEXT))],
        Some(Target::SetCancel),
    );
    foot.push(vec![Span::raw("  ")], None);
    foot.push(
        vec![Span::styled(
            "[⏎ save]",
            fg(SOUS).add_modifier(Modifier::BOLD),
        )],
        Some(Target::SetSave),
    );
    rows.push(foot);

    let w = (inner_w + 4).min(area.width);
    let h = (rows.len() as u16 + 2).min(area.height);
    let r = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 3,
        width: w,
        height: h,
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(fg(GUIDE))
        .title(Span::styled(
            " SETTINGS · , ",
            fg(SOUS).add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Line::styled(" saved in .state/tui.toml ", fg(DIM)).right_aligned())
        .style(St::default().bg(PANEL_BG));
    let inner = block.inner(r);
    f.render_widget(Clear, r);
    f.render_widget(block, r);
    let x0 = inner.x + 1;
    for (k, row) in rows.into_iter().enumerate().take(inner.height as usize) {
        let y = inner.y + k as u16;
        let mut line = Line::from(row.line);
        if let Some(bg) = row.bg {
            line = line.style(St::default().bg(bg));
        }
        let lr = Rect {
            x: x0,
            y,
            width: inner.width.saturating_sub(1),
            height: 1,
        };
        f.render_widget(Paragraph::new(line), lr);
        for (x, w, t) in row.hits {
            hits.add(
                Rect {
                    x: x0 + x,
                    y,
                    width: w.min(lr.width.saturating_sub(x)),
                    height: 1,
                },
                t,
            );
        }
    }
}
