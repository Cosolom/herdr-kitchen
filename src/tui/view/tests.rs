//! Rendering tests on ratatui's `TestBackend`: strings and colors only.

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::Color;

use crate::config::Autonomy;
use crate::ledger::{Agent, QKind, QStatus, Question, Role};
use crate::tui::app::{App, Levels, Tab, Toggles, View};
use crate::tui::model::{Inputs, Model, TenantView, build_model};
use crate::tui::theme;

pub fn render(app: &App, m: &Model, w: u16, h: u16) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| {
        super::draw(f, app, m);
    })
    .unwrap();
    t.backend().buffer().clone()
}

pub fn lines(b: &Buffer) -> Vec<String> {
    (0..b.area.height)
        .map(|y| {
            (0..b.area.width)
                .map(|x| b[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect()
}

pub fn text(b: &Buffer) -> String {
    lines(b).join("\n")
}

/// Foreground color of the first cell where `needle` starts on a line containing `line_has`.
pub fn fg_at(b: &Buffer, line_has: &str, needle: &str) -> Option<Color> {
    let ls = lines(b);
    let y = ls.iter().position(|l| l.contains(line_has))?;
    let line = &ls[y];
    let byte = line.find(needle)?;
    let x = unicode_width::UnicodeWidthStr::width(&line[..byte]) as u16;
    Some(b[(x, y as u16)].fg)
}

pub fn agent(id: i64, role: Role, tenant: Option<&str>, parent: Option<i64>) -> Agent {
    Agent {
        id,
        tenant: tenant.map(String::from),
        role,
        parent_id: parent,
        pane_id: format!("p{id}"),
        session_id: None,
        name: format!("{}{id}", role.as_str()),
        task_id: (role == Role::Cook).then(|| format!("T-{id}")),
        title: (role == Role::Cook).then(|| format!("task number {id}")),
        state: "working".into(),
        cost_usd: 0.0,
        created_at: "2026-11-21T10:00:00+00:00".into(),
        closed_at: None,
        tokens: None,
        ctx_k: None,
        ctx_peak_k: None,
        job: None,
        model: None,
        effort: None,
        kind: "claude".into(),
        ctx_window: None,
    }
}

pub fn question(id: i64, agent_id: i64, kind: QKind) -> Question {
    Question {
        id,
        tenant: "acme".into(),
        agent_id,
        owner: "human".into(),
        kind,
        text: "Block the three IPs in the WAF?\nThey hammer /user/login.".into(),
        options: if kind == QKind::Dialog {
            vec!["Yes, block".into(), "Rate limit".into()]
        } else {
            vec![]
        },
        type_option: (kind == QKind::Dialog).then_some(3),
        raw: (kind == QKind::Raw).then(|| "Allow write to /etc/hosts?\n1. Yes\n2. No".into()),
        status: QStatus::Open,
        answer: None,
        asked_at: "2026-11-21T10:54:00+00:00".into(),
        snooze_until: None,
        notified_at: None,
        decision_delivered_at: None,
        multi: false,
    }
}

pub fn tenant(id: &str) -> TenantView {
    TenantView {
        id: id.into(),
        priority: 1,
        autonomy: Autonomy::Command,
        max_cooks: 3,
        active_cooks: 2,
        budget_usd: 120.0,
        spent_today: Some(58.97),
        tokens_today: Some(14_600_000),
        retro_k: 200,
        badge: None,
        color: None,
        about: None,
        title: None,
        group: None,
    }
}

/// The tenant chip (`AC` on the tenant's color, dark text) at the first `AC` on the line.
fn chip_at(b: &Buffer, line_has: &str) -> (Color, Color) {
    let (x, y) = spot(b, line_has, "AC");
    (b[(x, y)].bg, b[(x, y)].fg)
}

#[test]
fn tenant_chips_on_rows_cards_pass_and_history() {
    let acme = (theme::PALETTE[0], theme::BG);
    let t = render(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    assert_eq!(chip_at(&t, "needs you ·"), acme, "sous row in the table");
    assert_eq!(chip_at(&t, "acme › cook7"), acme, "pass beside the table");
    let c = render(&cards(crate::tui::app::Style::C), &model(), 120, 40);
    assert_eq!(chip_at(&c, "●  ACM  ─"), acme, "card title");
    let m = pass_model(vec![question(1, 7, QKind::Dialog)]);
    let p = render(&pass_app(&m), &m, 140, 40);
    assert_eq!(chip_at(&p, "› cook7 T-7"), acme, "pass list");
    let mut i = inputs();
    i.history = vec![crate::ledger::TaskRow {
        tenant: "acme".into(),
        task_id: "T-1".into(),
        title: None,
        status: "done".into(),
        agent_id: None,
        retro: None,
        started_at: "2026-11-21T09:00:00+00:00".into(),
        ended_at: None,
        cost_usd: None,
        tokens: None,
        ctx_peak_k: None,
        r#ref: None,
        short: None,
        accepted_at: None,
    }];
    let m = build_model(&i, true, None);
    let h = render(
        &App::new(Toggles {
            tab: Tab::History,
            ..Default::default()
        }),
        &m,
        140,
        30,
    );
    assert_eq!(chip_at(&h, "T-1"), acme, "history tenant column");
}

/// chef 1; acme: sous 5, cooks 7 (waiting, commis 9) and 8; nova without sous.
pub fn inputs() -> Inputs {
    let mut sous = agent(5, Role::Sous, Some("acme"), None);
    sous.cost_usd = 3.10;
    let mut c7 = agent(7, Role::Cook, Some("acme"), Some(5));
    c7.cost_usd = 27.65;
    c7.tokens = Some(3_900_000);
    c7.ctx_k = Some(112);
    c7.model = Some("claude-opus-5-5".into());
    c7.effort = Some("xhigh".into());
    let c8 = agent(8, Role::Cook, Some("acme"), Some(5));
    let mut commis = agent(9, Role::Commis, Some("acme"), Some(7));
    commis.tokens = Some(400_000);
    commis.model = Some("claude-haiku-5-5".into());
    commis.effort = Some("low".into());
    let mut nova = tenant("nova");
    nova.spent_today = None;
    nova.tokens_today = None;
    nova.active_cooks = 0;
    Inputs {
        agents: vec![agent(1, Role::Chef, None, None), sous, c7, c8],
        commis: vec![commis],
        human: vec![question(1, 7, QKind::Dialog)],
        tenants: vec![tenant("acme"), nova],
        now: "2026-11-21T11:00:00+00:00".parse().unwrap(),
        ..Default::default()
    }
}

pub fn model() -> Model {
    build_model(&inputs(), true, None)
}

pub fn app(tab: Tab, view: View) -> App {
    let mut a = App::new(Toggles {
        tab,
        view,
        ..Default::default()
    });
    a.sync(&model());
    a
}

#[test]
fn header_shows_totals_and_pass_count() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 240, 30);
    // The header is three rows (canvas `Cards`): segment frames above and below the text row.
    let top = &lines(&b)[1];
    assert!(top.contains("kitchen"), "{top}");
    assert!(top.contains("the pass 1"), "{top}");
    assert!(top.contains("$58.97 of $240.00"), "{top}");
    assert!(top.contains("14.6M tok"), "{top}");
    assert!(top.contains("2 cooks"), "{top}");
    assert!(top.contains("● 1 on the pass"), "{top}");
    assert_eq!(
        fg_at(&b, "on the pass", "● 1 on the pass"),
        Some(theme::RED)
    );
}

#[test]
fn bus_down_banner_red() {
    let m = build_model(&inputs(), false, None);
    let b = render(&app(Tab::Brigade, View::Table), &m, 120, 30);
    assert_eq!(
        fg_at(&b, "bus down", "bus down"),
        Some(theme::RED),
        "{}",
        text(&b)
    );
    assert!(
        !text(&render(&app(Tab::Brigade, View::Table), &model(), 120, 30)).contains("bus down")
    );
}

#[test]
fn herdr_stale_banner_amber() {
    let m = build_model(&inputs(), true, Some(std::time::Duration::from_secs(12)));
    let b = render(&app(Tab::Brigade, View::Table), &m, 120, 30);
    assert_eq!(
        fg_at(&b, "herdr not responding", "herdr not responding"),
        Some(theme::AMBER),
        "{}",
        text(&b)
    );
    assert!(text(&b).contains("12s"));
}

#[test]
fn table_guides_match_canvas() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    let ls = lines(&b);
    let row = |needle: &str| {
        ls.iter()
            .find(|l| l.contains(needle))
            .cloned()
            .unwrap_or_default()
    };
    // In a tenant's block only a commis has a guide, an elbow under its cook.
    assert!(row("commis9").contains("▎  └─"), "{}", row("commis9"));
    for needle in ["task number 7", "task number 8", "NOV", "needs you ·"] {
        let r = row(needle);
        assert!(!r.contains("├─") && !r.contains("└─"), "{r}");
    }
    // One level keeps them: its rows are a folder's.
    let mut a = app(Tab::Brigade, View::Table);
    a.toggles.levels = Levels::One;
    let ls = lines(&render(&a, &model(), 160, 30));
    let nova = ls.iter().find(|l| l.contains("NOV")).unwrap();
    assert!(nova.contains("└─"), "{nova}");
}

// ----- tenant blocks (canvas `Main`, 2026-12-28; spec 2026-12-28 tenant blocks) -----

/// acme with two more cooks, 20 and 21, that rest; the cook 8 works.
fn block_inputs() -> Inputs {
    let mut i = inputs();
    for id in [20, 21] {
        let mut c = agent(id, Role::Cook, Some("acme"), Some(5));
        c.state = "idle".into();
        c.name = format!("ACME-{id} short{id}");
        i.agents.push(c);
    }
    i
}

fn table_app(m: &Model) -> App {
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        view: View::Table,
        ..Default::default()
    });
    a.sync(m);
    a
}

#[test]
fn a_tenant_block_has_a_rail_a_tinted_header_and_gaps() {
    let m = build_model(&block_inputs(), true, None);
    let a = table_app(&m);
    let b = render(&a, &m, 130, 30);
    let t = text(&b);
    let acme = theme::PALETTE[0];
    let (_, head) = spot(&b, " ACM ", "● 1 needs you");
    let (_, last) = spot(&b, "at rest", "at rest");
    for y in head..=last {
        let c = &b[(0, y)];
        let want = if lines(&b)[y as usize].contains("task number 7") {
            ("▌", theme::RED)
        } else {
            ("▎", acme)
        };
        assert_eq!((c.symbol(), c.fg), want, "line {y}\n{t}");
    }
    assert_eq!(b[(60, head)].bg, theme::tint(acme), "the header is tinted");
    let (x, y) = spot(&b, "task number 8", "task number 8");
    assert_ne!(b[(x, y)].bg, theme::tint(acme), "its cooks are not");
    let ls = lines(&b);
    for y in [head - 1, last + 1] {
        assert_eq!(ls[y as usize].trim(), "", "an empty line at {y}\n{t}");
    }
    let (x, y) = spot(&b, "NOV", "NOV");
    assert_eq!(y, last + 2, "{t}");
    assert_eq!(b[(0, y)].symbol(), "▎");
    assert_ne!(b[(x + 8, y)].bg, theme::tint(theme::PALETTE[1]), "no cooks");
}

#[test]
fn a_tenant_row_reads_its_cooks_by_state_and_its_checks() {
    let mut i = insp::insp_inputs();
    i.agents
        .extend(block_inputs().agents.into_iter().filter(|a| a.id >= 20));
    let m = build_model(&i, true, None);
    let a = table_app(&m);
    let b = render(&a, &m, 200, 30);
    let row = |b: &Buffer| {
        lines(b)
            .into_iter()
            .find(|l| l.contains(" ACM ") && l.contains("checks"))
            .unwrap_or_else(|| panic!("{}", text(b)))
    };
    let r = row(&b);
    assert!(
        r.contains("● 1 needs you · ● 1 working · ○ 2 idle   checks ✕ 2"),
        "{r}"
    );
    // Too narrow for the words: they go, then the last counts; the checks stay.
    let r = row(&render(&a, &m, 160, 30));
    assert!(r.contains("● 1 · ● 1 · ○ 2   checks ✕ 2"), "{r}");
    let r = row(&render(&a, &m, 100, 30));
    assert!(r.contains("● 1 ") && r.contains("…   checks ✕ 2"), "{r}");
    // A click on the checks is the inspector's, beside them the row's.
    let (b, h) = render_hits(&a, &m, 200, 30);
    let at = |needle: &str| hit_at(&b, &h, "checks ✕", needle);
    let checks = Some(Target::Checks("acme".into()));
    assert_eq!(at("checks"), checks);
    assert_eq!(at("✕ 2"), checks);
    assert_eq!(at("idle"), Some(Target::Row(NodeKey::Agent(5))));
}

#[test]
fn the_rest_row_names_the_calm_cooks() {
    let m = build_model(&block_inputs(), true, None);
    let mut a = table_app(&m);
    let find = |a: &App, needle: &str| {
        lines(&render(a, &m, 130, 30))
            .into_iter()
            .find(|l| l.contains(needle))
    };
    let r = find(&a, "at rest").unwrap();
    assert!(r.contains("▸   2 at rest  ○ ACME-20  ○ ACME-21"), "{r}");
    assert!(!r.contains(" — "), "no money, no model: {r}");
    assert_eq!(find(&a, "short20"), None);
    a.sel_brigade = Some(NodeKey::Rest("acme".into()));
    a.sync(&m);
    let b = render(&a, &m, 130, 30);
    assert!(text(&b).contains("⏎ unfold"), "{}", text(&b));
    crate::tui::app::on_key(
        &mut a,
        &m,
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Enter),
    );
    let r = find(&a, "at rest").unwrap();
    assert!(r.contains("▾   2 at rest"), "{r}");
    assert!(find(&a, "short20").is_some());
}

#[test]
fn rows_under_a_gap_are_hit_where_they_are_drawn() {
    let m = build_model(&block_inputs(), true, None);
    let a = table_app(&m);
    let (b, h) = render_hits(&a, &m, 130, 30);
    for (needle, key) in [
        (" ACM ", NodeKey::Agent(5)),
        ("task number 8", NodeKey::Agent(8)),
        ("NOV", NodeKey::Tenant("nova".into())),
    ] {
        assert_eq!(hit_at(&b, &h, needle, needle), Some(Target::Row(key)));
    }
    let (x, y) = spot(&b, " ACM ", " ACM ");
    assert_eq!(h.at(x, y - 1), None, "nothing to click in a gap");
}

#[test]
fn a_low_table_shows_the_last_row_past_the_gaps() {
    let m = build_model(&block_inputs(), true, None);
    let mut a = table_app(&m);
    a.toggles.thread = crate::tui::app::ThreadSize::Hide;
    a.sel_brigade = Some(NodeKey::Tenant("nova".into()));
    a.sync(&m);
    let t = text(&render(&a, &m, 130, 12));
    assert!(t.contains("NOV"), "{t}");
    assert!(!t.contains("chef1"), "scrolled: {t}");
}

#[test]
fn waiting_row_red_glyph_and_count() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 120, 30);
    // Table rows carry the title; the side pass mentions cook7 too, without it.
    assert_eq!(fg_at(&b, "task number 7", "●"), Some(theme::RED));
    assert_eq!(fg_at(&b, "task number 8", "●"), Some(theme::WORKING));
    // No role word, and no role color since 2026-12-28 (canvas `Main`): color means state.
    assert_eq!(fg_at(&b, "task number 7", "cook7"), Some(theme::TEXT));
    assert!(
        !lines(&b)
            .iter()
            .any(|l| l.contains("cook7") && l.contains(" cook ")),
        "{}",
        text(&b)
    );
}

#[test]
fn side_pass_only_when_wide() {
    let wide = text(&render(&app(Tab::Brigade, View::Table), &model(), 160, 30));
    assert!(wide.contains("THE PASS"), "{wide}");
    let narrow = text(&render(&app(Tab::Brigade, View::Table), &model(), 100, 30));
    assert!(!narrow.contains("THE PASS"));
}

#[test]
fn unknown_money_dash() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 120, 30);
    let ls = lines(&b);
    let c8 = ls.iter().find(|l| l.contains("task number 8")).unwrap();
    assert!(c8.contains(" — "), "{c8}");
    let c7 = ls.iter().find(|l| l.contains("task number 7")).unwrap();
    assert!(c7.contains("$27.65"), "{c7}");
    assert!(
        c7.contains("3.9M / 4.3M"),
        "tokens own / tree incl. commis: {c7}"
    );
}

/// Display column where `needle` starts on the first line containing `line_has`.
fn col(b: &Buffer, line_has: &str, needle: &str) -> usize {
    spot(b, line_has, needle).0 as usize
}

#[test]
fn table_names_stand_in_one_column_and_a_commis_steps_in() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    let ls = lines(&b);
    let row = |needle: &str| {
        ls.iter()
            .find(|l| l.contains(needle))
            .cloned()
            .unwrap_or_default()
    };
    assert!(
        row("task number 7").contains("▌▾ ● cook7 task"),
        "{}",
        row("task number 7")
    );
    assert!(
        row("task number 8").contains("▎  ● cook8 task"),
        "a leaf keeps the caret's place: {}",
        row("task number 8")
    );
    assert!(
        row("commis9").contains("▎  └─  ● commis9 "),
        "{}",
        row("commis9")
    );
    let chef = col(&b, "chef1", "chef1");
    let sous = col(&b, "needs you ·", " ACM ");
    let cook = col(&b, "task number 7", "cook7");
    let commis = col(&b, "commis9", "commis9");
    assert_eq!(
        (sous - chef, cook - sous, commis - cook),
        (0, 0, 4),
        "{}",
        text(&b)
    );
}

#[test]
fn table_name_and_title_flow_no_task_or_status_column() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    let t = text(&b);
    let ls = lines(&b);
    let row = |needle: &str| {
        ls.iter()
            .find(|l| l.contains(needle))
            .cloned()
            .unwrap_or_default()
    };
    assert!(
        row("task number 7").contains("cook7 task number 7"),
        "{}",
        text(&b)
    );
    // No task column since 2026-12-10 (the name leads with the number), no status column.
    let head = ls.iter().find(|l| l.contains("AGENT · TITLE")).unwrap();
    assert!(!head.contains("TASK") && !head.contains("STATUS"), "{head}");
    assert!(!row("task number 7").contains("T-7"), "{}", text(&b));
    // The sous row: only the tenant's chip in place of a name (one sous per tenant), then
    // its cooks by state; no "sous", no repeated tenant name.
    let r = row("needs you ·");
    assert!(r.contains("●  ACM   ● 1 needs you · ● 1 working"), "{r}");
    assert!(!r.contains("sous") && !r.contains("acme 1"), "{r}");
    assert!(!t.contains("[cmd"), "{t}");
}

#[test]
fn table_numbers_are_right_aligned() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    let end = |line_has: &str, needle: &str| col(&b, line_has, needle) + needle.chars().count();
    let cost = end("task number 7", "$27.65");
    assert_eq!(end("needs you ·", "$3.10 / $30.75"), cost, "{}", text(&b));
    assert_eq!(
        end("AGENT · TITLE", "$ OWN / SUBTREE"),
        cost,
        "{}",
        text(&b)
    );
    let tok = end("task number 7", "3.9M / 4.3M");
    assert_eq!(end("commis9", "400k"), tok, "{}", text(&b));
    assert_eq!(
        end("AGENT · TITLE", "TOK OWN / SUBTREE"),
        tok,
        "{}",
        text(&b)
    );
}

#[test]
fn hidden_columns_leave_the_table_and_give_their_room_to_the_title() {
    use crate::tui::app::Col;
    let mut a = app(Tab::Brigade, View::Table);
    a.toggles.cols.flip(Col::Tok);
    a.toggles.cols.flip(Col::Progress);
    let m = subtask_model(sample_list(false));
    let b = render(&a, &m, 100, 30);
    let ls = lines(&b);
    let head = ls.iter().find(|l| l.contains("AGENT · TITLE")).unwrap();
    assert!(
        !head.contains("TOK OWN") && !head.contains("PROG"),
        "{head}"
    );
    assert!(head.contains("CTX") && head.contains("$ OWN"), "{head}");
    let r = ls.iter().find(|l| l.contains("task number 7")).unwrap();
    assert!(!r.contains("7/12") && !r.contains("3.9M"), "{r}");
    assert!(r.contains("$27.65"), "{r}");
    // The cost column now ends at the table's right edge.
    assert_eq!(
        col(&b, "task number 7", "$27.65") + "$27.65".len(),
        100 - 2,
        "{}",
        text(&b)
    );
}

/// Canvas `Main`: the $ column is green (#a7cf7f), as the top bar's spend.
#[test]
fn the_cost_column_is_green() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 120, 30);
    assert_eq!(
        fg_at(&b, "task number 7", "$27.65"),
        Some(theme::GREEN),
        "{}",
        text(&b)
    );
}

/// Canvas `Main` (2026-12-12): a `MODEL · EFFORT` column, `opus 5.5 xhigh`; xhigh and max
/// amber, other efforts dim; `—` before an agent's first turn; hidden by the `model` toggle.
#[test]
fn the_model_column_shows_model_and_effort() {
    use crate::tui::app::Col;
    let b = render(&app(Tab::Brigade, View::Table), &model(), 240, 30);
    let row = |needle: &str| lines(&b).into_iter().find(|l| l.contains(needle)).unwrap();
    assert!(
        lines(&b).iter().any(|l| l.contains("MODEL")),
        "{}",
        text(&b)
    );
    assert!(
        row("task number 7").contains("opus 5.5 xhigh"),
        "{}",
        row("task number 7")
    );
    assert_eq!(fg_at(&b, "task number 7", "opus 5.5"), Some(theme::TEXT));
    assert_eq!(fg_at(&b, "task number 7", "xhigh"), Some(theme::AMBER));
    assert!(
        row("task number 8").contains(" — "),
        "no turn yet: {}",
        row("task number 8")
    );
    assert!(text(&b).contains("haiku 5.5 low"), "{}", text(&b));
    assert_eq!(fg_at(&b, "haiku 5.5 low", "low"), Some(theme::DIM));
    let mut a = app(Tab::Brigade, View::Table);
    a.toggles.cols.flip(Col::Model);
    let b = render(&a, &model(), 240, 30);
    assert!(
        !text(&b).contains("opus 5.5") && !text(&b).contains("MODEL"),
        "{}",
        text(&b)
    );
}

#[test]
fn model_names_read_short() {
    use super::table::model_label;
    assert_eq!(model_label("claude-opus-5-5"), "opus 5.5");
    assert_eq!(model_label("claude-sonnet-4-5-20250929"), "sonnet 4.5");
    assert_eq!(model_label("claude-fable-5-2"), "fable 5.2");
    assert_eq!(model_label("some-other-model"), "some-other-model");
}

#[test]
fn table_view_has_no_column_segments_cards_keep_the_style() {
    use crate::tui::app::Style;
    let b = render(&app(Tab::Brigade, View::Table), &model(), 240, 30);
    let ls = lines(&b);
    assert!(
        !ls[1].contains("progress") && !ls[1].contains("│ tok │"),
        "the columns are in the settings: {}",
        ls[1]
    );
    assert!(
        !ls[1].contains("B detailed"),
        "the card style is for cards: {}",
        ls[1]
    );
    let (b, h) = render_hits(&app(Tab::Brigade, View::Cards), &model(), 240, 30);
    assert!(!lines(&b)[1].contains("│ tok │"), "{}", lines(&b)[1]);
    assert_eq!(
        hit_at(&b, &h, "kitchen", "B detailed"),
        Some(Target::Style(Style::B))
    );
}

#[test]
fn table_caret_closes_on_a_collapsed_node_and_idle_tenants_start_collapsed() {
    let mut i = inputs();
    let mut c = agent(30, Role::Cook, Some("nova"), None);
    c.title = Some("left behind".into());
    i.agents.push(c);
    let m = build_model(&i, true, None);
    let model = || m.clone();
    let mut a = table_app(&m);
    let b = render(&a, &model(), 160, 30);
    let ls = lines(&b);
    let row = |ls: &[String], needle: &str| {
        ls.iter()
            .find(|l| l.contains(needle))
            .cloned()
            .unwrap_or_default()
    };
    assert!(
        row(&ls, "NOV").contains("▎▸ ○  NOV "),
        "a tenant without a sous starts folded: {}",
        text(&b)
    );
    assert!(
        !text(&b).contains("○ inspector "),
        "no inspector row while nothing asks there: {}",
        text(&b)
    );
    a.collapsed
        .remove(&crate::tui::model::NodeKey::Tenant("nova".into()));
    a.collapsed.insert(crate::tui::model::NodeKey::Agent(7));
    a.sync(&model());
    let ls = lines(&render(&a, &model(), 160, 30));
    assert!(
        row(&ls, "NOV").contains("▎▾ ○  NOV "),
        "unfolded by hand stays unfolded: {}",
        ls.join("\n")
    );
    assert!(
        row(&ls, "task number 7").contains("▌▸ ● cook7 "),
        "{}",
        ls.join("\n")
    );
}

#[test]
fn table_inspector_row_shows_its_worst_verdict_while_it_asks() {
    let mut i = insp::insp_inputs();
    let calm = build_model(&i, true, None);
    let t = text(&render(&table_app(&calm), &calm, 180, 30));
    assert!(
        !t.contains("✕ inspector "),
        "the header's checks say it: {t}"
    );
    i.human.push(question(2, 5, QKind::Check));
    let m = build_model(&i, true, None);
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        view: View::Table,
        ..Default::default()
    });
    a.sync(&m);
    let b = render(&a, &m, 180, 30);
    let t = text(&b);
    let row = lines(&b)
        .into_iter()
        .find(|l| l.contains("✕ inspector "))
        .unwrap();
    assert!(row.contains("✕ inspector 2 ok · 0 warn · 2 fail"), "{row}");
    assert!(row.contains(&next_check()), "{row}");
    assert_eq!(fg_at(&b, "✕ inspector ", "✕"), Some(theme::RED), "{t}");
    assert_eq!(
        fg_at(&b, "✕ inspector ", "inspector"),
        Some(theme::DIM),
        "{t}"
    );
    assert!(
        !row.contains(" — "),
        "no money or tokens on an inspector row: {row}"
    );
}

#[test]
fn table_chef_row_names_the_kitchen_home() {
    let mut i = inputs();
    i.home = Some("orcha".into());
    let m = build_model(&i, true, None);
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        view: View::Table,
        ..Default::default()
    });
    a.sync(&m);
    let t = text(&render(&a, &m, 160, 30));
    assert!(
        t.lines().any(|l| l.contains("▾ ● orcha ● 1 2 tenants")),
        "{t}"
    );
    let b = render(&a, &m, 160, 30);
    assert_eq!(
        fg_at(&b, "▾ ● orcha", "orcha"),
        Some(theme::CHEF),
        "the chef's name in violet"
    );
}

#[test]
fn scheduled_cook_title_has_no_wide_emoji() {
    let mut i = inputs();
    i.agents[3].title = Some("⏲ sites-smoke".into());
    let m = build_model(&i, true, None);
    let t = text(&render(&app(Tab::Brigade, View::Table), &m, 160, 30));
    assert!(!t.contains('⏲'), "{t}");
}

// ----- cards -----

fn cards(style: crate::tui::app::Style) -> App {
    let mut a = app(Tab::Brigade, View::Cards);
    a.toggles.style = style;
    a
}

#[test]
fn style_a_border_in_role_color() {
    let b = render(&cards(crate::tui::app::Style::A), &model(), 120, 40);
    assert_eq!(
        fg_at(&b, "●  ACM  ─", "┌"),
        Some(theme::SOUS),
        "{}",
        text(&b)
    );
    assert!(text(&b).contains("$3.10 / $30.75"), "{}", text(&b));
    assert!(!text(&b).contains("budget"), "A has no bars");
}

#[test]
fn style_b_has_budget_and_ctx_bars() {
    let b = text(&render(
        &cards(crate::tui::app::Style::B),
        &model(),
        120,
        40,
    ));
    assert!(
        b.lines()
            .any(|l| l.contains("budget ▓") && l.contains("░ 49% of $120")),
        "{b}"
    );
    assert!(
        !b.contains("inspector —") && !b.contains("◆ "),
        "no jobs, no checks line: {b}"
    );
    let mut a = cards(crate::tui::app::Style::B);
    a.toggles.levels = crate::tui::app::Levels::One;
    a.drill = vec![crate::tui::model::NodeKey::Agent(5)];
    a.sync(&model());
    let d = text(&render(&a, &model(), 120, 40));
    assert!(
        d.lines()
            .any(|l| l.contains("ctx ▓") && l.contains("░ 112k / 500k")),
        "{d}"
    );
    assert!(d.contains("? Block the three IPs"), "{d}");
}

/// acme with a description and scheduled checks (2 pass, 2 fail, next run 11:15 UTC).
fn canvas_inputs() -> Inputs {
    let mut i = insp::insp_inputs();
    i.tenants[0].about = Some("Acme Store · YouTrack".into());
    i
}

fn next_check() -> String {
    let t: chrono::DateTime<chrono::Utc> = "2026-11-21T11:15:00Z".parse().unwrap();
    format!("next {}", t.with_timezone(&chrono::Local).format("%H:%M"))
}

#[test]
fn style_b_card_follows_the_canvas() {
    let m = build_model(&canvas_inputs(), true, None);
    let b = render(&cards(crate::tui::app::Style::B), &m, 120, 40);
    let t = text(&b);
    let ls = lines(&b);
    let head = ls.iter().find(|l| l.contains("●  ACM  ─")).unwrap();
    assert!(
        head.contains("● 1 waiting ┐"),
        "status at the right of the title: {head}"
    );
    // One sous per tenant: the tenant card's title is its chip alone.
    assert!(!head.contains("sous") && !head.contains("acme"), "{head}");
    assert!(t.contains("Acme Store · YouTrack"), "{t}");
    assert!(t.contains("[cmd 2/3] 1 on the pass · 2 cooks"), "{t}");
    assert!(
        t.lines()
            .any(|l| l.contains("$ own $3.10") && l.contains("$ tree $30.75")),
        "{t}"
    );
    assert!(
        t.lines()
            .any(|l| l.contains("tok own —") && l.contains("tok tree 4.3M")),
        "{t}"
    );
    assert_eq!(fg_at(&b, "$ own $3.10", "$3.10"), Some(theme::GREEN));
    assert!(t.contains("49% of $120"), "{t}");
    let chips = ls
        .iter()
        .find(|l| l.contains("◆ 2"))
        .unwrap_or_else(|| panic!("{t}"));
    assert!(
        chips.contains("▲ 0") && chips.contains("✕ 2") && chips.contains(&next_check()),
        "{chips}"
    );
    assert_eq!(
        fg_at(&b, "◆ 2", "✕ 2"),
        Some(theme::RED),
        "a fail count is red"
    );
    assert_eq!(
        fg_at(&b, "◆ 2", "▲ 0"),
        Some(theme::DIM),
        "a zero count is dim"
    );
    assert!(!t.contains("$ $"), "{t}");
}

#[test]
fn style_b_cook_card_has_ctx_question_box_and_age() {
    let mut i = inputs();
    i.human[0].text = "3 IP addresses hammer /user/login: 1240 tries in two hours and no logins. Block them in the Cloudflare WAF?".into();
    let m = build_model(&i, true, None);
    let mut a = cards(crate::tui::app::Style::B);
    a.toggles.levels = crate::tui::app::Levels::One;
    a.drill = vec![NodeKey::Agent(5)];
    a.sync(&m);
    let b = render(&a, &m, 120, 40);
    let t = text(&b);
    let ls = lines(&b);
    let head = ls.iter().find(|l| l.contains("cook7")).unwrap();
    assert!(
        head.contains("cook7  cook ") && head.contains("● waiting"),
        "{head}"
    );
    assert!(t.contains("T-7 task number 7"), "{t}");
    let (x, y) = spot(&b, "? 3 IP addresses", "?");
    assert_eq!(
        (b[(x, y)].fg, b[(x, y)].bg),
        (theme::RED, theme::QUESTION_BG),
        "the question sits in a red box"
    );
    assert!(
        ls[y as usize + 1].contains("tries in two hours"),
        "it wraps: {t}"
    );
    assert!(
        ls[y as usize + 2].contains("Cloudflar…"),
        "three rows at most: {t}"
    );
    assert!(
        ls[y as usize + 3].starts_with("┃1h "),
        "the age under it: {t}"
    );
    let money_row = ls.iter().find(|l| l.contains("$ own $27.65")).unwrap();
    assert_eq!(
        money_row.matches("$ own").count(),
        2,
        "cooks have money, the checks card none: {t}"
    );
}

