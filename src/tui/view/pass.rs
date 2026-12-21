//! The pass (canvas `Pass`): the queue on the left, the selected item on the right.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::inspector::envelope::Verdict;
use crate::ledger::{Phase, Purpose, QKind, RunRow};
use crate::tui::app::{App, Hits, Target};
use crate::tui::inspector::clock;
use crate::tui::model::{Model, Node, NodeKey, PassRow};
use crate::tui::theme::{self, AMBER, BORDER, DIM, GREEN, RED, SELECTED_BG, SOUS, TEXT, fit};

fn fg(c: Color) -> St {
    St::default().fg(c)
}

fn find<'a>(n: &'a Node, key: &NodeKey) -> Option<&'a Node> {
    if &n.key == key {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, key))
}

fn list_row(r: &PassRow, n: usize, selected: bool, w: usize, m: &Model) -> Vec<Line<'static>> {
    let dot = if r.undelivered { AMBER } else { RED };
    let chip = theme::chip(m.badges.get(&r.tenant));
    let chip_w: usize = chip.iter().map(|s| s.content.width()).sum();
    let mut a = vec![Span::styled(format!(" {n:>2} "), fg(DIM)), Span::styled("● ", fg(dot))];
    a.extend(chip);
    // A check question's run: its glyph after the age.
    let mark = question_run(m, r.qid).map(|q| run_mark(&q));
    let mark_w = if mark.is_some() { 2 } else { 0 };
    a.push(Span::styled(
        fit(&format!("{} › {} {} {}", r.tenant, r.who, r.task.as_deref().unwrap_or(""), r.age), w.saturating_sub(6 + chip_w + mark_w)),
        fg(TEXT),
    ));
    if let Some((g, c)) = mark {
        a.push(Span::styled(format!(" {g}"), fg(c)));
    }
    // A multi question reads `☑` before its text: several answers.
    let multi = m.questions.get(&r.qid).is_some_and(|q| q.shown_as() == QKind::Multi);
    let lead = if multi { "    ☑ " } else { "      " };
    let mut b = vec![Span::styled(fit(&format!("{lead}{}", r.first_line), w), fg(DIM))];
    if selected {
        for s in a.iter_mut().chain(b.iter_mut()).filter(|s| s.style.bg.is_none()) {
            s.style = s.style.bg(SELECTED_BG);
        }
    }
    vec![Line::from(a), Line::from(b)]
}

pub fn draw(f: &mut Frame, area: Rect, app: &App, m: &Model, hits: &mut Hits) {
    let [left, right] = Layout::horizontal([Constraint::Percentage(38), Constraint::Percentage(62)]).areas(area);
    let lw = left.width as usize;
    let mut lines = vec![Line::styled(fit(" order: tenant priority → age", lw), fg(DIM))];
    for (i, r) in m.pass.iter().enumerate() {
        let y = left.y + lines.len() as u16;
        if y < left.bottom() {
            let height = 2.min(left.bottom() - y);
            hits.add(Rect { x: left.x, y, width: left.width, height }, Target::PassRow(r.qid));
        }
        lines.extend(list_row(r, i + 1, Some(r.qid) == app.sel_pass, lw, m));
    }
    if m.pass.is_empty() {
        lines.push(Line::styled(" nothing waits for you", fg(DIM)));
    }
    if !m.delegated.is_empty() {
        lines.push(Line::styled(" sous deciding", fg(DIM).add_modifier(Modifier::BOLD)));
        for r in &m.delegated {
            lines.push(Line::styled(
                fit(&format!("    {} › {} {} · sous deciding", r.tenant, r.who, r.task.as_deref().unwrap_or("")), lw),
                fg(DIM),
            ));
        }
    }
    if m.snoozed > 0 {
        lines.push(Line::styled(format!(" +{} snoozed", m.snoozed), fg(DIM)));
    }
    f.render_widget(Paragraph::new(lines), left);
    let block = Block::default().borders(Borders::LEFT).border_style(fg(BORDER));
    let inner = block.inner(right);
    f.render_widget(block, right);
    if let Some(r) = m.pass.iter().find(|r| Some(r.qid) == app.sel_pass) {
        // One entry per screen row (wrapped here, not by the widget), so a row's target is
        // exactly where it is drawn.
        let rows = detail(r, app, m, inner.width as usize);
        for (i, (_, t)) in rows.iter().enumerate() {
            let y = inner.y + i as u16;
            if let Some(t) = t
                && y < inner.bottom()
            {
                hits.add(Rect { x: inner.x, y, width: inner.width, height: 1 }, t.clone());
            }
        }
        f.render_widget(Paragraph::new(rows.into_iter().map(|(l, _)| l).collect::<Vec<_>>()), inner);
    }
}

