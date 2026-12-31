//! The F1 key reference: a box over the screen; any key or click closes it.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};

use crate::tui::theme::{DIM, PANEL_BG, SOUS, TEXT};

const SECTIONS: &[(&str, &[&str])] = &[
    (
        "general",
        &[
            "Tab / 1-5  switch tab · / filter · Esc clear the filter, then one level up · F1 this help · q quit",
            "F5 rebuild & restart kitchen (asks first; the bus and the board come back, agents keep running)",
            ", settings: the strip's tenant style (short / full), the table's columns (←→ pick, space show / hide) and the tenants' order (shift+↑↓ or K / J move); Tab next section, ⏎ save",
        ],
    ),
    (
        "brigade",
        &[
            "↑↓ move · ← fold, then parent · → unfold, then first child",
            "cards: ↑↓←→ move between cards; ↑ from the top row selects the chef (then i writes to it)",
            "⏎ open the agent in herdr (one level: go into) · Esc one level up",
            "the selected agent's thread is below: i (or m) write to it · t hide / half / full · PgUp PgDn (or the wheel over it) scroll · f unfolds tool calls (a click: one run) · a double click on a turn copies its text",
            "s right panel: question / subtasks (wheel scrolls the list, a click opens a subtask's link)",
            "a answer its question · r a cook's retro · C /compact · R restart chef / sous (/clear + skill)",
            "x stop a cook · e fold / unfold · S start the sous · A assign to the sous · M autonomy",
            "l tree / one level / tenants · F focus: only what needs you · n / N next / previous that needs you",
            "tenants: the chef and every tenant in a strip, its dot rolled up; [ ] (or a click) picks one, its tree below",
            "v table / cards · c card style A / B / C",
            "g 1-9 show / hide a tenant group (the top bar's segments, config order) · g 0 all groups on",
        ],
    ),
    (
        "the pass",
        &[
            "↑↓ move · n next · 1-9 answer with that option · i type your own answer",
            "o (or a double click on a question) open the asker in herdr · s let sous decide · z snooze 30m",
            "◇ a notice, nobody waits: ⏎ got it (or 1-9 / i) · PgUp PgDn or wheel scroll · click a link",
        ],
    ),
    (
        "orders",
        &[
            "what you asked a sous for in chat, until you close it · ↑↓ pick (cards: ←→ column) · [ ] tenant · v list / cards · d details right / below",
            "⏎ close · t to a tracker task, off the board · u undo the last of these · i write to the sous · o open the cook or the sous · PgUp PgDn or wheel scroll the details",
        ],
    ),
    (
        "plan",
        &[
            "1-9 check / uncheck an item · space all · ⏎ approve checked · e return with comment · x reject",
        ],
    ),
    (
        "writing",
        &[
            "the box wraps and grows · ⏎ send · ←→↑↓ Home End move · ctrl+←→ by word",
            "esc keeps the text as a draft for that addressee (✎ on its row): answer the pass, then i continues it; a failed send comes back as one",
            "shift+⏎, alt+⏎ or ctrl+j: a new line, in every box but assign (before Herdr 0.9.5 only alt+⏎)",
            "ctrl+z undo · ctrl+y redo · a paste lands whole · ctrl+s stash (⇣): another goes first, then it's back",
            "alt+v (or an empty paste) in any box: the clipboard's image is saved to a file and [image: <path>] goes into the text; the agent reads it",
        ],
    ),
    ("history", &["↑↓ move · / filter by tenant, task or title"]),
    (
        "inspector",
        &[
            "↑↓ job or check · ←→ tenant · r run now (on a check: its job) · a ack (stop paging)",
            "s → sous: hand a failing check, or the job's, to the sous now (fix-<job>, as the ladder's sous step)",
            "t tree / by tenant: every tenant's checks in one tree; there ←→ fold / open, P on a tenant row",
            "space fold / open a job (a job whose checks all pass starts folded) · f all / only problems",
            "o / x a WARN waiting for triage: ok (this run counts as PASS) / fail (the ladder starts); asks why",
            "p pause / resume the job, or the check (its job still runs it; its result climbs nothing)",
            "P pause / resume the tenant · [‖ pause all] stops every tenant and the chef (mouse only)",
            "⏎ open the run directory in herdr · double click a check waiting on the pass: answer it there",
        ],
    ),
    (
        "mouse",
        &[
            "click a tab, a row, a card or a question to select it · double click = ⏎",
            "click an option to answer · click a plan item to check it · click the input box to write (= i)",
            "click hide / half / full · wheel scrolls · on the pass the mouse lights what a click picks",
            "click an inspector button ([↻ run now] [→ sous] [‖ pause …] [ack]) to do what its key does",
            "a click outside an open box leaves it (the text stays as a draft) · after y the mouse selects text to copy, until y / esc · F12 shows raw mouse events",
        ],
    ),
];

fn lines() -> Vec<Line<'static>> {
    let mut out = vec![];
    for (name, rows) in SECTIONS {
        for (i, r) in rows.iter().enumerate() {
            let label = if i == 0 {
                format!("{name:<10}")
            } else {
                " ".repeat(10)
            };
            out.push(Line::from(vec![
                Span::styled(label, St::default().fg(SOUS).add_modifier(Modifier::BOLD)),
                Span::styled(r.to_string(), St::default().fg(TEXT)),
            ]));
        }
        out.push(Line::raw(""));
    }
    out.push(Line::styled(
        "any key closes this help",
        St::default().fg(DIM),
    ));
    out
}

pub fn draw(f: &mut Frame, area: Rect) {
    let body = lines();
    let w = area.width.saturating_sub(4).min(120);
    // Rows after wrapping, so the last line ("any key closes") is never cut off.
    let inner = w.saturating_sub(2).max(1) as usize;
    let rows: usize = body.iter().map(|l| l.width().max(1).div_ceil(inner)).sum();
    let h = (rows as u16 + 2).min(area.height.saturating_sub(2));
    let r = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(St::default().fg(SOUS))
        .title(Span::styled(
            " KEYS · F1 ",
            St::default().fg(SOUS).add_modifier(Modifier::BOLD),
        ))
        .style(St::default().bg(PANEL_BG));
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(body).block(block).wrap(Wrap { trim: false }),
        r,
    );
}