#[test]
fn style_c_card_is_inline_as_in_the_canvas() {
    let m = build_model(&canvas_inputs(), true, None);
    let b = render(&cards(crate::tui::app::Style::C), &m, 120, 40);
    let t = text(&b);
    let line = lines(&b)
        .into_iter()
        .find(|l| l.contains("$3.10 / $30.75"))
        .unwrap_or_else(|| panic!("{t}"));
    assert!(
        line.contains("— / 4.3M") && line.contains("◆2 ▲0 ✕2"),
        "{line}"
    );
    assert!(
        t.contains("49% of $120") && t.contains("Acme Store · YouTrack"),
        "{t}"
    );
    assert!(!t.contains("$ own"), "no grid in C: {t}");
    assert_eq!(
        chip_at(&b, "●  ACM  ─"),
        (theme::PALETTE[0], theme::BG),
        "the title is the chip"
    );
    assert!(
        lines(&b)
            .iter()
            .any(|l| l.contains("●  ACM  ─") && l.contains("● 1 waiting")),
        "{t}"
    );
}

#[test]
fn the_chef_line_has_one_dollar_sign() {
    let t = text(&render(
        &cards(crate::tui::app::Style::C),
        &model(),
        120,
        40,
    ));
    let chef = t.lines().find(|l| l.contains("chef1 · chef")).unwrap();
    assert!(!chef.contains("$ $"), "{chef}");
}

#[test]
fn style_c_border_in_state_color() {
    let b = render(&cards(crate::tui::app::Style::C), &model(), 120, 40);
    // Cards sit side by side: take the corner right before each card's title.
    assert_eq!(
        fg_at(&b, "●  ACM  ─", "┌ ●  ACM  ─"),
        Some(theme::RED),
        "a waiting child turns the card red"
    );
    assert_eq!(fg_at(&b, "○  NOV  ─", "┌ ○  NOV  ─"), Some(theme::DIM));
}

#[test]
fn one_level_shows_breadcrumb_and_children_only() {
    let mut a = cards(crate::tui::app::Style::C);
    a.toggles.levels = crate::tui::app::Levels::One;
    a.drill = vec![crate::tui::model::NodeKey::Agent(5)];
    a.sync(&model());
    let t = text(&render(&a, &model(), 120, 40));
    assert!(t.contains("chef1 › acme"), "{t}");
    assert!(t.contains("cook7") && t.contains("cook8"), "{t}");
    assert!(!t.contains("nova"), "{t}");
    assert!(t.contains("esc up"), "{t}");
}

#[test]
fn budget_bar_amber_at_80_red_at_100() {
    for (spent, color) in [
        (100.0, theme::AMBER),
        (130.0, theme::RED),
        (10.0, theme::GREEN),
    ] {
        let mut i = inputs();
        i.tenants[0].spent_today = Some(spent);
        let m = build_model(&i, true, None);
        let b = render(&cards(crate::tui::app::Style::B), &m, 120, 40);
        // The card's line (the top bar says `budget spent: …` once a tenant is over).
        assert_eq!(fg_at(&b, "% of $", "▓"), Some(color), "spent {spent}");
    }
}

#[test]
fn selecting_the_second_card_row_keeps_the_first_when_all_fit() {
    // 60 columns: one card per row, so nova sits on the second row.
    let mut a = cards(crate::tui::app::Style::C);
    a.toggles.thread = crate::tui::app::ThreadSize::Hide;
    a.sel_brigade = Some(crate::tui::model::NodeKey::Tenant("nova".into()));
    let t = text(&render(&a, &model(), 60, 40));
    assert!(t.contains("●  ACM  ─") && t.contains("○  NOV  ━"), "{t}");
}

#[test]
fn selected_card_row_scrolls_into_view_when_rows_overflow() {
    let mut a = cards(crate::tui::app::Style::C);
    a.sel_brigade = Some(crate::tui::model::NodeKey::Tenant("nova".into()));
    let t = text(&render(&a, &model(), 60, 12));
    assert!(t.contains("○  NOV  ━"), "{t}");
}

#[test]
fn the_selected_card_stands_out_and_the_chef_line_is_selectable() {
    let mut a = cards(crate::tui::app::Style::C);
    a.sel_brigade = Some(NodeKey::Tenant("nova".into()));
    let b = render(&a, &model(), 120, 40);
    let (x, y) = spot(&b, "○  NOV  ━", "○  NOV  ━");
    assert_eq!(
        (b[(x - 2, y)].symbol(), b[(x - 2, y)].fg),
        ("┏", theme::SOUS),
        "thick cream frame"
    );
    let (x, y) = spot(&b, "●  ACM  ─", "●  ACM  ─");
    assert_eq!(b[(x - 2, y)].symbol(), "┌", "other cards keep a thin frame");

    a.sel_brigade = Some(NodeKey::Root);
    let (b, h) = render_hits(&a, &model(), 120, 40);
    let (x, y) = spot(&b, "chef1 · chef", "chef1");
    assert_eq!(
        b[(x, y)].bg,
        theme::SELECTED_BG,
        "the chef line is lit when selected"
    );
    assert_eq!(b[(0, y)].symbol(), "▌");
    assert_eq!(
        h.at(x, y),
        Some(&Target::Row(NodeKey::Root)),
        "and clickable"
    );
}

#[test]
fn nested_children_inside_the_tenant_card() {
    let t = text(&render(
        &cards(crate::tui::app::Style::A),
        &model(),
        120,
        40,
    ));
    let ls: Vec<&str> = t.lines().collect();
    let acme = ls.iter().position(|l| l.contains("●  ACM  ─")).unwrap();
    let cook = ls.iter().position(|l| l.contains("cook7")).unwrap();
    let commis = ls.iter().position(|l| l.contains("commis9")).unwrap();
    assert!(acme < cook && cook < commis, "{t}");
}

// ----- what needs you (canvas `Main`, prop `view`; spec 2026-12-13 brigade focus) -----

/// The x of the table's selection / needs bar on the row holding `line_has`, and its y.
fn bar_cell(b: &Buffer, line_has: &str) -> (u16, u16) {
    (0, spot(b, line_has, line_has).1)
}

#[test]
fn needs_row_has_red_bar_and_wash() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 130, 30);
    let (x, y) = bar_cell(&b, "task number 7");
    assert_eq!(
        (b[(x, y)].symbol(), b[(x, y)].fg),
        ("▌", theme::RED),
        "{}",
        text(&b)
    );
    let (tx, ty) = spot(&b, "task number 7", "task number 7");
    assert_eq!(
        b[(tx, ty)].bg,
        theme::QUESTION_BG,
        "a faint red wash over the row"
    );
    let (x, y) = bar_cell(&b, "task number 8");
    assert_eq!(b[(x, y)].symbol(), "▎", "a working cook has only the rail");
}

#[test]
fn selected_needs_row_keeps_selection_colors() {
    let mut a = app(Tab::Brigade, View::Table);
    a.sel_brigade = Some(NodeKey::Agent(7));
    a.sync(&model());
    let b = render(&a, &model(), 130, 30);
    let (x, y) = bar_cell(&b, "task number 7");
    assert_eq!((b[(x, y)].symbol(), b[(x, y)].fg), ("▌", theme::SOUS));
    let (tx, ty) = spot(&b, "task number 7", "task number 7");
    assert_eq!(b[(tx, ty)].bg, theme::SELECTED_BG);
    assert!(
        lines(&b).iter().any(|l| l.contains("ACM   ● 1 ")),
        "the sous still counts it: {}",
        text(&b)
    );
}

#[test]
fn parents_show_needs_count() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 130, 30);
    assert!(
        lines(&b).iter().any(|l| l.contains("chef1 ● 1 ")),
        "{}",
        text(&b)
    );
    assert!(
        lines(&b).iter().any(|l| l.contains("ACM   ● 1 ")),
        "{}",
        text(&b)
    );
    assert_eq!(fg_at(&b, "ACM   ● 1 ", "● 1"), Some(theme::RED));
    assert!(
        !lines(&b).iter().any(|l| l.contains("NOV ●")),
        "nothing waits in nova: {}",
        text(&b)
    );
}

#[test]
fn calm_rows_are_dim() {
    use ratatui::style::Modifier;
    let mut i = inputs();
    i.agents[3].state = "idle".into();
    let m = build_model(&i, true, None);
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        ..Default::default()
    });
    a.sync(&m);
    let b = render(&a, &m, 130, 30);
    let (x, y) = spot(&b, "task number 8", "cook8");
    assert!(
        b[(x, y)].modifier.contains(Modifier::DIM),
        "an idle cook is dim"
    );
    let (x, y) = spot(&b, "task number 7", "cook7");
    assert!(
        !b[(x, y)].modifier.contains(Modifier::DIM),
        "a waiting one is not"
    );
    let (x, y) = spot(&b, "ACM", "ACM");
    assert!(
        !b[(x + 4, y)].modifier.contains(Modifier::DIM),
        "a tenant with work under it is not"
    );
}

#[test]
fn an_idle_parent_with_something_waiting_below_is_not_dim() {
    use ratatui::style::Modifier;
    let mut i = inputs();
    i.agents[0].state = "idle".into();
    i.agents[1].state = "idle".into();
    let m = build_model(&i, true, None);
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        ..Default::default()
    });
    a.sync(&m);
    a.sel_brigade = Some(NodeKey::Agent(8));
    a.sync(&m);
    let b = render(&a, &m, 130, 30);
    for name in ["chef1", "ACM"] {
        let (x, y) = spot(&b, name, "● 1");
        assert!(
            !b[(x, y)].modifier.contains(Modifier::DIM),
            "{name}'s ● 1 must not be dim"
        );
    }
}

#[test]
fn summary_spans_text() {
    use super::table::summary_spans;
    use crate::tui::model::Summary;
    let join = |s: &Summary, short| {
        summary_spans(s, short)
            .iter()
            .map(|s| s.content.to_string())
            .collect::<String>()
    };
    let s = Summary {
        needs: 1,
        waiting: 1,
        failed: 1,
        working: 2,
        unread: 1,
        done: 1,
        idle: 3,
        accepted: 4,
        cooks: 14,
        ..Default::default()
    };
    assert_eq!(
        join(&s, false),
        "● 1 needs you · ● 1 waiting · ✕ 1 failed · ● 2 working · ● 1 unread · ○ 1 to accept · \
         ○ 3 idle · ✓ 4 accepted"
    );
    assert_eq!(
        join(&s, true),
        "● 1 · ● 1 · ✕ 1 · ● 2 · ● 1 · ○ 1 · ○ 3 · ✓ 4"
    );
    assert_eq!(join(&Summary::default(), true), "no cooks");
    let colors: Vec<_> = summary_spans(&s, false)
        .iter()
        .map(|s| s.style.fg)
        .collect();
    assert_eq!(colors[0], Some(theme::RED));
    assert_eq!(colors[1], Some(DIM_SEP));
    assert_eq!(colors[6], Some(theme::WORKING));
    assert_eq!(colors[8], Some(theme::DONE), "unread in Herdr's done blue");
}

const DIM_SEP: Color = theme::DIM;

#[test]
fn folded_tenant_shows_summary() {
    let mut a = app(Tab::Brigade, View::Table);
    a.collapsed.insert(NodeKey::Agent(5));
    let b = render(&a, &model(), 130, 30);
    let row = lines(&b).into_iter().find(|l| l.contains("ACM")).unwrap();
    assert!(row.contains("● 1 needs you · ● 1 working"), "{row}");
    assert_eq!(fg_at(&b, "1 needs you ·", "1 needs you"), Some(theme::RED));
    assert!(row.contains("112k"), "the largest context: {row}");
    let nova = lines(&b).into_iter().find(|l| l.contains("NOV")).unwrap();
    assert!(nova.contains("no cooks · not started"), "{nova}");
}

#[test]
fn focus_with_nothing_waiting_says_so() {
    let mut i = inputs();
    i.human.clear();
    let m = build_model(&i, true, None);
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        focus: true,
        ..Default::default()
    });
    a.sync(&m);
    let t = text(&render(&a, &m, 130, 30));
    assert!(t.contains("nothing needs you"), "{t}");
    let t = text(&render(&a, &model(), 130, 30));
    assert!(!t.contains("nothing needs you"), "{t}");
}

#[test]
fn one_level_header_reads_the_path() {
    let mut i = inputs();
    i.home = Some("orcha".into());
    let m = build_model(&i, true, None);
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        levels: Levels::One,
        ..Default::default()
    });
    a.drill = vec![NodeKey::Agent(5)];
    a.sync(&m);
    let b = render(&a, &m, 130, 30);
    let ls = lines(&b);
    let head = ls
        .iter()
        .position(|l| l.contains("orcha › acme"))
        .unwrap_or_else(|| panic!("{}", text(&b)));
    assert!(!ls[head].contains("AGENT · TITLE"));
    let first = &ls[head + 1];
    assert!(
        first.contains("▴") && first.contains("ACM"),
        "the head row: {first}"
    );
    assert!(
        first.contains("1 needs you"),
        "the head row carries the summary: {first}"
    );
    assert!(text(&b).contains("⏎ up a level"), "{}", text(&b));
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        levels: Levels::One,
        ..Default::default()
    });
    a.sync(&m);
    a.sel_brigade = Some(NodeKey::Agent(5));
    a.sync(&m);
    let b = render(&a, &m, 130, 30);
    assert!(
        lines(&b)
            .iter()
            .any(|l| l.contains("orcha") && !l.contains("›") && !l.contains("AGENT")),
        "the top path"
    );
    assert!(text(&b).contains("⏎ open "), "{}", text(&b));
    assert!(!text(&b).contains("⏎ up a level"));
}

#[test]
fn focus_segment_in_the_header() {
    let (b, h) = render_hits(&app(Tab::Brigade, View::Table), &model(), 240, 30);
    assert!(
        lines(&b)[1].contains("│ all │ needs you │"),
        "{}",
        lines(&b)[1]
    );
    assert_eq!(
        hit_at(&b, &h, "kitchen", "needs you"),
        Some(Target::Focus(true))
    );
}

// ----- pass, history, inspector -----

fn pass_model(qs: Vec<Question>) -> Model {
    let mut i = inputs();
    i.human = qs;
    build_model(&i, true, None)
}

fn pass_app(m: &Model) -> App {
    let mut a = App::new(Toggles {
        tab: Tab::Pass,
        ..Default::default()
    });
    a.sync(m);
    a
}

#[test]
fn pass_detail_shows_options_and_breadcrumb() {
    let m = pass_model(vec![question(1, 7, QKind::Dialog)]);
    let t = text(&render(&pass_app(&m), &m, 140, 40));
    assert!(
        t.contains("chef chef1 ›  ACM  sous acme › cook cook7"),
        "{t}"
    );
    assert!(t.contains("T-7 · task number 7"), "{t}");
    assert!(t.contains("They hammer /user/login."), "{t}");
    assert!(
        t.contains("1  Yes, block") && t.contains("2  Rate limit"),
        "{t}"
    );
    assert!(t.contains("i  type your own answer"), "{t}");
    assert!(t.contains("$27.65") && t.contains("ctx 112k"), "{t}");
}

/// A question with a list in it, as Claude Code's dialog shows it, and options with
/// descriptions.
fn letter_question() -> Question {
    let mut q = question(1, 7, QKind::Dialog);
    q.text = "Send this to Adam?\nAdam, recap from today:\n• Storefront: not ready yet, I'll show it to the team at the end of today, \
              collect feedback and come back with a date.\n• Payments: asking for a gateway."
        .into();
    q.options = vec![
        "Send as is (Recommended) — Posts it in your name".into(),
        "Edit — Write the edits".into(),
        "Do not send".into(),
    ];
    q.type_option = Some(4);
    q
}

#[test]
fn a_question_keeps_its_lines_in_a_red_frame() {
    let m = pass_model(vec![letter_question()]);
    let mut a = pass_app(&m);
    a.screen = Some((
        1,
        include_str!("../../../tests/fixtures/dialog_tabs_v3_multiline.txt").into(),
    ));
    let b = render(&a, &m, 140, 44);
    let t = text(&b);
    assert!(t.contains("│ • Payments: asking for a gateway."), "{t}");
    assert!(
        t.contains("│   "),
        "a list item's next row is indented: {t}"
    );
    let (x, y) = spot(&b, "Adam, recap from today:  ", "Adam, recap from today:  ");
    assert_eq!(b[(x, y)].fg, theme::SOUS, "{t}");
    // The terminal shows the work before the dialog, not the dialog again.
    assert!(
        t.contains("terminal · last lines") && t.contains("slack drafts: 2 ready"),
        "{t}"
    );
    assert!(!t.contains("to navigate"), "{t}");
    // The description is dim beside its label.
    assert_eq!(fg_at(&b, "1  Send as is", "Send as is"), Some(theme::TEXT));
    assert_eq!(fg_at(&b, "1  Send as is", "Posts it"), Some(theme::DIM));
}

#[test]
fn a_low_screen_keeps_every_option_and_the_buttons() {
    let mut q = letter_question();
    q.text
        .push_str(&"\n• one more line of the letter".repeat(20));
    let m = pass_model(vec![q]);
    for h in [20, 24, 30, 40, 60] {
        let (b, hits) = render_hits(&pass_app(&m), &m, 140, h);
        let t = text(&b);
        for (n, o) in [(1, "Send as is"), (2, "Edit"), (3, "Do not send")] {
            assert_eq!(
                hit_at(&b, &hits, &format!("{n}  {o}"), o),
                Some(Target::PassOption { qid: 1, n }),
                "{h}: {t}"
            );
        }
        assert_eq!(
            hit_at(&b, &hits, "type your own answer", "type"),
            Some(Target::PassKey('i')),
            "{h}: {t}"
        );
        assert_eq!(
            hit_at(&b, &hits, "Open in herdr", "Open"),
            Some(Target::PassKey('o')),
            "{h}: {t}"
        );
        assert_eq!(
            hit_at(&b, &hits, "Open in herdr", "Snooze"),
            Some(Target::PassKey('z')),
            "{h}: {t}"
        );
        assert_eq!(
            t.contains("more lines · o opens it in herdr"),
            h < 50,
            "{h}: {t}"
        );
    }
}

#[test]
fn a_long_queue_keeps_its_cards_and_scrolls_to_the_selection() {
    // Found live: a queue at the edge of the screen flipped between cards and plain lines.
    let m = pass_model((1..=8).map(|i| question(i, 7, QKind::Dialog)).collect());
    let mut a = pass_app(&m);
    let rows = |a: &App, h: u16| -> (Vec<i64>, String) {
        let (b, hits) = render_hits(a, &m, 140, h);
        let mut seen = vec![];
        for y in 0..h {
            if let Some(Target::PassRow(q)) = hits.at(4, y)
                && !seen.contains(q)
            {
                seen.push(*q);
            }
        }
        (seen, text(&b))
    };
    // Whatever the height, the first card is as tall and stands on the same rows.
    let card = |h: u16| {
        let (_, hits) = render_hits(&a, &m, 140, h);
        (0..h)
            .filter(|y| hits.at(4, *y) == Some(&Target::PassRow(1)))
            .collect::<Vec<_>>()
    };
    let tall = card(80);
    assert!(tall.len() > 2, "{tall:?}");
    for h in 20..80 {
        assert_eq!(card(h), tall, "{h}");
    }
    let (seen, t) = rows(&a, 26);
    assert_eq!(seen[0], 1);
    assert!(seen.len() < 8, "{seen:?}");
    assert!(t.contains(&format!("↓ {} more", 8 - seen.len())), "{t}");
    // The last one selected is on the screen, with the ones above it counted.
    a.sel_pass = Some(8);
    let (last, t) = rows(&a, 26);
    assert_eq!(last.last(), Some(&8), "{t}");
    assert!(t.contains(&format!("↑ {} more", 8 - last.len())), "{t}");
    // Another card on the screen selected: the list does not move under the mouse.
    a.sel_pass = Some(last[0]);
    assert_eq!(rows(&a, 26).0, last);
    // All fit again: from the first, nothing counted.
    let (all, t) = rows(&a, 80);
    assert_eq!(all, (1..=8).collect::<Vec<_>>());
    assert!(!t.contains(" more"), "{t}");
}

#[test]
fn an_undelivered_ask_shows_why_its_answer_and_kitchens_options() {
    // Canvas `Pass` prop `ask = moved` / `unknown`.
    let mut q = question(1, 7, QKind::Ask);
    q.options = vec!["Yes, with retries".into(), "No".into()];
    q.type_option = Some(3);
    q.status = QStatus::DeliveryFailed;
    q.answer = Some("option 1: Yes, with retries".into());
    q.raw = Some(crate::bus::ASK_MOVED.into());
    let m = pass_model(vec![q.clone()]);
    let b = render(&pass_app(&m), &m, 140, 40);
    let t = text(&b);
    assert!(
        t.contains("✕ answer not delivered: the agent moved to another task"),
        "{t}"
    );
    assert!(
        t.contains("your answer: option 1: Yes, with retries"),
        "{t}"
    );
    assert!(
        t.contains("1  Resend to the agent")
            && t.contains("2  Hand it to the sous")
            && t.contains("3  Drop it"),
        "{t}"
    );
    assert!(
        !t.contains("1  Yes, with retries"),
        "the agent's options are answered already: {t}"
    );
    let (x, y) = spot(&b, "answer not delivered", "✕");
    assert_eq!(b[(x, y)].fg, theme::RED);

    q.raw = Some(crate::bus::ASK_UNKNOWN.into());
    let m = pass_model(vec![q]);
    let b = render(&pass_app(&m), &m, 200, 40);
    let t = text(&b);
    assert!(
        t.contains("◌ may have been delivered: the send was cut off"),
        "{t}"
    );
    assert!(
        t.contains("look at the agent's thread before you resend"),
        "{t}"
    );
    let (x, y) = spot(&b, "may have been delivered", "◌");
    assert_eq!(b[(x, y)].fg, theme::AMBER);
}

#[test]
fn pass_detail_screen_only_for_selected_qid() {
    let m = pass_model(vec![question(1, 7, QKind::Dialog)]);
    let mut a = pass_app(&m);
    a.screen = Some((99, "stale screen of another question".into()));
    assert!(!text(&render(&a, &m, 140, 40)).contains("stale screen"));
    a.screen = Some((1, "› grep -c POST access.log → 1263".into()));
    let t = text(&render(&a, &m, 140, 40));
    assert!(
        t.contains("terminal · last lines") && t.contains("grep -c POST"),
        "{t}"
    );
}

/// An answer on its way (canvas `Pass` prop `sent`): its frame replaces the options, the
/// answer line and the buttons; nothing is left to click but the queue's cards.
#[test]
fn a_sent_answer_replaces_the_options() {
    use crate::commands::answer::Reply;
    let m = pass_model(vec![question(1, 7, QKind::Dialog)]);
    let mut a = pass_app(&m);
    a.mark_sent(
        &crate::tui::app::Act::Answer {
            qid: 1,
            reply: Reply::Option(2),
        },
        &m,
    );
    let mut hits = crate::tui::app::Hits::default();
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    t.draw(|f| hits = super::draw(f, &a, &m)).unwrap();
    let b = t.backend().buffer().clone();
    let s = text(&b);
    assert!(s.contains("◌ sending to cook cook7…"), "{s}");
    assert!(s.contains("2 Rate limit"), "{s}");
    assert!(s.contains("They hammer /user/login."), "{s}");
    assert!(!s.contains("1  Yes, block"), "{s}");
    assert!(!s.contains("type your own answer"), "{s}");
    assert!(!s.contains("Snooze 30m"), "{s}");
    for y in 0..40 {
        for x in 0..140 {
            assert!(
                !matches!(
                    hits.at(x, y),
                    Some(Target::PassOption { .. } | Target::PassKey(_))
                ),
                "{x},{y}: {:?}",
                hits.at(x, y)
            );
        }
    }
    let (x, y) = spot(&b, "1 ◌", "◌");
    assert_eq!(b[(x, y)].fg, theme::SOUS, "the queue card's dot");
}

/// The same beside the thread: no option to click while the answer is on its way.
#[test]
fn a_sent_answer_replaces_the_options_beside_the_thread() {
    use crate::commands::answer::Reply;
    let m = pass_model(vec![question(1, 7, QKind::Dialog)]);
    let mut a = App::new(Toggles::default());
    a.sel_brigade = Some(NodeKey::Agent(7));
    a.sync(&m);
    let before = text(&render(&a, &m, 160, 44));
    assert!(
        before.contains("click or a: answer on the pass"),
        "{before}"
    );
    a.mark_sent(
        &crate::tui::app::Act::Answer {
            qid: 1,
            reply: Reply::Option(2),
        },
        &m,
    );
    let s = text(&render(&a, &m, 160, 44));
    assert!(s.contains("◌ sending…"), "{s}");
    assert!(!s.contains("click or a: answer on the pass"), "{s}");
}

#[test]
fn raw_item_shows_screen_and_limited_keys() {
    let m = pass_model(vec![question(1, 7, QKind::Raw)]);
    let t = text(&render(&pass_app(&m), &m, 140, 40));
    assert!(t.contains("Allow write to /etc/hosts?"), "{t}");
    assert!(t.contains("answer it in Herdr: o open"), "{t}");
    assert!(!t.contains("1  Yes"), "{t}");
}

#[test]
fn plan_item_checkboxes() {
    let mut i = inputs();
    let mut plan = question(4, 5, QKind::Plan);
    plan.text = "staffing plan · 2 items".into();
    i.human = vec![plan];
    let item = |idx: u32, task: &str, model: Option<&str>| crate::ledger::PlanItem {
        id: idx as i64,
        idx,
        task_id: task.into(),
        title: Some(format!("title {task}")),
        name: format!("cook{idx}"),
        model: model.map(String::from),
        note: Some("why now".into()),
        approved: None,
    };
    i.plan_items.insert(
        4,
        vec![item(1, "T-1", Some("sonnet")), item(2, "T-2", None)],
    );
    let m = build_model(&i, true, None);
    let mut a = pass_app(&m);
    a.plan_unchecked.insert(4, [2].into());
    let t = text(&render(&a, &m, 140, 40));
    assert!(t.contains("[x] 1 T-1 as cook1 (sonnet)"), "{t}");
    assert!(t.contains("[ ] 2 T-2 as cook2"), "{t}");
    assert!(t.contains("⏎ approve checked"), "{t}");
}

/// Canvas `Pass` prop `multi`: checkboxes, checked ones green, the queue row's `☑`.
#[test]
fn a_multi_question_draws_checkboxes() {
    let mut i = inputs();
    let mut q = question(4, 5, QKind::Multi);
    q.text = "Which to file?".into();
    q.options = vec!["alpha — first".into(), "beta — second".into()];
    q.type_option = Some(3);
    i.human = vec![q];
    let m = build_model(&i, true, None);
    let mut a = pass_app(&m);
    a.multi_on.insert(4, [2].into());
    let b = render(&a, &m, 140, 40);
    let t = text(&b);
    assert!(t.contains("1  [ ] alpha — first"), "{t}");
    assert!(t.contains("2  [x] beta — second"), "{t}");
    assert_eq!(fg_at(&b, "[x] beta", "[x]"), Some(theme::GREEN));
    assert!(t.contains("☑ Which to file?"), "{t}");
    assert!(t.contains("⏎ send checked"), "{t}");
    assert!(t.contains("i  add a text"), "{t}");
}

/// Canvas `Pass`: a multi question's send button is filled cream once something is checked,
/// also under the mouse; with nothing to send it is a plain button.
#[test]
fn the_send_button_is_filled_once_something_is_checked() {
    let mut i = inputs();
    let mut q = question(4, 5, QKind::Multi);
    q.options = vec!["alpha".into(), "beta".into()];
    i.human = vec![q];
    let m = build_model(&i, true, None);
    let mut a = pass_app(&m);
    let colors = |b: &Buffer, label: &str| {
        let c = &b[spot(b, label, label)];
        (c.fg, c.bg)
    };
    let b = render(&a, &m, 140, 40);
    assert_ne!(colors(&b, "Send 0 checked").1, theme::SOUS);
    a.multi_on.insert(4, [2].into());
    let b = render(&a, &m, 140, 40);
    let filled = (theme::BG, theme::SOUS);
    assert_eq!(colors(&b, "Send 1 checked"), filled);
    assert_ne!(colors(&b, "Snooze 30m").1, theme::SOUS);
    // The fill stays inside: the frame is a rounded cream line, as its neighbours' are.
    let (x, y) = spot(&b, "Send 1 checked", "Send 1 checked");
    for (at, sym) in [((x - 2, y - 1), "╭"), ((x - 2, y), "│"), ((x, y + 1), "─")] {
        let c = &b[at];
        assert_eq!((c.symbol(), c.fg), (sym, theme::SOUS));
        assert_ne!(c.bg, theme::SOUS, "{sym} is not filled");
    }
    a.hover = Some(spot(&b, "Send 1 checked", "Send"));
    let b = render(&a, &m, 140, 40);
    assert_eq!(colors(&b, "Send 1 checked"), filled, "under the mouse");
}

#[test]
fn delegated_dimmed_below_and_snoozed_counter() {
    let mut i = inputs();
    let mut d = question(3, 8, QKind::Dialog);
    d.owner = "sous".into();
    i.sous_q = vec![d];
    i.snoozed = 1;
    let m = build_model(&i, true, None);
    let b = render(&pass_app(&m), &m, 140, 40);
    let t = text(&b);
    assert!(t.contains("sous deciding"), "{t}");
    assert_eq!(fg_at(&b, "· sous deciding", "acme"), Some(theme::DIM));
    assert!(t.contains("+1 snoozed"), "{t}");
}

#[test]
fn history_columns_and_status_colors() {
    let mut i = inputs();
    let row = |id: &str, status: &str| crate::ledger::TaskRow {
        tenant: "acme".into(),
        task_id: id.into(),
        title: Some(format!("title {id}")),
        status: status.into(),
        agent_id: None,
        retro: Some("✓".into()),
        started_at: "2026-11-21T09:00:00+00:00".into(),
        ended_at: Some("2026-11-21T10:05:00+00:00".into()),
        cost_usd: Some(3.23),
        tokens: Some(500_000),
        ctx_peak_k: Some(80),
        r#ref: None,
        short: None,
        accepted_at: None,
    };
    i.history = vec![row("T-2", "failed"), row("T-1", "done")];
    let m = build_model(&i, true, None);
    let a = App::new(Toggles {
        tab: Tab::History,
        ..Default::default()
    });
    let b = render(&a, &m, 140, 30);
    let t = text(&b);
    assert!(
        t.contains("tenant") && t.contains("retro") && t.contains("duration"),
        "{t}"
    );
    assert!(
        t.contains("$3.23") && t.contains("500k") && t.contains("80k") && t.contains("1h 05m"),
        "{t}"
    );
    assert_eq!(fg_at(&b, "T-1", "done"), Some(theme::DONE));
    assert_eq!(fg_at(&b, "T-2", "failed"), Some(theme::RED));
}

#[test]
fn inspector_without_jobs_says_where_they_go() {
    let mut a = App::new(Toggles {
        tab: Tab::Inspector,
        ..Default::default()
    });
    a.sync(&model());
    let t = text(&render(&a, &model(), 120, 30));
    assert!(t.contains("acme") && t.contains("nova"), "{t}");
    assert!(t.contains("no jobs: write .kitchen/checks.toml"), "{t}");
}

// ----- mouse targets, help, canvas look -----

pub fn render_hits(app: &App, m: &Model, w: u16, h: u16) -> (Buffer, crate::tui::app::Hits) {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    let mut hits = Default::default();
    t.draw(|f| hits = super::draw(f, app, m)).unwrap();
    (t.backend().buffer().clone(), hits)
}

/// (x, y) of the first `needle` on the first line containing `line_has`.
pub fn spot(b: &Buffer, line_has: &str, needle: &str) -> (u16, u16) {
    let ls = lines(b);
    let y = ls
        .iter()
        .position(|l| l.contains(line_has))
        .unwrap_or_else(|| panic!("no line with {line_has}:\n{}", text(b)));
    let byte = ls[y]
        .find(needle)
        .unwrap_or_else(|| panic!("no {needle} in {}", ls[y]));
    (
        unicode_width::UnicodeWidthStr::width(&ls[y][..byte]) as u16,
        y as u16,
    )
}

fn hit_at(
    b: &Buffer,
    hits: &crate::tui::app::Hits,
    line_has: &str,
    needle: &str,
) -> Option<Target> {
    let (x, y) = spot(b, line_has, needle);
    hits.at(x, y).cloned()
}

use crate::tui::app::Target;
use crate::tui::model::NodeKey;

