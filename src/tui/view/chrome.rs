//! Header (tabs and today's totals), banners, the status line and key hints.

use std::borrow::Cow;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style as St};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::tui::app::{App, Hits, Input, Levels, Pending, Style, Tab, Target, View};
use crate::tui::model::Model;
use crate::tui::theme::{self, AMBER, BLUE, BORDER, DIM, RED, SELECTED_BG, SOUS, TEXT};

fn fg(c: ratatui::style::Color) -> St {
    St::default().fg(c)
}

fn width(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

/// One option of a header segment group: full and short label, what a click sets, whether on.
struct Seg {
    full: Cow<'static, str>,
    short: Cow<'static, str>,
    target: Target,
    on: bool,
    /// A count after the label (`problems 3`) and its color.
    n: Option<(u32, ratatui::style::Color)>,
}

impl Seg {
    fn label(&self, short: bool) -> String {
        let l: &str = if short { &self.short } else { &self.full };
        match self.n {
            Some((n, _)) => format!("{l} {n}"),
            None => l.to_string(),
        }
    }
}

fn segments(app: &App, m: &Model) -> Vec<Vec<Seg>> {
    let t = &app.toggles;
    let seg = |full: &'static str, short: &'static str, target, on| Seg {
        full: full.into(),
        short: short.into(),
        target,
        on,
        n: None,
    };
    match t.tab {
        Tab::Brigade => {}
        Tab::Inspector => {
            let tree = app.toggles.insp_tree;
            let mut groups = vec![vec![
                seg("by tenant", "tenant", Target::InspTree(false), !tree),
                seg("tree", "tree", Target::InspTree(true), tree),
            ]];
            // The view: every row or what needs a look, with their counts (problems red).
            if let Some(tl) = super::inspector::tally(app, m) {
                let (all, bad) = (tl.counts.iter().sum::<u32>() + tl.acked, tl.bad);
                let p = app.toggles.insp_problems;
                groups.push(vec![
                    Seg {
                        n: Some((all, DIM)),
                        ..seg("all", "all", Target::InspView(false), !p)
                    },
                    Seg {
                        n: Some((bad, if bad > 0 { RED } else { DIM })),
                        ..seg("problems", "bad", Target::InspView(true), p)
                    },
                ]);
            }
            return groups;
        }
        _ => return vec![],
    }
    let levels = vec![
        seg(
            "tree",
            "tree",
            Target::Levels(Levels::All),
            t.levels == Levels::All,
        ),
        seg(
            "one level",
            "one",
            Target::Levels(Levels::One),
            t.levels == Levels::One,
        ),
        seg(
            "tenants",
            "ten",
            Target::Levels(Levels::Tenants),
            t.levels == Levels::Tenants,
        ),
    ];
    let view = vec![
        seg(
            "cards",
            "cards",
            Target::View(View::Cards),
            t.view == View::Cards,
        ),
        seg(
            "table",
            "table",
            Target::View(View::Table),
            t.view == View::Table,
        ),
    ];
    // Focus (spec 2026-12-13): every row, or only what needs the author.
    let focus = vec![
        seg("all", "all", Target::Focus(false), !t.focus),
        seg("needs you", "you", Target::Focus(true), t.focus),
    ];
    let mut out = match t.view {
        // The table's columns are set in the board settings (canvas `Settings`, since
        // 2026-12-15); the card style only matters to the cards.
        View::Table => vec![levels, focus, view],
        View::Cards => vec![
            levels,
            view,
            vec![
                seg(
                    "A outline",
                    "A",
                    Target::Style(Style::A),
                    t.style == Style::A,
                ),
                seg(
                    "B detailed",
                    "B",
                    Target::Style(Style::B),
                    t.style == Style::B,
                ),
                seg("C state", "C", Target::Style(Style::C), t.style == Style::C),
            ],
        ],
    };
    // Tenant groups (canvas `Main`, prop `groups`): one segment each, lit while on; short
    // labels are the first three characters.
    if !m.groups.is_empty() {
        out.push(
            m.groups
                .iter()
                .map(|g| Seg {
                    full: g.name.clone().into(),
                    short: g.name.chars().take(3).collect::<String>().into(),
                    target: Target::Group(g.name.clone()),
                    on: !t.hidden_groups.contains(&g.name),
                    n: None,
                })
                .collect(),
        );
    }
    out
}

/// Width of the segment groups: per group `│ label │ label │`, one space between groups.
fn segments_width(groups: &[Vec<Seg>], short: bool) -> usize {
    let label = |s: &Seg| s.label(short).width();
    groups
        .iter()
        .map(|g| 1 + g.iter().map(|s| label(s) + 3).sum::<usize>())
        .sum::<usize>()
        + groups.len().saturating_sub(1)
}

/// Rows above and below the text row: segment frames and the active tab's underline.
struct Frame2 {
    top: Vec<(char, St)>,
    bottom: Vec<(char, St)>,
}

impl Frame2 {
    fn new(w: usize) -> Self {
        Self {
            top: vec![(' ', St::default()); w],
            bottom: vec![(' ', St::default()); w],
        }
    }

    fn set(row: &mut [(char, St)], x: usize, c: char, st: St) {
        if let Some(cell) = row.get_mut(x) {
            *cell = (c, st);
        }
    }

    fn line(row: Vec<(char, St)>) -> Line<'static> {
        let mut spans: Vec<Span<'static>> = vec![];
        for (c, st) in row {
            match spans.last_mut() {
                Some(s) if s.style == st => s.content.to_mut().push(c),
                _ => spans.push(Span::styled(c.to_string(), st)),
            }
        }
        Line::from(spans)
    }
}

