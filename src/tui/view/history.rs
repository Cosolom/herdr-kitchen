//! History (canvas `History`): tasks newest first. Filters beyond `/` come in phase 3.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::tui::app::{App, Hits, Target};
use crate::tui::model::Model;
use crate::tui::theme::{self, DIM, SELECTED_BG, TEXT, fit};

fn fg(c: Color) -> St {
    St::default().fg(c)
}

const W: [usize; 9] = [12, 12, 0, 13, 10, 8, 7, 15, 10];

pub fn draw(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let fixed: usize = W.iter().sum::<usize>() + 1;
    let title_w = (area.width as usize).saturating_sub(fixed).max(10);
    let cols = |c: [&str; 10]| -> String {
        let ws = [W[0], W[1], title_w, W[3], W[4], W[5], W[6], W[7], W[8], 8];
        c.iter()
            .zip(ws)
            .map(|(s, w)| fit(s, w))
            .collect::<Vec<_>>()
            .join("")
    };
    let mut lines = vec![Line::styled(
        format!(
            " {}",
            cols([
                "tenant", "task", "title", "status", "$", "tokens", "ctx", "retro", "duration",
                "started"
            ])
        ),
        fg(DIM),
    )];
    let q = app.filter.to_lowercase();
    let rows: Vec<_> = m
        .history
        .iter()
        .filter(|r| {
            q.is_empty()
                || [&r.tenant, &r.task_id, &r.title]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&q))
        })
        .collect();
    let height = area.height.saturating_sub(1) as usize;
    let skip = app.sel_history.saturating_sub(height.saturating_sub(1));
    for (i, r) in rows.iter().enumerate().skip(skip).take(height) {
        let y = area.y + 1 + (i - skip) as u16;
        hits.add(
            Rect {
                x: area.x,
                y,
                width: area.width,
                height: 1,
            },
            Target::HistoryRow(i),
        );
        let ctx = r
            .ctx_peak_k
            .map(|k| format!("{k}k"))
            .unwrap_or_else(|| "—".into());
        let chip = theme::chip(m.badges.get(&r.tenant));
        let chip_w: usize = chip
            .iter()
            .map(|s| unicode_width::UnicodeWidthStr::width(s.content.as_ref()))
            .sum();
        let mut spans = vec![Span::raw(" ")];
        spans.extend(chip);
        spans.extend([
            Span::styled(fit(&r.tenant, W[0].saturating_sub(chip_w)), fg(TEXT)),
            Span::styled(fit(&r.task_id, W[1]), fg(DIM)),
            Span::styled(fit(&r.title, title_w), fg(TEXT)),
            Span::styled(fit(&r.status, W[3]), fg(theme::status_color(&r.status))),
            Span::styled(fit(&theme::money(r.cost), W[4]), fg(TEXT)),
            Span::styled(fit(&theme::tokens(r.tokens), W[5]), fg(DIM)),
            Span::styled(fit(&ctx, W[6]), fg(DIM)),
            Span::styled(fit(&r.retro, W[7]), fg(DIM)),
            Span::styled(fit(&r.duration, W[8]), fg(DIM)),
            Span::styled(fit(&r.started, 8), fg(DIM)),
        ]);
        if i == app.sel_history {
            for s in spans.iter_mut().filter(|s| s.style.bg.is_none()) {
                s.style = s.style.bg(SELECTED_BG);
            }
        }
        lines.push(Line::from(spans));
    }
    if rows.is_empty() {
        lines.push(Line::styled(" no tasks yet", fg(DIM)));
    }
    f.render_widget(Paragraph::new(lines), area);
}
