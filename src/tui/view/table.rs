//! The brigade as a table with tree guide lines (canvas `Main`), and the pass beside it on
//! wide terminals.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::config::Autonomy;
use crate::tui::app::{App, Col, Columns, Hits, Target, VisRow, visible};
use crate::tui::model::{Disp, Model, Node, NodeRole, Summary};
use crate::tui::theme::{
    self, BORDER, DIM, GUIDE, PANEL_BG, QUESTION_BG, RED, SELECTED_BG, SIDE_BG, SOUS, TEXT, fit,
    pair,
};

fn fg(c: ratatui::style::Color) -> St {
    St::default().fg(c)
}

/// Guide prefix per row, as in the canvas: a bar for every ancestor level whose branch
/// continues below, then a tee (more siblings follow) or an elbow (last sibling). In a
/// tenant's block (`VisRow::rail`) the rail says whose a row is: only a commis has a guide.
pub fn guides(rows: &[VisRow]) -> Vec<String> {
    let next_at = |i: usize, lvl: usize| -> bool {
        for r in &rows[i + 1..] {
            if r.depth < lvl || r.rail != rows[i].rail {
                return false;
            }
            if r.depth == lvl {
                return true;
            }
        }
        false
    };
    rows.iter()
        .enumerate()
        .map(|(i, r)| {
            let mut s = String::new();
            if r.rail.is_some() {
                if r.node.role == NodeRole::Commis {
                    s.push_str(if next_at(i, r.depth) {
                        "  ├─"
                    } else {
                        "  └─"
                    });
                }
                return s;
            }
            for k in 1..r.depth {
                s.push_str(if next_at(i, k) { "│ " } else { "  " });
            }
            if r.depth > 0 {
                s.push_str(if next_at(i, r.depth) {
                    "├─"
                } else {
                    "└─"
                });
            }
            s
        })
        .collect()
}

pub fn autonomy_short(a: Autonomy) -> &'static str {
    match a {
        Autonomy::Command => "cmd",
        Autonomy::Plan => "plan",
        Autonomy::Auto => "auto",
    }
}

/// The word a tenant row's checks start with; a click from it on opens the inspector.
const CHECKS: &str = "checks";

/// A tenant's checks at the end of its row: `checks ✕ 2 ▲ 1` (a check with no verdict counts
/// with the warnings), `checks ◆ 31` when all pass; nothing without results.
fn check_spans(s: &Summary) -> Vec<Span<'static>> {
    let bad = [
        ("✕", s.fail, RED),
        ("▲", s.warn + s.unknown, theme::AMBER),
        (
            "◆",
            if s.fail + s.warn + s.unknown == 0 {
                s.pass
            } else {
                0
            },
            theme::GREEN,
        ),
    ];
    let parts: Vec<_> = bad.into_iter().filter(|(_, n, _)| *n > 0).collect();
    if parts.is_empty() {
        return vec![];
    }
    let mut out = vec![Span::raw("   "), Span::styled(CHECKS, fg(DIM))];
    out.extend(
        parts
            .into_iter()
            .map(|(g, n, c)| Span::styled(format!(" {g} {n}"), fg(c))),
    );
    out
}

/// A tenant's cooks by state as its row reads them (canvas `Main`, 2026-12-28): `● 1 needs
/// you · ● 2 working · ✓ 1 accepted`, each part with its state's glyph and color, zero parts
/// left out, `no cooks` when it has none. `short`: the glyphs and numbers alone.
pub fn summary_spans(s: &Summary, short: bool) -> Vec<Span<'static>> {
    let mut parts: Vec<(String, ratatui::style::Color)> = vec![];
    for (glyph, n, word, c) in [
        ("●", s.needs, "needs you", RED),
        ("●", s.waiting, "waiting", RED),
        ("✕", s.failed, "failed", RED),
        ("●", s.working, "working", theme::WORKING),
        ("●", s.unread, "unread", theme::DONE),
        ("○", s.done, "to accept", theme::IDLE),
        ("○", s.idle, "idle", theme::IDLE),
        ("✓", s.accepted, "accepted", DIM),
    ] {
        if n > 0 && short {
            parts.push((format!("{glyph} {n}"), c));
        } else if n > 0 {
            parts.push((format!("{glyph} {n} {word}"), c));
        }
    }
    if s.cooks == 0 {
        parts.push(("no cooks".into(), DIM));
    }
    let mut out = vec![];
    for (i, (t, c)) in parts.into_iter().enumerate() {
        if i > 0 {
            out.push(Span::styled(" · ", fg(DIM)));
        }
        out.push(Span::styled(t, fg(c)));
    }
    out
}