/// Wrap `text` into rows of `style`, the first after `lead` and the rest indented as wide.
fn wrapped(out: &mut Rows, lead: Option<Span<'static>>, text: &str, style: St, w: usize, target: Option<Target>) {
    let indent = lead.as_ref().map_or(0, |l| l.content.width());
    for (i, piece) in theme::wrap(text, w.saturating_sub(indent)).into_iter().enumerate() {
        let head = match (&lead, i) {
            (Some(l), 0) => l.clone(),
            _ => Span::raw(" ".repeat(indent)),
        };
        out.push((Line::from(vec![head, Span::styled(piece, style)]), target.clone()));
    }
}

type Rows = Vec<(Line<'static>, Option<Target>)>;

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
    let s = m.insp.states.iter().find(|s| s.question_id == Some(qid) || s.report_qid == Some(qid))?;
    if m.insp.jobs.iter().any(|j| j.tenant == s.tenant && j.id == s.job && j.run_requested) {
        return Some(QRun::Requested);
    }
    let asked = chrono::DateTime::parse_from_rfc3339(&q.asked_at).ok()?.with_timezone(&chrono::Utc);
    let r = m
        .insp
        .runs
        .get(&(s.tenant.clone(), s.job.clone()))?
        .iter()
        .find(|r| r.started_at >= asked && matches!(r.purpose, Purpose::Script | Purpose::Agent) && r.phase != Phase::Skipped)?;
    Some(match r.phase {
        Phase::Queued | Phase::Script | Phase::Agent => QRun::Running(r),
        _ => {
            let msg = m.insp.results.get(&r.id).and_then(|rs| {
                let mine = rs.iter().find(|(c, ..)| c.check == s.check);
                mine.or_else(|| rs.iter().find(|(c, ..)| c.verdict != Verdict::Pass)).map(|(c, ..)| c.message.as_str())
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
        QRun::Requested => (format!("{glyph} run requested · the bus starts it within 10s · a PASS closes this"), None),
        QRun::Running(r) => (format!("{glyph} run #{} running since {} · a PASS closes this", r.id, clock(r.started_at, now)), None),
        QRun::Done(r, msg) => {
            let v = r.verdict.map_or("UNKNOWN", |v| v.as_str());
            let at = clock(r.ended_at.unwrap_or(r.started_at), now);
            let tail = if r.verdict == Some(Verdict::Pass) { "recovered" } else { "the question stays: ack it, or fix and run again" };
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

fn detail(r: &PassRow, app: &App, m: &Model, w: usize) -> Rows {
    let plain = |l: Line<'static>| (l, None);
    let mut out: Rows = vec![];
    let asker = find(&m.tree, &NodeKey::Agent(r.agent_id));
    let sous = m.tree.children.iter().find(|t| t.tenant.as_deref() == Some(r.tenant.as_str()));
    let mut crumbs = vec![m.tree.name.clone()];
    if let Some(s) = sous {
        crumbs.push(format!("sous {}", s.name));
    }
    if let Some(a) = asker
        && sous.is_none_or(|s| s.key != a.key)
    {
        crumbs.push(format!("{} {}", theme::role_tag(a.role), a.name));
    }
    wrapped(&mut out, None, &crumbs.join(" › "), fg(SOUS).add_modifier(Modifier::BOLD), w, None);
    if let Some(a) = asker {
        if let Some(t) = &a.task_id {
            wrapped(&mut out, None, &format!("{t} · {}", a.title), fg(TEXT), w, None);
        }
        let ctx = a.ctx_k.map(|k| format!(" · ctx {k}k")).unwrap_or_default();
        let money = theme::pair(&theme::money(a.cost_own), &theme::money(a.cost_tree));
        wrapped(&mut out, None, &format!("asked {} ago · {money}{ctx}", r.age), fg(DIM), w, None);
    }
    out.push(plain(Line::raw("")));
    let Some(q) = m.questions.get(&r.qid) else { return out };
    if r.undelivered {
        let text = format!("{} · decided, not delivered to the sous", q.text);
        wrapped(&mut out, None, &text, fg(AMBER).add_modifier(Modifier::BOLD), w, None);
        out.push(plain(Line::styled("⏎ resend the decision", fg(DIM))));
        return out;
    }
    for l in q.text.lines() {
        wrapped(&mut out, None, l, fg(TEXT).add_modifier(Modifier::BOLD), w, None);
    }
    out.push(plain(Line::raw("")));
    let run = question_run(m, r.qid);
    if let Some(run) = &run {
        run_strip(&mut out, run, m.now, w);
    }
    // An `ask` whose answer came back undelivered (canvas `Pass` prop `ask`): why, the answer
    // kept, and kitchen's options instead of the agent's (answered already).
    if q.kind == QKind::Ask && q.status == crate::ledger::QStatus::DeliveryFailed {
        let (glyph, color, head, tail) = match q.raw.as_deref() {
            Some(crate::bus::ASK_UNKNOWN) => (
                "◌",
                AMBER,
                "may have been delivered: the bus stopped while sending it",
                " · look at the agent's thread before you resend",
            ),
            Some(crate::bus::ASK_CLOSED) => ("✕", RED, "answer not delivered: the agent closed", ""),
            _ => ("✕", RED, "answer not delivered: the agent moved to another task", ""),
        };
        wrapped(&mut out, None, &format!("{glyph} {head}"), fg(color), w, None);
        let kept = format!("your answer: {}{tail}", q.answer.as_deref().unwrap_or("—"));
        wrapped(&mut out, None, &kept, fg(DIM), w, None);
        out.push(plain(Line::raw("")));
        let answerable = !r.delegated;
        for (i, o) in ["Resend to the agent", "Hand it to the sous", "Drop it"].into_iter().enumerate() {
            let lead = Span::styled(format!("{}  ", i + 1), fg(SOUS).add_modifier(Modifier::BOLD));
            let target = answerable.then(|| Target::PassOption { qid: r.qid, n: i as u8 + 1 });
            wrapped(&mut out, Some(lead), o, fg(TEXT), w, target);
        }
        out.push(plain(Line::raw("")));
        let hint = if r.delegated { "with the sous · o open in herdr · z snooze" } else { "1-3 or click · o open in herdr · z snooze 30m" };
        wrapped(&mut out, None, hint, fg(DIM), w, None);
        return out;
    }
    // Terminal lines are cut, not wrapped: they are a picture of the screen.
    let screen_line = |l: &str| plain(Line::styled(fit(&format!("│ {l}"), w), fg(DIM)));
    match q.shown_as() {
        QKind::Raw => {
            for l in q.raw.as_deref().unwrap_or_default().lines().rev().take(12).collect::<Vec<_>>().into_iter().rev() {
                out.push(screen_line(l));
            }
            out.push(plain(Line::raw("")));
            wrapped(&mut out, None, "not a dialog: answer it in Herdr: o open · z snooze", fg(AMBER), w, None);
        }
        QKind::Dialog | QKind::Check | QKind::Proposal | QKind::Ask => {
            let answerable = !r.delegated;
            for (i, o) in q.options.iter().enumerate() {
                let lead = Span::styled(format!("{}  ", i + 1), fg(SOUS).add_modifier(Modifier::BOLD));
                let target = answerable.then(|| Target::PassOption { qid: r.qid, n: i as u8 + 1 });
                // The run-now option says when its run is on the way.
                let o = match &run {
                    Some(QRun::Requested) if crate::inspector::answer::is_run_now(o) => format!("{o}  ◌ requested"),
                    Some(QRun::Running(_)) if crate::inspector::answer::is_run_now(o) => format!("{o}  ● running"),
                    _ => o.clone(),
                };
                wrapped(&mut out, Some(lead), &o, fg(TEXT), w, target);
            }
            if q.type_option.is_some() {
                out.push(plain(Line::styled("i  type your own answer", fg(DIM))));
            }
            out.push(plain(Line::raw("")));
            let hint = if r.delegated {
                "with the sous · o open in herdr · z snooze"
            } else if q.kind == QKind::Proposal {
                "1-9 or click answer · i type · o open the sous in herdr · z snooze 30m"
            } else {
                "1-9 or click answer · i type · o open in herdr · s let sous decide · z snooze 30m · y select text"
            };
            wrapped(&mut out, None, hint, fg(DIM), w, None);
        }
        QKind::Multi => {
            // Checkboxes: toggled on the board, sent together (canvas `Pass` prop `multi`).
            let answerable = !r.delegated;
            let on = app.multi_checked(r.qid);
            for (i, o) in q.options.iter().enumerate() {
                let n = i as u8 + 1;
                let checked = on.contains(&n);
                let lead = Line::from(vec![
                    Span::styled(format!("{n}  "), fg(SOUS).add_modifier(Modifier::BOLD)),
                    Span::styled(if checked { "[x] " } else { "[ ] " }, fg(if checked { GREEN } else { DIM })),
                ]);
                let target = answerable.then_some(Target::PassOption { qid: r.qid, n });
                let pieces = theme::wrap(o, w.saturating_sub(7));
                for (j, piece) in pieces.into_iter().enumerate() {
                    let mut line = if j == 0 { lead.clone() } else { Line::raw("       ") };
                    line.spans.push(Span::styled(piece, fg(TEXT)));
                    out.push((line, target.clone()));
                }
            }
            if q.type_option.is_some() {
                out.push(plain(Line::styled("i  add a text: it goes with the checked ones", fg(DIM))));
            }
            out.push(plain(Line::raw("")));
            let hint = if r.delegated {
                "with the sous · o open in herdr · z snooze"
            } else {
                "several answers · 1-9 or click toggle · ⏎ send checked · i add text · o open in herdr · s let sous decide · z snooze 30m"
            };
            wrapped(&mut out, None, hint, fg(DIM), w, None);
        }
        QKind::Plan => {
            let unchecked = app.plan_unchecked.get(&r.qid);
            for it in m.plan_items.get(&r.qid).map(Vec::as_slice).unwrap_or_default() {
                let on = unchecked.is_none_or(|u| !u.contains(&it.idx));
                let model = it.model.as_ref().map(|m| format!(" ({m})")).unwrap_or_default();
                let head = format!("{} {}{model}", it.idx, crate::plan::item_label(&it.task_id, &it.name));
                let tail = format!(
                    "  {}{}",
                    it.title.clone().unwrap_or_default(),
                    it.note.as_ref().map(|n| format!(" — {n}")).unwrap_or_default()
                );
                // One row per item: the tail is cut to the width.
                let tail_w = w.saturating_sub(4 + head.width());
                out.push((
                    Line::from(vec![
                        Span::styled(if on { "[x] " } else { "[ ] " }, fg(if on { theme::GREEN } else { DIM })),
                        Span::styled(head, fg(TEXT)),
                        Span::styled(fit(&tail, tail_w), fg(DIM)),
                    ]),
                    Some(Target::PlanItem { qid: r.qid, idx: it.idx }),
                ));
            }
            out.push(plain(Line::raw("")));
            let hint = "1-9 or click toggle · space all · ⏎ approve checked · e return with comment · x reject · z snooze";
            wrapped(&mut out, None, hint, fg(DIM), w, None);
        }
    }
    if let Some((qid, screen)) = &app.screen
        && *qid == r.qid
        && q.kind != QKind::Raw
    {
        out.push(plain(Line::raw("")));
        out.push(plain(Line::styled("terminal · last lines", fg(DIM).add_modifier(Modifier::BOLD))));
        for l in screen.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev() {
            out.push(screen_line(l));
        }
    }
    out
}