#[test]
fn tabs_and_the_f1_hint_are_clickable() {
    let (b, h) = render_hits(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    assert_eq!(
        hit_at(&b, &h, "kitchen", "history"),
        Some(Target::Tab(Tab::History))
    );
    assert_eq!(
        hit_at(&b, &h, "kitchen", "the pass"),
        Some(Target::Tab(Tab::Pass))
    );
    assert_eq!(hit_at(&b, &h, "F1 help", "F1 help"), Some(Target::Help));
    assert_eq!(
        hit_at(&b, &h, "F5 reload", "F5 reload"),
        Some(Target::Reload)
    );
}

#[test]
fn reload_confirm_says_what_happens() {
    let mut a = app(Tab::Brigade, View::Table);
    a.input = crate::tui::app::Input::Confirm(crate::tui::app::Pending::Reload);
    let line = crate::tui::view::chrome::status_line(&a, 200).to_string();
    assert!(
        line.contains("rebuild and restart kitchen?")
            && line.contains("agents keep running")
            && line.contains("y / n"),
        "{line}"
    );
}

#[test]
fn table_rows_are_clickable() {
    let (b, h) = render_hits(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    assert_eq!(
        hit_at(&b, &h, "task number 8", "cook8"),
        Some(Target::Row(NodeKey::Agent(8)))
    );
    assert_eq!(
        hit_at(&b, &h, "task number 8", "—"),
        Some(Target::Row(NodeKey::Agent(8))),
        "whole row"
    );
}

#[test]
fn cards_and_rows_inside_cards_are_clickable() {
    let (b, h) = render_hits(&cards(crate::tui::app::Style::A), &model(), 120, 40);
    assert_eq!(
        hit_at(&b, &h, "○  NOV  ─", "NOV"),
        Some(Target::Row(NodeKey::Tenant("nova".into())))
    );
    assert_eq!(
        hit_at(&b, &h, "cook8", "cook8"),
        Some(Target::Row(NodeKey::Agent(8)))
    );
    assert_eq!(
        hit_at(&b, &h, "●  ACM  ─", "ACM"),
        Some(Target::Row(NodeKey::Agent(5)))
    );
}

#[test]
fn side_pass_items_are_clickable_cards_with_hints() {
    let (b, h) = render_hits(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    assert_eq!(
        hit_at(&b, &h, "Block the three IPs", "Block"),
        Some(Target::PassRow(1))
    );
    assert_eq!(fg_at(&b, "THE PASS", "THE PASS"), Some(theme::SOUS));
    let t = text(&b);
    assert!(t.contains("click to answer"), "{t}");
    // The first card (oldest, most urgent) has a red frame, as in the canvas.
    let (x, y) = spot(&b, "●  ACM  acme › cook7", "●  ACM  acme › cook7");
    assert_eq!(b[(x - 2, y - 1)].fg, theme::RED, "{t}");
}

#[test]
fn pass_options_and_plan_items_are_clickable() {
    let m = pass_model(vec![question(1, 7, QKind::Dialog)]);
    let (b, h) = render_hits(&pass_app(&m), &m, 140, 40);
    assert_eq!(
        hit_at(&b, &h, "Yes, block", "Yes"),
        Some(Target::PassOption { qid: 1, n: 1 })
    );
    assert_eq!(
        hit_at(&b, &h, "Rate limit", "Rate"),
        Some(Target::PassOption { qid: 1, n: 2 })
    );
    assert_eq!(
        hit_at(&b, &h, "acme › cook7 T-7", "acme"),
        Some(Target::PassRow(1))
    );

    let mut i = inputs();
    i.human = vec![question(4, 5, QKind::Plan)];
    let item = |idx: u32| crate::ledger::PlanItem {
        id: idx as i64,
        idx,
        task_id: format!("T-{idx}"),
        title: None,
        name: format!("cook{idx}"),
        model: None,
        note: None,
        approved: None,
    };
    i.plan_items.insert(4, vec![item(1), item(2)]);
    let m = build_model(&i, true, None);
    let (b, h) = render_hits(&pass_app(&m), &m, 140, 40);
    assert_eq!(
        hit_at(&b, &h, "2 T-2 as cook2", "T-2"),
        Some(Target::PlanItem { qid: 4, idx: 2 })
    );
}

#[test]
fn the_mouse_lights_what_a_click_picks_on_the_pass() {
    use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    let mut i = inputs();
    i.human.push(question(2, 7, QKind::Dialog));
    let m = build_model(&i, true, None);
    let mut a = pass_app(&m);
    let (b, h) = render_hits(&a, &m, 140, 40);
    let (x, y) = spot(&b, "Rate limit", "Rate");
    let moved = MouseEvent {
        kind: MouseEventKind::Moved,
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(
        crate::tui::app::on_mouse(&mut a, &m, &h, moved, std::time::Instant::now()),
        None
    );
    let b = render(&a, &m, 140, 40);
    let (yes_x, yes_y) = spot(&b, "Yes, block", "Yes");
    assert_eq!(b[(x, y)].bg, theme::HOVER_BG, "the option under the mouse");
    assert_eq!(b[(x + 20, y)].bg, theme::HOVER_BG, "its whole row");
    assert_ne!(
        b[(yes_x, yes_y)].bg,
        theme::HOVER_BG,
        "not the other options"
    );

    // A pass row lights too, both its lines; the selected one keeps its own background.
    let ls = lines(&b);
    let rows: Vec<(u16, u16)> = ls
        .iter()
        .enumerate()
        .filter(|(_, l)| l.contains("acme › cook7 T-7"))
        .map(|(y, l)| {
            (
                unicode_width::UnicodeWidthStr::width(&l[..l.find("acme").unwrap()]) as u16,
                y as u16,
            )
        })
        .collect();
    assert_eq!(rows.len(), 2, "two questions of cook7");
    let ((sx, sy), (ox, oy)) = (rows[0], rows[1]);
    a.hover = Some((ox, oy));
    let b = render(&a, &m, 140, 40);
    assert_eq!(b[(ox, oy)].bg, theme::HOVER_BG);
    assert_eq!(
        b[(ox, oy + 1)].bg,
        theme::HOVER_BG,
        "the whole two-line row"
    );
    a.hover = Some((sx, sy));
    let b = render(&a, &m, 140, 40);
    assert_eq!(
        b[(sx, sy)].bg,
        theme::SELECTED_BG,
        "the selected row stays selected"
    );

    // The tenant's chip keeps its color under the mouse, selected or not.
    a.hover = None;
    let calm = render(&a, &m, 140, 40);
    for (cx, cy) in [(sx, sy), (ox, oy)] {
        a.hover = Some((cx, cy));
        let lit = render(&a, &m, 140, 40);
        let chip = |b: &ratatui::buffer::Buffer| -> Vec<Color> {
            (cx - 6..cx - 1).map(|x| b[(x, cy)].bg).collect()
        };
        assert!(
            chip(&calm).contains(&theme::PALETTE[0]),
            "{:?}",
            chip(&calm)
        );
        assert_eq!(chip(&lit), chip(&calm));
    }

    // Nothing clickable on the pass under the mouse: no light.
    a.hover = Some((0, 0));
    let b = render(&a, &m, 140, 40);
    assert!((0..140).all(|x| b[(x, 0)].bg != theme::HOVER_BG));
}

#[test]
fn long_question_text_wraps_and_options_stay_clickable() {
    let mut q = question(1, 7, QKind::Dialog);
    q.text = "word ".repeat(60);
    let m = pass_model(vec![q]);
    let (b, h) = render_hits(&pass_app(&m), &m, 140, 40);
    assert_eq!(
        hit_at(&b, &h, "Rate limit", "Rate"),
        Some(Target::PassOption { qid: 1, n: 2 })
    );
}

#[test]
fn history_rows_are_clickable() {
    let mut i = inputs();
    let row = |id: &str| crate::ledger::TaskRow {
        tenant: "acme".into(),
        task_id: id.into(),
        title: None,
        status: "done".into(),
        agent_id: None,
        retro: None,
        started_at: "2026-11-21T09:00:00+00:00".into(),
        ended_at: None,
        cost_usd: None,
        tokens: None,
        ctx_peak_k: None,
        r#ref: None,
        short: None,
        accepted_at: None,
    };
    i.history = vec![row("T-2"), row("T-1")];
    let m = build_model(&i, true, None);
    let a = App::new(Toggles {
        tab: Tab::History,
        ..Default::default()
    });
    let (b, h) = render_hits(&a, &m, 140, 30);
    assert_eq!(hit_at(&b, &h, "T-1", "T-1"), Some(Target::HistoryRow(1)));
}

#[test]
fn f1_help_lists_keys_for_every_tab_and_the_mouse() {
    let mut a = app(Tab::Brigade, View::Table);
    a.help = true;
    let t = text(&render(&a, &model(), 120, 62));
    for s in [
        "KEYS",
        "orders",
        "brigade",
        "the pass",
        "plan",
        "history",
        "mouse",
        "double click",
        "let sous decide",
        "any key closes",
    ] {
        assert!(t.contains(s), "missing {s}:\n{t}");
    }
}

#[test]
fn canvas_backgrounds_bars_and_footer_keys() {
    let mut a = app(Tab::Brigade, View::Table);
    a.toggles.thread = crate::tui::app::ThreadSize::Hide;
    let b = render(&a, &model(), 160, 30);
    assert_eq!(b[(0, 0)].bg, theme::BAR_BG, "header bar");
    assert_eq!(b[(0, 29)].bg, theme::BAR_BG, "footer bar");
    assert_eq!(b[(60, 20)].bg, theme::BG, "body");
    assert_eq!(b[(150, 20)].bg, theme::SIDE_BG, "pass beside the table");
    assert_eq!(fg_at(&b, "move", "↑↓"), Some(theme::SOUS));
    assert_eq!(fg_at(&b, "↑↓", "move"), Some(theme::DIM));
}

#[test]
fn header_tabs_and_totals_in_canvas_colors() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 240, 30);
    assert_eq!(
        fg_at(&b, "kitchen", "brigade"),
        Some(theme::SOUS),
        "active tab"
    );
    assert_eq!(fg_at(&b, "kitchen", "history"), Some(theme::DIM));
    assert_eq!(
        fg_at(&b, "kitchen", "1 │ orders"),
        Some(theme::RED),
        "pass count"
    );
    assert_eq!(fg_at(&b, "kitchen", "$58.97"), Some(theme::GREEN));
    assert_eq!(fg_at(&b, "kitchen", "2 cooks"), Some(theme::BLUE));
    assert!(lines(&b)[1].contains("▓"), "budget bar: {}", lines(&b)[1]);
}

/// The brigade's CTX column (canvas `Main`, 2026-12-07): the bar spans half the window
/// (500k of 1M), blue below 15 % of the window, amber from 15 %, red from 25 %.
#[test]
fn brigade_shows_each_agents_context() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 160, 40);
    assert!(text(&b).contains("CTX"), "{}", text(&b));
    let l = lines(&b)
        .into_iter()
        .find(|l| l.contains("task number 7"))
        .unwrap();
    assert!(l.contains("▰▱▱▱▱▱ 112k"), "{l}");
    assert_eq!(fg_at(&b, "task number 7", "▰"), Some(theme::BLUE));
    assert_eq!(
        fg_at(&b, "task number 7", "112k"),
        Some(theme::DIM),
        "below the amber mark: dim"
    );
    let l8 = lines(&b)
        .into_iter()
        .find(|l| l.contains("task number 8"))
        .unwrap();
    assert!(!l8.contains('▱'), "no ctx, no bar: {l8}");
    for (k, bar, color) in [
        (168, "▰▰▱▱▱▱ 168k", theme::AMBER),
        (274, "▰▰▰▱▱▱ 274k", theme::RED),
        (900, "▰▰▰▰▰▰ 900k", theme::RED),
    ] {
        let mut i = inputs();
        i.agents[2].ctx_k = Some(k);
        let b = render(
            &app(Tab::Brigade, View::Table),
            &build_model(&i, true, None),
            160,
            40,
        );
        let l = lines(&b)
            .into_iter()
            .find(|l| l.contains("task number 7"))
            .unwrap();
        assert!(l.contains(bar), "{k}: {l}");
        assert_eq!(fg_at(&b, "task number 7", "▰"), Some(color), "{k}");
        assert_eq!(
            fg_at(&b, "task number 7", &format!("{k}k")),
            Some(color),
            "{k}"
        );
    }
    let mut i = inputs();
    i.agents[1].ctx_k = Some(96);
    let b = render(
        &app(Tab::Brigade, View::Table),
        &build_model(&i, true, None),
        160,
        40,
    );
    assert!(
        text(&b)
            .lines()
            .any(|l| l.contains("ACM") && l.contains("▰▱▱▱▱▱ 96k")),
        "the sous row: {}",
        text(&b)
    );
}

#[test]
fn brigade_header_has_level_view_and_style_segments_like_the_canvas() {
    let b = render(&app(Tab::Brigade, View::Cards), &model(), 240, 30);
    let ls = lines(&b);
    for s in [
        "tree",
        "one level",
        "cards",
        "table",
        "A outline",
        "B detailed",
        "C state",
    ] {
        assert!(ls[1].contains(s), "missing {s}: {}", ls[1]);
    }
    let b = render(&app(Tab::Brigade, View::Table), &model(), 260, 30);
    let ls = lines(&b);
    let (x, y) = spot(&b, "kitchen", "│ tree");
    let x = x + 2;
    assert_eq!(
        (b[(x, y)].fg, b[(x, y)].bg),
        (theme::SOUS, theme::BORDER),
        "active segment"
    );
    let (x, y) = spot(&b, "kitchen", "one level");
    assert_eq!(
        (b[(x, y)].fg, b[(x, y)].bg),
        (theme::TEXT, theme::BAR_BG),
        "inactive segment"
    );
    assert!(
        ls[0].contains("╭") && ls[2].contains("╰"),
        "segment frames:\n{}\n{}",
        ls[0],
        ls[2]
    );
    // The active tab is underlined by a cream bar on the row below it.
    let (x, _) = spot(&b, "kitchen", "brigade");
    assert_eq!((b[(x, 2)].symbol(), b[(x, 2)].fg), ("━", theme::SOUS));
}

#[test]
fn tabs_have_dividers_and_the_active_tab_includes_its_count() {
    let mut a = app(Tab::Pass, View::Table);
    a.sync(&model());
    let b = render(&a, &model(), 200, 30);
    let ls = lines(&b);
    assert!(
        ls[1].contains("│ brigade │ the pass 1 │ orders │ history │ inspector │"),
        "{}",
        ls[1]
    );
    // The whole active tab is lit and underlined, its count included.
    let (x, y) = spot(&b, "kitchen", "the pass 1");
    let count_x = x + "the pass ".len() as u16;
    assert_eq!(
        b[(count_x, y)].bg,
        theme::SELECTED_BG,
        "count on the active tab's background"
    );
    assert_eq!(b[(count_x, y)].fg, theme::RED, "count keeps its color");
    assert_eq!(
        (b[(count_x, 2)].symbol(), b[(count_x, 2)].fg),
        ("━", theme::SOUS),
        "underline under the count"
    );
    assert_eq!(
        b[(x - 1, 2)].symbol(),
        "━",
        "underline from the tab's left padding"
    );
    let (hx, _) = spot(&b, "kitchen", "history");
    assert_eq!(b[(hx, 2)].symbol(), " ", "inactive tabs are not underlined");
}

#[test]
fn tenants_mode_draws_the_strip_and_only_the_picked_tree() {
    let m = model();
    let mut a = app(Tab::Brigade, View::Table);
    a.toggles.levels = Levels::Tenants;
    a.toggles.strip_pick = Some("acme".into());
    a.sync(&m);
    let (b, h) = render_hits(&a, &m, 160, 30);
    let t = text(&b);
    let strip = lines(&b)
        .into_iter()
        .find(|l| l.contains("chef1 │"))
        .unwrap_or_else(|| panic!("{t}"));
    assert!(strip.starts_with(" ● chef1 │ ● ACM │ ✓ NOV │ "), "{strip}");
    assert_eq!(fg_at(&b, "chef1 │", "chef1"), Some(theme::CHEF));
    assert_eq!(
        fg_at(&b, "chef1 │", "● chef1"),
        Some(theme::WORKING),
        "the chef works"
    );
    assert_eq!(
        fg_at(&b, "chef1 │", "● ACM"),
        Some(theme::RED),
        "a question waits in acme"
    );
    assert_eq!(
        fg_at(&b, "chef1 │", "✓"),
        Some(theme::DIM),
        "nova: no cooks"
    );
    assert_eq!(
        hit_at(&b, &h, "chef1 │", "NOV"),
        Some(Target::Strip(Some("nova".into())))
    );
    assert_eq!(
        hit_at(&b, &h, "chef1 │", "chef1"),
        Some(Target::Strip(None))
    );
    assert!(t.contains("cook7") && t.contains("cook8"), "{t}");
    assert_eq!(
        t.matches("NOV").count(),
        1,
        "nova is in the strip only: {t}"
    );
    a.toggles.tenant_style = crate::tui::app::TenantStyle::Full;
    let full = text(&render(&a, &m, 160, 30));
    assert!(
        full.contains("● chef1 │ ● acme │ ✓ nova │"),
        "the title (default: the id) in the tab: {full}"
    );
}

#[test]
fn the_strip_is_tabs_standing_on_the_rule() {
    use ratatui::style::Modifier;
    let m = model();
    let mut a = app(Tab::Brigade, View::Table);
    a.toggles.levels = Levels::Tenants;
    a.toggles.strip_pick = Some("nova".into());
    a.sync(&m);
    let (b, h) = render_hits(&a, &m, 160, 30);
    let (acm, nova) = (m.badges["acme"].color, m.badges["nova"].color);
    let (_, y) = spot(&b, "chef1 │", "chef1");
    // " ● chef1 │ ● ACM │ ✓ NOV │": tabs at 0..9, 10..17, 18..25, dividers at 9, 17, 25.
    for x in [9, 17, 25] {
        assert_eq!(b[(x, y)].symbol(), "│", "x {x}");
        assert_eq!(b[(x, y + 1)].symbol(), "┴", "x {x}");
        assert_eq!(b[(x, y - 1)].symbol(), "╷", "x {x}");
    }
    // The gap above the tabs: the dividers and the picked tab's bar only, no fill.
    for x in (0..9).chain(10..17).chain(18..25) {
        if x < 18 {
            assert_eq!(b[(x, y - 1)].symbol(), " ", "x {x}");
        } else {
            assert_eq!((b[(x, y - 1)].symbol(), b[(x, y - 1)].fg), ("━", nova));
        }
        assert_ne!(b[(x, y - 1)].bg, theme::SELECTED_BG, "x {x}");
        assert_ne!(b[(x, y - 1)].bg, theme::QUESTION_BG, "x {x}");
    }
    // The picked tab: lit whole, its name bold in its color, the rule under it thick.
    for x in 18..25 {
        assert_eq!(b[(x, y)].bg, theme::SELECTED_BG, "x {x}");
        assert_eq!((b[(x, y + 1)].symbol(), b[(x, y + 1)].fg), ("━", nova));
    }
    assert_eq!(b[(21, y)].fg, nova);
    assert!(b[(21, y)].modifier.contains(Modifier::BOLD));
    // The others: their color dimmed; acme waits, its wash from divider to divider.
    assert_eq!(b[(13, y)].fg, acm);
    assert!(b[(13, y)].modifier.contains(Modifier::DIM));
    for x in 10..17 {
        assert_eq!(b[(x, y)].bg, theme::QUESTION_BG, "x {x}");
        assert_eq!(b[(x, y + 1)].symbol(), "─");
    }
    assert_ne!(b[(9, y)].bg, theme::QUESTION_BG, "not the divider");
    // The rule runs on to the edge of the table; the header follows it.
    assert_eq!(b[(60, y + 1)].symbol(), "─");
    assert!(lines(&b)[y as usize + 2].contains("AGENT"));
    // The whole tab is clickable, its padding too.
    for x in [18, 24] {
        assert_eq!(
            h.at(x, y).cloned(),
            Some(Target::Strip(Some("nova".into())))
        );
    }
    // Picked, a waiting tab is lit; the chef's bar is violet.
    a.toggles.strip_pick = Some("acme".into());
    let b = render(&a, &m, 160, 30);
    assert_eq!(b[(10, y)].bg, theme::SELECTED_BG);
    assert_eq!(b[(11, y)].fg, theme::RED);
    a.toggles.strip_pick = None;
    let b = render(&a, &m, 160, 30);
    assert_eq!(
        (b[(0, y + 1)].symbol(), b[(0, y + 1)].fg),
        ("━", theme::CHEF)
    );
}

#[test]
fn the_strip_wraps_when_it_does_not_fit() {
    let mut i = inputs();
    i.tenants = ["acme", "nova", "aaa", "bbb", "ccc", "ddd", "eee", "fff"]
        .iter()
        .map(|t| tenant(t))
        .collect();
    for t in &mut i.tenants {
        t.title = Some(format!("{} with a long title", t.id));
    }
    let m = build_model(&i, true, None);
    let mut a = app(Tab::Brigade, View::Table);
    a.toggles.levels = Levels::Tenants;
    a.toggles.tenant_style = crate::tui::app::TenantStyle::Full;
    a.sync(&m);
    let t = text(&render(&a, &m, 100, 30));
    assert!(
        t.contains("fff with a long title"),
        "every tenant shows: {t}"
    );
    let first = t.lines().position(|l| l.contains("chef1 │")).unwrap();
    assert!(!t.lines().nth(first).unwrap().contains("fff with"), "{t}");
    let last = t.lines().position(|l| l.contains("fff with")).unwrap();
    assert!(last > first, "wrapped: {t}");
    for i in (first..=last).step_by(3) {
        let gap = t.lines().nth(i - 1).unwrap();
        let (tabs, rule) = (t.lines().nth(i).unwrap(), t.lines().nth(i + 1).unwrap());
        assert_eq!(
            tabs.matches('│').count(),
            rule.matches('┴').count(),
            "every line has its own rule: {t}"
        );
        assert_eq!(
            tabs.matches('│').count(),
            gap.matches('╷').count(),
            "every line has its own gap: {t}"
        );
    }
}

#[test]
fn settings_dialog_draws_the_style_the_order_and_its_buttons() {
    let mut i = inputs();
    i.tenants[0].title = Some("Acme Store".into());
    i.tenants[1].group = Some("home".into());
    let m = build_model(&i, true, None);
    let mut a = app(Tab::Brigade, View::Table);
    a.open_settings(&m);
    a.settings.as_mut().unwrap().at = crate::tui::app::SetAt::Order(1);
    let (b, h) = render_hits(&a, &m, 140, 40);
    let t = text(&b);
    for s in [
        "SETTINGS",
        "TENANTS IN THE STRIP",
        "◉ short",
        "○ full",
        "ORDER OF TENANTS",
        "shift+↑↓ move",
        "esc cancel",
        "⏎ save",
    ] {
        assert!(t.contains(s), "missing {s}:\n{t}");
    }
    let full = t.lines().find(|l| l.contains("○ full")).unwrap();
    assert!(
        full.contains(" Acme Store ") && full.contains(" nova "),
        "the full style's look: {full}"
    );
    let row = t.lines().find(|l| l.contains("home")).unwrap();
    assert!(
        row.contains(" 2 ") && row.contains(" NOV ") && row.contains("↑ ↓"),
        "{row}"
    );
    assert!(
        t.lines()
            .any(|l| l.contains(" 1 ") && l.contains("Acme Store") && l.contains("acme")),
        "title, then the id: {t}"
    );
    let (x, y) = spot(&b, "home", " 2 ");
    assert_eq!(b[(x, y)].bg, theme::SELECTED_BG, "the cursor's row");
    let (x, y) = spot(&b, "Acme Store acme", " 1 ");
    assert_ne!(b[(x, y)].bg, theme::SELECTED_BG, "another row");
    assert_eq!(
        hit_at(&b, &h, "○ full", "full"),
        Some(Target::SetStyle(crate::tui::app::TenantStyle::Full))
    );
    assert_eq!(hit_at(&b, &h, "home", "↑"), Some(Target::SetMove(1, true)));
    assert_eq!(hit_at(&b, &h, "home", "↓"), Some(Target::SetMove(1, false)));
    assert_eq!(hit_at(&b, &h, "home", "NOV"), Some(Target::SetRow(1)));
    assert_eq!(hit_at(&b, &h, "⏎ save", "⏎ save"), Some(Target::SetSave));
    assert_eq!(
        hit_at(&b, &h, "esc cancel", "esc cancel"),
        Some(Target::SetCancel)
    );
}

#[test]
fn settings_dialog_draws_the_columns_checked_or_not() {
    use crate::tui::app::{Col, SetAt};
    let m = build_model(&inputs(), true, None);
    let mut a = app(Tab::Brigade, View::Table);
    a.open_settings(&m);
    let s = a.settings.as_mut().unwrap();
    s.cols.flip(Col::Model);
    s.at = SetAt::Col(Col::Ctx);
    let (b, h) = render_hits(&a, &m, 140, 40);
    let t = text(&b);
    assert!(
        t.contains("COLUMNS IN THE TABLE") && t.contains("space show / hide"),
        "{t}"
    );
    let row = t
        .lines()
        .find(|l| l.contains("[x] progress"))
        .unwrap_or_else(|| panic!("{t}"));
    assert!(
        row.contains("[x] ctx")
            && row.contains("[ ] model")
            && row.contains("[x] $")
            && row.contains("[x] tok"),
        "{row}"
    );
    let order = |n: &str| t.lines().position(|l| l.contains(n)).unwrap();
    assert!(
        order("TENANTS IN THE STRIP") < order("COLUMNS")
            && order("COLUMNS") < order("ORDER OF TENANTS"),
        "{t}"
    );
    assert_eq!(
        hit_at(&b, &h, "[x] progress", "] tok"),
        Some(Target::SetCol(Col::Tok))
    );
    assert_eq!(
        hit_at(&b, &h, "[x] progress", "[ ] model"),
        Some(Target::SetCol(Col::Model))
    );
    let (x, y) = spot(&b, "[x] progress", "[x] ctx");
    assert_eq!(b[(x, y)].bg, theme::SELECTED_BG, "the cursor's column");
    let (x, y) = spot(&b, "[x] progress", "[x] tok");
    assert_ne!(b[(x, y)].bg, theme::SELECTED_BG, "another column");
}

#[test]
fn segments_are_clickable() {
    let (b, h) = render_hits(&app(Tab::Brigade, View::Table), &model(), 260, 30);
    use crate::tui::app::Style;
    assert_eq!(
        hit_at(&b, &h, "kitchen", "one level"),
        Some(Target::Levels(Levels::One))
    );
    assert_eq!(
        hit_at(&b, &h, "kitchen", "cards"),
        Some(Target::View(View::Cards))
    );
    let (b, h) = render_hits(&app(Tab::Brigade, View::Cards), &model(), 240, 30);
    assert_eq!(
        hit_at(&b, &h, "kitchen", "B detailed"),
        Some(Target::Style(Style::B))
    );
}

#[test]
fn narrow_header_keeps_tabs_segments_and_the_pass_count() {
    // 140: the table's segments (levels, focus, view) need room.
    let b = render(&app(Tab::Brigade, View::Table), &model(), 140, 30);
    let row = &lines(&b)[1];
    assert!(
        row.contains("inspector") && row.contains("● 1 on the pass"),
        "{row}"
    );
    assert!(
        row.contains("│ tree │ one │") && row.contains("│ all │ you │"),
        "short labels: {row}"
    );
    let wide = &lines(&render(&app(Tab::Brigade, View::Table), &model(), 240, 30))[1];
    assert!(
        wide.contains("one level") && wide.contains("● 1 on the pass"),
        "{wide}"
    );
}

#[test]
fn other_tabs_show_totals_without_segments() {
    let a = App::new(Toggles {
        tab: Tab::History,
        ..Default::default()
    });
    let row = &lines(&render(&a, &model(), 160, 30))[1];
    assert!(
        row.contains("$58.97 of $240.00") && !row.contains("all levels"),
        "{row}"
    );
}

#[test]
fn selected_row_has_a_cream_mark() {
    let b = render(&app(Tab::Brigade, View::Table), &model(), 160, 30);
    let (_, y) = spot(&b, "chef1", "chef1");
    assert_eq!(b[(0, y)].symbol(), "▌");
    assert_eq!(b[(0, y)].fg, theme::SOUS);
}

// ----- agent thread -----

fn thread_app(size: crate::tui::app::ThreadSize) -> App {
    use crate::thread::Turn;
    use crate::tui::app::{ThreadRow, ThreadView};
    let row = |who: Option<&str>, turn, text: &str| ThreadRow {
        who: who.map(String::from),
        turn,
        text: text.into(),
        at: "12:31".into(),
        detail: None,
    };
    let mut a = app(Tab::Brigade, View::Table);
    a.toggles.thread = size;
    a.sel_brigade = Some(NodeKey::Agent(7));
    a.sync(&model());
    a.thread = Some(ThreadView {
        agent: 7,
        found: true,
        plain: None,
        rows: vec![
            row(
                Some("sous acme"),
                Turn::In,
                "Brief: find the brute force in access.log",
            ),
            row(None, Turn::Out, "On it."),
            row(None, Turn::Tool, "Bash · grep -c POST access.log"),
            row(Some("you"), Turn::In, "check 30 days too"),
        ],
    });
    a
}

#[test]
fn half_thread_sits_under_the_brigade_with_sender_labels() {
    let b = render(
        &thread_app(crate::tui::app::ThreadSize::Half),
        &model(),
        160,
        40,
    );
    let t = text(&b);
    let ls = lines(&b);
    let bar = ls
        .iter()
        .position(|l| l.contains("THREAD"))
        .expect("thread bar");
    let agent_header = ls
        .iter()
        .position(|l| l.contains("AGENT"))
        .expect("brigade header");
    assert!(agent_header < bar, "brigade above the thread:\n{t}");
    assert!(
        ls[bar].contains("cook7") && ls[bar].contains("T-7"),
        "{}",
        ls[bar]
    );
    assert_eq!(fg_at(&b, "Brief: find", "sous acme"), Some(theme::SOUS));
    assert_eq!(fg_at(&b, "check 30 days", "you"), Some(theme::SOUS));
    assert_eq!(
        fg_at(&b, "On it.", "cook7"),
        Some(theme::COOK),
        "the agent's own lines in its role color"
    );
    assert_eq!(fg_at(&b, "grep -c", "tool"), Some(theme::GUIDE));
    assert!(
        ls.iter()
            .any(|l| l.contains("check 30 days too") && l.contains("12:31")),
        "{t}"
    );
}

/// Background of the first cell where `needle` starts on a line containing `line_has`.
pub fn bg_at(b: &Buffer, line_has: &str, needle: &str) -> Option<Color> {
    let ls = lines(b);
    let y = ls.iter().position(|l| l.contains(line_has))?;
    let line = &ls[y];
    let byte = line.find(needle)?;
    let x = unicode_width::UnicodeWidthStr::width(&line[..byte]) as u16;
    Some(b[(x, y as u16)].bg)
}

#[test]
fn incoming_turns_have_a_background() {
    let b = render(
        &thread_app(crate::tui::app::ThreadSize::Half),
        &model(),
        160,
        40,
    );
    assert_eq!(
        bg_at(&b, "check 30 days", "check"),
        Some(theme::IN_YOU_BG),
        "your words"
    );
    assert_eq!(
        bg_at(&b, "Brief: find", "Brief"),
        Some(theme::IN_BG),
        "another sender's"
    );
    assert_ne!(
        bg_at(&b, "On it.", "On it."),
        Some(theme::IN_BG),
        "the agent's reply has none"
    );
    assert_ne!(bg_at(&b, "On it.", "On it."), Some(theme::IN_YOU_BG));
    assert_ne!(
        bg_at(&b, "check 30 days", "you"),
        Some(theme::IN_YOU_BG),
        "not the label"
    );
}

#[test]
fn an_incoming_turn_has_a_bar_in_its_senders_color_and_two_in_a_row_a_gap() {
    use crate::thread::Turn;
    use crate::tui::app::ThreadRow;
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    let rows = &mut a.thread.as_mut().expect("a thread").rows;
    rows.push(ThreadRow {
        who: Some("you".into()),
        turn: Turn::In,
        text: "and the password form".into(),
        at: "12:32".into(),
        detail: None,
    });
    let b = render(&a, &model(), 160, 40);
    let ls = lines(&b);
    // `▌` right before the text, in the sender's color on the turn's background.
    for (line, word, color, bg) in [
        ("check 30 days", "check", theme::SOUS, theme::IN_YOU_BG),
        ("Brief: find", "Brief", theme::SOUS, theme::IN_BG),
    ] {
        let (x, y) = spot(&b, line, word);
        let cell = &b[(x - 1, y)];
        assert_eq!(
            (cell.symbol(), cell.fg, cell.bg),
            ("▌", color, bg),
            "{line}"
        );
    }
    let (x, y) = spot(&b, "On it.", "On it.");
    assert_ne!(
        b[(x - 1, y)].symbol(),
        "▌",
        "the agent's own text has no bar"
    );
    // Two of your turns in a row are kept apart by an empty line.
    let first = ls
        .iter()
        .position(|l| l.contains("check 30 days"))
        .expect("first");
    let second = ls
        .iter()
        .position(|l| l.contains("and the password form"))
        .expect("second");
    assert_eq!(second, first + 2, "{}", ls.join("\n"));
}