/// A calm row is drawn dim (spec 2026-12-13): nothing there needs the author or works.
fn calm(r: &VisRow) -> bool {
    let n = &r.node;
    // A row with work or a wait under it (its `● N` above all) is never dim.
    if n.needs || n.needs_below > 0 || r.busy_below {
        return false;
    }
    match n.role {
        // The at-rest row is drawn in dim colors already.
        NodeRole::Kitchen | NodeRole::Rest => false,
        NodeRole::Inspector => theme::checks_state(n.checks.as_ref()).2 == "ok",
        NodeRole::Tenant => true,
        _ => matches!(n.disp, Disp::Idle | Disp::Done | Disp::Asleep),
    }
}

/// Status cell: a parent with waiting children says so in red.
pub fn status_span(n: &Node, w: usize) -> Span<'static> {
    if n.needs_below > 0 {
        return cell(&format!("● {} waiting", n.needs_below), w, fg(RED));
    }
    match n.role {
        NodeRole::Tenant => cell("not started", w, fg(DIM)),
        NodeRole::Inspector => {
            let (_, c, word) = theme::checks_state(n.checks.as_ref());
            cell(word, w, fg(c))
        }
        NodeRole::Kitchen => cell("", w, fg(DIM)),
        _ => {
            let (_, c) = theme::glyph(n.disp);
            cell(theme::disp_text(n.disp), w, fg(c))
        }
    }
}

pub fn title_of(n: &Node) -> String {
    match (n.autonomy, n.cooks) {
        (Some(a), Some((c, max))) => format!("[{} {c}/{max}] {}", autonomy_short(a), n.title),
        _ => n.title.clone(),
    }
}

/// A column cell: `w` wide including one space of gap after the text.
fn cell(text: &str, w: usize, style: St) -> Span<'static> {
    Span::styled(format!("{} ", fit(text, w.saturating_sub(1))), style)
}

/// Columns right of the flowing one (canvas `Main`): progress, context, then $ and tokens
/// (right-aligned), each with its gap; any of them may be hidden (`Toggles::cols`). No status
/// column since 2026-12-08 (the glyph says it), no task column since 2026-12-10 (the name
/// leads with the task number).
/// The context column: a bar of `CTX_BAR` cells, `1000k` at most, a gap.
const CTX_BAR: usize = 6;
const CTX_W: usize = CTX_BAR + 1 + 5 + 1;
/// The model column: `sonnet 5.5 medium`, a gap; the model alone when narrow.
const MODEL_W: usize = 18;
const MODEL_W_NARROW: usize = 11;
const COST_W: usize = 18;
const TOK_W: usize = 19;

/// The fold caret: `▾` open, `▸` folded, blank for a leaf (its place kept).
fn caret(r: &VisRow) -> &'static str {
    // The one-level head: `▴` goes up; the top level has nothing above.
    if r.head {
        return if r.depth == 0 && r.node.key != crate::tui::model::NodeKey::Root {
            "▴"
        } else {
            " "
        };
    }
    match (r.has_children, r.open) {
        (false, _) => " ",
        (true, true) => "▾",
        (true, false) => "▸",
    }
}

/// `text` right-aligned in `w` columns, then `gap` spaces.
fn rcell(text: &str, w: usize, gap: usize, style: St) -> Span<'static> {
    let text = if text.width() > w {
        fit(text, w)
    } else {
        text.to_string()
    };
    Span::styled(
        format!("{}{text}{}", " ".repeat(w - text.width()), " ".repeat(gap)),
        style,
    )
}

/// Spans cut to `w` columns (the last kept one ends in `…`) and padded to exactly `w`.
fn clip(spans: Vec<Span<'static>>, w: usize) -> Vec<Span<'static>> {
    let total: usize = spans.iter().map(|s| s.content.width()).sum();
    let mut out = vec![];
    if total <= w {
        out = spans;
        out.push(Span::raw(" ".repeat(w - total)));
        return out;
    }
    let mut used = 0;
    for s in spans {
        let sw = s.content.width();
        if used + sw < w {
            used += sw;
            out.push(s);
            continue;
        }
        let left = w - used;
        out.push(Span::styled(fit(&s.content, left), s.style));
        break;
    }
    out
}

/// Money and tokens of a row: `own / tree`; blank where a row has none of its own (an
/// inspector, a tenant without a sous), `—` where an agent's is unknown.
fn money_tok(n: &Node) -> (String, String) {
    let none = n.cost_own.is_none()
        && n.cost_tree.is_none()
        && n.tok_own.is_none()
        && n.tok_tree.is_none();
    if matches!(
        n.role,
        NodeRole::Inspector | NodeRole::Tenant | NodeRole::Kitchen | NodeRole::Rest
    ) && none
    {
        return (String::new(), String::new());
    }
    (
        pair(&theme::money(n.cost_own), &theme::money(n.cost_tree)),
        pair(&theme::tokens(n.tok_own), &theme::tokens(n.tok_tree)),
    )
}

/// Width of the progress column (canvas `Main`, 2026-12-10): 0 (hidden, or no cook has
/// progress), the count only when narrow, or bar, count and skips.
const PROG_W: usize = 20;
const PROG_W_NARROW: usize = 7;
const SUB_BAR: usize = 6;

fn prog_width(rows: &[VisRow], m: &Model, cols: Columns, main_w: u16) -> usize {
    let any = cols.shows(Col::Progress) && rows.iter().any(|r| row_progress(r, m).is_some());
    match (any, main_w < 100) {
        (false, _) => 0,
        (true, true) => PROG_W_NARROW,
        (true, false) => PROG_W,
    }
}

/// `▰▰▰▰▱▱ 5/7 ·1 skip`: a cook's progress (canvas `Main`, `Subtasks`, `Cards`): tracker
/// subtasks, else its steps; green once all are done, the last cell left empty until then;
/// skipped steps in amber. `None` without either.
pub fn progress_spans(n: &Node, m: &Model) -> Option<Vec<Span<'static>>> {
    let p = m.progress_of(n)?;
    Some(bar_spans(p))
}