/// The tenants whose spending today reached their daily budget, in brigade order.
fn spent_tenants(m: &Model) -> Vec<String> {
    fn walk(n: &crate::tui::model::Node, out: &mut Vec<String>) {
        use crate::tui::model::NodeRole;
        if matches!(n.role, NodeRole::Sous | NodeRole::Tenant)
            && let (Some(t), Some((Some(spent), cap))) = (&n.tenant, n.budget)
            && cap > 0.0
            && spent >= cap
            && !out.contains(t)
        {
            out.push(t.clone());
        }
        for c in &n.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    walk(&m.tree, &mut out);
    out
}

/// The header bar (canvas `Cards`), three rows: tabs on the left (the active one underlined),
/// today's totals, and on the right the brigade's levels / view / card style segments or the
/// inspector's `by tenant` / `tree`. Everything is clickable. When the width runs out the totals shrink to the pass
/// count first, then the segment labels shorten, then the segments go (keys still work).
pub fn header(app: &App, m: &Model, area: Rect, hits: &mut Hits) -> Vec<Line<'static>> {
    let t = &m.totals;
    let w = area.width as usize;
    let mut fr = Frame2::new(w);
    let mut row = vec![
        Span::styled(" kitchen ", fg(SOUS).add_modifier(Modifier::BOLD)),
        Span::raw(" "),
    ];
    // Tabs are boxes split by dividers (canvas nav); the active one is lit on all three rows
    // and underlined across its whole width, count included.
    let divider = |row: &mut Vec<Span<'static>>, fr: &mut Frame2| {
        let x = width(row);
        row.push(Span::styled("│", fg(BORDER)));
        Frame2::set(&mut fr.top, x, '│', fg(BORDER));
        Frame2::set(&mut fr.bottom, x, '│', fg(BORDER));
    };
    divider(&mut row, &mut fr);
    for (tab, label) in [
        (Tab::Brigade, "brigade"),
        (Tab::Pass, "the pass"),
        (Tab::Orders, "orders"),
        (Tab::History, "history"),
        (Tab::Inspector, "inspector"),
    ] {
        let x = width(&row);
        let active = app.toggles.tab == tab;
        let lit = |st: St| if active { st.bg(SELECTED_BG) } else { st };
        row.push(Span::styled(" ", lit(St::default())));
        row.push(Span::styled(
            label.to_string(),
            lit(if active {
                fg(SOUS).add_modifier(Modifier::BOLD)
            } else {
                fg(DIM)
            }),
        ));
        if tab == Tab::Pass {
            row.push(Span::styled(" ", lit(St::default())));
            row.push(Span::styled(
                t.on_pass.to_string(),
                lit(fg(if t.on_pass > 0 { RED } else { DIM })),
            ));
            // Unread notices, apart from the questions: amber once one is overdue.
            if !m.notices.is_empty() {
                let late = m.notices.iter().any(|n| n.overdue);
                row.push(Span::styled(
                    format!(" ◇{}", m.notices.len()),
                    lit(fg(if late { AMBER } else { BLUE })),
                ));
            }
        }
        // Open orders, in the color of what they need of the human.
        if tab == Tab::Orders && !m.orders.is_empty() {
            let has = |c| m.orders.iter().any(|r| r.color == c);
            let color = [RED, BLUE].into_iter().find(|c| has(*c)).unwrap_or(DIM);
            row.push(Span::styled(format!(" {}", m.orders.len()), lit(fg(color))));
        }
        // Inspector: what needs a look (WARN, FAIL, UNKNOWN, a job file error), as the rows
        // count it; nothing when all is well.
        let bad = crate::tui::inspector::bad_total(m);
        if tab == Tab::Inspector && bad > 0 {
            row.push(Span::styled(" ", lit(St::default())));
            row.push(Span::styled(bad.to_string(), lit(fg(RED))));
        }
        row.push(Span::styled(" ", lit(St::default())));
        let tw = width(&row) - x;
        if active {
            for dx in 0..tw {
                Frame2::set(&mut fr.top, x + dx, ' ', St::default().bg(SELECTED_BG));
                Frame2::set(&mut fr.bottom, x + dx, '━', fg(SOUS).bg(SELECTED_BG));
            }
        }
        hits.add(
            Rect {
                x: area.x + x as u16,
                y: area.y,
                width: tw as u16,
                height: area.height,
            },
            Target::Tab(tab),
        );
        divider(&mut row, &mut fr);
    }
    let pass = if t.on_pass > 0 {
        Span::styled(
            format!("● {} on the pass ", t.on_pass),
            fg(RED).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled("○ 0 on the pass ".to_string(), fg(DIM))
    };
    let ratio = t.spent.unwrap_or(0.0) / t.budget.max(f64::EPSILON);
    let money = theme::budget_color(ratio);
    let mut full = vec![
        Span::styled("today ", fg(DIM)),
        Span::styled(theme::money(t.spent), fg(money)),
        Span::styled(format!(" of ${:.2} ", t.budget), fg(DIM)),
        Span::styled(theme::bar(ratio, 10), fg(money)),
        Span::styled(format!("  {} tok", theme::tokens(t.tokens)), fg(DIM)),
        Span::styled(format!("  {} cooks  ", t.cooks), fg(BLUE)),
    ];
    // Tenants whose daily budget is spent: no cook is hired there (canvas `Inspector`, prop
    // `warn = cook not hired`).
    let broke = spent_tenants(m);
    let broke = (!broke.is_empty()).then(|| {
        Span::styled(
            format!("● budget spent: {}  ", broke.join(", ")),
            fg(RED).add_modifier(Modifier::BOLD),
        )
    });
    full.extend(broke.clone());
    full.push(pass.clone());
    let short: Vec<Span<'static>> = broke.into_iter().chain([pass]).collect();
    let groups = segments(app, m);
    // (totals, short segment labels, show segments), best first.
    let layouts = [
        (&full, false, true),
        (&short, false, true),
        (&short, true, true),
        (&full, false, false),
        (&short, false, false),
    ];
    let left_w = width(&row);
    let fits = |tot: &Vec<Span>, sh: bool, seg: bool| {
        let sw = if seg && !groups.is_empty() {
            segments_width(&groups, sh) + 2
        } else {
            0
        };
        left_w + 1 + width(tot) + sw <= w
    };
    let (totals, short_labels, show) = layouts
        .into_iter()
        .find(|(tot, sh, seg)| fits(tot, *sh, *seg))
        .unwrap_or((&short, true, false));
    let seg_w = if show && !groups.is_empty() {
        segments_width(&groups, short_labels) + 2
    } else {
        0
    };
    let gap = w.saturating_sub(left_w + width(totals) + seg_w).max(1);
    row.push(Span::raw(" ".repeat(gap)));
    row.extend(totals.iter().cloned());
    if seg_w > 0 {
        row.push(Span::raw(" "));
        let line = fg(BORDER);
        for (gi, g) in groups.iter().enumerate() {
            if gi > 0 {
                row.push(Span::raw(" "));
            }
            let start = width(&row);
            row.push(Span::styled("│", line));
            for (i, s) in g.iter().enumerate() {
                let x = width(&row);
                let label: &str = if short_labels { &s.short } else { &s.full };
                let st = if s.on { fg(SOUS).bg(BORDER) } else { fg(TEXT) };
                row.push(Span::styled(format!(" {label}"), st));
                if let Some((n, c)) = s.n {
                    row.push(Span::styled(
                        format!(" {n}"),
                        if s.on { fg(c).bg(BORDER) } else { fg(c) },
                    ));
                }
                row.push(Span::styled(" ", st));
                let sw = s.label(short_labels).width() + 2;
                hits.add(
                    Rect {
                        x: area.x + x as u16,
                        y: area.y,
                        width: sw as u16,
                        height: area.height,
                    },
                    s.target.clone(),
                );
                for dx in 0..sw {
                    Frame2::set(&mut fr.top, x + dx, '─', line);
                    Frame2::set(&mut fr.bottom, x + dx, '─', line);
                }
                let end = x + sw;
                let last = i + 1 == g.len();
                Frame2::set(&mut fr.top, end, if last { '╮' } else { '┬' }, line);
                Frame2::set(&mut fr.bottom, end, if last { '╯' } else { '┴' }, line);
                row.push(Span::styled("│", line));
            }
            Frame2::set(&mut fr.top, start, '╭', line);
            Frame2::set(&mut fr.bottom, start, '╰', line);
        }
    }
    vec![
        Frame2::line(fr.top),
        Line::from(row),
        Frame2::line(fr.bottom),
    ]
}