#[test]
fn every_box_names_alt_v_for_an_image() {
    use crate::tui::app::Input;
    use crate::tui::editor::Editor;
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    a.input = Input::Message {
        agent: 7,
        text: Editor::with_text(true, "look"),
    };
    let t = text(&render(&a, &model(), 180, 40));
    assert!(t.contains("alt+v image") && !t.contains("ctrl+v"), "{t}");
    a.input = Input::Answer {
        qid: 1,
        text: Editor::with_text(false, "x"),
    };
    let t = text(&render(&a, &model(), 180, 40));
    assert!(t.contains("alt+v image"), "{t}");
}

#[test]
fn full_thread_hides_the_brigade_and_hide_leaves_the_bar() {
    let full = text(&render(
        &thread_app(crate::tui::app::ThreadSize::Full),
        &model(),
        160,
        40,
    ));
    assert!(
        !full.contains("AGENT") && full.contains("check 30 days too"),
        "{full}"
    );
    let b = render(
        &thread_app(crate::tui::app::ThreadSize::Hide),
        &model(),
        160,
        40,
    );
    let hidden = text(&b);
    assert!(
        hidden.contains("THREAD") && !hidden.contains("check 30 days too"),
        "{hidden}"
    );
    let ls = lines(&b);
    assert_eq!(
        ls.iter().position(|l| l.contains("THREAD")),
        Some(ls.len() - 3),
        "the bar sits right above the status line"
    );
}

#[test]
fn thread_size_segments_are_clickable_and_lit() {
    let (b, h) = render_hits(
        &thread_app(crate::tui::app::ThreadSize::Half),
        &model(),
        160,
        40,
    );
    use crate::tui::app::ThreadSize;
    assert_eq!(
        hit_at(&b, &h, "THREAD", "full"),
        Some(Target::ThreadSize(ThreadSize::Full))
    );
    let (x, y) = spot(&b, "THREAD", "half");
    assert_eq!(b[(x, y)].bg, theme::BORDER, "the current size is lit");
}

#[test]
fn the_thread_title_offers_compact_and_for_chef_or_sous_restart() {
    // Cook 7 waits on the pass: compact only, dimmed.
    let (b, h) = render_hits(
        &thread_app(crate::tui::app::ThreadSize::Half),
        &model(),
        200,
        40,
    );
    let title = lines(&b)
        .into_iter()
        .find(|l| l.contains("THREAD"))
        .unwrap();
    assert!(
        title.contains("⇲ compact C") && !title.contains("restart"),
        "{title}"
    );
    assert_eq!(
        fg_at(&b, "THREAD", "⇲ compact"),
        Some(theme::DIM),
        "a busy agent's button is dim"
    );
    assert_eq!(
        hit_at(&b, &h, "THREAD", "⇲ compact"),
        Some(Target::Session('C')),
        "a press still says why"
    );
    // The sous rests: both, lit.
    let mut i = inputs();
    i.agents
        .iter_mut()
        .filter(|a| a.id == 5)
        .for_each(|a| a.state = "idle".into());
    let m = build_model(&i, true, None);
    let mut a = app(Tab::Brigade, View::Table);
    a.sel_brigade = Some(NodeKey::Agent(5));
    a.sync(&m);
    let (b, h) = render_hits(&a, &m, 200, 40);
    let title = lines(&b)
        .into_iter()
        .find(|l| l.contains("THREAD"))
        .unwrap();
    assert!(
        title.contains("⇲ compact C") && title.contains("↻ restart R"),
        "{title}"
    );
    assert_eq!(fg_at(&b, "THREAD", "↻ restart"), Some(theme::TEXT));
    assert_eq!(
        hit_at(&b, &h, "THREAD", "↻ restart"),
        Some(Target::Session('R'))
    );
}

#[test]
fn an_undelivered_ask_beside_the_thread_offers_kitchens_options() {
    // A click on the agent's own option 3 would have been "Drop it" on the pass.
    let mut q = question(1, 7, QKind::Ask);
    q.options = vec!["Yes".into(), "No".into(), "Later".into()];
    q.status = QStatus::DeliveryFailed;
    q.answer = Some("option 1: Yes".into());
    q.raw = Some(crate::bus::ASK_MOVED.into());
    let m = pass_model(vec![q]);
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    a.sync(&m);
    let (b, h) = render_hits(&a, &m, 160, 40);
    let t = text(&b);
    assert!(t.contains("your answer: option 1: Yes"), "{t}");
    assert!(
        t.contains("1  Resend to the agent") && t.contains("3  Drop it"),
        "{t}"
    );
    assert!(
        !t.contains("3  Later"),
        "the agent's options are answered already: {t}"
    );
    assert_eq!(
        hit_at(&b, &h, "Drop it", "Drop"),
        Some(Target::PassOption { qid: 1, n: 3 })
    );
}

#[test]
fn a_waiting_agent_shows_its_question_and_clickable_options_beside_the_thread() {
    let m = pass_model(vec![question(1, 7, QKind::Dialog)]);
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    a.sync(&m);
    let (b, h) = render_hits(&a, &m, 160, 40);
    let t = text(&b);
    assert!(t.contains("waiting for you"), "{t}");
    let yes = lines(&b)
        .into_iter()
        .rposition(|l| l.contains("Yes, block"))
        .unwrap();
    let x = lines(&b)[yes].find("Yes").unwrap();
    let x = unicode_width::UnicodeWidthStr::width(&lines(&b)[yes][..x]) as u16;
    assert_eq!(
        h.at(x, yes as u16),
        Some(&Target::PassOption { qid: 1, n: 1 })
    );
}

#[test]
fn the_mouse_lights_an_option_in_the_waiting_panel() {
    use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    let m = pass_model(vec![question(1, 7, QKind::Dialog)]);
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    a.sync(&m);
    let (b, h) = render_hits(&a, &m, 160, 40);
    let y = lines(&b)
        .into_iter()
        .rposition(|l| l.contains("Yes, block"))
        .unwrap();
    let x =
        unicode_width::UnicodeWidthStr::width(&lines(&b)[y][..lines(&b)[y].find("Yes").unwrap()])
            as u16;
    let moved = MouseEvent {
        kind: MouseEventKind::Moved,
        column: x,
        row: y as u16,
        modifiers: KeyModifiers::NONE,
    };
    crate::tui::app::on_mouse(&mut a, &m, &h, moved, std::time::Instant::now());
    let b = render(&a, &m, 160, 40);
    assert_eq!(
        b[(x, y as u16)].bg,
        theme::HOVER_BG,
        "the option under the mouse"
    );
    assert_eq!(b[(x + 8, y as u16)].bg, theme::HOVER_BG, "its whole row");
}

#[test]
fn thread_drag_copies_a_wrapped_fragment_and_keeps_real_newlines() {
    use crate::tui::app::{Act, on_mouse};
    use ratatui::crossterm::event::{
        KeyModifiers, MouseButton::Left, MouseEvent, MouseEventKind::*,
    };
    let m = model();
    let mut a = thread_app(crate::tui::app::ThreadSize::Full);
    use ratatui::style::Modifier;
    let path = format!("https://example.test/{}end", "abcd/".repeat(12));
    let rows = &mut a.thread.as_mut().unwrap().rows;
    rows.truncate(1);
    rows[0].text = format!("skip `{path}`\n界e\u{301}xx");
    let (b, h) = render_hits(&a, &m, 64, 30);
    let start = spot(&b, "https:", "https:");
    let wide = spot(&b, "界", "界");
    let end = (wide.0 + 2, wide.1);
    let now = std::time::Instant::now();
    let event = |kind, (column, row)| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    for (from, to) in [(start, end), (end, start)] {
        assert_eq!(on_mouse(&mut a, &m, &h, event(Down(Left), from), now), None);
        assert_eq!(on_mouse(&mut a, &m, &h, event(Drag(Left), to), now), None);
        let b = render(&a, &m, 64, 30);
        assert!(b[start].modifier.contains(Modifier::REVERSED));
        assert!(b[wide].modifier.contains(Modifier::REVERSED));
        assert!(!b[(end.0 + 1, end.1)].modifier.contains(Modifier::REVERSED));
        assert_eq!(
            on_mouse(&mut a, &m, &h, event(Up(Left), to), now),
            Some(Act::Copy(format!("{path}\n界e\u{301}")))
        );
    }
}

#[test]
fn thread_drag_omits_guides_and_preserves_word_wrap_spaces() {
    use crate::tui::app::{Act, on_mouse};
    use ratatui::crossterm::event::{
        KeyModifiers, MouseButton::Left, MouseEvent, MouseEventKind::*,
    };

    let m = model();
    let mut a = thread_app(crate::tui::app::ThreadSize::Full);
    let rows = &mut a.thread.as_mut().unwrap().rows;
    rows.truncate(1);
    let words = "start some words that wrap under the hanging list indent";
    let path = "/home/a/very-long-path/that/is/visually/wrapped/on/screen/end";
    rows[0].text = format!("> - {words}\n\n```\n  {path}\n```");
    let (b, h) = render_hits(&a, &m, 52, 30);
    let start = spot(&b, "start", "start");
    let (x, y) = spot(&b, "end", "end");
    let at = std::time::Instant::now();
    let event = |kind, (column, row)| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    on_mouse(&mut a, &m, &h, event(Down(Left), start), at);
    // Some terminals deliver the release at the new location without intervening motion.
    assert_eq!(
        on_mouse(&mut a, &m, &h, event(Up(Left), (x + 2, y)), at),
        Some(Act::Copy(format!("{words}\n\n  {path}")))
    );
    let whole = a.thread.as_ref().unwrap().rows[0].text.clone();
    for result in [None, Some(Act::Copy(whole))] {
        assert_eq!(on_mouse(&mut a, &m, &h, event(Down(Left), start), at), None);
        assert_eq!(on_mouse(&mut a, &m, &h, event(Up(Left), start), at), result);
    }
}

#[test]
fn thread_drag_keeps_pressed_text_and_tool_target_during_refresh() {
    use crate::tui::app::{Act, on_mouse};
    use ratatui::crossterm::event::{
        KeyModifiers, MouseButton::Left, MouseEvent, MouseEventKind::*,
    };

    let m = model();
    let mut a = markdown_app();
    let now = std::time::Instant::now();
    let ev = |kind, (column, row)| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let append = |a: &mut App| {
        let rows = &mut a.thread.as_mut().unwrap().rows;
        let mut turn = rows[0].clone();
        turn.text = "new output".into();
        rows.push(turn);
    };
    let (b, h) = render_hits(&a, &m, 100, 38);
    let at = spot(&b, "Stopped all three", "Stopped");
    on_mouse(&mut a, &m, &h, ev(Down(Left), at), now);
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    crate::tui::app::on_key(
        &mut a,
        &m,
        KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE),
    );
    append(&mut a);
    let (b, h) = render_hits(&a, &m, 100, 38);
    assert_eq!(spot(&b, "Stopped all three", "Stopped"), at);
    on_mouse(&mut a, &m, &h, ev(ScrollUp, at), now);
    assert_eq!(
        on_mouse(&mut a, &m, &h, ev(Up(Left), (at.0 + 6, at.1)), now),
        Some(Act::Copy("Stopped".into()))
    );

    let (b, h) = render_hits(&a, &m, 100, 38);
    let at = spot(&b, "3 calls", "3 calls");
    on_mouse(&mut a, &m, &h, ev(Down(Left), at), now);
    append(&mut a);
    let (_, h) = render_hits(&a, &m, 100, 38);
    on_mouse(&mut a, &m, &h, ev(Up(Left), at), now);
    assert!(text(&render(&a, &m, 100, 38)).contains("kitchen stop 7"));

    // Recover if the user released outside the pane and then hovered back over it.
    let (b, h) = render_hits(&a, &m, 100, 38);
    let at = spot(&b, "Stopped all three", "Stopped");
    on_mouse(&mut a, &m, &h, ev(Down(Left), at), now);
    a.thread.as_mut().unwrap().rows.last_mut().unwrap().text = "resumed output".into();
    on_mouse(&mut a, &m, &h, ev(Moved, at), now);
    assert!(text(&render(&a, &m, 100, 38)).contains("resumed output"));

    // A changed viewport, unlike new output, invalidates the pressed grid.
    let (b, h) = render_hits(&a, &m, 100, 38);
    let at = spot(&b, "Stopped all three", "Stopped");
    on_mouse(&mut a, &m, &h, ev(Down(Left), at), now);
    let (_, h) = render_hits(&a, &m, 85, 38);
    assert_eq!(
        on_mouse(&mut a, &m, &h, ev(Up(Left), (at.0 + 2, at.1)), now),
        None
    );
}

#[test]
fn thread_drag_between_margins_only_copies_enclosed_text() {
    use crate::tui::app::{Act, on_mouse};
    use ratatui::crossterm::event::{
        KeyModifiers, MouseButton::Left, MouseEvent, MouseEventKind::*,
    };
    let m = model();
    let mut a = thread_app(crate::tui::app::ThreadSize::Full);
    let rows = &mut a.thread.as_mut().unwrap().rows;
    rows.truncate(1);
    rows[0].text = "first\nsecond\n\nthird\nlast".into();
    let (b, h) = render_hits(&a, &m, 80, 38);
    let (x, y) = spot(&b, "first", "first");
    let ev = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let now = std::time::Instant::now();
    for (end_row, expected) in [
        (y + 1, None),
        (y + 4, Some(Act::Copy("second\n\nthird".into()))),
    ] {
        on_mouse(&mut a, &m, &h, ev(Down(Left), x + 7, y), now);
        assert_eq!(
            on_mouse(&mut a, &m, &h, ev(Up(Left), x - 1, end_row), now),
            expected
        );
    }
}

#[test]
fn the_thread_scrolls_up_from_the_newest_line() {
    // Full and short: the thread does not fit, so it can scroll.
    let mut a = thread_app(crate::tui::app::ThreadSize::Full);
    a.thread_scroll = 1;
    let t = text(&render(&a, &model(), 160, 11));
    assert!(
        !t.contains("check 30 days too") && t.contains("grep -c POST"),
        "{t}"
    );
}

#[test]
fn wheel_over_the_thread_scrolls_it_up_to_its_start() {
    use crate::tui::app::{THREAD_WHEEL, on_key, on_mouse};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
    let wheel = |kind, (x, y): (u16, u16)| MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    };
    let m = model();
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    let rows = &mut a.thread.as_mut().unwrap().rows;
    for k in 0..30 {
        rows.push(crate::tui::app::ThreadRow {
            who: None,
            turn: crate::thread::Turn::Out,
            text: format!("line {k}"),
            at: "12:40".into(),
            detail: None,
        });
    }
    let sel = a.sel_brigade.clone();
    let (b, h) = render_hits(&a, &m, 160, 40);
    let at = spot(&b, "line 29", "line 29");
    on_mouse(
        &mut a,
        &m,
        &h,
        wheel(MouseEventKind::ScrollUp, at),
        std::time::Instant::now(),
    );
    assert_eq!(
        a.sel_brigade, sel,
        "the wheel over the thread keeps the selection"
    );
    let max = a.thread_max.get().expect("set by the view");
    assert!(max > 0, "the thread has lines above the newest");
    assert_eq!(a.thread_scroll, THREAD_WHEEL.min(max));
    for _ in 0..20 {
        on_mouse(
            &mut a,
            &m,
            &h,
            wheel(MouseEventKind::ScrollUp, at),
            std::time::Instant::now(),
        );
    }
    assert_eq!(a.thread_scroll, max, "stops at the oldest line");
    on_mouse(
        &mut a,
        &m,
        &h,
        wheel(MouseEventKind::ScrollDown, at),
        std::time::Instant::now(),
    );
    assert_eq!(
        a.thread_scroll,
        max.saturating_sub(THREAD_WHEEL),
        "one notch down moves at once"
    );
    for _ in 0..20 {
        on_key(
            &mut a,
            &m,
            KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
        );
    }
    assert_eq!(a.thread_scroll, max, "PgUp stops at the oldest line too");
}

/// `thread_app` whose agent wrote markdown and then ran three tools in a row.
fn markdown_app() -> App {
    use crate::thread::Turn;
    use crate::tui::app::ThreadRow;
    let row = |turn, text: &str, at: &str| ThreadRow {
        who: None,
        turn,
        text: text.into(),
        at: at.into(),
        detail: None,
    };
    let mut a = thread_app(crate::tui::app::ThreadSize::Full);
    let t = a.thread.as_mut().unwrap();
    t.rows.push(row(
        Turn::Out,
        "Stopped all three.\n\n**2. Not me.** `kitchen spawn` refused:\n- press `A` on the row",
        "12:32",
    ));
    t.rows
        .push(row(Turn::Tool, "PowerShell · kitchen status", "12:33"));
    t.rows
        .push(row(Turn::Tool, "PowerShell · kitchen stop 7", "12:33"));
    t.rows.push(row(Turn::Tool, "Read · README.md", "12:34"));
    a
}

#[test]
fn the_thread_keeps_paragraphs_and_draws_markdown() {
    let b = render(&markdown_app(), &model(), 160, 40);
    let ls = lines(&b);
    let t = text(&b);
    let first = ls
        .iter()
        .position(|l| l.contains("Stopped all three."))
        .expect(&t);
    assert!(
        ls[first].contains("cook7"),
        "the turn's first row carries the label: {}",
        ls[first]
    );
    // A panel border may close the row on the right.
    let blank = |l: &str| l.trim_matches(|c: char| c == ' ' || c == '│').is_empty();
    assert!(
        blank(&ls[first + 1]),
        "the blank line between paragraphs stays: {}",
        ls[first + 1]
    );
    assert!(
        ls[first + 2].contains("2. Not me. kitchen spawn refused:"),
        "{t}"
    );
    assert!(ls[first + 3].contains("- press A on the row"), "{t}");
    assert!(!t.contains("**") && !t.contains('`'), "no raw marks: {t}");
    assert_eq!(fg_at(&b, "Not me", "spawn"), Some(theme::COOK));
    let (x, y) = spot(&b, "Not me", "Not");
    assert!(b[(x, y)].modifier.contains(ratatui::style::Modifier::BOLD));
    let gap = ls
        .iter()
        .position(|l| l.contains("check 30 days too"))
        .unwrap();
    assert!(
        blank(&ls[gap + 1]),
        "a blank row where the speaker changes: {}",
        ls[gap + 1]
    );
}

#[test]
fn a_run_of_tool_calls_folds_to_one_line_and_f_unfolds_them() {
    use crate::tui::app::on_key;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let m = model();
    let mut a = markdown_app();
    let t = text(&render(&a, &m, 160, 40));
    assert!(
        t.contains("▸ 3 calls · PowerShell ×2 · Read · last: README.md"),
        "{t}"
    );
    assert!(!t.contains("kitchen stop 7"), "folded: {t}");
    assert!(
        t.contains("Bash · grep -c POST"),
        "a lone call is not folded: {t}"
    );
    on_key(
        &mut a,
        &m,
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
    );
    let t = text(&render(&a, &m, 160, 40));
    assert!(
        t.contains("▾ PowerShell · kitchen status")
            && t.contains("kitchen stop 7")
            && t.contains("Read · README.md"),
        "{t}"
    );
    on_key(
        &mut a,
        &m,
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
    );
    assert!(text(&render(&a, &m, 160, 40)).contains("▸ 3 calls"));
}

#[test]
fn a_click_unfolds_one_run_and_folds_it_back() {
    use crate::tui::app::on_mouse;
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let m = model();
    let mut a = markdown_app();
    let click = |a: &mut App, needle: &str| {
        let (b, h) = render_hits(a, &m, 160, 40);
        let (x, y) = spot(&b, needle, needle);
        let ev = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        };
        on_mouse(a, &m, &h, ev, std::time::Instant::now());
        on_mouse(
            a,
            &m,
            &h,
            MouseEvent {
                kind: MouseEventKind::Up(MouseButton::Left),
                ..ev
            },
            std::time::Instant::now(),
        );
    };
    click(&mut a, "3 calls");
    let t = text(&render(&a, &m, 160, 40));
    assert!(t.contains("kitchen stop 7"), "{t}");
    click(&mut a, "kitchen stop 7");
    assert!(!text(&render(&a, &m, 160, 40)).contains("kitchen stop 7"));
}

/// Left click on the first `needle` drawn.
fn click_on(a: &mut App, needle: &str) {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let m = model();
    let (b, h) = render_hits(a, &m, 160, 40);
    let (column, row) = spot(&b, needle, needle);
    let ev = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    crate::tui::app::on_mouse(a, &m, &h, ev, std::time::Instant::now());
    crate::tui::app::on_mouse(
        a,
        &m,
        &h,
        MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            ..ev
        },
        std::time::Instant::now(),
    );
}

#[test]
fn a_click_shows_a_calls_output_and_hides_it() {
    // Canvas `Thread` prop `tools = output`: a lone call.
    let mut a = markdown_app();
    let rows = &mut a.thread.as_mut().unwrap().rows;
    rows.truncate(rows.len() - 3);
    let mut call = rows.last().unwrap().clone();
    call.turn = crate::thread::Turn::Tool;
    call.text = "Shell · npm test".into();
    call.detail = Some("exit 1\n1 failed".into());
    rows.push(call);
    let shown = |a: &App| text(&render(a, &model(), 160, 40));
    let t = shown(&a);
    assert!(
        t.contains("▸ Shell · npm test") && !t.contains("1 failed"),
        "{t}"
    );
    click_on(&mut a, "npm test");
    let t = shown(&a);
    assert!(
        t.contains("▾ Shell · npm test") && t.contains("│ exit 1") && t.contains("│ 1 failed"),
        "{t}"
    );
    click_on(&mut a, "1 failed");
    assert!(!shown(&a).contains("1 failed"), "a click on it hides it");
}

#[test]
fn an_open_run_with_outputs_has_a_head_line() {
    let mut a = markdown_app();
    let rows = &mut a.thread.as_mut().unwrap().rows;
    let n = rows.len();
    rows[n - 2].detail = Some("stopped 7".into());
    let shown = |a: &App| text(&render(a, &model(), 160, 40));
    assert!(shown(&a).contains("▸ 3 calls · PowerShell ×2 · Read"));
    click_on(&mut a, "3 calls");
    let t = shown(&a);
    assert!(
        t.contains("▾ 3 calls")
            && t.contains("  PowerShell · kitchen status")
            && t.contains("▸ PowerShell · kitchen stop 7")
            && !t.contains("stopped 7"),
        "{t}"
    );
    // A call's click shows its output and leaves the run open; the head folds the run.
    click_on(&mut a, "kitchen stop 7");
    let t = shown(&a);
    assert!(
        t.contains("│ stopped 7") && t.contains("Read · README.md"),
        "{t}"
    );
    click_on(&mut a, "3 calls");
    assert!(!shown(&a).contains("kitchen stop 7"));
}

#[test]
fn thread_placeholders() {
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    a.thread = Some(crate::tui::app::ThreadView {
        agent: 7,
        found: false,
        rows: vec![],
        plain: None,
    });
    assert!(text(&render(&a, &model(), 160, 40)).contains("no session yet"));
    a.sel_brigade = Some(NodeKey::Agent(9));
    assert!(text(&render(&a, &model(), 160, 40)).contains("works inside its cook's session"));
    a.sel_brigade = Some(NodeKey::Agent(7));
    a.input = crate::tui::app::Input::Message {
        agent: 7,
        text: crate::tui::editor::Editor::with_text(true, "hello"),
    };
    let t = text(&render(&a, &model(), 160, 40));
    assert!(t.contains("to cook cook7") && t.contains("hello"), "{t}");
}

#[test]
fn plain_thread_draws_the_pane_screen_under_a_dim_line() {
    // Canvas `Thread` prop `plain = on`.
    let mut i = inputs();
    i.agents.iter_mut().find(|a| a.id == 7).unwrap().kind = "opencode".into();
    let m = build_model(&i, true, None);
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    let screen = "  $ npm test -- checkout\n    ✓ 41 passed · 0 failed".to_string();
    a.thread = Some(crate::tui::app::ThreadView {
        agent: 7,
        found: true,
        rows: vec![],
        plain: Some(crate::tui::app::PlainScreen {
            kind: "opencode".into(),
            screen,
        }),
    });
    let b = render(&a, &m, 160, 40);
    let t = text(&b);
    assert!(
        t.contains("plain mode: opencode has no kitchen adapter"),
        "{t}"
    );
    assert!(t.contains("✓ 41 passed · 0 failed"), "{t}");
    let (x, y) = spot(&b, "plain mode", "plain mode");
    assert_eq!(b[(x, y)].fg, theme::DIM);
    // The session buttons are dim: kitchen cannot type opencode's commands.
    let (x, y) = spot(&b, "⇲ compact", "⇲ compact");
    assert_eq!(b[(x, y)].fg, theme::DIM);
    assert!(
        lines(&b)[y as usize].contains("· opencode"),
        "the title names the agent: {}",
        lines(&b)[y as usize]
    );
}

// ----- the input box (canvas `Thread`, prop `input`) -----

mod input_box {
    use super::*;
    use crate::tui::app::{Input, ThreadSize};
    use crate::tui::editor::Editor;

    /// Rows strictly between the input box's top (`╭`) and bottom (`╰`) border lines: the
    /// lowest box on screen (the header's segment frames use the same corners, at the top).
    fn box_rows(ls: &[String]) -> usize {
        let bottom = ls
            .iter()
            .rposition(|l| l.contains('╰'))
            .expect("a box bottom");
        let top = ls[..bottom]
            .iter()
            .rposition(|l| l.contains('╭'))
            .expect("a box top");
        assert!(top > 3, "found the header, not the input box");
        bottom - top - 1
    }

    #[test]
    fn the_thread_box_wraps_and_grows() {
        let mut a = thread_app(ThreadSize::Half);
        let long = format!("{} TAIL-END", "слово ".repeat(60));
        a.input = Input::Message {
            agent: 7,
            text: Editor::with_text(true, &long),
        };
        let ls = lines(&render(&a, &model(), 160, 40));
        let t = ls.join("\n");
        // Alt+⏎: through Herdr, Shift+⏎ and Ctrl+J arrive as a plain ⏎ and would send.
        assert!(
            t.contains("to cook cook7") && t.contains("alt+⏎ new line"),
            "{t}"
        );
        assert_eq!(
            t.matches("TAIL-END").count(),
            1,
            "shown once, in the box: {t}"
        );
        let rows = box_rows(&ls);
        assert!(rows > 1 && rows <= 8, "{rows} rows: {t}");
    }

    #[test]
    fn an_idle_thread_shows_the_empty_box() {
        let a = thread_app(ThreadSize::Half);
        let ls = lines(&render(&a, &model(), 160, 40));
        assert_eq!(box_rows(&ls), 1, "{}", ls.join("\n"));
        assert!(
            ls.iter().any(|l| l.contains("i write")),
            "{}",
            ls.join("\n")
        );
    }

    #[test]
    fn the_idle_box_is_a_click_target() {
        let a = thread_app(ThreadSize::Half);
        let (b, hits) = render_hits(&a, &model(), 160, 40);
        assert_eq!(
            hit_at(&b, &hits, "i write", "i write"),
            Some(Target::WriteBox)
        );
        // The whole box, frame included.
        assert_eq!(hit_at(&b, &hits, "i write", "│"), Some(Target::WriteBox));
    }

    #[test]
    fn an_answer_box_sits_above_the_status_line() {
        let mut a = app(Tab::Pass, View::Table);
        a.input = Input::Answer {
            qid: 1,
            text: Editor::with_text(false, "green"),
        };
        let ls = lines(&render(&a, &model(), 160, 40));
        let t = ls.join("\n");
        let top = ls
            .iter()
            .position(|l| l.contains('╭') && l.contains("answer #1"))
            .unwrap_or_else(|| panic!("{t}"));
        let green = ls
            .iter()
            .position(|l| l.contains("green"))
            .unwrap_or_else(|| panic!("{t}"));
        assert!(green > top && green < ls.len() - 2, "{t}");
        assert_eq!(
            t.matches("green").count(),
            1,
            "the status line does not repeat it: {t}"
        );
    }

    #[test]
    fn a_hidden_thread_moves_the_box_to_the_bottom() {
        let mut a = thread_app(ThreadSize::Hide);
        a.input = Input::Message {
            agent: 7,
            text: Editor::with_text(true, "hello"),
        };
        let t = text(&render(&a, &model(), 160, 40));
        assert!(t.contains("to cook cook7") && t.contains('╭'), "{t}");
        assert_eq!(t.matches("hello").count(), 1, "{t}");
    }

    #[test]
    fn queued_messages_mark_the_row() {
        let mut i = inputs();
        i.queued.insert(7, 2);
        let m = build_model(&i, true, None);
        let a = thread_app(ThreadSize::Half);
        let b = render(&a, &m, 160, 40);
        let ls = lines(&b);
        assert!(
            ls.iter().any(|l| l.contains("cook7 ✉ 2 ")),
            "{}",
            ls.join("\n")
        );
        assert_eq!(fg_at(&b, "cook7 ✉", "✉"), Some(theme::SOUS));
        assert!(!ls.iter().any(|l| l.contains("cook8 ✉")));
    }

    #[test]
    fn a_kept_draft_shows_dim_in_the_closed_box_and_marks_the_row() {
        let mut a = thread_app(ThreadSize::Half);
        a.input = Input::Message {
            agent: 7,
            text: Editor::with_text(true, "half a\nthought"),
        };
        let typing = text(&render(&a, &model(), 160, 40));
        assert!(typing.contains("esc keep as draft"), "{typing}");
        a.park();
        let b = render(&a, &model(), 160, 40);
        let ls = lines(&b);
        let t = ls.join("\n");
        assert!(t.contains("✎ draft · 2 lines · i continue"), "{t}");
        assert!(t.contains("✎ half a") && t.contains("thought"), "{t}");
        assert!(!t.contains("i write ·"), "{t}");
        assert_eq!(
            fg_at(&b, "✎ half a", "half a"),
            Some(theme::DIM),
            "the draft is dim"
        );
        // The brigade row of the agent: ✎ after its name.
        assert!(
            ls.iter().any(|l| l.contains("● cook7 ✎ task number 7")),
            "{t}"
        );
        assert_eq!(fg_at(&b, "cook7 ✎", "✎"), Some(theme::SOUS));
        assert!(!t.contains("cook8 ✎"), "only the agent with a draft: {t}");
    }

    #[test]
    fn a_short_terminal_clamps_the_box() {
        let mut a = thread_app(ThreadSize::Half);
        a.input = Input::Message {
            agent: 7,
            text: Editor::with_text(true, &"word ".repeat(400)),
        };
        let ls = lines(&render(&a, &model(), 160, 12));
        assert!(box_rows(&ls) >= 1, "{}", ls.join("\n"));
    }

    #[test]
    fn tail_keeps_the_end() {
        assert_eq!(theme::tail("давай", 3), "…ай");
        assert_eq!(theme::tail("да", 3), "да");
    }
}

// ----- inspector (canvas `Inspector`) -----

mod insp {
    use super::*;
    use crate::inspector::envelope::{CheckResult, Verdict};
    use crate::ledger::{CheckState, JobRow, Phase, Purpose, RunRow};
    use crate::tui::app::{Act, Target, ThreadRow, ThreadView, on_key, on_mouse};
    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };

    fn t(s: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .with_timezone(&chrono::Utc)
    }

    fn job_row(tenant: &str, id: &str, kind: &str, schedule: &str, last: Verdict) -> JobRow {
        JobRow {
            tenant: tenant.into(),
            id: id.into(),
            kind: kind.into(),
            schedule: schedule.into(),
            paused: false,
            run_requested: false,
            next_due: Some(t("2026-11-21T11:15:00Z")),
            last_run_at: Some(t("2026-11-21T10:59:00Z")),
            last_verdict: Some(last),
            verify_requested: false,
        }
    }

    fn run(
        id: i64,
        tenant: &str,
        job: &str,
        phase: Phase,
        v: Option<Verdict>,
        agent: Option<i64>,
    ) -> RunRow {
        RunRow {
            id,
            tenant: tenant.into(),
            job: job.into(),
            purpose: Purpose::Script,
            phase,
            started_at: t("2026-11-21T10:59:00Z"),
            ended_at: None,
            script_verdict: None,
            verdict: v,
            reason: None,
            path: Some(format!("/r/.kitchen/runs/{job}/{id}")),
            agent_id: agent,
            check: None,
            verify: false,
        }
    }

    fn res(check: &str, v: Verdict, msg: &str, accepted: bool) -> CheckResult {
        CheckResult {
            check: check.into(),
            verdict: v,
            message: msg.into(),
            accepted,
            keys: None,
        }
    }

    fn state(tenant: &str, job: &str, check: &str, v: Verdict, streak: u32) -> CheckState {
        CheckState {
            verdict: v,
            streak,
            ..CheckState::new(tenant, job, check)
        }
    }

    const ACME_JOBS: &str = r#"