/// A row's progress: a cook's own, or a summary row's cooks summed.
fn row_progress(r: &VisRow, m: &Model) -> Option<Vec<Span<'static>>> {
    match (r.summary, r.tally) {
        (true, Some(t)) => {
            let (done, total) = t.prog?;
            Some(bar_spans(crate::tui::model::Progress {
                done,
                skipped: 0,
                total,
            }))
        }
        _ => progress_spans(&r.node, m),
    }
}

/// The progress bar, `done/total` and skips of `p`.
pub(super) fn bar_spans(p: crate::tui::model::Progress) -> Vec<Span<'static>> {
    let (done, total) = (p.done, p.total.max(1));
    let color = if done >= total { theme::GREEN } else { TEXT };
    let filled = (done * SUB_BAR).div_ceil(total).min(SUB_BAR);
    let filled = if done < total {
        filled.min(SUB_BAR - 1)
    } else {
        filled
    };
    let mut out = vec![
        Span::styled("▰".repeat(filled), fg(color)),
        Span::styled("▱".repeat(SUB_BAR - filled), fg(GUIDE)),
        Span::styled(format!(" {}/{}", p.done, p.total), fg(color)),
    ];
    if p.skipped > 0 {
        out.push(Span::styled(
            format!(" ·{} skip", p.skipped),
            fg(theme::WORKING),
        ));
    }
    out
}

/// The context column (canvas `Main`): `▰▱▱▱▱▱ 112k`, the bar over half the window, in the
/// context's color; the number dim until it turns amber. Blank without a reading.
fn ctx_spans(ctx_k: Option<i64>, window_k: Option<i64>) -> Vec<Span<'static>> {
    let Some(k) = ctx_k else {
        return vec![Span::raw(" ".repeat(CTX_W))];
    };
    let color = theme::ctx_color(k, window_k);
    let filled = ((theme::ctx_ratio(k, window_k).clamp(0.0, 1.0) * CTX_BAR as f64).round()
        as usize)
        .min(CTX_BAR);
    let num = format!("{k}k");
    let num_color = if color == theme::BLUE { DIM } else { color };
    vec![
        Span::styled("▰".repeat(filled), fg(color)),
        Span::styled("▱".repeat(CTX_BAR - filled), fg(GUIDE)),
        Span::raw(" "),
        Span::styled(fit(&num, CTX_W - CTX_BAR - 1), fg(num_color)),
    ]
}

/// A model id as the brigade shows it: `claude-opus-5-5` → `opus 5.5`, a dated id's date
/// dropped (`claude-sonnet-4-5-20250929` → `sonnet 4.5`); anything else as it is.
pub fn model_label(id: &str) -> String {
    let Some(rest) = id.strip_prefix("claude-") else {
        return id.to_string();
    };
    let mut parts: Vec<&str> = rest.split('-').collect();
    if parts
        .last()
        .is_some_and(|p| p.len() == 8 && p.bytes().all(|b| b.is_ascii_digit()))
    {
        parts.pop();
    }
    match parts.split_first() {
        Some((name, ver))
            if !ver.is_empty() && ver.iter().all(|v| v.bytes().all(|b| b.is_ascii_digit())) =>
        {
            format!("{name} {}", ver.join("."))
        }
        _ => rest.to_string(),
    }
}

/// The model column (canvas `Main`, 2026-12-12): `opus 5.5 xhigh`, the model in text color,
/// the effort dim, xhigh and max (the costly ones) amber; `—` before an agent's first turn;
/// blank on rows that are no agent. `w` is the column's width with its gap.
fn model_spans(n: &Node, w: usize) -> Vec<Span<'static>> {
    if matches!(
        n.role,
        NodeRole::Inspector | NodeRole::Tenant | NodeRole::Kitchen | NodeRole::Rest
    ) {
        return vec![Span::raw(" ".repeat(w))];
    }
    let Some(model) = n.model.as_deref() else {
        return vec![cell("—", w, fg(DIM))];
    };
    let mut spans = vec![Span::styled(model_label(model), fg(TEXT))];
    if let Some(e) = n.effort.as_deref().filter(|_| w >= MODEL_W) {
        let color = if matches!(e, "xhigh" | "max") {
            theme::AMBER
        } else {
            DIM
        };
        spans.push(Span::raw(" "));
        spans.push(Span::styled(e.to_string(), fg(color)));
    }
    clip(spans, w - 1)
        .into_iter()
        .chain([Span::raw(" ")])
        .collect()
}