pub fn banner(m: &Model) -> Option<Line<'static>> {
    if !m.bus_up {
        return Some(Line::styled(
            " ■ bus down: questions are not filed and nobody is notified. Open the bus tab or run `kitchen ensure`.",
            fg(RED).add_modifier(Modifier::BOLD),
        ));
    }
    m.herdr_stale.map(|d| {
        Line::styled(
            format!(
                " ▲ herdr not responding for {}s; showing the last state",
                d.as_secs()
            ),
            fg(AMBER),
        )
    })
}

/// The status line: the status, the filter being typed, or a confirm.
pub fn status_line(app: &App, w: u16) -> Line<'static> {
    let caret = "▏";
    // The filter keeps its end (and the caret) in view on a narrow line.
    let typed = |label: String, text: &str| {
        let room = usize::from(w).saturating_sub(label.width() + caret.width());
        Line::styled(
            format!("{label}{}{caret}", theme::tail(text, room)),
            fg(TEXT),
        )
    };
    // An error is red; a run requested (canvas `Inspector`, prop `run`) cream.
    let status_color = if app.status.starts_with("error:") {
        RED
    } else if app.status.contains("run requested: ") {
        SOUS
    } else {
        DIM
    };
    match &app.input {
        // Select mode says so while it lasts: the board's clicks are off.
        Input::None if app.select => Line::from(vec![
            Span::styled(
                " select: drag to copy text · y / esc back to clicks",
                fg(AMBER),
            ),
            Span::styled(format!("   {}", app.status), fg(status_color)),
        ]),
        Input::None if !app.filter.is_empty() => Line::from(vec![
            Span::styled(format!(" filter: {}", app.filter), fg(AMBER)),
            Span::styled(format!("   {}", app.status), fg(status_color)),
        ]),
        Input::None => Line::styled(format!(" {}", app.status), fg(status_color)),
        Input::Filter(t) => typed(" / ".into(), t),
        // The box shows what you type; the status line keeps the status.
        Input::Answer { .. }
        | Input::Notice { .. }
        | Input::Message { .. }
        | Input::Chef(_)
        | Input::Assign { .. }
        | Input::Comment { .. }
        | Input::Triage { .. } => Line::styled(format!(" {}", app.status), fg(DIM)),
        Input::Confirm(p) => {
            let q = match p {
                Pending::Stop { name, .. } => format!("stop cook {name} and cancel its task?"),
                Pending::Restart { name, chef, .. } => {
                    let (role, skill) = if *chef { ("chef", "/kitchen-chef") } else { ("sous", "/kitchen-sous") };
                    format!("restart {role} {name}? /clear wipes its context, then {skill} starts it anew ·")
                }
                Pending::Autonomy { tenant, mode } => format!("switch {tenant} to {} autonomy?", mode.as_str()),
                Pending::PlanReject { qid } => format!("reject plan #{qid}?"),
                Pending::Reload => {
                    "rebuild and restart kitchen? the bus and this board close and come back; agents keep running ·"
                        .into()
                }
            };
            Line::styled(
                format!(" {q} y / n"),
                fg(AMBER).add_modifier(Modifier::BOLD),
            )
        }
    }
}