[[job]]
id = "server"
command = ["s"]
schedule = "every 15m"

[[job]]
id = "daily-checkup"
command = ["c"]
skill = "daily-checkup"
schedule = "0 9 * * *"
accept = { "awin.activity" = "UNKNOWN" }
"#;

    const VNT_JOBS: &str =
        "[[job]]\nid = \"daily-wrap\"\nskill = \"daily-wrap\"\nschedule = \"0 19 * * 1-5\"\n";

    /// acme: `server` (one check, FAIL ×2, escalated) and `daily-checkup` (three checks, one
    /// accepted UNKNOWN, a cook working); nova: a routine.
    pub fn insp_inputs() -> Inputs {
        let mut i = inputs();
        let defs = |s: &str| crate::inspector::config::parse_jobs(s).unwrap();
        i.insp.defs.insert("acme".into(), defs(ACME_JOBS));
        i.insp.defs.insert("nova".into(), defs(VNT_JOBS));
        i.insp.jobs = vec![
            job_row(
                "acme",
                "daily-checkup",
                "checkup",
                "0 9 * * *",
                Verdict::Fail,
            ),
            job_row("acme", "server", "check", "every 15m", Verdict::Fail),
            job_row(
                "nova",
                "daily-wrap",
                "routine",
                "0 19 * * 1-5",
                Verdict::Pass,
            ),
        ];
        i.insp.runs.insert(
            ("acme".into(), "server".into()),
            vec![
                run(10, "acme", "server", Phase::Done, Some(Verdict::Fail), None),
                run(9, "acme", "server", Phase::Done, Some(Verdict::Pass), None),
            ],
        );
        i.insp.runs.insert(
            ("acme".into(), "daily-checkup".into()),
            vec![run(
                20,
                "acme",
                "daily-checkup",
                Phase::Agent,
                None,
                Some(8),
            )],
        );
        i.insp.runs.insert(
            ("nova".into(), "daily-wrap".into()),
            vec![run(
                30,
                "nova",
                "daily-wrap",
                Phase::Done,
                Some(Verdict::Pass),
                None,
            )],
        );
        i.insp.results.insert(
            10,
            vec![(
                res("disk", Verdict::Fail, "disk 93% used", false),
                2,
                Some("escalate".into()),
            )],
        );
        i.insp.results.insert(
            20,
            vec![
                (
                    res(
                        "awin.orders",
                        Verdict::Fail,
                        "order 5512 not reported",
                        false,
                    ),
                    1,
                    Some("notify".into()),
                ),
                (res("ads", Verdict::Pass, "", false), 0, None),
                (
                    res("awin.activity", Verdict::Unknown, "403 on this plan", true),
                    0,
                    None,
                ),
            ],
        );
        i.insp.states = vec![
            CheckState {
                question_id: Some(1),
                ..state("acme", "server", "disk", Verdict::Fail, 2)
            },
            state("acme", "daily-checkup", "awin.orders", Verdict::Fail, 1),
            state("acme", "daily-checkup", "ads", Verdict::Pass, 0),
            state("acme", "daily-checkup", "awin.activity", Verdict::Pass, 0),
        ];
        i
    }

    fn insp_model() -> Model {
        build_model(&insp_inputs(), true, None)
    }

    /// `insp_inputs` plus a nova job `server` with two checks (`a` FAIL, `b` PASS): two
    /// tenants each have a job `server`.
    fn two_servers() -> Inputs {
        let mut i = insp_inputs();
        let src = format!(
            "{VNT_JOBS}\n[[job]]\nid = \"server\"\ncommand = [\"s\"]\nschedule = \"every 5m\"\n"
        );
        i.insp.defs.insert(
            "nova".into(),
            crate::inspector::config::parse_jobs(&src).unwrap(),
        );
        i.insp.jobs.push(job_row(
            "nova",
            "server",
            "check",
            "every 5m",
            Verdict::Fail,
        ));
        i.insp.runs.insert(
            ("nova".into(), "server".into()),
            vec![run(
                40,
                "nova",
                "server",
                Phase::Done,
                Some(Verdict::Fail),
                None,
            )],
        );
        i.insp.results.insert(
            40,
            vec![
                (res("a", Verdict::Fail, "a down", false), 1, None),
                (res("b", Verdict::Pass, "", false), 0, None),
            ],
        );
        i.insp
            .states
            .push(state("nova", "server", "a", Verdict::Fail, 1));
        i.insp
            .states
            .push(state("nova", "server", "b", Verdict::Pass, 0));
        i
    }

    #[test]
    fn is_child_compares_the_tenant() {
        use crate::tui::inspector::{RowKey, is_child, key_of, rows};
        let m = build_model(&two_servers(), true, None);
        let mut all = rows(&m, "nova");
        all.extend(rows(&m, "acme"));
        let i = all
            .iter()
            .position(|r| r.tenant == "acme" && r.job == "server")
            .unwrap();
        assert!(
            !is_child(&all, i),
            "acme's one-check server is a job row, not nova's check"
        );
        assert_eq!(key_of(&all, i), RowKey::Job("acme".into(), "server".into()));
        let a = all
            .iter()
            .position(|r| r.tenant == "nova" && r.check.as_deref() == Some("a"))
            .unwrap();
        assert_eq!(
            key_of(&all, a),
            RowKey::Check("nova".into(), "server".into(), "a".into())
        );
    }

    #[test]
    fn shown_marks_last_per_tenant() {
        use crate::tui::inspector::{rows, shown};
        let m = build_model(&two_servers(), true, None);
        let mut all = rows(&m, "nova");
        all.extend(rows(&m, "acme"));
        let out = shown(all, |_| Some(true), false);
        let b = out
            .iter()
            .find(|r| r.tenant == "nova" && r.check.as_deref() == Some("b"))
            .unwrap();
        assert!(b.last, "nova's b is its job's last check");
    }

    #[test]
    fn head_counts_from_rows_not_state() {
        use crate::tui::inspector::head;
        // The stored state says PASS (a paused check keeps it), the newest run says FAIL.
        let mut i = insp_inputs();
        i.insp.states[0].verdict = Verdict::Pass;
        let m = build_model(&i, true, None);
        assert_eq!(m.insp.counts("acme")[2], 1, "state-based counts miss disk");
        let h = head(&m, "acme").head.unwrap();
        assert_eq!(h.bad, 2, "disk and awin.orders, from the rows");
        assert_eq!(h.worst, Some(Verdict::Fail));
        assert_eq!((h.jobs, h.checks), (2, 4));
    }

    #[test]
    fn a_paused_check_with_a_newer_fail_keeps_its_tenant_in_problems() {
        // A held check whose stored state stayed PASS while its newest run says FAIL.
        let l = crate::ledger::Ledger::open_memory().unwrap();
        l.set_hold(
            &crate::ledger::Hold::Check {
                tenant: "acme".into(),
                job: "server".into(),
                check: "disk".into(),
            },
            true,
        )
        .unwrap();
        let mut i = insp_inputs();
        i.insp.holds = l.holds().unwrap();
        i.insp.states[0].verdict = Verdict::Pass;
        // acme's only other problem goes away.
        i.insp.results.get_mut(&20).unwrap()[0].0.verdict = Verdict::Pass;
        let m = build_model(&i, true, None);
        let mut a = tree_app(&m);
        a.toggles.insp_problems = true;
        a.insp_open_tenant.insert("acme".into(), false);
        a.sync(&m);
        let ls = lines(&render(&a, &m, 160, 40));
        let row = ls
            .iter()
            .find(|l| l.contains("ACM"))
            .expect("acme stays under problems");
        assert!(row.contains("1 bad"), "{row}");
    }

    #[test]
    fn the_tab_counts_what_the_rows_show() {
        // disk's stored state stayed PASS (a paused check), its newest run says FAIL.
        let mut i = insp_inputs();
        i.insp.states[0].verdict = Verdict::Pass;
        let m = build_model(&i, true, None);
        let t = text(&render(&insp_app(&m), &m, 160, 40));
        assert!(t.contains("inspector 2"), "disk and awin.orders: {t}");
    }

    #[test]
    fn tenant_line_counts_a_run_failure_check() {
        // nova's daily-wrap failed to run: its `!run` check is a row, so it is a check.
        let mut i = insp_inputs();
        i.insp.states.push(state(
            "nova",
            "daily-wrap",
            "daily-wrap!run",
            Verdict::Fail,
            1,
        ));
        let m = build_model(&i, true, None);
        assert_eq!(
            crate::tui::inspector::head(&m, "nova").head.unwrap().checks,
            1
        );
        assert!(
            crate::tui::inspector::tenant_line(&m, "nova").contains("· 1 check"),
            "{}",
            crate::tui::inspector::tenant_line(&m, "nova")
        );
    }

    #[test]
    fn head_with_jobs_but_no_results() {
        use crate::tui::inspector::{head, tree};
        let m = insp_model();
        let h = head(&m, "nova").head.unwrap();
        assert_eq!((h.jobs, h.checks, h.bad), (1, 0, 0));
        let rows = tree(&m, |t| (t == "nova").then_some(true), |_, _| None, false);
        let at = rows
            .iter()
            .position(|r| r.head.is_some() && r.tenant == "nova")
            .unwrap();
        assert!(rows[at].head.as_ref().unwrap().open);
        assert_eq!(rows.get(at + 1).map(|r| r.job.as_str()), Some("daily-wrap"));
    }

    #[test]
    fn file_error_is_a_problem() {
        use crate::tui::inspector::{head, tree};
        let mut i = insp_inputs();
        i.insp.files.push(crate::ledger::JobFile {
            tenant: "nova".into(),
            path: "/v/.kitchen/checks.toml".into(),
            error: Some("line 1".into()),
        });
        let m = build_model(&i, true, None);
        assert_eq!(
            head(&m, "nova").head.unwrap().error.as_deref(),
            Some("line 1")
        );
        assert!(head(&m, "nova").head.unwrap().bad >= 1);
        assert!(
            tree(&m, |_| None, |_, _| None, true)
                .iter()
                .any(|r| r.head.is_some() && r.tenant == "nova")
        );
    }

    #[test]
    fn problems_drop_green_tenants() {
        use crate::tui::inspector::tree;
        let m = insp_model();
        let heads = |rows: &[crate::tui::inspector::InspRow]| -> Vec<(String, bool)> {
            rows.iter()
                .filter_map(|r| r.head.as_ref().map(|h| (r.tenant.clone(), h.open)))
                .collect()
        };
        assert_eq!(
            heads(&tree(&m, |_| None, |_, _| None, true)),
            vec![("acme".to_string(), true)]
        );
        assert_eq!(
            heads(&tree(&m, |_| None, |_, _| None, false)),
            vec![("acme".to_string(), true), ("nova".to_string(), false)]
        );
    }

    fn sel_key(a: &App, m: &Model) -> crate::tui::inspector::RowKey {
        crate::tui::inspector::key_of(&a.insp_rows(m), a.sel_insp_row)
    }

    fn select_key(a: &mut App, m: &Model, k: &crate::tui::inspector::RowKey) {
        let rows = a.insp_rows(m);
        a.sel_insp_row = (0..rows.len())
            .find(|&i| &crate::tui::inspector::key_of(&rows, i) == k)
            .expect("row shown");
    }

    #[test]
    fn t_switches_to_the_tree_and_keeps_the_row() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        let k = RowKey::Check("acme".into(), "daily-checkup".into(), "ads".into());
        a.insp_open
            .insert(("acme".into(), "daily-checkup".into()), true);
        select_key(&mut a, &m, &k);
        // Folded by hand in the tree earlier (the job folds are shared with this view).
        a.insp_open_tenant.insert("acme".into(), false);
        on_key(&mut a, &m, key(KeyCode::Char('t')));
        assert!(a.toggles.insp_tree);
        assert_eq!(
            sel_key(&a, &m),
            k,
            "the row stays selected; its tenant and job opened"
        );
    }

    #[test]
    fn t_back_from_a_tenant_row_selects_its_first_row() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        a.toggles.insp_tree = true;
        select_key(&mut a, &m, &RowKey::Tenant("nova".into()));
        on_key(&mut a, &m, key(KeyCode::Char('t')));
        assert!(!a.toggles.insp_tree);
        assert_eq!(
            (a.sel_insp_tenant.as_deref(), a.sel_insp_row),
            (Some("nova"), 0)
        );
    }

    #[test]
    fn refresh_keeps_the_selected_key() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        a.toggles.insp_tree = true;
        let k = RowKey::Tenant("nova".into());
        select_key(&mut a, &m, &k);
        on_key(&mut a, &m, key(KeyCode::Up));
        on_key(&mut a, &m, key(KeyCode::Down));
        let before = a.sel_insp_row;
        // The next model has acme's daily-checkup and its checks gone: rows above nova's.
        let mut i = insp_inputs();
        i.insp.jobs.retain(|j| j.id != "daily-checkup");
        i.insp.states.retain(|s| s.job != "daily-checkup");
        i.insp
            .runs
            .remove(&("acme".to_string(), "daily-checkup".to_string()));
        let m2 = build_model(&i, true, None);
        a.sync(&m2);
        assert_eq!(sel_key(&a, &m2), k);
        assert!(a.sel_insp_row < before, "the index moved, the key held");
    }

    #[test]
    fn f_moves_off_a_hidden_tenant_row() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        a.toggles.insp_tree = true;
        select_key(&mut a, &m, &RowKey::Tenant("nova".into()));
        on_key(&mut a, &m, key(KeyCode::Char('f')));
        assert!(a.toggles.insp_problems);
        assert_eq!(
            sel_key(&a, &m),
            RowKey::Tenant("acme".into()),
            "nova is gone: the first row"
        );
    }

    #[test]
    fn f_back_from_an_empty_problems_view_keys_the_first_row() {
        let mut i = insp_inputs();
        for j in &mut i.insp.jobs {
            j.last_verdict = Some(Verdict::Pass);
        }
        i.insp
            .results
            .insert(10, vec![(res("disk", Verdict::Pass, "", false), 0, None)]);
        i.insp.results.get_mut(&20).unwrap()[0].0.verdict = Verdict::Pass;
        let m = build_model(&i, true, None);
        let mut a = tree_app(&m);
        on_key(&mut a, &m, key(KeyCode::Char('f')));
        assert!(a.insp_rows(&m).is_empty());
        on_key(&mut a, &m, key(KeyCode::Char('f')));
        assert_eq!(
            a.sel_insp_key,
            Some(crate::tui::inspector::RowKey::Tenant("acme".into()))
        );
    }

    #[test]
    fn arrows_fold_in_the_tree() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        a.toggles.insp_tree = true;
        select_key(&mut a, &m, &RowKey::Tenant("nova".into()));
        on_key(&mut a, &m, key(KeyCode::Right));
        assert_eq!(a.insp_open_tenant.get("nova"), Some(&true));
        assert_eq!(sel_key(&a, &m), RowKey::Tenant("nova".into()));
        on_key(&mut a, &m, key(KeyCode::Left));
        assert_eq!(a.insp_open_tenant.get("nova"), Some(&false));
        assert_eq!(
            a.sel_insp_tenant.as_deref(),
            Some("acme"),
            "arrows no longer step tenants"
        );
    }

    #[test]
    fn shift_p_only_on_a_tenant_row() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        a.toggles.insp_tree = true;
        select_key(&mut a, &m, &RowKey::Job("acme".into(), "server".into()));
        assert_eq!(on_key(&mut a, &m, key(KeyCode::Char('P'))), None);
        assert_eq!(a.status, "select a tenant row to pause it");
        select_key(&mut a, &m, &RowKey::Tenant("nova".into()));
        assert_eq!(
            on_key(&mut a, &m, key(KeyCode::Char('P'))),
            Some(Act::Pause {
                target: "nova".into(),
                pause: true
            })
        );
    }

    #[test]
    fn row_keys_do_nothing_on_a_tenant_row() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        a.toggles.insp_tree = true;
        for c in [
            KeyCode::Char('r'),
            KeyCode::Char('p'),
            KeyCode::Char('a'),
            KeyCode::Char('o'),
            KeyCode::Enter,
        ] {
            select_key(&mut a, &m, &RowKey::Tenant("acme".into()));
            assert_eq!(on_key(&mut a, &m, key(c)), None, "{c:?}");
            assert_eq!(a.status, "select a job or check", "{c:?}");
        }
    }

    fn tree_app(m: &Model) -> App {
        let mut a = insp_app(m);
        a.toggles.insp_tree = true;
        a.sync(m);
        a
    }

    #[test]
    fn header_buttons_stay_inside_the_table() {
        // 100 columns beside one tenant: the table is 38 wide, its three buttons need 42.
        let m = insp_model();
        let (b, hits) = render_hits(&insp_app(&m), &m, 100, 40);
        let table_end = 28 + 38;
        let mut pause_all = false;
        for y in 0..8u16 {
            for x in 0..100u16 {
                if hits.at(x, y) == Some(&Target::InspPauseAll) {
                    assert!(
                        x < table_end,
                        "pause all's hit at {x},{y} is past the table:\n{}",
                        text(&b)
                    );
                    pause_all = true;
                }
            }
        }
        assert!(pause_all, "pause all is still reachable:\n{}", text(&b));
    }

    #[test]
    fn summary_shares_the_buttons_rows_when_the_tenant_line_has_none() {
        // The tenant line is too long for the buttons, so they go under it; the summary (bar
        // and counts) is drawn on their middle row instead of a row of its own.
        let m = insp_model();
        let (b, _) = render_hits(&insp_app(&m), &m, 150, 40);
        let rows: Vec<String> = (0..10u16)
            .map(|y| {
                (0..150u16)
                    .map(|x| b[(x, y)].symbol().to_string())
                    .collect()
            })
            .collect();
        let at = |s: &str| rows.iter().position(|r| r.contains(s));
        let (pause, pass) = (at("‖ pause all"), at("✓ 2 pass"));
        assert!(
            pause.is_some() && pause == pass,
            "summary beside the buttons:\n{}",
            text(&b)
        );
        assert_ne!(
            at("acme"),
            pause,
            "the buttons are under the tenant line:\n{}",
            text(&b)
        );
    }

    #[test]
    fn a_one_check_checkup_shows_its_check_verdict() {
        use crate::tui::inspector::{head, rows};
        // The newest run recorded FAIL for the only check and waits for a cook; the job's last
        // verdict is still the previous PASS.
        let mut i = insp_inputs();
        i.insp
            .jobs
            .iter_mut()
            .find(|j| j.id == "server")
            .unwrap()
            .last_verdict = Some(Verdict::Pass);
        let m = build_model(&i, true, None);
        let r = rows(&m, "acme")
            .into_iter()
            .find(|r| r.job == "server")
            .unwrap();
        assert_eq!(r.verdict, Some(Verdict::Fail));
        assert_eq!(head(&m, "acme").head.unwrap().bad, 2);
    }

    #[test]
    fn t_opens_a_folded_selected_job() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        a.insp_open
            .insert(("acme".into(), "daily-checkup".into()), false);
        let k = RowKey::Job("acme".into(), "daily-checkup".into());
        select_key(&mut a, &m, &k);
        on_key(&mut a, &m, key(KeyCode::Char('t')));
        assert_eq!(
            a.insp_open
                .get(&("acme".to_string(), "daily-checkup".to_string())),
            Some(&true)
        );
        assert_eq!(sel_key(&a, &m), k);
    }

    #[test]
    fn a_file_error_counts_in_the_switch_and_the_detail() {
        use crate::tui::inspector::RowKey;
        let mut i = insp_inputs();
        i.insp.files.push(crate::ledger::JobFile {
            tenant: "nova".into(),
            path: "/v/.kitchen/checks.toml".into(),
            error: Some("line 1".into()),
        });
        let m = build_model(&i, true, None);
        let mut a = tree_app(&m);
        select_key(&mut a, &m, &RowKey::Tenant("nova".into()));
        let t = text(&render(&a, &m, 160, 40));
        let top = lines(&render(&a, &m, 240, 40))[1].clone();
        assert!(
            top.contains("problems 3"),
            "acme's 2 and nova's file error: {top}"
        );
        assert!(
            t.contains("✕ file error  line 1") || t.contains("file error: line 1"),
            "{t}"
        );
        assert!(!t.contains("of 0 checks"), "{t}");
    }

    #[test]
    fn all_accepted_is_a_pass() {
        use crate::tui::inspector::head;
        let mut i = insp_inputs();
        i.insp.jobs.retain(|j| j.id == "daily-checkup");
        i.insp.results.insert(
            20,
            vec![(res("awin.activity", Verdict::Unknown, "403", true), 0, None)],
        );
        i.insp.states.retain(|s| s.check == "awin.activity");
        let m = build_model(&i, true, None);
        assert_eq!(head(&m, "acme").head.unwrap().worst, Some(Verdict::Pass));
    }

    #[test]
    fn k_bad_survives_a_very_narrow_tree() {
        let m = insp_model();
        let mut a = tree_app(&m);
        a.insp_open_tenant.insert("acme".into(), false);
        let ls = lines(&render(&a, &m, 48, 40));
        let row = ls.iter().find(|l| l.contains("ACM")).expect("acme's head");
        assert!(row.contains("2 bad"), "{row}");
    }

    #[test]
    fn a_folded_job_keeps_k_bad_when_tight() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.insp_open
            .insert(("acme".into(), "daily-checkup".into()), false);
        let ls = lines(&render(&a, &m, 48, 40));
        let row = ls
            .iter()
            .find(|l| l.contains("daily-"))
            .expect("the folded job");
        assert!(row.contains("1 bad"), "{row}");
    }

    #[test]
    fn tenant_detail_lists_what_needs_a_look() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = tree_app(&m);
        select_key(&mut a, &m, &RowKey::Tenant("acme".into()));
        let t = text(&render(&a, &m, 160, 40));
        assert!(t.contains("acme  tenant"), "{t}");
        assert!(t.contains("2 of 4 checks need a look."), "{t}");
        assert!(
            t.contains("CHECKS · WORST FIRST") && t.contains("NEEDS A LOOK"),
            "{t}"
        );
        assert!(t.contains("✕ FAIL  disk · job server"), "{t}");
        assert!(t.contains("✕ FAIL  awin.orders · job daily-checkup"), "{t}");
        assert!(
            t.lines().filter(|l| l.contains("‖ pause acme P")).count() >= 2,
            "header and detail: {t}"
        );
    }

    #[test]
    fn tenant_detail_all_green_lists_jobs() {
        use crate::tui::inspector::RowKey;
        // acme without problems.
        let mut i = insp_inputs();
        for j in &mut i.insp.jobs {
            j.last_verdict = Some(Verdict::Pass);
        }
        i.insp
            .results
            .insert(10, vec![(res("disk", Verdict::Pass, "", false), 0, None)]);
        i.insp.results.get_mut(&20).unwrap()[0].0.verdict = Verdict::Pass;
        let m = build_model(&i, true, None);
        let mut a = tree_app(&m);
        select_key(&mut a, &m, &RowKey::Tenant("acme".into()));
        let t = text(&render(&a, &m, 160, 40));
        assert!(
            t.contains("All 4 checks pass. Kitchen stays silent."),
            "{t}"
        );
        assert!(
            t.contains(" JOBS") && t.contains("server · every 15m"),
            "{t}"
        );
        select_key(&mut a, &m, &RowKey::Tenant("nova".into()));
        let t = text(&render(&a, &m, 160, 40));
        assert!(t.contains("1 job, no results yet: r runs it now."), "{t}");
    }

    #[test]
    fn chef_without_jobs_points_at_kitchen_toml() {
        let chef = crate::inspector::sched::CHEF;
        let mut i = insp_inputs();
        i.insp.files.push(crate::ledger::JobFile {
            tenant: chef.into(),
            path: "/home/kitchen.toml".into(),
            error: None,
        });
        let m = build_model(&i, true, None);
        let d = crate::tui::inspector::tenant_detail(&m, &crate::tui::inspector::head(&m, chef));
        assert_eq!(
            d.message,
            "No jobs yet: a [[job]] in the home's kitchen.toml adds them."
        );
    }

    #[test]
    fn tenant_detail_under_all_pause() {
        use crate::tui::inspector::RowKey;
        let m = held_model(&[crate::ledger::Hold::All]);
        let mut a = tree_app(&m);
        select_key(&mut a, &m, &RowKey::Tenant("acme".into()));
        let d = crate::tui::inspector::tenant_detail(&m, &a.insp_rows(&m)[a.sel_insp_row]);
        assert!(
            d.message.starts_with("All checks paused at ")
                && d.message
                    .ends_with(": resume them with ▶ resume all above."),
            "{}",
            d.message
        );
    }

    #[test]
    fn worst_first_strip_keeps_the_head() {
        let mut v = vec![Verdict::Pass; 50];
        v.insert(25, Verdict::Fail);
        let spans = super::super::inspector::worst_first(&v, 31);
        let first = spans.iter().find(|s| s.content.contains('█')).unwrap();
        assert_eq!(first.style.fg, Some(theme::RED));
        let line: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(line.trim_end().ends_with("+38"), "{line}");
        assert!(
            unicode_width::UnicodeWidthStr::width(line.as_str()) <= 31,
            "{line}"
        );
    }

    #[test]
    fn worst_first_fills_the_width() {
        let line = |n: usize, w: usize| -> String {
            super::super::inspector::worst_first(&vec![Verdict::Pass; n], w)
                .iter()
                .map(|s| s.content.to_string())
                .collect()
        };
        // ` █ █ … █`: 16 blocks take exactly 32 columns.
        assert_eq!(line(16, 32).matches('█').count(), 16, "{}", line(16, 32));
        let more = line(17, 32);
        assert_eq!(more.matches('█').count(), 14, "{more}");
        assert!(
            more.ends_with("+3") && unicode_width::UnicodeWidthStr::width(more.as_str()) <= 32,
            "{more}"
        );
    }

    #[test]
    fn tenant_held_job_says_tenant_row_in_tree() {
        use crate::tui::inspector::RowKey;
        let m = held_model(&[crate::ledger::Hold::Tenant("acme".into())]);
        let mut a = tree_app(&m);
        select_key(&mut a, &m, &RowKey::Job("acme".into(), "server".into()));
        assert!(text(&render(&a, &m, 160, 40)).contains("Resume it on the tenant's row (P)"));
        let mut f = insp_app(&m);
        f.sel_insp_row = 0;
        assert!(text(&render(&f, &m, 160, 40)).contains("Resume with the button above"));
    }

    #[test]
    fn tree_footer_names_fold_and_the_tenant_row() {
        let m = insp_model();
        let t = text(&render(&tree_app(&m), &m, 200, 40));
        let foot = t.lines().last().unwrap();
        assert!(
            foot.contains("←→ fold") && !foot.contains("←→ tenant"),
            "{foot}"
        );
        assert!(foot.contains("P pause tenant row"), "{foot}");
    }

    #[test]
    fn help_names_t() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.help = true;
        let t = text(&render(&a, &m, 160, 60));
        assert!(
            t.contains("t tree / by tenant") && t.contains("P on a tenant row"),
            "{t}"
        );
        let foot = text(&render(&insp_app(&m), &m, 160, 40));
        assert!(foot.contains("t tree"), "{foot}");
    }

    #[test]
    fn tree_has_no_sidebar() {
        let m = insp_model();
        let t = text(&render(&tree_app(&m), &m, 160, 40));
        assert!(!t.contains("TENANT ·"), "{t}");
        assert!(
            t.contains("all tenants") && t.contains("2 tenants · 3 jobs · 4 checks"),
            "{t}"
        );
        assert!(!t.contains("⊟"), "the mode moved to the top bar: {t}");
    }

    #[test]
    fn tree_head_rows() {
        let m = insp_model();
        let ls = lines(&render(&tree_app(&m), &m, 160, 40));
        let nova = ls.iter().find(|l| l.contains("NOV")).unwrap();
        assert!(
            nova.contains("▸") && nova.contains("nova  1 job · no results yet"),
            "{nova}"
        );
        let acme = ls
            .iter()
            .find(|l| l.contains("ACM") && l.contains("2 fail"))
            .expect("acme's head");
        assert!(acme.contains("▾") && acme.contains("✕ FAIL"), "{acme}");
        // Its jobs two columns right of the per-tenant table.
        let col = |ls: &[String]| {
            let l = ls
                .iter()
                .find(|l| l.contains("daily-checkup") && l.contains("checkup "))
                .unwrap();
            unicode_width::UnicodeWidthStr::width(&l[..l.find("daily-checkup").unwrap()])
        };
        let flat = lines(&render(&insp_app(&m), &m, 160, 40));
        let tree_x = col(&ls);
        let flat_x = col(&flat) - 28; // the sidebar's width
        assert_eq!(tree_x, flat_x + 2);
    }

    #[test]
    fn tenant_button_only_on_head() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = tree_app(&m);
        select_key(&mut a, &m, &RowKey::Job("acme".into(), "server".into()));
        let b = render(&a, &m, 160, 40);
        assert!(!text(&b).contains("pause acme"), "{}", text(&b));
        select_key(&mut a, &m, &RowKey::Tenant("acme".into()));
        assert!(text(&render(&a, &m, 160, 40)).contains("‖ pause acme P"));
    }

    #[test]
    fn mode_segments_in_the_top_bar() {
        let m = insp_model();
        for (a, on, off) in [
            (tree_app(&m), "tree", "by tenant"),
            (insp_app(&m), "by tenant", "tree"),
        ] {
            let b = render(&a, &m, 240, 40);
            let ls = lines(&b);
            assert!(
                ls[1].contains("by tenant") && ls[1].contains(" tree "),
                "{}",
                ls[1]
            );
            let at = |s: &str| {
                let x =
                    unicode_width::UnicodeWidthStr::width(&ls[1][..ls[1].rfind(s).unwrap()]) as u16;
                (b[(x, 1)].fg, b[(x, 1)].bg)
            };
            assert_eq!(at(on), (theme::SOUS, theme::BORDER), "active {on}");
            assert_eq!(at(off).0, theme::TEXT, "inactive {off}");
        }
        let (b, h) = render_hits(&tree_app(&m), &m, 240, 40);
        assert_eq!(
            hit_at(&b, &h, "kitchen", "by tenant"),
            Some(Target::InspTree(false))
        );
    }

    #[test]
    fn view_segments_in_the_top_bar() {
        let m = fold_model();
        let mut a = insp_app(&m);
        let (b, h) = render_hits(&a, &m, 240, 40);
        let top = &lines(&b)[1];
        assert!(top.contains("all 6") && top.contains("problems 2"), "{top}");
        assert_eq!(
            hit_at(&b, &h, "kitchen", "problems 2"),
            Some(Target::InspView(true))
        );
        let x = unicode_width::UnicodeWidthStr::width(
            &top[..top.find("problems 2").unwrap() + "problems ".len()],
        ) as u16;
        assert_eq!(b[(x, 1)].fg, theme::RED, "the problems count is red");
        a.toggles.insp_problems = true;
        let b = render(&a, &m, 240, 40);
        let top = &lines(&b)[1];
        let x = unicode_width::UnicodeWidthStr::width(&top[..top.find("problems").unwrap()]) as u16;
        assert_eq!(
            (b[(x, 1)].fg, b[(x, 1)].bg),
            (theme::SOUS, theme::BORDER),
            "lit"
        );
    }

    #[test]
    fn folded_count_survives_a_narrow_table() {
        let long = "a-very-long-tenant-name-for-the-tree";
        let mut i = insp_inputs();
        i.tenants.push(tenant(long));
        i.insp
            .jobs
            .push(job_row(long, "server", "check", "every 5m", Verdict::Fail));
        i.insp
            .states
            .push(state(long, "server", "disk", Verdict::Fail, 1));
        let m = build_model(&i, true, None);
        let mut a = tree_app(&m);
        a.insp_open_tenant.insert(long.into(), false);
        let ls = lines(&render(&a, &m, 100, 40));
        let row = ls.iter().find(|l| l.contains("a-v")).expect("its head");
        assert!(row.contains("1 bad"), "{row}");
    }

    #[test]
    fn fold_click_at_the_caret() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let a = tree_app(&m);
        let (b, hits) = render_hits(&a, &m, 160, 40);
        let ls = lines(&b);
        let y = ls
            .iter()
            .position(|l| l.contains("daily-checkup") && l.contains("checkup "))
            .unwrap() as u16;
        let k = RowKey::Job("acme".into(), "daily-checkup".into());
        assert_eq!(hits.at(1, y), Some(&Target::InspRow(k.clone())));
        assert_eq!(hits.at(4, y), Some(&Target::InspFold(k)));
        let yh = ls.iter().position(|l| l.contains("ACM")).unwrap() as u16;
        assert_eq!(
            hits.at(2, yh),
            Some(&Target::InspFold(RowKey::Tenant("acme".into())))
        );
    }

    #[test]
    fn tree_summary_counts_all() {
        let m = build_model(&two_servers(), true, None);
        let ls = lines(&render(&tree_app(&m), &m, 240, 40));
        assert!(
            ls[1].contains("all 6") && ls[1].contains("problems 3"),
            "{}",
            ls[1]
        );
    }

    #[test]
    fn tree_problems_nothing_anywhere() {
        let mut i = insp_inputs();
        for j in &mut i.insp.jobs {
            j.last_verdict = Some(Verdict::Pass);
        }
        i.insp
            .results
            .insert(10, vec![(res("disk", Verdict::Pass, "", false), 0, None)]);
        i.insp.results.get_mut(&20).unwrap()[0].0.verdict = Verdict::Pass;
        let m = build_model(&i, true, None);
        let mut a = tree_app(&m);
        a.toggles.insp_problems = true;
        a.sync(&m);
        let t = text(&render(&a, &m, 160, 40));
        assert!(
            t.contains("✓ nothing to look at in any tenant · 4 checks pass · f shows all"),
            "{t}"
        );
    }

    #[test]
    fn click_targets_carry_the_key() {
        use crate::tui::inspector::RowKey;
        let m = insp_model();
        let mut a = insp_app(&m);
        a.toggles.insp_tree = true;
        a.sync(&m);
        let (b, hits) = render_hits(&a, &m, 160, 40);
        let ls = lines(&b);
        let y = ls
            .iter()
            .position(|l| l.contains("nova") && !l.contains("acme"))
            .unwrap() as u16;
        assert_eq!(
            hits.at(40, y),
            Some(&Target::InspRow(RowKey::Tenant("nova".into())))
        );
    }

    #[test]
    fn chef_is_listed_with_a_job_file_only() {
        let mut i = insp_inputs();
        i.insp.files.push(crate::ledger::JobFile {
            tenant: crate::inspector::sched::CHEF.into(),
            path: "/home/kitchen.toml".into(),
            error: Some("line 2: bad".into()),
        });
        let m = build_model(&i, true, None);
        assert_eq!(
            m.insp_tenants.last().map(String::as_str),
            Some(crate::inspector::sched::CHEF)
        );
    }

    fn insp_app(m: &Model) -> App {
        let mut a = App::new(Toggles {
            tab: Tab::Inspector,
            ..Default::default()
        });
        a.sync(m);
        a
    }

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    #[test]
    fn inspector_lists_tenants_with_counts_and_badges() {
        let m = insp_model();
        let b = render(&insp_app(&m), &m, 160, 40);
        let t = text(&b);
        assert!(
            t.contains("ACM") && t.contains("acme") && t.contains("nova"),
            "{t}"
        );
        assert!(t.contains("2·0·2·0"), "{t}");
        assert!(
            t.contains("server") && t.contains("every 15m") && t.contains("daily-checkup"),
            "{t}"
        );
    }

    #[test]
    fn job_with_many_checks_expands() {
        let m = insp_model();
        let t = text(&render(&insp_app(&m), &m, 160, 40));
        assert!(t.contains("├─ awin.orders"), "{t}");
        assert!(
            t.contains("└─ awin.activity") || t.contains("├─ awin.activity"),
            "{t}"
        );
        assert!(
            !t.contains("├─ disk") && !t.contains("└─ disk"),
            "a one-check job stays one row: {t}"
        );
    }

    #[test]
    fn selected_fail_shows_ladder_step_and_message() {
        let m = insp_model();
        let mut a = insp_app(&m);
        // rows in file order: server, then daily-checkup and its checks
        a.sel_insp_row = 0;
        let t = text(&render(&a, &m, 160, 40));
        assert!(t.contains("acme › server"), "{t}");
        assert!(t.contains("disk 93% used"), "{t}");
        assert!(
            t.lines()
                .any(|l| l.contains("2nd FAIL") && l.contains("escalate") && l.contains("◀ now")),
            "{t}"
        );
    }

    #[test]
    fn accepted_check_is_dim_and_not_counted() {
        let m = insp_model();
        let b = render(&insp_app(&m), &m, 160, 40);
        assert_eq!(
            fg_at(&b, "awin.activity", "awin.activity"),
            Some(theme::DIM)
        );
        assert!(
            text(&b).contains("2·0·2·0"),
            "only disk and awin.orders count as ✕"
        );
    }

    #[test]
    fn header_count_is_non_green_checks() {
        let m = insp_model();
        let b = render(&insp_app(&m), &m, 160, 40);
        assert!(lines(&b)[1].contains("inspector 2"), "{}", lines(&b)[1]);
    }

    #[test]
    fn keys_r_p_a_send_acts() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        assert_eq!(
            on_key(&mut a, &m, key(KeyCode::Char('r'))),
            Some(Act::RunJob {
                tenant: "acme".into(),
                job: "server".into()
            })
        );
        assert_eq!(
            on_key(&mut a, &m, key(KeyCode::Char('p'))),
            Some(Act::Pause {
                target: "acme/server".into(),
                pause: true
            })
        );
        assert_eq!(
            on_key(&mut a, &m, key(KeyCode::Char('a'))),
            Some(Act::AckCheck {
                tenant: "acme".into(),
                job: "server".into(),
                check: "disk".into()
            })
        );
        assert_eq!(
            on_key(&mut a, &m, key(KeyCode::Enter)),
            Some(Act::OpenRun {
                tenant: "acme".into(),
                path: "/r/.kitchen/runs/server/10".into()
            })
        );
        on_key(&mut a, &m, key(KeyCode::Down));
        assert_eq!(a.sel_insp_row, 1);
        on_key(&mut a, &m, key(KeyCode::Right));
        assert_eq!(
            (a.sel_insp_tenant.as_deref(), a.sel_insp_row),
            (Some("nova"), 0)
        );
    }

    /// `insp_inputs` plus acme job `web` whose two checks both PASS.
    fn fold_model() -> Model {
        let mut i = insp_inputs();
        i.insp
            .jobs
            .push(job_row("acme", "web", "check", "every 1h", Verdict::Pass));
        i.insp.runs.insert(
            ("acme".into(), "web".into()),
            vec![run(
                40,
                "acme",
                "web",
                Phase::Done,
                Some(Verdict::Pass),
                None,
            )],
        );
        i.insp.results.insert(
            40,
            vec![
                (res("web.home", Verdict::Pass, "", false), 0, None),
                (res("web.cart", Verdict::Pass, "", false), 0, None),
            ],
        );
        i.insp
            .states
            .push(state("acme", "web", "web.home", Verdict::Pass, 0));
        i.insp
            .states
            .push(state("acme", "web", "web.cart", Verdict::Pass, 0));
        build_model(&i, true, None)
    }

    fn insp_at(a: &App, m: &Model, job: &str, check: Option<&str>) -> Option<usize> {
        a.insp_rows(m)
            .iter()
            .position(|r| r.job == job && r.check.as_deref() == check)
    }

    #[test]
    fn a_job_whose_checks_all_pass_starts_folded() {
        let m = fold_model();
        let a = insp_app(&m);
        let t = text(&render(&a, &m, 160, 40));
        assert!(t.contains("▸ web") && t.contains("2 checks"), "{t}");
        assert!(!t.contains("web.home"), "folded: {t}");
        assert!(
            t.contains("▾ daily-checkup") && t.contains("├─ awin.orders"),
            "a job with a FAIL stays open: {t}"
        );
        assert_eq!(insp_at(&a, &m, "web", Some("web.home")), None);
    }

    #[test]
    fn space_folds_and_opens_a_job() {
        let m = fold_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = insp_at(&a, &m, "web", None).unwrap();
        on_key(&mut a, &m, key(KeyCode::Char(' ')));
        assert!(insp_at(&a, &m, "web", Some("web.home")).is_some(), "opened");
        assert!(text(&render(&a, &m, 160, 40)).contains("▾ web"));
        // Space on a check folds its job and selects the job.
        a.sel_insp_row = insp_at(&a, &m, "daily-checkup", Some("ads")).unwrap();
        on_key(&mut a, &m, key(KeyCode::Char(' ')));
        assert_eq!(insp_at(&a, &m, "daily-checkup", Some("ads")), None);
        assert_eq!(
            a.sel_insp_row,
            insp_at(&a, &m, "daily-checkup", None).unwrap()
        );
        assert!(text(&render(&a, &m, 160, 40)).contains("3 checks · 1 bad"));
    }

    #[test]
    fn f_shows_only_problems() {
        let m = fold_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = insp_at(&a, &m, "daily-checkup", Some("awin.orders")).unwrap();
        on_key(&mut a, &m, key(KeyCode::Char('f')));
        let rows: Vec<_> = a
            .insp_rows(&m)
            .into_iter()
            .map(|r| (r.job, r.check))
            .collect();
        let want = vec![
            ("server".to_string(), Some("disk".to_string())),
            ("daily-checkup".to_string(), None),
            ("daily-checkup".to_string(), Some("awin.orders".to_string())),
        ];
        assert_eq!(rows, want, "an accepted check and PASS rows are hidden");
        assert_eq!(a.sel_insp_row, 2, "the selection stays on its row");
        let t = text(&render(&a, &m, 160, 40));
        assert!(t.contains("└─ awin.orders"), "the last shown check: {t}");
        on_key(&mut a, &m, key(KeyCode::Char('f')));
        assert!(insp_at(&a, &m, "web", None).is_some(), "all again");
    }

    #[test]
    fn the_tenant_shows_a_bar_of_verdicts_and_the_view_switch() {
        let m = fold_model();
        let b = render(&insp_app(&m), &m, 160, 40);
        let t = text(&b);
        assert!(
            t.contains("✕ 2 fail") && t.contains("▲ 0 warn") && t.contains("✓ 4 pass"),
            "{t}"
        );
        let ls = lines(&b);
        let bar = ls.iter().find(|l| l.contains("✕ 2 fail")).unwrap();
        assert!(
            !bar.contains("problems"),
            "the switch is in the top bar: {bar}"
        );
        // The bar takes what the counts leave in the table's column.
        assert!((8..=40).contains(&bar.matches('█').count()), "{bar}");
        assert!(!t.contains("unknown"), "no UNKNOWN: no count for it: {t}");
        assert_eq!(
            fg_at(&b, "✕ 2 fail", "█"),
            Some(theme::RED),
            "failures first"
        );
    }

    #[test]
    fn problems_view_without_problems_says_so() {
        let m = fold_model();
        let mut a = insp_app(&m);
        a.sel_insp_tenant = Some("nova".into());
        on_key(&mut a, &m, key(KeyCode::Char('f')));
        let t = text(&render(&a, &m, 160, 40));
        assert!(t.contains("nothing to look at in nova"), "{t}");
    }

    fn held_model(h: &[crate::ledger::Hold]) -> Model {
        let l = crate::ledger::Ledger::open_memory().unwrap();
        for x in h {
            l.set_hold(x, true).unwrap();
        }
        let mut i = insp_inputs();
        i.insp.holds = l.holds().unwrap();
        build_model(&i, true, None)
    }

    fn orders() -> crate::ledger::Hold {
        crate::ledger::Hold::Check {
            tenant: "acme".into(),
            job: "daily-checkup".into(),
            check: "awin.orders".into(),
        }
    }

    /// The row index of `check` (a child row) in the selected tenant.
    fn check_row(a: &App, m: &Model, check: &str) -> usize {
        a.insp_rows(m)
            .iter()
            .position(|r| r.check.as_deref() == Some(check))
            .unwrap()
    }

    #[test]
    fn p_on_a_check_row_pauses_the_check() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = check_row(&a, &m, "awin.orders");
        let want = Act::Pause {
            target: "acme/daily-checkup/awin.orders".into(),
            pause: true,
        };
        assert_eq!(on_key(&mut a, &m, key(KeyCode::Char('p'))), Some(want));
        let m = held_model(&[orders()]);
        assert_eq!(
            on_key(&mut a, &m, key(KeyCode::Char('p'))),
            Some(Act::Pause {
                target: "acme/daily-checkup/awin.orders".into(),
                pause: false
            })
        );
    }

    #[test]
    fn shift_p_pauses_the_tenant() {
        let m = insp_model();
        let mut a = insp_app(&m);
        let big_p = KeyEvent::new(KeyCode::Char('P'), KeyModifiers::SHIFT);
        assert_eq!(
            on_key(&mut a, &m, big_p),
            Some(Act::Pause {
                target: "acme".into(),
                pause: true
            })
        );
        let m = held_model(&[crate::ledger::Hold::Tenant("acme".into())]);
        assert_eq!(
            on_key(&mut a, &m, big_p),
            Some(Act::Pause {
                target: "acme".into(),
                pause: false
            })
        );
    }

    #[test]
    fn held_rows_and_detail_say_why() {
        use crate::tui::inspector::{self as iv, HeldBy};
        let m = held_model(&[orders()]);
        let a = insp_app(&m);
        let rows = a.insp_rows(&m);
        let i = check_row(&a, &m, "awin.orders");
        assert_eq!(rows[i].held, Some(HeldBy::Check));
        assert_eq!(rows[check_row(&a, &m, "ads")].held, None);
        let d = iv::detail(&m, &rows[i], true, false);
        assert!(
            d.message.starts_with("Paused by you at ") && d.message.contains("climbs nothing"),
            "{}",
            d.message
        );
        let m = held_model(&[crate::ledger::Hold::All]);
        let rows = a.insp_rows(&m);
        assert!(rows.iter().all(|r| r.held == Some(HeldBy::All)), "{rows:?}");
        assert!(
            iv::detail(&m, &rows[0], false, false)
                .message
                .starts_with("All checks paused at ")
        );
        assert!(iv::tenants(&m).iter().all(|t| t.held));
    }

    /// Click `needle` on the line holding `line_has`; the act it gives.
    fn press(a: &mut App, m: &Model, line_has: &str, needle: &str) -> Option<Act> {
        let (b, hits) = super::render_hits(a, m, 160, 40);
        let (x, y) = super::spot(&b, line_has, needle);
        let ev = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        };
        on_mouse(a, m, &hits, ev, std::time::Instant::now())
    }

    // ----- WARN triage (canvas `Inspector`, prop `warn`) -----

    /// acme/daily-checkup/ads came out WARN in run 20, with `triage`.
    fn triage_model(triage: crate::ledger::Triage) -> Model {
        let mut i = insp_inputs();
        let res = i.insp.results.get_mut(&20).unwrap();
        res[1] = (
            self::res("ads", Verdict::Warn, "pace 41% of the cap by 09:00", false),
            0,
            Some("triage".into()),
        );
        let s = i.insp.states.iter_mut().find(|s| s.check == "ads").unwrap();
        (s.verdict, s.triage) = (Verdict::Warn, Some(triage));
        build_model(&i, true, None)
    }

    fn waiting(to: &str, qid: Option<i64>) -> crate::ledger::Triage {
        crate::ledger::Triage {
            run: 20,
            since: t("2026-11-21T09:00:00Z"),
            to: to.into(),
            qid,
            decision: None,
            keys: None,
        }
    }

    fn ads_app(m: &Model) -> App {
        let mut a = insp_app(m);
        a.sel_insp_row = check_row(&a, m, "ads");
        a
    }

    #[test]
    fn a_waiting_warn_says_who_decides() {
        let m = triage_model(waiting("cook", None));
        let b = render(&ads_app(&m), &m, 160, 40);
        let t = text(&b);
        let row = lines(&b)
            .into_iter()
            .find(|l| l.contains("├─ ads"))
            .unwrap();
        assert!(
            row.contains("▲ WARN") && row.contains("triage · cook"),
            "{row}"
        );
        assert_eq!(fg_at(&b, "├─ ads", "triage · cook"), Some(theme::AMBER));
        assert!(t.contains(" ✓ ok o ") && t.contains(" ✕ fail x "), "{t}");
        assert!(
            t.lines().any(|l| l.contains("WARN")
                && l.contains("triage: ok / fail")
                && l.contains("◀ now")),
            "{t}"
        );
        assert!(
            t.contains("TRIAGE")
                && t.contains("▲ WARN from the script")
                && t.contains("→ cook daily-checkup"),
            "{t}"
        );
        assert!(
            t.contains("counts as PASS · fail: the ladder starts"),
            "{t}"
        );
    }

    /// acme/daily-checkup's run 20 queued: its cook was refused (the tenant's budget is spent),
    /// so the bus handed its WARN to the sous.
    fn not_hired_model() -> Model {
        let mut i = insp_inputs();
        let res = i.insp.results.get_mut(&20).unwrap();
        res[1] = (
            self::res("ads", Verdict::Warn, "pace 41% of the cap by 09:00", false),
            0,
            Some("triage".into()),
        );
        let s = i.insp.states.iter_mut().find(|s| s.check == "ads").unwrap();
        (s.verdict, s.triage) = (Verdict::Warn, Some(waiting("sous", None)));
        let r = &mut i
            .insp
            .runs
            .get_mut(&("acme".into(), "daily-checkup".into()))
            .unwrap()[0];
        (r.phase, r.agent_id, r.reason) = (
            Phase::Queued,
            None,
            Some("daily budget spent: $23.03 of $20.00".into()),
        );
        build_model(&i, true, None)
    }

    #[test]
    fn a_cook_not_hired_says_why_in_red() {
        let m = not_hired_model();
        let b = render(&ads_app(&m), &m, 160, 40);
        let ls = lines(&b);
        let all = ls.join("\n");
        // The job row, the triage path and the log name the refusal.
        assert_eq!(
            fg_at(&b, "▾ daily-checkup", "◌ cook not hired"),
            Some(theme::RED),
            "{all}"
        );
        assert_eq!(
            fg_at(
                &b,
                "◌ cook not hired: daily budget spent",
                "◌ cook not hired"
            ),
            Some(theme::RED),
            "{all}"
        );
        assert!(
            ls.iter().any(|l| l.contains("queued run #20")),
            "a space after the status:\n{all}"
        );
    }

    #[test]
    fn a_tenant_over_its_budget_is_red_in_the_top_bar() {
        let mut i = inputs();
        i.tenants[0].spent_today = Some(i.tenants[0].budget_usd + 3.0);
        let id = i.tenants[0].id.clone();
        let m = build_model(&i, true, None);
        let b = render(&App::default(), &m, 220, 30);
        let needle = format!("budget spent: {id}");
        assert_eq!(
            fg_at(&b, &needle, &needle),
            Some(theme::RED),
            "{}",
            lines(&b).join("\n")
        );
    }

    #[test]
    fn a_one_check_job_waiting_triage_offers_pause_job() {
        // acme/server has one check (disk): its row is the job's, so `p` pauses the job.
        let mut i = insp_inputs();
        i.insp.results.insert(
            10,
            vec![(
                res("disk", Verdict::Warn, "disk 85% used", false),
                0,
                Some("triage".into()),
            )],
        );
        let s = i
            .insp
            .states
            .iter_mut()
            .find(|s| s.check == "disk")
            .unwrap();
        (s.verdict, s.triage) = (
            Verdict::Warn,
            Some(crate::ledger::Triage {
                run: 10,
                ..waiting("sous", None)
            }),
        );
        let m = build_model(&i, true, None);
        let mut a = insp_app(&m);
        a.sel_insp_row = insp_at(&a, &m, "server", Some("disk")).unwrap();
        let t = text(&render(&a, &m, 160, 40));
        assert!(
            t.contains(" ✓ ok o ") && t.contains("‖ pause job p") && !t.contains("pause check"),
            "{t}"
        );
    }

    #[test]
    fn a_warn_on_the_pass_is_red() {
        let m = triage_model(waiting("sous", Some(6)));
        let b = render(&ads_app(&m), &m, 160, 40);
        assert_eq!(fg_at(&b, "├─ ads", "triage · on pass"), Some(theme::RED));
        assert!(text(&b).contains("asks you: #6"), "{}", text(&b));
    }

    #[test]
    fn an_ok_warn_reads_pass_with_who_and_why() {
        let d = crate::ledger::TriageDecision {
            ok: true,
            by: "sous".into(),
            why: "stage noise".into(),
            at: t("2026-11-21T09:06:00Z"),
            applied: true,
        };
        let m = triage_model(crate::ledger::Triage {
            decision: Some(d),
            ..waiting("sous", None)
        });
        let b = render(&ads_app(&m), &m, 160, 40);
        let t = text(&b);
        let row = lines(&b)
            .into_iter()
            .find(|l| l.contains("├─ ads"))
            .unwrap();
        assert!(
            row.contains("✓ PASS") && row.contains("WARN → ok · sous"),
            "{row}"
        );
        assert!(
            t.contains("✓ ok · sous: stage noise") && !t.contains(" ✓ ok o "),
            "{t}"
        );
    }

    #[test]
    fn o_and_x_ask_for_the_reason_then_triage() {
        let m = triage_model(waiting("cook", None));
        let mut a = ads_app(&m);
        assert_eq!(on_key(&mut a, &m, key(KeyCode::Char('o'))), None);
        let b = render(&a, &m, 160, 40);
        assert!(
            text(&b).contains("why ok: acme/daily-checkup/ads"),
            "{}",
            text(&b)
        );
        for c in "noise".chars() {
            on_key(&mut a, &m, key(KeyCode::Char(c)));
        }
        let want = Act::Triage {
            tenant: "acme".into(),
            job: "daily-checkup".into(),
            check: "ads".into(),
            ok: true,
            why: "noise".into(),
        };
        assert_eq!(on_key(&mut a, &m, key(KeyCode::Enter)), Some(want));
        on_key(&mut a, &m, key(KeyCode::Char('x')));
        on_key(&mut a, &m, key(KeyCode::Char('y')));
        assert!(matches!(
            on_key(&mut a, &m, key(KeyCode::Enter)),
            Some(Act::Triage { ok: false, .. })
        ));
        a.sel_insp_row = check_row(&a, &m, "awin.orders");
        assert_eq!(on_key(&mut a, &m, key(KeyCode::Char('o'))), None);
        assert!(a.status.contains("no WARN"), "{}", a.status);
    }

    /// `server` with a run requested; `busy`: a run of it is at its script.
    fn requested_model(busy: bool) -> Model {
        let mut i = insp_inputs();
        i.insp
            .jobs
            .iter_mut()
            .find(|j| j.id == "server")
            .unwrap()
            .run_requested = true;
        if busy {
            i.insp
                .runs
                .get_mut(&("acme".to_string(), "server".to_string()))
                .unwrap()
                .insert(0, run(11, "acme", "server", Phase::Script, None, None));
        }
        build_model(&i, true, None)
    }

    fn server_line(b: &ratatui::buffer::Buffer) -> String {
        lines(b)
            .into_iter()
            .find(|l| l.contains("server") && l.contains("every 15m"))
            .unwrap()
    }

    /// A run in progress shows (canvas `Inspector`, prop `run = started`, 2026-12-07): found
    /// live, nova partner-applications read `FAIL · notify` while its new cook worked.
    #[test]
    fn a_run_in_progress_shows_on_the_row_and_in_the_detail() {
        let m = build_model(&insp_inputs(), true, None);
        let mut a = insp_app(&m);
        a.sel_insp_row = a
            .insp_rows(&m)
            .iter()
            .position(|r| r.job == "daily-checkup" && r.check.is_none())
            .unwrap();
        let b = render(&a, &m, 180, 40);
        let t = text(&b);
        let row = lines(&b)
            .into_iter()
            .find(|l| l.contains("daily-checkup") && l.contains("0 9 * * *"))
            .unwrap();
        assert!(row.contains("● running"), "{row}");
        assert!(row.contains("in work · ✕ fail"), "{row}");
        assert!(!row.contains("FAIL"), "{row}");
        assert_eq!(fg_at(&b, "0 9 * * *", "● running"), Some(theme::WORKING));
        assert_eq!(fg_at(&b, "0 9 * * *", "in work"), Some(theme::WORKING));
        // It wraps in the detail.
        assert!(
            t.lines()
                .any(|l| l.contains("● run #20 running since") && l.contains("cook #8 at work")),
            "{t}"
        );
        assert!(t.contains("verdict FAIL stays until it ends"), "{t}");
        assert_eq!(fg_at(&b, "● run #20", "● run #20"), Some(theme::WORKING));
        // The running run's own cell at the end of LAST RUNS, in the working color.
        let (_, y) = spot(&b, "LAST RUNS", "LAST RUNS");
        let strip = lines(&b)[y as usize + 1].clone();
        let col = strip
            .rfind('█')
            .map(|i| strip[..i].chars().count())
            .unwrap() as u16;
        assert_eq!(b[(col, y + 1)].fg, theme::WORKING, "{strip}");
    }

    #[test]
    fn a_requested_run_shows_until_the_bus_takes_it() {
        let m = requested_model(false);
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let b = render(&a, &m, 160, 40);
        let t = text(&b);
        assert!(server_line(&b).contains("◌ now"), "{}", server_line(&b));
        assert_eq!(fg_at(&b, "every 15m", "◌ now"), Some(theme::SOUS));
        assert!(
            t.contains(" ◌ requested r ") && !t.contains("↻ run now"),
            "{t}"
        );
        assert_eq!(fg_at(&b, "◌ requested r", "◌ requested"), Some(theme::SOUS));
        assert!(
            t.lines()
                .any(|l| l.contains("◌") && l.contains("requested · starts within 10s")),
            "{t}"
        );
        assert_eq!(
            press(&mut a, &m, "◌ requested", "◌ requested"),
            Some(Act::RunJob {
                tenant: "acme".into(),
                job: "server".into()
            })
        );
    }

    #[test]
    fn a_request_on_a_busy_job_waits_for_its_run() {
        let m = requested_model(true);
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let b = render(&a, &m, 160, 40);
        assert!(server_line(&b).contains("◌ after"), "{}", server_line(&b));
        assert!(
            text(&b).contains("requested · starts after run #11"),
            "{}",
            text(&b)
        );
    }

    #[test]
    fn a_request_on_a_held_job_shows_nothing() {
        let mut i = insp_inputs();
        let j = i.insp.jobs.iter_mut().find(|j| j.id == "server").unwrap();
        (j.run_requested, j.paused) = (true, true);
        let m = build_model(&i, true, None);
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let b = render(&a, &m, 160, 40);
        assert!(
            !text(&b).contains("◌ now") && !text(&b).contains("requested"),
            "{}",
            text(&b)
        );
    }

    #[test]
    fn the_status_line_shows_a_request_cream_and_an_error_red() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.status = "run requested: acme/server · starts within 10s".into();
        let b = render(&a, &m, 160, 40);
        assert_eq!(
            fg_at(&b, "run requested: acme", "run requested"),
            Some(theme::SOUS)
        );
        a.status = "error: acme/server is paused: resume it first".into();
        let b = render(&a, &m, 160, 40);
        assert_eq!(fg_at(&b, "error: acme", "error"), Some(theme::RED));
    }

    /// Background of the first cell where `needle` starts on a line containing `line_has`.
    fn bg_at(
        b: &ratatui::buffer::Buffer,
        line_has: &str,
        needle: &str,
    ) -> Option<ratatui::style::Color> {
        let ls = lines(b);
        let y = ls.iter().position(|l| l.contains(line_has))?;
        let byte = ls[y].find(needle)?;
        let x = unicode_width::UnicodeWidthStr::width(&ls[y][..byte]) as u16;
        Some(b[(x, y as u16)].bg)
    }

    /// The frame around the button labelled `label`: the rows above and below carry `╭─╮` and
    /// `╰─╯` over the label's `│ … │`. Returns the (top, middle, bottom) row texts' slices.
    fn frame_of(b: &ratatui::buffer::Buffer, label: &str) -> (String, String, String) {
        let ls = lines(b);
        let y = ls
            .iter()
            .position(|l| l.contains(&format!("│ {label} │")))
            .unwrap_or_else(|| panic!("no │ {label} │ in\n{}", ls.join("\n")));
        let byte = ls[y].find(&format!("│ {label} │")).unwrap();
        let x = unicode_width::UnicodeWidthStr::width(&ls[y][..byte]);
        let w = unicode_width::UnicodeWidthStr::width(label) + 4;
        let cut = |s: &str| s.chars().skip(x).take(w).collect::<String>();
        (cut(&ls[y - 1]), cut(&ls[y]), cut(&ls[y + 1]))
    }

    #[test]
    fn buttons_are_framed_like_the_top_bar() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let b = render(&a, &m, 160, 40);
        for label in [
            "↻ run now r",
            "‖ pause job p",
            "‖ pause acme P",
            "‖ pause all",
        ] {
            let (top, _, bottom) = frame_of(&b, label);
            let n = unicode_width::UnicodeWidthStr::width(label) + 2;
            assert_eq!(top, format!("╭{}╮", "─".repeat(n)), "{label}");
            assert_eq!(bottom, format!("╰{}╯", "─".repeat(n)), "{label}");
        }
        assert_eq!(fg_at(&b, "│ ↻ run now r │", "│ ↻"), Some(theme::BORDER));
        assert_eq!(fg_at(&b, "│ ↻ run now r │", "↻ run now"), Some(theme::TEXT));
        assert_ne!(
            bg_at(&b, "│ ↻ run now r │", "↻ run now"),
            Some(theme::HOLD_BG),
            "no fill"
        );
        let held = held_model(&[crate::ledger::Hold::Tenant("acme".into())]);
        let b = render(&insp_app(&held), &held, 160, 40);
        frame_of(&b, "▶ resume acme P");
        assert_eq!(
            bg_at(&b, "│ ▶ resume acme P │", "▶ resume acme"),
            Some(theme::HOLD_BG)
        );
        assert_eq!(
            fg_at(&b, "│ ▶ resume acme P │", "▶ resume acme"),
            Some(theme::AMBER)
        );
        assert_eq!(
            fg_at(&b, "│ ▶ resume acme P │", "│ ▶"),
            Some(theme::HOLD_BORDER)
        );
    }

    #[test]
    fn a_click_on_a_buttons_frame_presses_it() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let (b, h) = render_hits(&a, &m, 160, 40);
        let ls = lines(&b);
        let y = ls
            .iter()
            .position(|l| l.contains("│ ↻ run now r │"))
            .unwrap();
        let x = unicode_width::UnicodeWidthStr::width(&ls[y][..ls[y].find("│ ↻ run now").unwrap()])
            as u16
            + 3;
        for dy in [-1i32, 0, 1] {
            assert_eq!(
                h.at(x, (y as i32 + dy) as u16),
                Some(&Target::InspKey('r')),
                "row {dy}"
            );
        }
    }

    #[test]
    fn key_s_hands_a_failing_check_or_job_to_the_sous() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        assert_eq!(
            on_key(&mut a, &m, key(KeyCode::Char('s'))),
            Some(Act::HandToSous {
                target: "acme/server".into()
            })
        );
        a.sel_insp_row = check_row(&a, &m, "awin.orders");
        let want = Act::HandToSous {
            target: "acme/daily-checkup/awin.orders".into(),
        };
        assert_eq!(on_key(&mut a, &m, key(KeyCode::Char('s'))), Some(want));
        a.sel_insp_row = check_row(&a, &m, "ads");
        assert_eq!(on_key(&mut a, &m, key(KeyCode::Char('s'))), None);
        assert_eq!(
            a.status,
            "nothing to hand to the sous here: no failing check that is not acked or with it"
        );
    }

    #[test]
    fn a_check_row_runs_its_job_and_hands_to_the_sous() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = check_row(&a, &m, "awin.orders");
        let run = press(&mut a, &m, "↻ run job", "↻ run job");
        assert_eq!(
            run,
            Some(Act::RunJob {
                tenant: "acme".into(),
                job: "daily-checkup".into()
            })
        );
        let hand = press(&mut a, &m, "→ sous", "→ sous");
        assert_eq!(
            hand,
            Some(Act::HandToSous {
                target: "acme/daily-checkup/awin.orders".into()
            })
        );
        // A green check: no → sous; with the sous already: none either.
        a.sel_insp_row = check_row(&a, &m, "ads");
        let b = render(&a, &m, 160, 40);
        assert!(
            text(&b).contains("↻ run job r") && !text(&b).contains("→ sous s"),
            "{}",
            text(&b)
        );
        let mut i = insp_inputs();
        i.insp.states[1].handed_at = Some(chrono::Utc::now());
        let m = build_model(&i, true, None);
        a.sel_insp_row = check_row(&a, &m, "awin.orders");
        assert!(!text(&render(&a, &m, 160, 40)).contains("→ sous s"));
    }

    #[test]
    fn pause_buttons_are_drawn_and_clickable() {
        let m = insp_model();
        let mut a = insp_app(&m);
        let all = press(&mut a, &m, "‖ pause all", "‖ pause all");
        assert_eq!(
            all,
            Some(Act::Pause {
                target: "*".into(),
                pause: true
            })
        );
        assert_eq!(
            press(&mut a, &m, "‖ pause acme", "‖ pause acme"),
            Some(Act::Pause {
                target: "acme".into(),
                pause: true
            })
        );
        a.sel_insp_row = 0;
        assert_eq!(
            press(&mut a, &m, "‖ pause job", "‖ pause job"),
            Some(Act::Pause {
                target: "acme/server".into(),
                pause: true
            })
        );
        assert_eq!(
            press(&mut a, &m, "↻ run now", "↻ run now"),
            Some(Act::RunJob {
                tenant: "acme".into(),
                job: "server".into()
            })
        );
        a.sel_insp_row = check_row(&a, &m, "awin.orders");
        let want = Act::Pause {
            target: "acme/daily-checkup/awin.orders".into(),
            pause: true,
        };
        assert_eq!(
            press(&mut a, &m, "‖ pause check", "‖ pause check"),
            Some(want)
        );
    }

    #[test]
    fn all_hold_banner_and_rows() {
        let m = held_model(&[crate::ledger::Hold::All]);
        let mut a = insp_app(&m);
        let b = render(&a, &m, 160, 40);
        let t = text(&b);
        assert!(t.contains("‖ all checks paused at "), "{t}");
        assert!(
            t.contains("no script runs, no reaction fires · cooks at work finish"),
            "{t}"
        );
        assert!(
            lines(&b).iter().any(|l| l.contains("every 15m")
                && l.contains("‖ paused")
                && l.contains("all paused")),
            "{t}"
        );
        assert_eq!(fg_at(&b, "every 15m", "‖ paused"), Some(theme::AMBER));
        assert_eq!(
            press(&mut a, &m, "‖ all checks paused", "▶ resume all"),
            Some(Act::Pause {
                target: "*".into(),
                pause: false
            })
        );
    }

    #[test]
    fn held_check_row_reads_silent() {
        let m = held_model(&[orders()]);
        let b = render(&insp_app(&m), &m, 160, 40);
        let row = lines(&b)
            .into_iter()
            .find(|l| l.contains("├─ awin.orders"))
            .unwrap();
        assert!(
            row.contains("‖ paused") && row.contains("FAIL · silent"),
            "{row}"
        );
        let mut a = insp_app(&m);
        a.sel_insp_row = check_row(&a, &m, "awin.orders");
        assert!(text(&render(&a, &m, 160, 40)).contains("▶ resume check"));
    }

    #[test]
    fn click_selects_row_and_tenant() {
        let m = insp_model();
        let mut a = insp_app(&m);
        let (b, hits) = super::render_hits(&a, &m, 160, 40);
        let click = |x: u16, y: u16| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        };
        let (x, y) = super::spot(&b, "├─ awin.orders", "awin.orders");
        assert!(matches!(hits.at(x, y), Some(Target::InspRow(_))));
        on_mouse(&mut a, &m, &hits, click(x, y), std::time::Instant::now());
        assert_eq!(a.sel_insp_row, 2);
        let (x, y) = super::spot(&b, "NOV", "nova");
        on_mouse(
            &mut a,
            &m,
            &hits,
            click(x, y),
            std::time::Instant::now() + std::time::Duration::from_secs(1),
        );
        assert_eq!(a.sel_insp_tenant.as_deref(), Some("nova"));
    }

    #[test]
    fn double_click_on_a_check_waiting_on_the_pass_opens_it_there() {
        let mut i = escalated_inputs();
        i.human.push(i.insp.questions[&2].clone());
        let m = build_model(&i, true, None);
        let mut a = insp_app(&m);
        let (b, hits) = super::render_hits(&a, &m, 160, 40);
        let click = |x: u16, y: u16| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        };
        let (x, y) = super::spot(&b, "every 15m", "server");
        let now = std::time::Instant::now();
        assert_eq!(on_mouse(&mut a, &m, &hits, click(x, y), now), None);
        assert_eq!(a.toggles.tab, Tab::Inspector, "one click only selects");
        assert_eq!(on_mouse(&mut a, &m, &hits, click(x, y), now), None);
        assert_eq!((a.toggles.tab, a.sel_pass), (Tab::Pass, Some(2)));
    }

    #[test]
    fn double_click_on_a_snoozed_question_stays_and_says_so() {
        // Question #2 is open but snoozed: it is not in the pass's list.
        let mut i = escalated_inputs();
        i.insp.questions.get_mut(&2).unwrap().snooze_until = Some("2099-01-01T12:00:00Z".into());
        let m = build_model(&i, true, None);
        assert!(m.pass.iter().all(|r| r.qid != 2));
        let mut a = insp_app(&m);
        let (b, hits) = super::render_hits(&a, &m, 160, 40);
        let click = |x: u16, y: u16| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        };
        let (x, y) = super::spot(&b, "every 15m", "server");
        let now = std::time::Instant::now();
        on_mouse(&mut a, &m, &hits, click(x, y), now);
        assert_eq!(on_mouse(&mut a, &m, &hits, click(x, y), now), None);
        assert_eq!(a.toggles.tab, Tab::Inspector, "no jump to another question");
        assert!(
            a.status.contains("#2") && a.status.contains("snoozed"),
            "{}",
            a.status
        );
    }

    #[test]
    fn double_click_without_an_open_question_opens_the_run() {
        let m = insp_model();
        let mut a = insp_app(&m);
        let (b, hits) = super::render_hits(&a, &m, 160, 40);
        let click = |x: u16, y: u16| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        };
        let (x, y) = super::spot(&b, "every 15m", "server");
        let now = std::time::Instant::now();
        on_mouse(&mut a, &m, &hits, click(x, y), now);
        assert_eq!(
            on_mouse(&mut a, &m, &hits, click(x, y), now),
            Some(Act::OpenRun {
                tenant: "acme".into(),
                path: "/r/.kitchen/runs/server/10".into()
            })
        );
        assert_eq!(a.toggles.tab, Tab::Inspector);
    }

    #[test]
    fn narrow_terminal_moves_detail_below() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let ls = lines(&render(&a, &m, 90, 30));
        let table = ls
            .iter()
            .position(|l| l.contains("every 15m"))
            .expect("table row");
        let detail = ls
            .iter()
            .position(|l| l.contains("acme › server"))
            .expect("detail title");
        assert!(detail > table, "{}", ls.join("\n"));
    }

    #[test]
    fn agent_job_detail_shows_cook_thread() {
        let m = insp_model();
        let mut a = insp_app(&m);
        a.sel_insp_row = 1; // daily-checkup, its cook #8 at work
        assert_eq!(crate::tui::app::thread_agent(&a, &m), Some(8));
        a.thread = Some(ThreadView {
            agent: 8,
            found: true,
            plain: None,
            rows: vec![ThreadRow {
                who: None,
                turn: crate::thread::Turn::Out,
                text: "Checking Partner orders now".into(),
                at: "10:58".into(),
                detail: None,
            }],
        });
        let t = text(&render(&a, &m, 160, 40));
        assert!(t.contains("Checking Partner orders now"), "{t}");
    }

    /// acme/server/disk: escalated (#1, answered "to sous"), handed to the sous, reported with a
    /// fix (#2, open).
    pub fn escalated_inputs() -> Inputs {
        let mut i = insp_inputs();
        let s = &mut i.insp.states[0];
        s.escalated_at = Some(t("2026-11-21T10:45:00Z"));
        s.handed_at = Some(t("2026-11-21T10:52:00Z"));
        s.note = Some("lock left over\nFix: clear the lock".into());
        s.noted_at = Some(t("2026-11-21T10:58:00Z"));
        s.report_qid = Some(2);
        let q = |id: i64, status: QStatus, answer: Option<&str>, text: &str| Question {
            status,
            answer: answer.map(String::from),
            text: text.into(),
            ..question(id, 2, QKind::Check)
        };
        i.insp.questions.insert(
            1,
            q(
                1,
                QStatus::Answered,
                Some("to sous"),
                "acme › server: check `disk` is FAIL",
            ),
        );
        i.insp.questions.insert(
            2,
            q(
                2,
                QStatus::Open,
                None,
                "sous acme on server/disk: lock left over\nFix: clear the lock",
            ),
        );
        i
    }

    fn esc_detail(i: &Inputs) -> crate::tui::inspector::InspDetail {
        let m = build_model(i, true, None);
        let rows = crate::tui::inspector::rows(&m, "acme");
        crate::tui::inspector::detail(&m, &rows[0], false, false)
    }

    /// The sous report #2 of `escalated_inputs` on the pass with the report options (the
    /// last runs the job now), its question asked at 10:54.
    fn report_on_pass(edit: impl FnOnce(&mut Inputs)) -> (Model, ratatui::buffer::Buffer) {
        let mut i = escalated_inputs();
        let mut q = i.insp.questions[&2].clone();
        q.options = crate::lang::Lang::En.report_options(true);
        i.human = vec![q];
        edit(&mut i);
        let m = build_model(&i, true, None);
        let b = render(&pass_app(&m), &m, 160, 40);
        (m, b)
    }

    /// Canvas `Pass`, prop `run` (2026-12-07): a check question shows the job's run since it
    /// was asked. Found live: "run the check now" on acme emergency-channel FAILed again and
    /// the pass gave no sign.
    #[test]
    fn a_check_question_shows_its_run_since_it_was_asked() {
        // Run #10 (10:59) FAILed after the question (10:54): the verdict, why it stays, the
        // check's message.
        let (_, b) = report_on_pass(|_| {});
        let t = text(&b);
        assert!(
            t.lines()
                .any(|l| l.contains("✕ run #10 FAIL") && l.contains("the question stays")),
            "{t}"
        );
        assert!(t.contains("disk 93% used"), "{t}");
        assert_eq!(fg_at(&b, "✕ run #10", "✕ run #10"), Some(theme::RED));
        let row = lines(&b)
            .into_iter()
            .find(|l| l.contains("acme › "))
            .unwrap();
        assert!(row.contains('✕'), "the queue row carries the glyph: {row}");

        // A run at its script: blue, and the run-now option says so.
        let (_, b) = report_on_pass(|i| {
            i.insp
                .runs
                .get_mut(&("acme".to_string(), "server".to_string()))
                .unwrap()
                .insert(0, run(11, "acme", "server", Phase::Script, None, None));
        });
        let t = text(&b);
        assert!(t.contains("● run #11 running since"), "{t}");
        assert_eq!(fg_at(&b, "● run #11", "● run #11"), Some(theme::WORKING));
        assert!(
            t.lines()
                .any(|l| l.contains("4  Run the check now") && l.contains("● running")),
            "{t}"
        );

        // Requested, not yet taken by the bus.
        let (_, b) = report_on_pass(|i| {
            i.insp
                .jobs
                .iter_mut()
                .find(|j| j.id == "server")
                .unwrap()
                .run_requested = true
        });
        let t = text(&b);
        assert!(
            t.contains("◌ run requested") && t.contains("starts it within 10s"),
            "{t}"
        );
        assert_eq!(
            fg_at(&b, "◌ run requested", "◌ run requested"),
            Some(theme::SOUS)
        );
        assert!(
            t.lines()
                .any(|l| l.contains("4  Run the check now") && l.contains("◌ requested")),
            "{t}"
        );

        // Asked after the last run: nothing to show.
        let (_, b) = report_on_pass(|i| i.human[0].asked_at = "2026-11-21T11:30:00+00:00".into());
        let t = text(&b);
        assert!(
            !t.contains("run #10") && !t.contains("run requested"),
            "{t}"
        );
    }

    #[test]
    fn escalation_path_lists_each_step() {
        let d = esc_detail(&escalated_inputs());
        let (id, steps) = d.escalation.expect("an escalation");
        assert_eq!(id, Some(1));
        let texts: Vec<&str> = steps.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "on the pass",
                "→ sous acme",
                "sous: lock left over. Fix: clear the lock",
                "asks you: #2"
            ]
        );
        assert_eq!(
            steps.iter().map(|s| s.open).collect::<Vec<_>>(),
            [false, false, false, true]
        );
        assert!(
            d.linked.iter().any(|(r, t, open)| r == "pass #2"
                && t.starts_with("sous acme on server/disk")
                && *open),
            "{:?}",
            d.linked
        );
    }

    #[test]
    fn escalation_answered_report_shows_the_answer_and_ack() {
        let mut i = escalated_inputs();
        i.insp.questions.get_mut(&2).unwrap().status = QStatus::Answered;
        i.insp.questions.get_mut(&2).unwrap().answer = Some("ack, assigned fix-server".into());
        i.insp.states[0].acked_at = Some(t("2026-11-21T11:03:00Z"));
        let (_, steps) = esc_detail(&i).escalation.unwrap();
        assert_eq!(
            steps.last().unwrap().text,
            "asked #2 → ack, assigned fix-server"
        );
        assert!(steps.iter().all(|s| !s.open));
    }

    #[test]
    fn escalation_snoozed_question_says_till_when() {
        let mut i = escalated_inputs();
        i.insp.questions.get_mut(&2).unwrap().snooze_until =
            Some("2099-01-01T12:00:00+00:00".into());
        let (_, steps) = esc_detail(&i).escalation.unwrap();
        assert!(
            steps
                .last()
                .unwrap()
                .text
                .starts_with("asks you: #2 · snoozed till "),
            "{:?}",
            steps.last()
        );
    }

    /// acme/server/disk handed to the sous by the ladder's `sous` step: no question.
    fn ladder_inputs() -> Inputs {
        let mut i = insp_inputs();
        let s = &mut i.insp.states[0];
        s.question_id = None;
        s.streak = 1;
        s.handed_at = Some(t("2026-11-21T10:45:00Z"));
        i.insp
            .defs
            .get_mut("acme")
            .unwrap()
            .iter_mut()
            .find(|j| j.id == "server")
            .unwrap()
            .ladder = std::collections::BTreeMap::from([
            (1, crate::inspector::config::Reaction::Sous),
            (2, crate::inspector::config::Reaction::Escalate),
        ]);
        i
    }

    /// `ladder_inputs` plus the sous's cook on `fix-server` (#50).
    fn fixing_inputs() -> Inputs {
        let mut i = ladder_inputs();
        let mut c = agent(50, Role::Cook, Some("acme"), Some(5));
        c.task_id = Some("fix-server".into());
        c.name = "fixer".into();
        i.agents.push(c);
        i
    }

    fn dcom_stage(i: &Inputs) -> Option<crate::tui::inspector::EscStage> {
        crate::tui::inspector::rows(&build_model(i, true, None), "acme")[0].stage
    }

    #[test]
    fn ladder_hand_off_reads_to_sous() {
        use crate::tui::inspector::EscStage;
        let i = ladder_inputs();
        assert_eq!(dcom_stage(&i), Some(EscStage::ToSous));
        let (id, steps) = esc_detail(&i)
            .escalation
            .expect("a path without a question");
        assert_eq!(id, None);
        assert_eq!(
            steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            ["→ sous acme (ladder) · assigned fix-server"]
        );
        let d = esc_detail(&i);
        let l: Vec<(&str, &str, bool)> = d
            .ladder
            .iter()
            .map(|s| (s.when.as_str(), s.reaction.as_str(), s.now))
            .collect();
        assert_eq!(
            l,
            [("1st FAIL", "sous", true), ("2nd FAIL", "escalate", false)]
        );
    }

    #[test]
    fn path_steps_follow_time_when_the_ladder_handed_first() {
        // Found in the lab: the sous got it at 1st FAIL, the escalation came at the 2nd.
        let mut i = ladder_inputs();
        i.insp.states[0].question_id = Some(1);
        i.insp.states[0].escalated_at = Some(t("2026-11-21T10:50:00Z"));
        i.insp.questions.insert(
            1,
            Question {
                status: QStatus::Open,
                ..question(1, 2, QKind::Check)
            },
        );
        let (_, steps) = esc_detail(&i).escalation.unwrap();
        let texts: Vec<&str> = steps.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["→ sous acme", "on the pass"]);
    }

    #[test]
    fn fix_cook_at_work_reads_in_work() {
        use crate::tui::inspector::EscStage;
        let i = fixing_inputs();
        assert_eq!(dcom_stage(&i), Some(EscStage::InWork));
        assert_eq!(EscStage::InWork.word(), "◐ in work");
        let (_, steps) = esc_detail(&i).escalation.unwrap();
        assert_eq!(steps.last().unwrap().text, "cook fixer at work");
        let m = build_model(&i, true, None);
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let t = text(&render(&a, &m, 160, 40));
        assert!(
            t.contains("1 · ◐ in work") && t.contains("WITH THE SOUS"),
            "{t}"
        );
    }

    #[test]
    fn fix_cook_done_with_a_verify_request_reads_verify() {
        use crate::tui::inspector::EscStage;
        let mut i = fixing_inputs();
        i.tasks.push(crate::ledger::TaskRow {
            tenant: "acme".into(),
            task_id: "fix-server".into(),
            title: None,
            status: "done".into(),
            agent_id: Some(50),
            retro: None,
            started_at: "2026-11-21T10:50:00+00:00".into(),
            ended_at: Some("2026-11-21T10:58:00+00:00".into()),
            cost_usd: None,
            tokens: None,
            ctx_peak_k: None,
            r#ref: None,
            short: None,
            accepted_at: None,
        });
        let j = i.insp.jobs.iter_mut().find(|j| j.id == "server").unwrap();
        (j.run_requested, j.verify_requested) = (true, true);
        assert_eq!(dcom_stage(&i), Some(EscStage::Verify));
        assert_eq!(EscStage::Verify.word(), "◌ verify");
        let (_, steps) = esc_detail(&i).escalation.unwrap();
        let texts: Vec<&str> = steps.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts[1..], ["cook fixer done", "◌ verify run · next tick"]);
    }

    #[test]
    fn stage_follows_the_newest_open_step() {
        use crate::tui::inspector::{EscStage, rows};
        let stage = |i: &Inputs| rows(&build_model(i, true, None), "acme")[0].stage;
        let mut i = escalated_inputs();
        assert_eq!(stage(&i), Some(EscStage::SousAsks));
        i.insp.questions.get_mut(&2).unwrap().status = QStatus::Answered;
        assert_eq!(stage(&i), Some(EscStage::ToSous));
        i.insp.states[0].acked_at = Some(t("2026-11-21T11:03:00Z"));
        assert_eq!(stage(&i), Some(EscStage::Acked));
        let mut j = insp_inputs();
        j.insp.states[0].escalated_at = Some(t("2026-11-21T10:45:00Z"));
        j.insp.questions.insert(
            1,
            Question {
                status: QStatus::Open,
                ..question(1, 2, QKind::Check)
            },
        );
        assert_eq!(stage(&j), Some(EscStage::OnPass));
        assert_eq!(
            stage(&insp_inputs()),
            None,
            "question #1 unknown to the model: no stage"
        );
        assert_eq!(EscStage::SousAsks.word(), "sous asks");
        assert_eq!(EscStage::ToSous.word(), "→ sous");
    }

    #[test]
    fn an_acked_check_keeps_its_verdict_dimmed_and_needs_no_look() {
        use crate::tui::inspector as iv;
        let mut i = escalated_inputs();
        i.insp.states[0].acked_at = Some(t("2026-11-21T11:03:00Z"));
        let m = build_model(&i, true, None);
        let rows = iv::rows(&m, "acme");
        assert!(!iv::bad(&rows[0]), "acked: not a problem");
        assert_eq!(iv::bad_total(&m), 1, "only awin.orders is left");
        // The ladder stops where it was: that step reads `acked`, nothing is `now`.
        let d = iv::detail(&m, &rows[0], false, false);
        let l: Vec<(bool, bool, bool)> =
            d.ladder.iter().map(|s| (s.fired, s.now, s.acked)).collect();
        assert_eq!(
            l,
            [
                (true, false, false),
                (false, false, true),
                (false, false, false)
            ]
        );
        let b = esc_screen(&i);
        let ls = lines(&b);
        assert!(
            ls[row_of(&ls, "2nd FAIL")].contains("acked"),
            "{}",
            ls.join("\n")
        );
        assert!(!ls.iter().any(|l| l.contains("◀ now")), "{}", ls.join("\n"));
        assert_eq!(
            fg_at(&b, "2 · acked", "✕ FAIL"),
            Some(theme::DIM),
            "{}",
            ls.join("\n")
        );
        // The summary counts it apart; the top bar's problems leave it out.
        assert!(
            ls.iter()
                .any(|l| l.contains("✕ 1 fail") && l.contains("✕ 1 acked")),
            "{}",
            ls.join("\n")
        );
        assert!(
            ls.iter().any(|l| l.contains("problems 1")),
            "{}",
            ls.join("\n")
        );
    }

    #[test]
    fn a_tenant_whose_only_fail_is_acked_is_not_red() {
        use crate::tui::inspector as iv;
        let mut i = escalated_inputs();
        i.insp.states[0].acked_at = Some(t("2026-11-21T11:03:00Z"));
        i.insp.results.get_mut(&20).unwrap()[0].0.verdict = Verdict::Pass; // awin.orders
        let m = build_model(&i, true, None);
        let h = iv::head(&m, "acme").head.unwrap();
        assert_eq!((h.bad, h.acked), (0, 1));
        assert_ne!(
            h.worst,
            Some(Verdict::Fail),
            "the acked disk FAIL does not make acme red"
        );
    }

    #[test]
    fn ladder_marks_fired_and_now() {
        let d = esc_detail(&escalated_inputs());
        let l: Vec<(&str, &str, bool, bool)> = d
            .ladder
            .iter()
            .map(|s| (s.when.as_str(), s.reaction.as_str(), s.fired, s.now))
            .collect();
        assert_eq!(
            l,
            [
                ("1st FAIL", "sous", true, false),
                ("2nd FAIL", "escalate", false, true),
                ("3rd FAIL", "page_me", false, false)
            ]
        );
    }

    #[test]
    fn detail_sub_and_log_carry_messages() {
        let d = esc_detail(&escalated_inputs());
        assert_eq!(d.kind_line, "check");
        assert!(d.sub.starts_with("s · run "), "{}", d.sub);
        let first = &d.log[0];
        assert_eq!(
            (first.status.as_str(), first.color),
            ("FAIL", crate::tui::inspector::LogColor::Fail)
        );
        assert!(first.text.contains("disk 93% used"), "{first:?}");
        assert!(
            d.log
                .iter()
                .any(|l| l.status == "→" && l.text == "disk 2 → escalate"),
            "{:?}",
            d.log
        );
        assert!(
            d.log.iter().any(|l| l.status == "ok"),
            "the PASS run: {:?}",
            d.log
        );
    }

    #[test]
    fn tenant_line_counts_jobs_and_checks() {
        let m = build_model(&insp_inputs(), true, None);
        assert_eq!(
            crate::tui::inspector::tenant_line(&m, "acme"),
            ".kitchen/checks.toml · 2 jobs · 4 checks"
        );
    }

    #[test]
    fn tenant_line_shows_a_file_error() {
        let mut i = insp_inputs();
        i.insp.files.push(crate::ledger::JobFile {
            tenant: "acme".into(),
            path: "/r/.kitchen/checks.toml".into(),
            error: Some("line 3: expected `]`".into()),
        });
        let m = build_model(&i, true, None);
        assert_eq!(
            crate::tui::inspector::tenant_line(&m, "acme"),
            ".kitchen/checks.toml: line 3: expected `]`"
        );
    }

    #[test]
    fn inspector_tenant_rows_follow_the_canvas() {
        let m = insp_model();
        let b = render(&insp_app(&m), &m, 160, 40);
        let ls = lines(&b);
        assert!(
            ls.iter().any(|l| l.contains("TENANT · ✓ ▲ ✕ ?")),
            "{}",
            ls.join("\n")
        );
        assert!(!text(&b).contains("✓2 ▲0"), "compact counts");
        let acme = ls
            .iter()
            .find(|l| l.contains("2·0·2·0"))
            .expect("acme's compact counts");
        let (glyph, badge) = (acme.find('✕').unwrap(), acme.find("ACM").unwrap());
        assert!(glyph < badge, "glyph before the badge: {acme}");
        assert!(
            acme.starts_with("▌ ✕"),
            "the selected tenant has the bar, then padding: {acme}"
        );
        assert_eq!(fg_at(&b, "2·0·2·0", "▌"), Some(theme::SOUS));
        let head = ls.iter().find(|l| l.contains("TENANT ·")).unwrap();
        assert!(
            head.starts_with("  TENANT"),
            "the header lines up with the glyphs: {head}"
        );
        // A tenant without checks has nothing wrong: a green ✓ and `—`, as in the canvas.
        let nova = ls.iter().find(|l| l.contains("NOV")).expect("nova row");
        assert!(nova.starts_with("  ✓") && nova.contains('—'), "{nova}");
        assert_eq!(fg_at(&b, "NOV", "✓"), Some(theme::GREEN));
        // The sidebar has its own background, as the board's side panels.
        let bg_at = |line_has: &str, needle: &str| {
            let y = ls.iter().position(|l| l.contains(line_has)).unwrap();
            let x =
                unicode_width::UnicodeWidthStr::width(&ls[y][..ls[y].find(needle).unwrap()]) as u16;
            b[(x, y as u16)].bg
        };
        assert_eq!(bg_at("TENANT ·", "TENANT"), theme::SIDE_BG);
        assert_eq!(bg_at("NOV", "✓"), theme::SIDE_BG);
        // A blank line after the header and between tenants, as the canvas's 34px rows.
        let row = |needle: &str| ls.iter().position(|l| l.contains(needle)).unwrap();
        let (head, acme, nova) = (row("TENANT ·"), row("2·0·2·0"), row("NOV"));
        assert_eq!((acme - head, nova - acme), (2, 2), "{}", ls.join("\n"));
    }

    #[test]
    fn inspector_tenants_go_compact_when_short() {
        let m = insp_model();
        let ls = lines(&render(&insp_app(&m), &m, 160, 8));
        let row = |needle: &str| ls.iter().position(|l| l.contains(needle));
        let (Some(acme), Some(nova)) = (row("2·0·2·0"), row("NOV")) else {
            panic!("both tenants fit: {}", ls.join("\n"))
        };
        assert_eq!(nova - acme, 1, "{}", ls.join("\n"));
    }

    #[test]
    fn click_on_a_spaced_tenant_row_selects_it() {
        let m = insp_model();
        let a = insp_app(&m);
        let (b, hits) = render_hits(&a, &m, 160, 40);
        let ls = lines(&b);
        let y = ls.iter().position(|l| l.contains("NOV")).unwrap() as u16;
        assert_eq!(hits.at(3, y), Some(&Target::InspTenant("nova".into())));
    }

    #[test]
    fn inspector_shows_the_tenant_line() {
        let m = insp_model();
        let t = text(&render(&insp_app(&m), &m, 160, 40));
        assert!(
            t.contains(".kitchen/checks.toml · 2 jobs · 4 checks"),
            "{t}"
        );
    }

    #[test]
    fn inspector_name_column_is_capped() {
        let m = insp_model();
        let ls = lines(&render(&insp_app(&m), &m, 200, 40));
        let head = ls.iter().find(|l| l.contains("JOB / CHECK")).unwrap();
        let kind = head[..head.find("KIND").unwrap()].chars().count();
        assert!(kind <= 28 + 1 + 40 + 1, "KIND at {kind}: {head}");
    }

    #[test]
    fn inspector_reaction_shows_the_stage_and_bar() {
        let m = build_model(&escalated_inputs(), true, None);
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let b = render(&a, &m, 160, 40);
        let row = lines(&b)
            .into_iter()
            .find(|l| l.contains("every 15m"))
            .unwrap();
        assert!(row.contains("2 · sous asks") && !row.contains('×'), "{row}");
        assert_eq!(fg_at(&b, "2 · sous asks", "sous asks"), Some(theme::RED));
        assert!(row.contains('▌'), "the selected row has the bar: {row}");
    }

    fn esc_screen(i: &Inputs) -> Buffer {
        let m = build_model(i, true, None);
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        render(&a, &m, 160, 44)
    }

    fn row_of(ls: &[String], needle: &str) -> usize {
        ls.iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("{needle:?} not on screen:\n{}", ls.join("\n")))
    }

    #[test]
    fn detail_follows_the_canvas_order() {
        let ls = lines(&esc_screen(&escalated_inputs()));
        let ys: Vec<usize> = [
            "LAST RUNS",
            "REACTION LADDER",
            "ESCALATION #1",
            "LOG",
            "LINKED",
        ]
        .iter()
        .map(|s| row_of(&ls, s))
        .collect();
        assert!(
            ys.windows(2).all(|w| w[0] < w[1]),
            "{ys:?}\n{}",
            ls.join("\n")
        );
        assert!(
            ls.iter()
                .any(|l| l.contains("sous: lock left over. Fix: clear the lock")),
            "{}",
            ls.join("\n")
        );
        assert!(ls.iter().any(|l| l.contains("asks you: #2")));
    }

    #[test]
    fn detail_wraps_the_message() {
        let mut i = escalated_inputs();
        let long = format!(
            "{} tail-word-here",
            "disk 93% used on /var with logs growing fast".repeat(3)
        );
        i.insp.results.insert(
            10,
            vec![(
                res("disk", Verdict::Fail, &long, false),
                2,
                Some("escalate".into()),
            )],
        );
        let t = text(&esc_screen(&i));
        assert!(
            t.contains("tail-word-here"),
            "the whole message is shown:\n{t}"
        );
    }

    #[test]
    fn detail_log_marks_a_verify_run() {
        let mut i = escalated_inputs();
        i.insp
            .runs
            .get_mut(&("acme".into(), "server".into()))
            .unwrap()[0]
            .verify = true;
        let ls = lines(&esc_screen(&i));
        assert!(
            ls.iter().any(|l| l.contains("verify run #10")),
            "{}",
            ls.join("\n")
        );
    }

    #[test]
    fn a_new_incident_shows_in_the_log() {
        // Run 9 (not the newest) started a new incident after an ack.
        let mut i = escalated_inputs();
        let keys = ["k1", "k2", "k3", "k4"].map(String::from).to_vec();
        i.insp.new_keys.insert(9, vec![("disk".into(), keys)]);
        let b = esc_screen(&i);
        let ls = lines(&b);
        let y = row_of(&ls, "new after ack: k1, k2, k3 +1");
        assert!(ls[y].contains('↻'), "{}", ls[y]);
        assert!(
            y > row_of(&ls, "run #9"),
            "under its run:\n{}",
            ls.join("\n")
        );
        assert_eq!(
            fg_at(&b, "new after ack", "new after ack"),
            Some(theme::AMBER)
        );
    }

    #[test]
    fn detail_ladder_marks_now_and_fired() {
        let ls = lines(&esc_screen(&escalated_inputs()));
        assert!(
            ls[row_of(&ls, "1st FAIL")].contains("fired"),
            "{}",
            ls.join("\n")
        );
        assert!(ls[row_of(&ls, "2nd FAIL")].contains("◀ now"));
        assert!(!ls[row_of(&ls, "3rd FAIL")].contains("fired"));
    }

    #[test]
    fn detail_strip_is_colored() {
        // The canvas draws a row of equal blocks with a gap, each in its run's verdict color.
        let b = esc_screen(&escalated_inputs());
        let ls = lines(&b);
        let y = row_of(&ls, "LAST RUNS") + 1;
        let x = unicode_width::UnicodeWidthStr::width(&ls[y][..ls[y].find('█').unwrap()]) as u16;
        assert!(ls[y].contains("█ █"), "{}", ls[y]);
        assert_eq!(b[(x, y as u16)].fg, theme::GREEN);
        assert_eq!(b[(x + 2, y as u16)].fg, theme::RED);
    }

    #[test]
    fn detail_strip_keeps_the_newest_runs_when_narrow() {
        let strip: Vec<Option<Verdict>> = (0..30)
            .map(|i| Some(if i < 29 { Verdict::Pass } else { Verdict::Fail }))
            .collect();
        let spans = crate::tui::view::inspector::strip_spans(&strip, 20);
        let w: usize = spans
            .iter()
            .map(|s| unicode_width::UnicodeWidthStr::width(s.content.as_ref()))
            .sum();
        assert!(w <= 20, "fits: {w}");
        assert_eq!(
            spans.last().unwrap().style.fg,
            Some(theme::RED),
            "the newest run stays"
        );
    }

    #[test]
    fn detail_lists_linked_question_and_open_step_red() {
        let b = esc_screen(&escalated_inputs());
        let ls = lines(&b);
        assert!(
            ls[row_of(&ls, "pass #2")].contains("sous acme on server/disk"),
            "{}",
            ls.join("\n")
        );
        assert_eq!(fg_at(&b, "asks you: #2", "asks you"), Some(theme::RED));
        assert_eq!(fg_at(&b, "→ sous acme", "→ sous"), Some(theme::DIM));
    }

    #[test]
    fn tight_table_drops_columns_but_keeps_the_reaction() {
        // Found in the lab: at 120 columns the table cut STREAK · REACTION, where the stage is.
        let m = build_model(&escalated_inputs(), true, None);
        let mut a = insp_app(&m);
        a.sel_insp_row = 0;
        let ls = lines(&render(&a, &m, 120, 40));
        let row = &ls[row_of(&ls, "✕ FAIL")];
        assert!(row.contains("2 · sous asks"), "{}", ls.join("\n"));
    }

    #[test]
    fn brigade_sous_shows_check_counts_and_scheduled_mark() {
        let mut i = insp_inputs();
        i.agents[3].title = Some(crate::inspector::brief::title(&i.insp.defs["acme"][1]));
        i.agents[3].job = Some("daily-checkup".into());
        let m = build_model(&i, true, None);
        let t = text(&render(&super::app(Tab::Brigade, View::Table), &m, 160, 30));
        assert!(t.contains("checks ✕ 2"), "{t}");
        assert!(t.contains("scheduled checkup"), "{t}");
        assert!(!t.contains("checks arrive"), "{t}");
    }
}