/// The progress column: bar, `done/total` and skips, or the count only when narrow.
fn prog_spans(r: &VisRow, m: &Model, w: usize) -> Vec<Span<'static>> {
    if w == 0 {
        return vec![];
    }
    let Some(spans) = row_progress(r, m) else {
        return vec![Span::raw(" ".repeat(w))];
    };
    if w < PROG_W {
        return vec![cell(spans[2].content.trim(), w, spans[2].style)];
    }
    clip(spans, w - 1)
        .into_iter()
        .chain([Span::raw(" ")])
        .collect()
}

/// Widths of the table's columns; 0 for a hidden one.
#[derive(Clone, Copy)]
struct Widths {
    flow: usize,
    prog: usize,
    ctx: usize,
    model: usize,
    cost: usize,
    tok: usize,
}

impl Widths {
    fn new(rows: &[VisRow], m: &Model, cols: Columns, main_w: u16) -> Self {
        let on = |c: Col, w: usize| if cols.shows(c) { w } else { 0 };
        let mut w = Widths {
            flow: 0,
            prog: prog_width(rows, m, cols, main_w),
            ctx: on(Col::Ctx, CTX_W),
            model: on(
                Col::Model,
                if main_w < 100 {
                    MODEL_W_NARROW
                } else {
                    MODEL_W
                },
            ),
            cost: on(Col::Cost, COST_W),
            tok: on(Col::Tok, TOK_W),
        };
        let fixed = 1 + w.prog + w.ctx + w.model + w.cost + w.tok;
        w.flow = (main_w as usize).saturating_sub(fixed).max(20);
        w
    }
}

/// The color of a name's lead (its task number, canvas `Main` 2026-12-10): the row's state
/// color, dim while the agent rests.
fn lead_color(n: &Node) -> ratatui::style::Color {
    match n.disp {
        Disp::Working | Disp::Waiting | Disp::Unread | Disp::Failed => theme::glyph(n.disp).1,
        _ => DIM,
    }
}

/// A state's glyph and color in the table: an accepted cook's `✓` is dim (blue is `unread`).
fn state_glyph(d: Disp) -> (&'static str, ratatui::style::Color) {
    match theme::glyph(d) {
        (g, _) if d == Disp::Done => (g, DIM),
        g => g,
    }
}