/// Key hints (key in cream, meaning dim) and, always on the right, the clickable `F1 help`.
pub fn footer(app: &App, m: &Model, area: Rect, hits: &mut Hits) -> Line<'static> {
    let hints: &[(&str, &str)] = match app.toggles.tab {
        Tab::Brigade => &[
            ("↑↓←→", "move"),
            ("⏎", "open"),
            ("esc", "up"),
            ("i", "write"),
            ("t", "thread"),
            ("a", "answer"),
            ("e", "expand"),
            ("r", "retro"),
            ("C R", "compact restart"),
            ("x", "stop"),
            ("S", "sous"),
            ("A", "assign"),
            ("M", "mode"),
            ("v l c", "view"),
            ("[ ]", "tenant"),
            (",", "settings"),
            ("/", "filter"),
            ("q", "quit"),
        ],
        Tab::Pass if let Some(n) = app.notice(m) => {
            if n.notice.options.is_empty() && n.notice.order_id.is_some() {
                &[
                    ("↑↓", "move"),
                    ("⏎", "got it"),
                    ("i", "type"),
                    ("PgUp PgDn", "scroll"),
                    ("o", "open"),
                    ("n", "next"),
                ]
            } else if n.notice.options.is_empty() {
                &[
                    ("↑↓", "move"),
                    ("⏎", "got it"),
                    ("PgUp PgDn", "scroll"),
                    ("o", "open"),
                    ("n", "next"),
                ]
            } else {
                &[
                    ("↑↓", "move"),
                    ("1-9", "answer"),
                    ("i", "type"),
                    ("PgUp PgDn", "scroll"),
                    ("o", "open"),
                    ("n", "next"),
                ]
            }
        }
        Tab::Pass => &[
            ("↑↓", "move"),
            ("1-9", "answer"),
            ("i", "type"),
            ("o", "open"),
            ("s", "let sous decide"),
            ("z", "snooze"),
            ("n", "next"),
            ("⏎", "approve plan"),
            ("e", "return"),
            ("x", "reject"),
        ],
        Tab::Orders => &[
            ("↑↓", "pick"),
            ("[ ]", "tenant"),
            ("v", "list / cards"),
            ("d", "details right / below"),
            ("⏎", "close"),
            ("t", "to a task"),
            ("i", "write"),
            ("o", "open"),
            ("u", "undo"),
            ("PgUp PgDn", "scroll"),
            ("/", "filter"),
            ("q", "quit"),
        ],
        Tab::History => &[
            ("↑↓", "move"),
            ("/", "filter"),
            ("tab", "next"),
            ("q", "quit"),
        ],
        // The tree of all tenants: arrows fold, P on a tenant's row.
        Tab::Inspector if app.toggles.insp_tree => &[
            ("↑↓", "row"),
            ("←→", "fold"),
            ("space", "fold"),
            ("f", "all/problems"),
            ("t", "by tenant"),
            ("r", "run now"),
            ("s", "→ sous"),
            ("p", "pause"),
            ("P", "pause tenant row"),
            ("a", "ack"),
            ("o/x", "WARN ok/fail"),
            ("⏎", "open run"),
            ("tab", "next"),
            ("q", "quit"),
        ],
        Tab::Inspector => &[
            ("↑↓", "job"),
            ("←→", "tenant"),
            ("space", "fold"),
            ("f", "all/problems"),
            ("t", "tree"),
            ("r", "run now"),
            ("s", "→ sous"),
            ("p", "pause"),
            ("P", "pause tenant"),
            ("a", "ack"),
            ("o/x", "WARN ok/fail"),
            ("⏎", "open run"),
            ("tab", "next"),
            ("q", "quit"),
        ],
    };
    let right = vec![
        Span::styled("F5", fg(SOUS)),
        Span::styled(" reload", fg(DIM)),
        Span::raw("  "),
        Span::styled("F1", fg(SOUS)),
        Span::styled(" help", fg(DIM)),
        Span::styled(format!(" · kitchen {} ", crate::version()), fg(DIM)),
    ];
    let mut hints = hints.to_vec();
    // The group keys, before the filter, when the config has groups.
    if app.toggles.tab == Tab::Brigade
        && !m.groups.is_empty()
        && let Some(i) = hints.iter().position(|(k, _)| *k == "/")
    {
        hints.insert(i, ("g1-9", "groups"));
    }
    let room = (area.width as usize).saturating_sub(width(&right) + 1);
    let mut left = vec![Span::raw(" ")];
    for (k, d) in hints {
        let pair = [
            Span::styled(k.to_string(), fg(SOUS)),
            Span::styled(format!(" {d}  "), fg(DIM)),
        ];
        if width(&left) + width(&pair) > room {
            break;
        }
        left.extend(pair);
    }
    let gap = (area.width as usize).saturating_sub(width(&left) + width(&right));
    left.push(Span::raw(" ".repeat(gap)));
    let x = width(&left) as u16;
    hits.add(
        Rect {
            x: area.x + x,
            y: area.y,
            width: 9,
            height: 1,
        },
        Target::Reload,
    );
    hits.add(
        Rect {
            x: area.x + x + 11,
            y: area.y,
            width: 7,
            height: 1,
        },
        Target::Help,
    );
    left.extend(right);
    Line::from(left)
}