/// The canvas `seo` list (7 of 12 done) under cook 7's task `T-7`.
pub fn sample_list(all_done: bool) -> crate::ledger::SubtaskList {
    let mut items = crate::subtasks::tests::canvas_sample();
    for it in &mut items {
        if it.parent == "HRB-705" {
            it.parent = "T-7".into();
        }
        if all_done {
            it.state = crate::subtasks::SubState::Done;
        }
        if it.id == "HRB-706" {
            it.spent_min = Some(190);
            it.closed = Some("2026-11-18".into());
        }
    }
    crate::ledger::SubtaskList {
        source: "youtrack".into(),
        ok_at: Some("2026-11-21T10:58:00+00:00".parse().unwrap()),
        tried_at: "2026-11-21T10:58:00+00:00".parse().unwrap(),
        error: None,
        items,
    }
}

pub fn subtask_model(list: crate::ledger::SubtaskList) -> Model {
    let mut i = inputs();
    i.subtasks.insert(("acme".into(), "T-7".into()), list);
    build_model(&i, true, None)
}

mod subtasks_column {
    use super::*;

    fn cook_line(b: &Buffer) -> String {
        lines(b)
            .into_iter()
            .find(|l| l.contains("cook7") && l.contains("task num"))
            .unwrap()
    }