/// One brigade row (canvas `Main`): a tenant's block has its color down the left edge, its
/// own row tinted with it; the caret and glyph, then the name (color means state: a cook's
/// is bold text color, a tenant's its chip) and title flow in one column; progress, context,
/// $ and tokens sit in fixed columns on the right.
/// `draft`: a draft is kept for writing to it, `✎` after the name (canvas `Thread`).
fn line(
    r: &VisRow,
    guide: &str,
    selected: bool,
    draft: bool,
    w: Widths,
    m: &Model,
) -> Line<'static> {
    let n = &r.node;
    let (g, gc) = match n.role {
        NodeRole::Tenant | NodeRole::Kitchen => ("○", DIM),
        NodeRole::Inspector => {
            let (g, c, _) = theme::checks_state(n.checks.as_ref());
            (g, c)
        }
        NodeRole::Rest => (" ", DIM),
        _ => state_glyph(n.disp),
    };
    // Color means state (canvas `Main`, 2026-12-28): a cook's blue was `unread`'s, the
    // inspector's amber `working`'s. Only the chef keeps its role's color.
    let name_style = match n.role {
        NodeRole::Chef | NodeRole::Kitchen => {
            fg(theme::role_color(n.role)).add_modifier(Modifier::BOLD)
        }
        NodeRole::Cook => fg(TEXT).add_modifier(Modifier::BOLD),
        _ => fg(DIM),
    };
    let mut flow = vec![
        Span::styled(guide.to_string(), fg(GUIDE)),
        Span::styled(caret(r), fg(DIM)),
        Span::raw(" "),
        Span::styled(format!("{g} "), fg(gc)),
    ];
    let chip = match n.role {
        NodeRole::Sous | NodeRole::Tenant => {
            theme::chip(n.tenant.as_ref().and_then(|t| m.badges.get(t)))
        }
        _ => vec![],
    };
    if chip.is_empty() {
        let name = if n.role == NodeRole::Inspector {
            "inspector"
        } else {
            n.name.as_str()
        };
        // A cook's name leads with its task number (`ACME-2786 brute-force-logs`): the lead
        // in the state color, the rest in the cook's. Names from before have no space.
        match name
            .split_once(' ')
            .filter(|_| matches!(n.role, NodeRole::Cook))
        {
            Some((lead, rest)) => {
                flow.push(Span::styled(format!("{lead} "), fg(lead_color(n))));
                flow.push(Span::styled(format!("{rest} "), name_style));
            }
            None => flow.push(Span::styled(format!("{name} "), name_style)),
        }
    } else {
        // One sous per tenant: its row shows only the tenant's chip in place of a name.
        flow.extend(chip);
        flow.push(Span::raw(" "));
    }
    if draft {
        flow.push(Span::styled("✎ ", fg(SOUS)));
    }
    // Messages waiting for its dialog to be answered (canvas `Main`, 2026-12-15).
    if n.queued > 0 {
        flow.push(Span::styled(format!("✉ {} ", n.queued), fg(SOUS)));
    }
    // What waits on the author below the chef, right after its name (spec 2026-12-13): in
    // red, before the title so a narrow column keeps it. A tenant's counts start with it.
    if matches!(n.role, NodeRole::Chef | NodeRole::Kitchen) && n.needs_below > 0 {
        flow.push(Span::styled(
            format!("● {} ", n.needs_below),
            fg(RED).add_modifier(Modifier::BOLD),
        ));
    }
    let summary = r.tally.filter(|_| r.summary);
    let width = |spans: &[Span]| spans.iter().map(|s| s.content.width()).sum::<usize>();
    match r.tally {
        Some(s) => {
            let counts = |short| {
                let mut c = summary_spans(&s, short);
                // A tenant without a sous says so (its title, `sous not started`, gave way).
                if n.role == NodeRole::Tenant {
                    c.push(Span::styled(" · not started", fg(DIM)));
                }
                c
            };
            // Too long for the column: the words go, then the last counts; the checks stay.
            let checks = check_spans(&s);
            let room = (w.flow - 1)
                .saturating_sub(width(&flow))
                .saturating_sub(width(&checks));
            let mut c = counts(false);
            if width(&c) > room {
                c = counts(true);
            }
            if width(&c) > room {
                // Whole counts go, with a sign that some did.
                let dot = |c: &[Span]| c.last().is_some_and(|s| s.content.trim() == "·");
                while c.len() > 1 && (width(&c) + 2 > room || dot(&c)) {
                    c.pop();
                }
                c.push(Span::styled(" …", fg(DIM)));
            }
            flow.extend(c);
            flow.extend(checks);
        }
        None if n.role == NodeRole::Rest => {
            // `3 at rest  ○ ACME-1  ✓ ACME-2`.
            flow.insert(
                flow.len() - 1,
                Span::styled(r.rest.len().to_string(), fg(DIM)),
            );
            flow.insert(flow.len() - 1, Span::raw(" "));
            for (d, lead) in &r.rest {
                let (g, c) = state_glyph(*d);
                flow.push(Span::styled(format!(" {g} "), fg(c)));
                flow.push(Span::styled(format!("{lead} "), fg(GUIDE)));
            }
        }
        None => {
            let title = match n.role {
                NodeRole::Inspector | NodeRole::Kitchen | NodeRole::Chef => n.title.clone(),
                _ => title_of(n),
            };
            flow.push(Span::styled(title, fg(DIM)));
        }
    }
    // The left edge: the selected row's cream bar, a red one on a row that needs the author,
    // else the rail of the tenant's block in its color.
    let badge = r.rail.as_ref().and_then(|t| m.badges.get(t));
    let (bar, bar_color) = match badge {
        _ if selected => ("▌", SOUS),
        _ if n.needs => ("▌", RED),
        Some(b) => ("▎", b.color),
        None => (" ", DIM),
    };
    let mut spans = vec![Span::styled(bar, fg(bar_color))];
    spans.extend(clip(flow, w.flow - 1));
    spans.push(Span::raw(" "));
    spans.extend(prog_spans(r, m, w.prog));
    if w.ctx > 0 {
        // A folded tenant's largest context is drawn on the default window.
        spans.extend(match summary {
            Some(s) => ctx_spans(s.ctx_k, None),
            None => ctx_spans(n.ctx_k, n.ctx_window_k),
        });
    }
    if w.model > 0 {
        spans.extend(if summary.is_some() {
            vec![Span::raw(" ".repeat(w.model))]
        } else {
            model_spans(n, w.model)
        });
    }
    let (cost, tok) = money_tok(n);
    if w.cost > 0 {
        spans.push(rcell(&cost, COST_W - 2, 2, fg(theme::GREEN)));
    }
    if w.tok > 0 {
        spans.push(rcell(&tok, TOK_W - 1, 1, fg(DIM)));
    }
    // The chip keeps its own colors; everything else takes the row's background, and a calm
    // row is dim (never the selected one).
    // A tenant with cooks: its row is a header, tinted in its color.
    let header = r.tally.is_some_and(|s| s.cooks > 0);
    let bg = if selected {
        Some(SELECTED_BG)
    } else if n.needs {
        Some(QUESTION_BG)
    } else {
        badge.filter(|_| header).map(|b| theme::tint(b.color))
    };
    let dim = !selected && calm(r);
    for (i, s) in spans.iter_mut().enumerate() {
        if s.style.bg.is_some() {
            continue;
        }
        if let Some(bg) = bg {
            s.style = s.style.bg(bg);
        }
        // The rail stays bright: it is the tenant's color, not the row's.
        if dim && i > 0 {
            s.style = s.style.add_modifier(Modifier::DIM);
        }
    }
    Line::from(spans)
}

