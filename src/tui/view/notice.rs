//! A notice on the pass (canvas `PassNotice`): information from `kitchen notice`, nobody waits
//! on it. A blue `◇` and a calm frame where a question has red; amber once overdue. Its text is
//! markdown and scrolls between the title and the options, which always stay on the screen.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style as St};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::inspector::{button, buttons_left};
use super::pass::{Opt, Rows, answer_line, crumbs, framed, option, wrapped};
use crate::tui::app::{App, DraftKey, Hits, Target};
use crate::tui::markdown;
use crate::tui::model::{Model, NoticeRow};
use crate::tui::theme::{
    self, AMBER, BLUE, BORDER, COOK, DIM, PANEL_BG, SELECTED_BG, SOUS, TEXT, fit,
};

/// Rows of the text that stay on a low screen before the options lose their frames.
const MIN_BODY: usize = 4;

fn fg(c: Color) -> St {
    St::default().fg(c)
}

pub fn color(n: &NoticeRow) -> Color {
    if n.overdue { AMBER } else { BLUE }
}

/// A queue card: the head line, then the title in at most two rows.
pub fn card(n: &NoticeRow, w: usize, app: &App, m: &Model) -> Vec<Line<'static>> {
    let mut a = vec![if app.notice_sent(n.notice.id) {
        Span::styled("  ◌ ", fg(SOUS))
    } else {
        Span::styled("  ◇ ", fg(color(n)))
    }];
    a.extend(theme::chip(m.badges.get(&n.notice.tenant)));
    a.extend([
        Span::styled(n.notice.tenant.clone(), fg(SOUS)),
        Span::styled(" › ", fg(DIM)),
    ]);
    let end = if n.overdue {
        format!(" unread {}", n.age)
    } else {
        format!(" {}", n.age)
    };
    let used: usize = a.iter().map(|s| s.content.width()).sum();
    let room = w.saturating_sub(used + end.width());
    let who_w = n.who.width().min(room);
    a.push(Span::styled(fit(&n.who, who_w), fg(COOK)));
    a.push(Span::styled(
        fit(&format!(" {}", n.notice.task_id), room - who_w),
        fg(DIM),
    ));
    a.push(Span::styled(end, fg(DIM)));
    let mut title = theme::wrap(&n.notice.title, w);
    if title.len() > 2 {
        title.truncate(2);
        let keep = title[1].width().min(w.saturating_sub(2));
        title[1] = format!("{} …", fit(&title[1], keep));
    }
    std::iter::once(Line::from(a))
        .chain(title.into_iter().map(|t| Line::styled(t, fg(TEXT))))
        .collect()
}

/// The web addresses written in `text`, in order, each once.
fn urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut rest = text;
    while let Some(at) = [rest.find("https://"), rest.find("http://")]
        .into_iter()
        .flatten()
        .min()
    {
        rest = &rest[at..];
        // Up to a space or a mark no address ends with; a `)` ends it unless it opened inside
        // (`[text](address)`).
        let mut depth = 0;
        let end = rest
            .char_indices()
            .find(|&(_, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                depth < 0
                    || c.is_whitespace()
                    || c.is_control()
                    || matches!(c, '<' | '>' | '"' | '`' | '|' | ']')
            })
            .map_or(rest.len(), |(i, _)| i);
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_', '\'']);
        if crate::subtasks::is_web_url(url) && !out.iter().any(|u| u == url) {
            out.push(url.to_string());
        }
        // Past the scheme at least: `rest` always gets shorter.
        rest = &rest[end.max("http://".len())..];
    }
    out
}

/// The text and, under it, the links: the notice's own and those of the text that no row of
/// it shows whole. A row with a whole address opens it on a click.
fn body(n: &NoticeRow, w: usize) -> Rows {
    let inside = urls(&n.notice.body);
    let mut shown = vec![false; inside.len()];
    let mut rows: Rows = vec![];
    for r in markdown::render_cached(&n.notice.body, w, fg(TEXT)).iter() {
        let text: String = r.iter().map(|s| s.content.as_ref()).collect();
        let mut target = Target::NoticeBody;
        let mut longest = 0;
        for (i, u) in inside.iter().enumerate() {
            if text.contains(u.as_str()) {
                shown[i] = true;
                if u.len() > longest {
                    longest = u.len();
                    target = Target::Url(u.clone());
                }
            }
        }
        rows.push((Line::from(r.clone()), Some(target)));
    }
    let hidden = inside.iter().zip(&shown).filter(|(_, s)| !**s);
    let mut links: Vec<&String> = n.notice.links.iter().collect();
    for (u, _) in hidden {
        if !links.contains(&u) {
            links.push(u);
        }
    }
    if !links.is_empty() {
        rows.push((Line::raw(""), Some(Target::NoticeBody)));
    }
    for u in links {
        let text = format!("↗ {u}");
        let line = Span::styled(
            fit(&text, text.width().min(w)),
            fg(BLUE).add_modifier(Modifier::UNDERLINED),
        );
        rows.push((Line::from(line), Some(Target::Url(u.clone()))));
    }
    rows
}