    #[test]
    fn brigade_shows_subtask_progress() {
        let m = subtask_model(sample_list(false));
        let b = render(&app(Tab::Brigade, View::Table), &m, 160, 40);
        assert!(text(&b).contains("PROGRESS"), "{}", text(&b));
        let l = cook_line(&b);
        assert!(
            l.contains("7/12") && l.contains('▰') && l.contains('▱'),
            "{l}"
        );
        let m = subtask_model(sample_list(true));
        let b = render(&app(Tab::Brigade, View::Table), &m, 160, 40);
        assert_eq!(
            fg_at(&b, "task num", "▰"),
            Some(theme::GREEN),
            "all done: green"
        );
        assert!(cook_line(&b).contains("12/12"));
    }

    #[test]
    fn no_subtask_column_without_lists() {
        let b = render(&app(Tab::Brigade, View::Table), &model(), 160, 40);
        assert!(!text(&b).contains("PROGRESS"));
    }

    #[test]
    fn a_cook_line_in_the_tenant_card_shows_its_subtasks() {
        let m = subtask_model(sample_list(false));
        for style in [
            crate::tui::app::Style::A,
            crate::tui::app::Style::B,
            crate::tui::app::Style::C,
        ] {
            let t = text(&render(&cards(style), &m, 120, 40));
            assert!(
                t.lines()
                    .any(|l| l.contains("├ ● cook7 T-7 ▰▰▰▰▱▱ 7/12 $27.65")),
                "{style:?}: {t}"
            );
        }
        let b = render(
            &cards(crate::tui::app::Style::C),
            &subtask_model(sample_list(true)),
            120,
            40,
        );
        assert_eq!(
            fg_at(&b, "cook7 T-7", "▰"),
            Some(theme::GREEN),
            "all done: green"
        );
        let t = text(&render(
            &cards(crate::tui::app::Style::C),
            &model(),
            120,
            40,
        ));
        assert!(
            t.lines().any(|l| l.contains("├ ● cook7 T-7 $27.65")),
            "no list, no bar: {t}"
        );
    }