/// The one-level path: the root's name, then each drilled node's (a tenant's by its id).
fn path(app: &App, m: &Model) -> String {
    let name = |n: &Node| match (&n.role, &n.tenant) {
        (NodeRole::Sous | NodeRole::Tenant, Some(t)) => t.clone(),
        _ => n.name.clone(),
    };
    fn find<'a>(n: &'a Node, k: &crate::tui::model::NodeKey) -> Option<&'a Node> {
        if &n.key == k {
            Some(n)
        } else {
            n.children.iter().find_map(|c| find(c, k))
        }
    }
    std::iter::once(name(&m.tree))
        .chain(app.drill.iter().filter_map(|k| find(&m.tree, k)).map(name))
        .collect::<Vec<_>>()
        .join(" › ")
}

/// One strip tab as drawn: where it starts on its line, its width (without the divider after
/// it), the item it picks (`None` is the chef), its spans, and the color of the thick rule
/// under it when it is the picked one.
pub(super) struct StripTab {
    x: u16,
    width: u16,
    item: Option<String>,
    spans: Vec<Span<'static>>,
    bar: Option<ratatui::style::Color>,
}

/// The strip's tabs by line (canvas `Tenants`): the chef, then the shown tenants, each
/// ` ● name ` (the tenant's letters, or its title in the full style) with a cell for the divider
/// after it. The picked tab is lit whole, its name bold; the other names are dimmed. One a
/// question waits in has the red wash. Wraps to as many lines as it needs.
fn strip_lines(app: &App, m: &Model, width: u16) -> Vec<Vec<StripTab>> {
    use crate::tui::app::{TenantStyle, strip_items, strip_node};
    use crate::tui::model::Dot;
    let mut out = vec![];
    for item in strip_items(app, m) {
        let Some(node) = strip_node(app, m, item.as_deref()) else {
            continue;
        };
        let (glyph, color) = match m.dot(&node) {
            Dot::Waiting => ("●", RED),
            Dot::Working => ("●", theme::WORKING),
            Dot::Unread => ("●", theme::DONE),
            Dot::Idle => ("○", theme::IDLE),
            Dot::AllDone => ("✓", DIM),
        };
        let picked = item == app.toggles.strip_pick;
        let ground = |s: St| {
            if picked {
                s.bg(theme::SELECTED_BG)
            } else if node.needs || node.needs_below > 0 {
                s.bg(QUESTION_BG)
            } else {
                s
            }
        };
        let (text, name_color) = match &item {
            None => (node.name.clone(), theme::CHEF),
            Some(t) => match m.badges.get(t) {
                Some(b) => (
                    if app.toggles.tenant_style == TenantStyle::Full {
                        b.title.clone()
                    } else {
                        b.text.clone()
                    },
                    b.color,
                ),
                None => (t.clone(), SOUS),
            },
        };
        let weight = if picked {
            Modifier::BOLD
        } else {
            Modifier::DIM
        };
        let spans = vec![
            Span::styled(format!(" {glyph} "), ground(fg(color))),
            Span::styled(text, ground(fg(name_color).add_modifier(weight))),
            Span::styled(" ", ground(St::default())),
        ];
        out.push((item, spans, picked.then_some(name_color)));
    }
    strip_pack(out, width)
}

/// Tabs (the item, its spans, the bar's color when picked) on as many lines as `width` needs.
pub(super) fn strip_pack(
    tabs: Vec<(
        Option<String>,
        Vec<Span<'static>>,
        Option<ratatui::style::Color>,
    )>,
    width: u16,
) -> Vec<Vec<StripTab>> {
    let mut lines: Vec<Vec<StripTab>> = vec![vec![]];
    let mut x = 0u16;
    for (item, spans, bar) in tabs {
        let w: u16 = spans.iter().map(|s| s.width() as u16).sum();
        if x > 0 && x + w + 1 > width {
            lines.push(vec![]);
            x = 0;
        }
        lines.last_mut().expect("one line at least").push(StripTab {
            x,
            width: w,
            item,
            spans,
            bar,
        });
        x += w + 1;
    }
    lines
}