/// What is under the text: the options, and the answer line (any notice takes words).
fn choices(n: &NoticeRow, app: &App, w: usize, compact: bool) -> Rows {
    let id = n.notice.id;
    let mut out: Rows = vec![];
    if app.notice_sent(id) {
        let rows = vec![vec![Span::styled(
            "◌ sending…",
            fg(SOUS).add_modifier(Modifier::BOLD),
        )]];
        framed(&mut out, "", rows, SOUS, PANEL_BG, w, None);
        return out;
    }
    for (i, o) in n.notice.options.iter().enumerate() {
        let k = i as u8 + 1;
        option(
            &mut out,
            Opt {
                n: k,
                text: o,
                checked: None,
                note: "",
            },
            w,
            compact,
            Some(Target::NoticeOption { id, n: k }),
        );
    }
    let hint = if n.notice.options.is_empty() {
        "write back"
    } else {
        "type your own answer"
    };
    answer_line(&mut out, app, &DraftKey::Notice(id), hint, w, compact);
    out
}

pub fn draw(f: &mut Frame, area: Rect, n: &NoticeRow, app: &App, m: &Model, hits: &mut Hits) {
    let w = area.width as usize;
    let room = usize::from(area.height);
    let mut head: Rows = vec![];
    let asker = crumbs(
        &mut head,
        m,
        &n.notice.tenant,
        n.notice.agent_id,
        Some(&n.who),
        w,
    );
    let when = if n.overdue {
        format!("unread for {}", n.age)
    } else {
        format!("sent {} ago", n.age)
    };
    let ctx = asker
        .and_then(|a| a.ctx_k)
        .map(|k| format!(" · ctx {k}k"))
        .unwrap_or_default();
    let meta = format!(
        "◇ notice #{} · {} · {when} · nobody waits for it{ctx}",
        n.notice.id, n.notice.task_id
    );
    let meta_color = if n.overdue { AMBER } else { DIM };
    wrapped(&mut head, None, &meta, fg(meta_color), w, None);
    let title = theme::wrap(&n.notice.title, w.saturating_sub(4))
        .into_iter()
        .map(|l| vec![Span::styled(l, fg(SOUS))])
        .collect();
    let frame = if n.overdue { AMBER } else { BORDER };
    framed(&mut head, "", title, frame, SELECTED_BG, w, None);

    let mut body = body(n, w);
    let mut buttons = vec![];
    if n.notice.options.is_empty() && !app.notice_sent(n.notice.id) {
        let mut b = button(n.lang.notice_read(), "⏎", false);
        b.fill();
        buttons.push((b, Target::PassKey('⏎')));
    }
    let buttons_h = if buttons.is_empty() { 0 } else { 3 };
    // A blank row parts the text from what is under it.
    let left = |c: &Rows| room.saturating_sub(head.len() + 1 + c.len() + buttons_h);
    let mut under = choices(n, app, w, false);
    if left(&under) < body.len().min(MIN_BODY) {
        under = choices(n, app, w, true);
    }
    let left = left(&under).max(1);
    let over = body.len() > left;
    // Cut short, the last row says how much is left.
    let shown = if over {
        left.saturating_sub(1).max(1)
    } else {
        body.len()
    };
    let max = body.len() - shown;
    app.notice_max.set(max);
    let from = app.notice_scroll().min(max);
    let mut rows = head;
    rows.extend(body.drain(from..from + shown));
    if over {
        let more = max - from;
        let hint = if more > 0 {
            format!("↓ {more} more rows · PgDn or the wheel")
        } else {
            "↑ PgUp or the wheel".into()
        };
        rows.push((
            Line::styled(fit(&hint, hint.width().min(w)), fg(DIM)),
            Some(Target::NoticeBody),
        ));
    }
    rows.push((Line::raw(""), None));
    rows.extend(under);

    for (i, (_, t)) in rows.iter().enumerate().take(room) {
        if let Some(t) = t {
            let y = area.y + i as u16;
            hits.add(
                Rect {
                    y,
                    height: 1,
                    ..area
                },
                t.clone(),
            );
        }
    }
    let mut lines: Vec<Line> = rows.into_iter().map(|(l, _)| l).collect();
    let y = area.y + lines.len() as u16;
    if !buttons.is_empty() && y + 3 <= area.bottom() {
        let at = Rect {
            x: area.x.saturating_sub(1),
            ..area
        };
        lines.extend(buttons_left(buttons, at, y, hits).into_iter().map(|mut l| {
            // `buttons_left` starts one column in; here the frame stands flush.
            l.spans.remove(0);
            l
        }));
    }
    f.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };

    use super::super::tests::{fg_at, inputs, question, render, render_hits, spot, text};
    use crate::ledger::{Notice, NoticeState, QKind};
    use crate::tui::app::{Act, App, Input, Tab, Toggles, on_key, on_mouse, on_paste};
    use crate::tui::model::{Model, NoticeIn, PassItem, build_model};
    use crate::tui::theme;

    /// Notice `id` of cook 7, sent at 10:55 (the model's now is 11:00).
    fn note(id: i64, options: &[&str]) -> NoticeIn {
        NoticeIn {
            notice: Notice {
                id,
                tenant: "acme".into(),
                agent_id: 7,
                task_id: "ACME-9".into(),
                title: format!("Finding number {id}"),
                body: "The limit is **live**:\n- see https://a.example/x, then go on".into(),
                options: options.iter().map(|o| o.to_string()).collect(),
                links: vec!["https://b.example/issue".into()],
                state: NoticeState::Unread,
                answer: None,
                created_at: "2026-11-21T10:55:00+00:00".into(),
                remind_at: "2026-11-21T14:55:00+00:00".into(),
                settled_at: None,
                order_id: None,
            },
            who: "cook7".into(),
            lang: crate::lang::Lang::Ru,
        }
    }

    fn overdue(mut n: NoticeIn) -> NoticeIn {
        n.notice.created_at = "2026-11-21T06:00:00+00:00".into();
        n.notice.remind_at = "2026-11-21T10:00:00+00:00".into();
        n
    }

    fn model(questions: &[i64], notices: Vec<NoticeIn>) -> Model {
        let mut i = inputs();
        i.human = questions
            .iter()
            .map(|q| question(*q, 7, QKind::Dialog))
            .collect();
        i.notices = notices;
        build_model(&i, true, None)
    }

    fn app(m: &Model, id: i64) -> App {
        let mut a = App::new(Toggles {
            tab: Tab::Pass,
            ..Default::default()
        });
        a.sel_notice = Some(id);
        a.sync(m);
        a
    }

    fn press(a: &mut App, m: &Model, c: KeyCode) -> Option<Act> {
        on_key(a, m, KeyEvent::new(c, KeyModifiers::NONE))
    }

    fn mouse(a: &mut App, m: &Model, on: &str, kind: MouseEventKind) -> Option<Act> {
        let (b, hits) = render_hits(a, m, 140, 40);
        let (column, row) = spot(&b, on, on);
        let ev = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        on_mouse(a, m, &hits, ev, Instant::now())
    }

    fn click(a: &mut App, m: &Model, on: &str) -> Option<Act> {
        mouse(a, m, on, MouseEventKind::Down(MouseButton::Left))
    }

    #[test]
    fn overdue_first_then_questions_then_the_rest_and_none_counts_as_a_question() {
        let m = model(
            &[1, 2],
            vec![note(9, &[]), note(8, &[]), overdue(note(3, &[]))],
        );
        use PassItem::{Notice as N, Question as Q};
        assert_eq!(m.pass_items(), [N(3), Q(1), Q(2), N(9), N(8)]);
        let bare = model(&[1, 2], vec![]);
        assert_eq!(m.totals.on_pass, bare.totals.on_pass);
        assert_eq!(m.rollup, bare.rollup);
        // The list walks through both kinds, and `n` wraps.
        let mut a = app(&m, 3);
        for want in [Q(1), Q(2), N(9), N(8), N(3)] {
            press(&mut a, &m, KeyCode::Char('n'));
            assert_eq!(a.pass_at(), Some(want));
        }
        let b = render(&a, &m, 140, 60);
        let t = text(&b);
        assert!(t.contains("the pass 2 ◇3"), "{t}");
        assert_eq!(fg_at(&b, "the pass 2 ◇3", "◇"), Some(theme::AMBER));
        assert_eq!(fg_at(&b, "unread 5h", "◇"), Some(theme::AMBER));
        assert!(t.contains("unread for 5h"), "{t}");
    }

    #[test]
    fn a_plain_notice_has_a_button_in_the_tenants_language_and_takes_words() {
        let m = model(&[], vec![note(9, &[])]);
        let mut a = app(&m, 9);
        let b = render(&a, &m, 140, 40);
        let t = text(&b);
        assert!(t.contains("Ознакомлен ⏎"), "{t}");
        assert!(t.contains("◇ notice #9 · ACME-9 · sent 5m ago"), "{t}");
        assert!(t.contains("The limit is live:"), "markdown: {t}");
        for no in ["Snooze", "Let sous", "type your own", "terminal"] {
            assert!(!t.contains(no), "{no}: {t}");
        }
        assert!(t.contains("write back"), "{t}");
        assert_eq!(b[spot(&b, "Ознакомлен", "Ознакомлен")].bg, theme::SOUS);
        for c in ['1', 's', 'z'] {
            assert_eq!(press(&mut a, &m, KeyCode::Char(c)), None, "{c}");
            assert_eq!(a.input, Input::None, "{c}");
        }
        assert_eq!(press(&mut a, &m, KeyCode::Enter), Some(Act::NoticeRead(9)));
        assert_eq!(click(&mut a, &m, "Ознакомлен"), Some(Act::NoticeRead(9)));
        for by_click in [false, true] {
            let opened = if by_click {
                click(&mut a, &m, "write back")
            } else {
                press(&mut a, &m, KeyCode::Char('i'))
            };
            assert_eq!(opened, None);
            on_paste(&mut a, "and the WAF?");
            assert_eq!(
                press(&mut a, &m, KeyCode::Enter),
                Some(Act::NoticeAnswer {
                    id: 9,
                    option: None,
                    text: Some("and the WAF?".into()),
                })
            );
        }
    }

    #[test]
    fn the_answer_of_an_order_takes_words_too() {
        let mut n = note(9, &[]);
        n.notice.order_id = Some(4);
        let m = model(&[], vec![n]);
        let mut a = app(&m, 9);
        let t = text(&render(&a, &m, 140, 40));
        assert!(
            t.contains("Ознакомлен ⏎") && t.contains("write back"),
            "{t}"
        );
        press(&mut a, &m, KeyCode::Char('i'));
        assert!(
            matches!(a.input, Input::Notice { id: 9, .. }),
            "{:?}",
            a.input
        );
        press(&mut a, &m, KeyCode::Char('x'));
        assert_eq!(
            press(&mut a, &m, KeyCode::Enter),
            Some(Act::NoticeAnswer {
                id: 9,
                option: None,
                text: Some("x".into()),
            })
        );
    }

    #[test]
    fn options_answer_by_key_and_click_and_i_types() {
        let m = model(&[], vec![note(9, &["Wait (Recommended)", "Ask again"])]);
        let mut a = app(&m, 9);
        let pick = |n| Act::NoticeAnswer {
            id: 9,
            option: Some(n),
            text: None,
        };
        assert_eq!(press(&mut a, &m, KeyCode::Char('1')), Some(pick(1)));
        assert_eq!(press(&mut a, &m, KeyCode::Char('3')), None);
        assert_eq!(press(&mut a, &m, KeyCode::Enter), None, "nothing chosen");
        assert_eq!(click(&mut a, &m, "Ask again"), Some(pick(2)));
        assert_eq!(click(&mut a, &m, "type your own answer"), None);
        on_paste(&mut a, "not\nnow");
        let act = press(&mut a, &m, KeyCode::Enter).unwrap();
        let own = Act::NoticeAnswer {
            id: 9,
            option: None,
            text: Some("not\nnow".into()),
        };
        assert_eq!(act, own);
        assert!(a.keep_unsent(&act), "a failed send keeps the text");
        assert!(text(&render(&a, &m, 140, 40)).contains("✎ not"));
    }

    #[test]
    fn an_act_goes_once_until_a_newer_model() {
        let mut m = model(&[1], vec![note(9, &[]), note(8, &[])]);
        let mut a = app(&m, 9);
        let act = press(&mut a, &m, KeyCode::Enter).unwrap();
        assert!(a.mark_sent(&act, &m));
        assert!(!a.mark_sent(&act, &m), "a second click");
        assert_eq!(press(&mut a, &m, KeyCode::Enter), None);
        let t = text(&render(&a, &m, 140, 40));
        assert!(t.contains("◌ sending…") && !t.contains("Ознакомлен"), "{t}");
        a.settle_notice(9, m.now + chrono::Duration::seconds(1));
        a.hold_sent(&mut m);
        assert!(a.notice_sent(9), "this model is older than the outcome");
        let mut next = model(&[1], vec![note(8, &[])]);
        next.now += chrono::Duration::seconds(2);
        a.hold_sent(&mut next);
        a.sync(&next);
        assert!(!a.notice_sent(9));
        assert_eq!(a.pass_at(), Some(PassItem::Notice(8)), "the next one");
    }

    #[test]
    fn links_open_on_a_click() {
        let m = model(&[], vec![note(9, &[])]);
        let mut a = app(&m, 9);
        let open = |u: &str| Some(Act::OpenUrl(u.into()));
        assert_eq!(
            click(&mut a, &m, "https://a.example"),
            open("https://a.example/x")
        );
        assert_eq!(
            click(&mut a, &m, "↗ https://b"),
            open("https://b.example/issue")
        );
        // An address the text cuts in two is listed whole under it.
        let long = format!("https://c.example/{}", "k".repeat(120));
        let mut n = note(9, &[]);
        n.notice.body = format!("here: {long}");
        let m = model(&[], vec![n]);
        assert_eq!(click(&mut a, &m, "↗ https://c"), open(&long));
    }

    #[test]
    fn a_long_text_scrolls_and_the_choices_stay() {
        let mut n = note(9, &["Wait", "Ask again"]);
        n.notice.body = (1..=80).map(|i| format!("line {i}.\n")).collect();
        let m = model(&[], vec![n, note(8, &[])]);
        let mut a = app(&m, 9);
        for h in [18, 24, 40] {
            let t = text(&render(&a, &m, 140, h));
            for has in ["line 1.", "more rows", "Wait", "Ask again", "type your own"] {
                assert!(t.contains(has), "{has} at {h} rows:\n{t}");
            }
        }
        mouse(&mut a, &m, "line 1.", MouseEventKind::ScrollDown);
        let t = text(&render(&a, &m, 140, 40));
        assert!(!t.contains("line 3.") && t.contains("line 4."), "{t}");
        assert_eq!(a.pass_at(), Some(PassItem::Notice(9)), "the wheel scrolls");
        for _ in 0..20 {
            press(&mut a, &m, KeyCode::PageDown);
        }
        let t = text(&render(&a, &m, 140, 40));
        assert!(
            t.contains("line 80.") && t.contains("https://b.example"),
            "{t}"
        );
        press(&mut a, &m, KeyCode::PageUp);
        assert!(!text(&render(&a, &m, 140, 40)).contains("https://b.example"));
        press(&mut a, &m, KeyCode::Char('n'));
        let t = text(&render(&a, &m, 140, 40));
        assert!(
            t.contains("The limit is live:"),
            "another one, its top: {t}"
        );
    }

    #[test]
    fn a_closed_sender_is_named() {
        let mut n = note(9, &[]);
        n.notice.agent_id = 70;
        n.who = "9 limits".into();
        let m = model(&[], vec![n]);
        let t = text(&render(&app(&m, 9), &m, 140, 40));
        assert!(t.contains("sous acme › 9 limits (closed)"), "{t}");
    }

    #[test]
    fn a_long_queue_keeps_the_selected_card_on_the_screen() {
        let m = model(&[1], (10..60).rev().map(|i| note(i, &[])).collect());
        let mut a = app(&m, 10);
        let t = text(&render(&a, &m, 140, 40));
        assert_eq!(
            t.matches("Finding number 10").count(),
            2,
            "card, detail: {t}"
        );
        a.sel_pass = Some(1);
        a.sync(&m);
        let t = text(&render(&a, &m, 140, 40));
        assert!(t.contains("Finding number 59"), "from the top: {t}");
    }

    #[test]
    fn urls_end_where_the_address_does() {
        let t = "See https://a.com/x, [the thread](https://b.com/p?q=1) and \
                 <http://c.com/w_(1)>.\n| https://a.com/x | https://d.com/\u{435}|\nhttps:// http://";
        assert_eq!(
            super::urls(t),
            [
                "https://a.com/x",
                "https://b.com/p?q=1",
                "http://c.com/w_(1)",
                "https://d.com/\u{435}"
            ]
        );
    }
}