    #[test]
    fn a_cook_card_shows_its_subtasks_in_one_level_mode() {
        let m = subtask_model(sample_list(false));
        let mut a = cards(crate::tui::app::Style::C);
        a.toggles.levels = crate::tui::app::Levels::One;
        a.drill = vec![crate::tui::model::NodeKey::Agent(5)];
        a.sync(&m);
        let b = render(&a, &m, 120, 40);
        assert!(text(&b).contains("subtasks ▰▰▰▰▱▱ 7/12"), "{}", text(&b));
        assert_eq!(fg_at(&b, "subtasks ▰", "subtasks"), Some(theme::DIM));
        assert_eq!(fg_at(&b, "subtasks ▰", "▱"), Some(theme::GUIDE));
    }

    #[test]
    fn narrow_table_keeps_only_the_count() {
        let m = subtask_model(sample_list(false));
        let b = render(&app(Tab::Brigade, View::Table), &m, 99, 40);
        let l = cook_line(&b);
        assert!(
            l.contains("7/12") && !l.contains("▱ 7/12"),
            "no subtask bar: {l}"
        );
    }
}

mod subtasks_panel {
    use super::*;
    use crate::tui::app::{Act, SideTab, ThreadSize, on_key, on_mouse};
    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };

    /// Cook 7 with the canvas list; `asking`: its question is on the pass.
    fn sub_model(list: crate::ledger::SubtaskList, asking: bool) -> Model {
        let mut i = inputs();
        if !asking {
            i.human.clear();
        }
        i.subtasks.insert(("acme".into(), "T-7".into()), list);
        build_model(&i, true, None)
    }

    fn sub_app(m: &Model) -> App {
        let mut a = thread_app(ThreadSize::Half);
        a.sync(m);
        a
    }

    fn mouse(kind: MouseEventKind, (x, y): (u16, u16)) -> MouseEvent {
        MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    #[test]
    fn tasks_tab_lists_subtasks_beside_the_thread() {
        let m = sub_model(sample_list(false), false);
        let b = render(&sub_app(&m), &m, 160, 40);
        let t = text(&b);
        for want in [
            "tasks 7/12",
            "[~]",
            "HRB-710",
            "HRB-711 ›",
            "youtrack",
            "7 of 12 closed",
        ] {
            assert!(t.contains(want), "{want}:\n{t}");
        }
        assert_eq!(fg_at(&b, "HRB-706", "[x]"), Some(theme::GREEN));
        assert_eq!(fg_at(&b, "HRB-737", "[!]"), Some(theme::RED));
    }

    #[test]
    fn waiting_cook_opens_on_question_and_s_switches() {
        let m = sub_model(sample_list(false), true);
        let mut a = sub_app(&m);
        assert!(text(&render(&a, &m, 160, 40)).contains("waiting for you"));
        on_key(&mut a, &m, key('s'));
        let t = text(&render(&a, &m, 160, 40));
        assert!(
            t.contains("HRB-710") && !t.contains("waiting for you"),
            "{t}"
        );
        on_key(&mut a, &m, key('s'));
        assert!(text(&render(&a, &m, 160, 40)).contains("waiting for you"));
    }

    #[test]
    fn red_cook_without_pass_question_gets_tasks() {
        let mut i = inputs();
        i.human.clear();
        i.statuses
            .insert("p7".into(), crate::herdr::AgentStatus::Blocked);
        i.subtasks
            .insert(("acme".into(), "T-7".into()), sample_list(false));
        let m = build_model(&i, true, None);
        let t = text(&render(&sub_app(&m), &m, 160, 40));
        assert!(
            t.contains("HRB-710") && !t.contains("waiting for you"),
            "{t}"
        );
    }

    #[test]
    fn error_only_list_shows_the_error() {
        let mut l = sample_list(false);
        l.items.clear();
        l.ok_at = None;
        l.error = Some("exit 1: 401 Unauthorized".into());
        let m = sub_model(l, false);
        let b = render(&sub_app(&m), &m, 160, 40);
        let t = text(&b);
        assert!(
            t.contains("failed") && t.contains("401 Unauthorized"),
            "{t}"
        );
        assert_eq!(fg_at(&b, "401 Unauthorized", "failed"), Some(theme::AMBER));
        let mut empty = sample_list(false);
        empty.items.clear();
        let m = sub_model(empty, false);
        let t = text(&render(&sub_app(&m), &m, 160, 40));
        assert!(
            !t.contains("tasks 0/0") && !t.contains("closed"),
            "no list, no error: no panel\n{t}"
        );
    }

    #[test]
    fn tab_click_switches() {
        let m = sub_model(sample_list(false), true);
        let mut a = sub_app(&m);
        let (b, h) = render_hits(&a, &m, 160, 40);
        let at = spot(&b, "tasks 7/12", "tasks 7/12");
        assert_eq!(h.at(at.0, at.1), Some(&Target::SideTab(SideTab::Tasks)));
        on_mouse(
            &mut a,
            &m,
            &h,
            mouse(MouseEventKind::Down(MouseButton::Left), at),
            std::time::Instant::now(),
        );
        assert_eq!(a.side, Some(SideTab::Tasks));
    }

    #[test]
    fn wheel_over_list_scrolls_it_not_the_brigade() {
        let m = sub_model(sample_list(false), false);
        let mut a = sub_app(&m);
        // A short panel: the list overflows, so it can scroll.
        let (b, h) = render_hits(&a, &m, 160, 34);
        let sel = a.sel_brigade.clone();
        let at = spot(&b, "HRB-734", "HRB-734");
        on_mouse(
            &mut a,
            &m,
            &h,
            mouse(MouseEventKind::ScrollDown, at),
            std::time::Instant::now(),
        );
        assert_eq!((a.sub_scroll, &a.sel_brigade), (1, &sel));
        let row = spot(&b, "cook8", "cook8");
        on_mouse(
            &mut a,
            &m,
            &h,
            mouse(MouseEventKind::ScrollDown, row),
            std::time::Instant::now(),
        );
        assert_eq!(
            (a.sub_scroll, &a.sel_brigade),
            (1, &sel),
            "over the brigade the wheel leaves the selection and the list"
        );
    }

    #[test]
    fn wheel_scrolls_the_brigade_and_keeps_the_selection() {
        let mut i = inputs();
        for id in 20..60 {
            i.agents.push(agent(id, Role::Cook, Some("acme"), Some(5)));
        }
        let m = build_model(&i, true, None);
        for view in [View::Table, View::Cards] {
            let mut a = app(Tab::Brigade, view);
            if view == View::Cards {
                a.toggles.levels = Levels::One;
                a.drill = vec![NodeKey::Agent(5)];
            }
            a.sync(&m);
            let sel = a.sel_brigade.clone();
            let now = std::time::Instant::now();
            let roll = |a: &mut App, kind, n: usize| {
                for _ in 0..n {
                    let (_, h) = render_hits(a, &m, 160, 40);
                    on_mouse(a, &m, &h, mouse(kind, (5, 8)), now);
                }
                render(a, &m, 160, 40)
            };
            let start = text(&roll(&mut a, MouseEventKind::ScrollDown, 0));
            let down = text(&roll(&mut a, MouseEventKind::ScrollDown, 1));
            assert_ne!(start, down, "{view:?}: the rows moved\n{down}");
            let end = text(&roll(&mut a, MouseEventKind::ScrollDown, 60));
            assert_eq!(a.sel_brigade, sel, "{view:?}");
            let max = a.brigade_top.get();
            assert!(max > 0 && max == a.brigade_max.get(), "{view:?}\n{end}");
            roll(&mut a, MouseEventKind::ScrollUp, 1);
            assert!(a.brigade_top.get() < max, "{view:?}: up at once");
            // A key brings the selection back on screen.
            roll(&mut a, MouseEventKind::ScrollDown, 60);
            on_key(&mut a, &m, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            let (_, h) = render_hits(&a, &m, 160, 40);
            let want = Target::Row(a.sel_brigade.clone().unwrap());
            let shown = (0..40).any(|y| (0..160).any(|x| h.at(x, y) == Some(&want)));
            assert!(shown, "{view:?}: the selection is on screen again");
        }
    }

    #[test]
    fn row_click_opens_only_web_urls() {
        let mut l = sample_list(false);
        l.items.iter_mut().find(|i| i.id == "HRB-710").unwrap().url = Some("https://yt.x/1".into());
        l.items.iter_mut().find(|i| i.id == "HRB-734").unwrap().url = Some("file:///c".into());
        let m = sub_model(l, false);
        let mut a = sub_app(&m);
        let (b, h) = render_hits(&a, &m, 160, 40);
        let click = |p| mouse(MouseEventKind::Down(MouseButton::Left), p);
        let now = std::time::Instant::now();
        let act = on_mouse(&mut a, &m, &h, click(spot(&b, "HRB-710", "HRB-710")), now);
        assert_eq!(act, Some(Act::OpenUrl("https://yt.x/1".into())));
        let act = on_mouse(
            &mut a,
            &m,
            &h,
            click(spot(&b, "HRB-734", "HRB-734")),
            now + std::time::Duration::from_secs(1),
        );
        assert_eq!(act, None);
    }

    #[test]
    fn tasks_tab_survives_a_model_refresh() {
        let m = sub_model(sample_list(false), true);
        let mut a = sub_app(&m);
        a.side = Some(SideTab::Tasks);
        a.sub_scroll = 2;
        a.sync(&sub_model(sample_list(false), true));
        assert_eq!((a.side, a.sub_scroll), (Some(SideTab::Tasks), 2));
        on_key(&mut a, &m, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(
            (a.side, a.sub_scroll),
            (None, 0),
            "another agent: both reset"
        );
    }

    #[test]
    fn panel_widths() {
        let m = sub_model(sample_list(false), false);
        let a = sub_app(&m);
        for w in [99, 109] {
            let t = text(&render(&a, &m, w, 40));
            assert!(!t.contains("7 of 12 closed"), "{w}: no panel\n{t}");
        }
        let t = text(&render(&a, &m, 120, 40));
        assert!(t.contains("7 of 12 closed") && !t.contains("11-18"), "{t}");
        let t = text(&render(&a, &m, 140, 40));
        assert!(t.contains("11-18") && t.contains("3h 10m"), "{t}");
    }
}

mod subtasks_tails {
    use super::*;
    use crate::tui::app::{ThreadSize, on_mouse};
    use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};

    fn wheel(kind: MouseEventKind, (x, y): (u16, u16)) -> MouseEvent {
        MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn wheel_past_the_end_comes_back_at_once() {
        let mut i = inputs();
        i.human.clear();
        i.subtasks
            .insert(("acme".into(), "T-7".into()), sample_list(false));
        let m = build_model(&i, true, None);
        let mut a = thread_app(ThreadSize::Half);
        a.sync(&m);
        // A short panel: the list does not fit, so it can scroll a little.
        let (b, h) = render_hits(&a, &m, 160, 34);
        let at = spot(&b, "HRB-734", "HRB-734");
        for _ in 0..50 {
            on_mouse(
                &mut a,
                &m,
                &h,
                wheel(MouseEventKind::ScrollDown, at),
                std::time::Instant::now(),
            );
        }
        let max = a.sub_scroll;
        assert!(max > 0 && max < 13, "clamped to the list: {max}");
        on_mouse(
            &mut a,
            &m,
            &h,
            wheel(MouseEventKind::ScrollUp, at),
            std::time::Instant::now(),
        );
        assert_eq!(a.sub_scroll, max - 1, "one notch up moves at once");
    }

    #[test]
    fn task_id_with_spaces_still_finds_its_list() {
        let mut i = inputs();
        i.human.clear();
        i.agents.iter_mut().find(|a| a.id == 7).unwrap().task_id = Some(" T-7 ".into());
        i.subtasks
            .insert(("acme".into(), "T-7".into()), sample_list(false));
        let m = build_model(&i, true, None);
        let b = render(&app(Tab::Brigade, View::Table), &m, 160, 40);
        assert!(text(&b).contains("7/12"), "{}", text(&b));
    }
}

// ----- tenant groups (canvas `Main`, prop `groups`) -----

/// `model()` with acme in group `work` and nova in `home` (or the names given).
fn grouped_model(work: &str, home: &str) -> Model {
    let mut i = inputs();
    i.tenants[0].group = Some(work.into());
    i.tenants[1].group = Some(home.into());
    build_model(&i, true, None)
}

fn grouped_app(view: View, m: &Model, hidden: &[&str]) -> App {
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        view,
        ..Default::default()
    });
    a.toggles.hidden_groups = hidden.iter().map(|s| s.to_string()).collect();
    a.sync(m);
    a
}

#[test]
fn group_segments_on_the_brigade_tab() {
    let m = grouped_model("work", "home");
    for view in [View::Table, View::Cards] {
        let (b, h) = render_hits(&grouped_app(view, &m, &[]), &m, 240, 30);
        assert!(
            lines(&b)[1].contains("│ work │ home │"),
            "{view:?}: {}",
            lines(&b)[1]
        );
        assert_eq!(
            hit_at(&b, &h, "kitchen", "work │"),
            Some(Target::Group("work".into()))
        );
    }
    let b = render(&grouped_app(View::Table, &m, &["work"]), &m, 240, 30);
    let (x, y) = spot(&b, "kitchen", "work │");
    assert_eq!(
        (b[(x, y)].fg, b[(x, y)].bg),
        (theme::TEXT, theme::BAR_BG),
        "an off group is not lit"
    );
    let (x, y) = spot(&b, "kitchen", "home │");
    assert_eq!(
        (b[(x, y)].fg, b[(x, y)].bg),
        (theme::SOUS, theme::BORDER),
        "an on one is"
    );
    for tab in [Tab::Pass, Tab::Inspector] {
        let mut a = grouped_app(View::Table, &m, &[]);
        a.toggles.tab = tab;
        let b = render(&a, &m, 240, 30);
        assert!(
            !lines(&b)[1].contains("│ work │"),
            "{tab:?}: {}",
            lines(&b)[1]
        );
    }
}

#[test]
fn short_group_labels_cut_at_three_chars() {
    let m = grouped_model("дом-работа", "home");
    let wide = render(&grouped_app(View::Table, &m, &[]), &m, 240, 30);
    assert!(
        lines(&wide)[1].contains("│ дом-работа │"),
        "{}",
        lines(&wide)[1]
    );
    // Every width draws (no panic on a Cyrillic cut); some width takes the short labels.
    let rows: Vec<String> = (60..240)
        .map(|w| lines(&render(&grouped_app(View::Table, &m, &[]), &m, w, 30))[1].clone())
        .collect();
    assert!(
        rows.iter().any(|l| l.contains("│ дом │ hom │")),
        "no short labels at any width"
    );
}

#[test]
fn hidden_cards_are_gone() {
    let m = grouped_model("work", "home");
    let (b, h) = render_hits(&grouped_app(View::Cards, &m, &["work"]), &m, 160, 40);
    assert!(!text(&b).contains("ACM"), "{}", text(&b));
    for id in [5, 7, 8, 9] {
        let row = Target::Row(crate::tui::model::NodeKey::Agent(id));
        assert!(
            (0..b.area.height).all(|y| (0..b.area.width).all(|x| h.at(x, y) != Some(&row))),
            "agent {id} clickable"
        );
    }
    assert!(
        text(&b).contains("NOV"),
        "the other tenant's card stays: {}",
        text(&b)
    );
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    for code in [KeyCode::Down, KeyCode::Right] {
        let mut a = grouped_app(View::Cards, &m, &["work"]);
        a.sel_brigade = Some(crate::tui::model::NodeKey::Root);
        render(&a, &m, 160, 40);
        crate::tui::app::on_key(&mut a, &m, KeyEvent::from(code));
        assert_eq!(
            a.sel_brigade,
            Some(crate::tui::model::NodeKey::Tenant("nova".into())),
            "{code:?} from the chef"
        );
    }
}

#[test]
fn a_hidden_tenants_question_stays_on_the_pass() {
    let m = grouped_model("work", "home");
    let b = render(&grouped_app(View::Table, &m, &["work"]), &m, 160, 30);
    assert!(
        text(&b).contains("Block the three IPs"),
        "beside the table: {}",
        text(&b)
    );
    let mut a = grouped_app(View::Table, &m, &["work"]);
    a.toggles.tab = Tab::Pass;
    a.sync(&m);
    let b = render(&a, &m, 160, 30);
    assert!(
        text(&b).contains("Block the three IPs"),
        "on the pass tab: {}",
        text(&b)
    );
    let k =
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Char('o'));
    assert_eq!(
        crate::tui::app::on_key(&mut a, &m, k),
        Some(crate::tui::app::Act::Open(1))
    );
}

#[test]
fn footer_names_the_group_keys() {
    let m = grouped_model("work", "home");
    let b = render(&grouped_app(View::Table, &m, &[]), &m, 240, 30);
    assert!(text(&b).contains("g1-9 groups"), "{}", text(&b));
    let b = render(&app(Tab::Brigade, View::Table), &model(), 240, 30);
    assert!(!text(&b).contains("g1-9"), "no groups, no hint");
}

/// Names that lead with the task number, one progress column and the steps panel (spec
/// 2026-12-10-kitchen-names-and-steps, canvas `Main`, `Subtasks`).
mod names_and_steps {
    use super::*;
    use crate::ledger::{Step, StepList};
    use crate::tui::app::ThreadSize;

    fn step(
        idx: u32,
        title: &str,
        required: bool,
        own: bool,
        state: &str,
        why: Option<&str>,
    ) -> Step {
        Step {
            idx,
            title: title.into(),
            required,
            own,
            state: state.into(),
            why: why.map(String::from),
            split: false,
            group: None,
        }
    }

    /// 4 done and 1 skipped of 7 (canvas `Subtasks` `amazon`).
    pub fn steps7() -> StepList {
        StepList {
            template: Some("listing".into()),
            why: Some("no code change: Seller Central only".into()),
            items: vec![
                step(1, "repro", false, true, "done", None),
                step(2, "find the cause", false, false, "done", None),
                step(3, "fix", false, false, "done", None),
                step(4, "deploy", true, false, "done", None),
                step(
                    5,
                    "Sentry and alerts",
                    true,
                    false,
                    "skipped",
                    Some("no deploy: config only"),
                ),
                step(6, "log hours", true, false, "in progress", None),
                step(7, "close task", true, false, "open", None),
            ],
        }
    }

    /// Cook 7 named `ACME-2786 brute-force-logs`, working, with `steps7` on T-7; no question.
    fn named() -> Inputs {
        let mut i = inputs();
        i.human.clear();
        i.agents.iter_mut().find(|a| a.id == 7).unwrap().name = "ACME-2786 brute-force-logs".into();
        i.statuses
            .insert("p7".into(), crate::herdr::AgentStatus::Working);
        i.steps.insert(7, steps7());
        i
    }

    #[test]
    fn cook_name_ref_in_state_color() {
        let m = build_model(&named(), true, None);
        let b = render(&app(Tab::Brigade, View::Table), &m, 200, 30);
        assert_eq!(
            fg_at(&b, "brute-force-logs", "ACME-2786"),
            Some(theme::WORKING)
        );
        assert_eq!(
            fg_at(&b, "brute-force-logs", "brute-force-logs"),
            Some(theme::TEXT)
        );
        let mut i = named();
        i.statuses
            .insert("p7".into(), crate::herdr::AgentStatus::Done);
        let m = build_model(&i, true, None);
        let b = render(&app(Tab::Brigade, View::Table), &m, 200, 30);
        assert_eq!(fg_at(&b, "brute-force-logs", "ACME-2786"), Some(theme::DIM));
    }

    /// The board's Herdr state rolls up kitchen's agents only; another pane (the board's own,
    /// a stray shell) never counts.
    #[test]
    fn rollup_counts_kitchen_panes_only() {
        use crate::herdr::AgentStatus::*;
        let mut i = named();
        i.statuses.insert("p-board".into(), Blocked);
        let r = build_model(&i, true, None).rollup;
        assert_eq!((r.state(), r.text().as_str()), (Working, "1 working"));
        i.statuses.insert("p7".into(), Done);
        let r = build_model(&i, true, None).rollup;
        assert_eq!((r.state(), r.text().as_str()), (Done, "1 done"));
        i.statuses.insert("p7".into(), Idle);
        assert_eq!(build_model(&i, true, None).rollup.state(), Idle);
    }

    #[test]
    fn progress_from_steps() {
        let m = build_model(&named(), true, None);
        let b = render(&app(Tab::Brigade, View::Table), &m, 200, 30);
        let l = lines(&b)
            .into_iter()
            .find(|l| l.contains("brute-force-logs"))
            .unwrap();
        assert!(l.contains("5/7") && l.contains("·1 skip"), "{l}");
        assert_eq!(
            fg_at(&b, "brute-force-logs", "·1 skip"),
            Some(theme::WORKING)
        );
    }

    #[test]
    fn tracker_list_wins_over_steps() {
        let mut i = named();
        i.subtasks
            .insert(("acme".into(), "T-7".into()), sample_list(false));
        let m = build_model(&i, true, None);
        let l = lines(&render(&app(Tab::Brigade, View::Table), &m, 200, 30))
            .into_iter()
            .find(|l| l.contains("brute-force-logs"))
            .unwrap();
        assert!(l.contains("7/12") && !l.contains("5/7"), "{l}");
    }

    #[test]
    fn no_task_column() {
        let m = build_model(&named(), true, None);
        let b = render(&app(Tab::Brigade, View::Table), &m, 200, 30);
        let head = lines(&b)
            .into_iter()
            .find(|l| l.contains("AGENT · TITLE"))
            .unwrap();
        assert!(
            head.contains("PROGRESS") && !head.contains("TASK"),
            "{head}"
        );
    }

    /// The name leads with the task number: the thread bar does not repeat the task id
    /// (lab 2026-12-10: `cook L-3 board-check  L-3 · third probe`).
    #[test]
    fn thread_bar_does_not_repeat_the_number() {
        let m = build_model(&named(), true, None);
        let mut a = app(Tab::Brigade, View::Table);
        a.toggles.thread = ThreadSize::Half;
        a.sel_brigade = Some(crate::tui::model::NodeKey::Agent(7));
        a.sync(&m);
        let b = render(&a, &m, 180, 40);
        let bar = lines(&b)
            .into_iter()
            .find(|l| l.contains("THREAD"))
            .unwrap();
        assert!(
            bar.contains("ACME-2786 brute-force-logs  task number 7") && !bar.contains("T-7 ·"),
            "{bar}"
        );
        // An older name keeps the task id beside it.
        let m = model();
        a.sync(&m);
        let bar = lines(&render(&a, &m, 180, 40))
            .into_iter()
            .find(|l| l.contains("THREAD"))
            .unwrap();
        assert!(bar.contains("cook7  T-7 · task number 7"), "{bar}");
    }

    #[test]
    fn steps_panel() {
        let m = build_model(&named(), true, None);
        let mut a = app(Tab::Brigade, View::Table);
        a.toggles.thread = ThreadSize::Half;
        a.sel_brigade = Some(crate::tui::model::NodeKey::Agent(7));
        a.sync(&m);
        let b = render(&a, &m, 180, 40);
        let t = text(&b);
        for want in [
            "steps 5/7",
            "[x] 1 repro · own",
            "[-] 5 Sentry and alerts !",
            "why: no deploy: config only",
            "↻ listing",
            "Seller Central only",
        ] {
            assert!(t.contains(want), "{want}:\n{t}");
        }
        assert_eq!(fg_at(&b, "Sentry and alerts", "!"), Some(theme::RED));
    }

    /// A split step's own steps under `▾ <its title> 1 of 3`, with guides; a step still to be
    /// split reads `⇣ split` and the command (canvas `Subtasks` `bounty`, `listly`; 2026-12-16).
    #[test]
    fn steps_panel_split() {
        let grp = |mut s: Step| {
            s.group = Some("fix".into());
            s
        };
        let mut todo = step(5, "make the changes", false, false, "open", None);
        todo.split = true;
        let list = StepList {
            template: Some("bugfix".into()),
            why: None,
            items: vec![
                step(1, "red test", false, false, "done", None),
                grp(step(2, "guard a null shipment", false, true, "done", None)),
                grp(step(
                    3,
                    "retry the carrier call",
                    false,
                    true,
                    "in progress",
                    None,
                )),
                grp(step(4, "migrate stuck rows", false, true, "open", None)),
                todo,
            ],
        };
        let mut i = named();
        i.steps.insert(7, list);
        let m = build_model(&i, true, None);
        let mut a = app(Tab::Brigade, View::Table);
        a.toggles.thread = ThreadSize::Half;
        a.sel_brigade = Some(crate::tui::model::NodeKey::Agent(7));
        a.sync(&m);
        let b = render(&a, &m, 180, 40);
        let t = text(&b);
        for want in [
            "▾ fix 1 of 3",
            "[x] 2 ├ guard a null shipment",
            "[ ] 4 └ migrate stuck rows",
            "[ ] 5 make the changes ⇣ split",
            "kitchen steps split 5",
        ] {
            assert!(t.contains(want), "{want}:\n{t}");
        }
        assert!(
            !t.contains("guard a null shipment · own"),
            "a split's steps are the cook's by nature:\n{t}"
        );
        assert_eq!(fg_at(&b, "make the changes", "⇣"), Some(theme::AMBER));
    }
}

#[test]
fn old_tui_toml_task_maps_to_progress() {
    let t: crate::tui::app::Toggles = toml::from_str("[cols]\ntask = false\n").unwrap();
    assert!(!t.cols.shows(crate::tui::app::Col::Progress));
}

#[test]
fn the_box_shows_its_stash() {
    use crate::tui::app::Input;
    use crate::tui::editor::Editor;
    let mut a = thread_app(crate::tui::app::ThreadSize::Half);
    a.input = Input::Message {
        agent: 7,
        text: Editor::with_text(true, "long\nreply"),
    };
    let t = text(&render(&a, &model(), 200, 40));
    assert!(t.contains("ctrl+s stash"), "{t}");
    assert!(!t.contains("⇣"), "nothing stashed yet:\n{t}");
    a.stash_flip();
    let b = render(&a, &model(), 200, 40);
    let t = text(&b);
    assert!(t.contains("⇣ stashed · 2 lines"), "{t}");
    assert_eq!(fg_at(&b, "⇣ stashed", "⇣"), Some(theme::SOUS));
}

#[test]
fn answer_assign_and_triage_boxes_offer_an_image() {
    use crate::tui::app::Input;
    use crate::tui::editor::Editor;
    let mut a = app(Tab::Brigade, View::Table);
    a.input = Input::Assign {
        tenant: "acme".into(),
        text: Editor::with_text(false, "ACME-1"),
    };
    let t = text(&render(&a, &model(), 200, 40));
    assert!(t.contains("alt+v image"), "{t}");
    a.input = Input::Answer {
        qid: 1,
        text: Editor::with_text(false, "x"),
    };
    assert!(text(&render(&a, &model(), 200, 40)).contains("alt+v image"));
    a.input = Input::Triage {
        tenant: "t".into(),
        job: "j".into(),
        check: "c".into(),
        ok: true,
        text: Editor::new(true),
    };
    assert!(text(&render(&a, &model(), 200, 40)).contains("alt+v image"));
}

#[test]
#[ignore]
fn bench_thread_draw() {
    use crate::thread::Turn;
    use crate::tui::app::ThreadRow;
    let mut a = thread_app(crate::tui::app::ThreadSize::Full);
    let body = "Some **bold** text with `code` and a list:\n- one item that goes on and on and wraps around the line many times over\n- two\n\n| a | b |\n|---|---|\n| x | y |\n\n```\nfn main() {}\n```\n".repeat(4);
    let rows = &mut a.thread.as_mut().expect("a thread").rows;
    rows.clear();
    for k in 0..500 {
        let turn = if k % 3 == 0 { Turn::In } else { Turn::Out };
        rows.push(ThreadRow {
            who: (turn == Turn::In).then(|| "you".into()),
            turn,
            text: body.clone(),
            at: "12:31".into(),
            detail: None,
        });
    }
    let m = model();
    let t = std::time::Instant::now();
    for _ in 0..20 {
        render(&a, &m, 200, 60);
    }
    eprintln!("thread draw: {:?} per frame", t.elapsed() / 20);
}