/// The gap above one line of tabs, as tall to the eye as the one down to the rule: `╷` over
/// each divider, in its color, and over the picked tab the same thick bar as under it.
fn strip_gap(tabs: &[StripTab]) -> Line<'static> {
    let mut spans = vec![];
    for t in tabs {
        let w = t.width as usize;
        spans.push(match t.bar {
            Some(c) => Span::styled("━".repeat(w), fg(c)),
            None => Span::raw(" ".repeat(w)),
        });
        spans.push(Span::styled("╷", fg(strip_divider(t))));
    }
    Line::from(spans)
}

/// The color of the divider after a tab: the chef's is brighter.
fn strip_divider(t: &StripTab) -> ratatui::style::Color {
    if t.item.is_none() { GUIDE } else { BORDER }
}

/// The rule one line of tabs stands on, across the table: `┴` under each divider, a thick bar
/// in its color under the picked tab.
fn strip_rule(tabs: &[StripTab], width: u16) -> Line<'static> {
    let mut spans = vec![];
    for t in tabs {
        let w = t.width as usize;
        spans.push(match t.bar {
            Some(c) => Span::styled("━".repeat(w), fg(c)),
            None => Span::styled("─".repeat(w), fg(BORDER)),
        });
        spans.push(Span::styled("┴", fg(BORDER)));
    }
    let used = tabs.last().map_or(0, |t| t.x + t.width + 1);
    let rest = width.saturating_sub(used) as usize;
    spans.push(Span::styled("─".repeat(rest), fg(BORDER)));
    Line::from(spans)
}

/// Draws the strip at the top of `area`, a click on a tab being `target` of its item; the area
/// left under it.
pub(super) fn strip_draw(
    f: &mut Frame,
    area: Rect,
    lines: Vec<Vec<StripTab>>,
    hits: &mut Hits,
    target: fn(Option<String>) -> Target,
) -> Rect {
    let mut out = vec![];
    for tabs in lines {
        let rule = strip_rule(&tabs, area.width);
        out.push(strip_gap(&tabs));
        let y = area.y + out.len() as u16;
        let mut spans = vec![];
        for t in tabs {
            let divider = strip_divider(&t);
            hits.add(
                Rect {
                    x: area.x + t.x,
                    y,
                    width: t.width,
                    height: 1,
                },
                target(t.item),
            );
            spans.extend(t.spans);
            spans.push(Span::styled("│", fg(divider)));
        }
        out.push(Line::from(spans));
        out.push(rule);
    }
    let h = (out.len() as u16).min(area.height);
    f.render_widget(Paragraph::new(out), Rect { height: h, ..area });
    Rect {
        y: area.y + h,
        height: area.height - h,
        ..area
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let (main, side) = if area.width >= super::SIDE_PASS_MIN_WIDTH {
        let [a, b] = Layout::horizontal([Constraint::Min(80), Constraint::Length(44)]).areas(area);
        (a, Some(b))
    } else {
        (area, None)
    };
    let main = if app.toggles.levels == crate::tui::app::Levels::Tenants {
        let tabs = strip_lines(app, m, main.width);
        strip_draw(f, main, tabs, hits, Target::Strip)
    } else {
        main
    };
    let rows = visible(app, m);
    let gs = guides(&rows);
    let w = Widths::new(&rows, m, app.toggles.cols, main.width);
    // One level reads where it is (`orcha › acme`), like a folder's path.
    let first = match app.toggles.levels {
        crate::tui::app::Levels::One => path(app, m),
        crate::tui::app::Levels::All | crate::tui::app::Levels::Tenants => {
            "AGENT · TITLE".to_string()
        }
    };
    let mut head = vec![
        Span::styled(format!(" {}", fit(&first, w.flow)), fg(DIM)),
        Span::styled(
            fit(
                if w.prog >= PROG_W {
                    "PROGRESS"
                } else if w.prog > 0 {
                    "PROG"
                } else {
                    ""
                },
                w.prog,
            ),
            fg(DIM),
        ),
        Span::styled(fit("CTX", w.ctx), fg(DIM)),
        Span::styled(fit("MODEL", w.model), fg(DIM)),
    ];
    if w.cost > 0 {
        head.push(rcell("$ OWN / SUBTREE", COST_W - 2, 2, fg(DIM)));
    }
    if w.tok > 0 {
        head.push(rcell("TOK OWN / SUBTREE", TOK_W - 1, 1, fg(DIM)));
    }
    let header = Line::from(head);
    let sel = rows
        .iter()
        .position(|r| Some(&r.node.key) == app.sel_brigade.as_ref())
        .unwrap_or(0);
    // The lines of the list: a row each, and an empty one before a row with a gap.
    let list: Vec<Option<usize>> = rows
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.gap.then_some(None).into_iter().chain([Some(i)]))
        .collect();
    let sel = list.iter().position(|l| *l == Some(sel)).unwrap_or(0);
    let height = main.height.saturating_sub(1) as usize;
    let max = list.len().saturating_sub(height);
    let mut skip = app.brigade_top.get().min(max);
    if app.brigade_follows() {
        skip = skip.clamp(sel.saturating_sub(height.saturating_sub(1)), sel);
    }
    app.brigade_top.set(skip);
    app.brigade_max.set(max);
    let mut lines = vec![header];
    for (y, at) in list.iter().skip(skip).take(height).enumerate() {
        let y = main.y + 1 + y as u16;
        let Some(i) = *at else {
            lines.push(Line::default());
            continue;
        };
        let r = &rows[i];
        hits.add(
            Rect {
                x: main.x,
                y,
                width: main.width,
                height: 1,
            },
            Target::Row(r.node.key.clone()),
        );
        let draft = super::thread::draft_of(&r.node, app).is_some();
        let line = line(
            r,
            &gs[i],
            Some(&r.node.key) == app.sel_brigade.as_ref(),
            draft,
            w,
            m,
        );
        if let (Some(_), Some(t)) = (r.tally, &r.node.tenant)
            && let Some(at) = line.spans.iter().position(|s| s.content == CHECKS)
        {
            let end = line.spans[at + 1..]
                .iter()
                .take_while(|s| s.content.starts_with([' ']) && !s.content.trim().is_empty())
                .count();
            let w = |s: &[Span]| s.iter().map(|s| s.content.width() as u16).sum::<u16>();
            hits.add(
                Rect {
                    x: main.x + w(&line.spans[..at]),
                    y,
                    width: w(&line.spans[at..=at + end]),
                    height: 1,
                },
                Target::Checks(t.clone()),
            );
        }
        lines.push(line);
    }
    if rows.is_empty() {
        lines.push(Line::styled(" nothing matches the filter", fg(DIM)));
    } else if app.toggles.focus
        && rows
            .iter()
            .all(|r| !r.node.needs && r.node.needs_below == 0)
    {
        lines.push(Line::styled("      nothing needs you", fg(DIM)));
    }
    f.render_widget(Paragraph::new(lines), main);
    if let Some(side) = side {
        draw_side_pass(f, side, app, m, hits);
    }
}

/// The pass beside the table, as cards (canvas `Main`): the first, most urgent item framed in
/// red. A click opens it on the pass tab.
fn draw_side_pass(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_style(fg(BORDER))
        .style(St::default().bg(SIDE_BG));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let w = inner.width as usize;
    let count = format!("{} waiting · by priority ", m.pass.len());
    let title = " THE PASS";
    let gap = w.saturating_sub(title.len() + count.width());
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(title, fg(SOUS).add_modifier(Modifier::BOLD)),
            Span::raw(" ".repeat(gap)),
            Span::styled(count, fg(DIM)),
        ])),
        Rect { height: 1, ..inner },
    );
    let mut y = inner.y + 1;
    if m.pass.is_empty() {
        f.render_widget(
            Paragraph::new(Line::styled(" nothing waits for you", fg(DIM))),
            Rect {
                y,
                height: 1,
                ..inner
            },
        );
        return;
    }
    let card_w = inner.width.saturating_sub(2);
    for (i, r) in m.pass.iter().enumerate() {
        let text_w = card_w.saturating_sub(4) as usize;
        let mut text: Vec<String> = theme::wrap(&r.first_line, text_w);
        text.truncate(2);
        let h = text.len() as u16 + 4;
        if y + h > inner.bottom() {
            break;
        }
        let card = Rect {
            x: inner.x + 1,
            y,
            width: card_w,
            height: h,
        };
        let first = i == 0;
        let frame = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(fg(if first { RED } else { BORDER }))
            .padding(Padding::horizontal(1))
            .style(St::default().bg(if first { SELECTED_BG } else { PANEL_BG }));
        let body = frame.inner(card);
        let head = format!("{} {}", r.task.as_deref().unwrap_or(""), r.age);
        let chip = theme::chip(m.badges.get(&r.tenant));
        let chip_w: usize = chip.iter().map(|s| s.content.width()).sum();
        let who_w = (body.width as usize)
            .saturating_sub(2 + chip_w + r.tenant.width() + 3 + head.width() + 1);
        let mut first = vec![super::pass::dot(r, app)];
        first.extend(chip);
        first.extend([
            Span::styled(r.tenant.clone(), fg(SOUS)),
            Span::styled(" › ", fg(DIM)),
            Span::styled(fit(&r.who, who_w), fg(theme::COOK)),
            Span::styled(format!(" {head}"), fg(DIM)),
        ]);
        let mut lines = vec![Line::from(first)];
        lines.extend(text.into_iter().map(|t| Line::styled(t, fg(TEXT))));
        // `a` / `⏎` act on the selected table row, not on this card: only the click is promised.
        lines.push(Line::styled("click to answer", fg(DIM)));
        f.render_widget(frame, card);
        f.render_widget(Paragraph::new(lines), body);
        hits.add(card, Target::PassRow(r.qid));
        y += h;
    }
}
