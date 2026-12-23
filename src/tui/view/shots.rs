//! The README's screenshots: the real board drawn on demo data (`TestBackend`), written as SVG.
//!
//! Regenerate after a UI change:
//! `cargo test --lib tui::view::shots -- --ignored`, which writes `docs/img/*.svg`.

use std::collections::HashMap;
use std::fmt::Write as _;

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

use super::tests::{agent, render, tenant};
use crate::herdr::AgentStatus;
use crate::inspector::envelope::{CheckResult, Verdict};
use crate::ledger::{
    Agent, CheckState, JobRow, Phase, Purpose, QKind, QStatus, Question, Role, RunRow, Step,
    StepList, TaskRow,
};
use crate::tui::app::{App, Tab, ThreadRow, ThreadSize, ThreadView, Toggles, View};
use crate::tui::model::{Inputs, Model, NodeKey, TenantView, build_model};
use crate::tui::theme;

const NOW: &str = "2026-12-21T11:40:00+00:00";

fn t(s: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(s)
        .unwrap()
        .with_timezone(&chrono::Utc)
}

/// A cook on a tracker task: `ref`, `short`, title, cost, context and model.
#[allow(clippy::too_many_arguments)]
fn cook(
    id: i64,
    tenant: &str,
    sous: i64,
    task: &str,
    short: &str,
    title: &str,
    cost: f64,
    ctx: i64,
    model: &str,
    effort: &str,
) -> Agent {
    let mut a = agent(id, Role::Cook, Some(tenant), Some(sous));
    let num = task.rsplit('-').next().unwrap_or(task);
    a.name = format!("{num} {short}");
    a.task_id = Some(task.into());
    a.title = Some(title.into());
    a.cost_usd = cost;
    a.tokens = Some((cost * 160_000.0) as i64);
    a.ctx_k = Some(ctx);
    a.model = Some(model.into());
    a.effort = Some(effort.into());
    a
}

fn task(tenant: &str, a: &Agent, status: &str) -> TaskRow {
    TaskRow {
        tenant: tenant.into(),
        task_id: a.task_id.clone().unwrap(),
        title: a.title.clone(),
        status: status.into(),
        agent_id: Some(a.id),
        retro: None,
        started_at: "2026-12-21T09:10:00+00:00".into(),
        ended_at: None,
        cost_usd: Some(a.cost_usd),
        tokens: a.tokens,
        ctx_peak_k: a.ctx_k,
        r#ref: None,
        short: None,
        accepted_at: None,
    }
}

fn steps(done: usize, titles: &[&str]) -> StepList {
    StepList {
        template: Some("bugfix".into()),
        why: None,
        items: titles
            .iter()
            .enumerate()
            .map(|(i, s)| Step {
                idx: i as u32 + 1,
                title: (*s).into(),
                required: true,
                own: false,
                state: if i < done {
                    "done"
                } else if i == done {
                    "in progress"
                } else {
                    "open"
                }
                .into(),
                why: None,
                split: false,
                group: None,
            })
            .collect(),
    }
}

fn demo_tenant(id: &str, title: &str, cooks: u32, max: u32, spent: f64, budget: f64) -> TenantView {
    TenantView {
        title: Some(title.into()),
        active_cooks: cooks,
        max_cooks: max,
        spent_today: Some(spent),
        tokens_today: Some((spent * 160_000.0) as i64),
        budget_usd: budget,
        ..tenant(id)
    }
}

fn ask(id: i64, tenant: &str, agent_id: i64, text: &str, options: &[&str]) -> Question {
    Question {
        id,
        tenant: tenant.into(),
        agent_id,
        owner: "human".into(),
        kind: QKind::Dialog,
        text: text.into(),
        options: options.iter().map(|s| (*s).into()).collect(),
        type_option: Some(options.len() as u8 + 1),
        raw: None,
        status: QStatus::Open,
        answer: None,
        asked_at: "2026-12-21T11:31:00+00:00".into(),
        snooze_until: None,
        notified_at: None,
        decision_delivered_at: None,
        multi: false,
    }
}

/// Three tenants at work: acme (a cook waits on the pass, one working with a commis, one done
/// and not yet accepted), nova (two cooks), market (one cook).
fn demo_inputs() -> Inputs {
    let mut chef = agent(1, Role::Chef, None, None);
    chef.cost_usd = 2.40;
    chef.state = "idle".into();
    let mut sous_a = agent(10, Role::Sous, Some("acme"), None);
    sous_a.cost_usd = 3.85;
    sous_a.ctx_k = Some(64);
    let mut sous_n = agent(20, Role::Sous, Some("nova"), None);
    sous_n.cost_usd = 1.90;
    sous_n.ctx_k = Some(41);
    let mut sous_m = agent(30, Role::Sous, Some("market"), None);
    sous_m.cost_usd = 1.15;
    sous_m.ctx_k = Some(22);

    let c11 = cook(
        11,
        "acme",
        10,
        "ACME-1204",
        "login-rate-limit",
        "Rate-limit the login form",
        6.20,
        118,
        "claude-opus-5-5",
        "xhigh",
    );
    let c12 = cook(
        12,
        "acme",
        10,
        "ACME-1198",
        "checkout-tax",
        "Tax rounding at checkout",
        3.75,
        74,
        "claude-opus-5-5",
        "medium",
    );
    let c13 = cook(
        13,
        "acme",
        10,
        "ACME-1187",
        "sitemap",
        "Sitemap misses product pages",
        1.95,
        38,
        "claude-sonnet-5-5",
        "medium",
    );
    let c21 = cook(
        21,
        "nova",
        20,
        "NOV-88",
        "payout-report",
        "Monthly payout report",
        8.40,
        156,
        "claude-opus-5-5",
        "high",
    );
    let c22 = cook(
        22,
        "nova",
        20,
        "NOV-91",
        "webhook-retry",
        "Retry failed partner webhooks",
        2.10,
        52,
        "claude-sonnet-5-5",
        "medium",
    );
    let c31 = cook(
        31,
        "market",
        30,
        "MRK-412",
        "search-facets",
        "Facets in product search",
        4.60,
        96,
        "claude-opus-5-5",
        "medium",
    );
    let mut commis = agent(14, Role::Commis, Some("acme"), Some(11));
    commis.name = "Explore".into();
    commis.tokens = Some(310_000);
    commis.model = Some("claude-haiku-5-5".into());
    commis.effort = Some("low".into());

    let statuses: HashMap<String, AgentStatus> = [
        ("p1", AgentStatus::Idle),
        ("p10", AgentStatus::Idle),
        ("p20", AgentStatus::Working),
        ("p30", AgentStatus::Idle),
        ("p11", AgentStatus::Working),
        ("p12", AgentStatus::Blocked),
        ("p13", AgentStatus::Idle),
        ("p21", AgentStatus::Working),
        ("p22", AgentStatus::Working),
        ("p31", AgentStatus::Working),
        ("p14", AgentStatus::Working),
    ]
    .into_iter()
    .map(|(p, s)| (p.to_string(), s))
    .collect();

    let mut st = HashMap::new();
    st.insert(
        11,
        steps(
            2,
            &[
                "reproduce",
                "fix",
                "test",
                "review the diff",
                "deploy to stage",
            ],
        ),
    );
    st.insert(
        12,
        steps(1, &["reproduce", "fix", "test", "deploy to stage"]),
    );
    st.insert(
        21,
        steps(
            3,
            &[
                "gather the data",
                "draft the report",
                "check the totals",
                "send for review",
            ],
        ),
    );
    st.insert(22, steps(0, &["reproduce", "fix", "test"]));
    st.insert(
        31,
        steps(
            1,
            &["design the facets", "build", "test", "deploy to stage"],
        ),
    );

    let tasks = vec![
        task("acme", &c11, "in progress"),
        task("acme", &c12, "in progress"),
        task("acme", &c13, "done"),
        task("nova", &c21, "in progress"),
        task("nova", &c22, "in progress"),
        task("market", &c31, "in progress"),
    ];

    let mut acme = demo_tenant("acme", "Acme Store", 3, 4, 15.75, 50.0);
    acme.group = Some("clients".into());
    let mut nova = demo_tenant("nova", "Nova Pay", 2, 2, 12.40, 50.0);
    nova.priority = 2;
    let mut market = demo_tenant("market", "Marketplace", 1, 2, 5.75, 50.0);
    market.priority = 3;

    Inputs {
        agents: vec![chef, sous_a, sous_n, sous_m, c11, c12, c13, c21, c22, c31],
        commis: vec![commis],
        tasks,
        human: vec![
            ask(
                1,
                "acme",
                12,
                "Round tax per line or per order?\nThe cart shows 0.01 off on orders with 3+ items: line rounding sums to more than the order total.",
                &[
                    "Per order (matches the invoice)",
                    "Per line (matches the cart today)",
                ],
            ),
            ask(
                2,
                "nova",
                21,
                "Send the payout report to finance now?",
                &["Send", "Wait for the totals check"],
            ),
        ],
        tenants: vec![acme, nova, market],
        statuses,
        steps: st,
        home: Some("kitchen".into()),
        now: NOW.parse().unwrap(),
        ..Default::default()
    }
}

fn job_row(tenant: &str, id: &str, kind: &str, schedule: &str, last: Verdict) -> JobRow {
    JobRow {
        tenant: tenant.into(),
        id: id.into(),
        kind: kind.into(),
        schedule: schedule.into(),
        paused: false,
        run_requested: false,
        next_due: Some(t("2026-12-21T11:45:00Z")),
        last_run_at: Some(t("2026-12-21T11:30:00Z")),
        last_verdict: Some(last),
        verify_requested: false,
    }
}

fn run(id: i64, tenant: &str, job: &str, v: Verdict, at: &str) -> RunRow {
    RunRow {
        id,
        tenant: tenant.into(),
        job: job.into(),
        purpose: Purpose::Script,
        phase: Phase::Done,
        started_at: t(at),
        ended_at: Some(t(at)),
        script_verdict: Some(v),
        verdict: Some(v),
        reason: None,
        path: Some(format!("/r/.kitchen/runs/{job}/{id}")),
        agent_id: None,
        check: None,
        verify: false,
    }
}

fn res(check: &str, v: Verdict, msg: &str) -> CheckResult {
    CheckResult {
        check: check.into(),
        verdict: v,
        message: msg.into(),
        accepted: false,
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
id = "shop-health"
command = ["c"]
skill = "shop-health"
schedule = "0 9 * * *"
"#;

/// `demo_inputs` plus acme's checks: `server` (disk FAIL twice, escalated; load PASS) and
/// `shop-health` (a WARN on slow checkout, the rest PASS).
fn insp_inputs() -> Inputs {
    let mut i = demo_inputs();
    i.insp.defs.insert(
        "acme".into(),
        crate::inspector::config::parse_jobs(ACME_JOBS).unwrap(),
    );
    i.insp.jobs = vec![
        job_row("acme", "server", "check", "every 15m", Verdict::Fail),
        job_row("acme", "shop-health", "checkup", "0 9 * * *", Verdict::Warn),
    ];
    let mut server = Vec::new();
    for (n, v, at) in [
        (40, Verdict::Fail, "2026-12-21T11:30:00Z"),
        (39, Verdict::Fail, "2026-12-21T11:15:00Z"),
        (38, Verdict::Pass, "2026-12-21T11:00:00Z"),
        (37, Verdict::Pass, "2026-12-21T10:45:00Z"),
        (36, Verdict::Pass, "2026-12-21T10:30:00Z"),
    ] {
        server.push(run(n, "acme", "server", v, at));
    }
    i.insp.runs.insert(("acme".into(), "server".into()), server);
    i.insp.runs.insert(
        ("acme".into(), "shop-health".into()),
        vec![run(
            50,
            "acme",
            "shop-health",
            Verdict::Warn,
            "2026-12-21T09:00:00Z",
        )],
    );
    i.insp.results.insert(
        40,
        vec![
            (
                res("disk", Verdict::Fail, "/var 93% used (limit 90%)"),
                2,
                Some("escalate".into()),
            ),
            (res("load", Verdict::Pass, ""), 0, None),
            (res("certs", Verdict::Pass, ""), 0, None),
        ],
    );
    i.insp.results.insert(
        50,
        vec![
            (
                res("checkout", Verdict::Warn, "p95 2.4s (warn at 2s)"),
                1,
                None,
            ),
            (res("orders", Verdict::Pass, ""), 0, None),
            (res("emails", Verdict::Pass, ""), 0, None),
        ],
    );
    i.insp.states = vec![
        state("acme", "server", "disk", Verdict::Fail, 2),
        state("acme", "server", "load", Verdict::Pass, 0),
        state("acme", "server", "certs", Verdict::Pass, 0),
        state("acme", "shop-health", "checkout", Verdict::Warn, 1),
        state("acme", "shop-health", "orders", Verdict::Pass, 0),
        state("acme", "shop-health", "emails", Verdict::Pass, 0),
    ];
    i
}

fn thread() -> ThreadView {
    use crate::thread::Turn;
    let row = |who: Option<&str>, turn, text: &str, at: &str| ThreadRow {
        who: who.map(String::from),
        turn,
        text: text.into(),
        at: at.into(),
        detail: None,
    };
    ThreadView {
        agent: 11,
        found: true,
        plain: None,
        rows: vec![
            row(
                Some("sous acme"),
                Turn::In,
                "Brief: ACME-1204. Bots try passwords on /user/login, ~40 req/s from rotating IPs. Rate-limit it without locking out real users.",
                "10:02",
            ),
            row(
                None,
                Turn::Out,
                "Reproduced on stage: 300 attempts in 8 s, no limit. The form posts straight to the auth controller.",
                "10:09",
            ),
            row(
                None,
                Turn::Tool,
                "Bash · rg -n 'login' src/Controller",
                "10:10",
            ),
            row(
                None,
                Turn::Tool,
                "Edit · src/Security/LoginThrottle.php",
                "10:24",
            ),
            row(
                Some("you"),
                Turn::In,
                "keep the limit per account too, not only per IP",
                "10:31",
            ),
            row(
                None,
                Turn::Out,
                "Done: 5 tries per account per 15 min, 20 per IP per minute. Tests pass. Moving to review the diff.",
                "11:38",
            ),
        ],
    }
}

fn brigade_app(m: &Model) -> App {
    let mut a = App::new(Toggles {
        tab: Tab::Brigade,
        view: View::Table,
        thread: ThreadSize::Half,
        ..Default::default()
    });
    a.sel_brigade = Some(NodeKey::Agent(11));
    a.sync(m);
    a.thread = Some(thread());
    a
}

fn pass_app(m: &Model) -> App {
    let mut a = App::new(Toggles {
        tab: Tab::Pass,
        ..Default::default()
    });
    a.sync(m);
    a
}

fn insp_app(m: &Model) -> App {
    let mut a = App::new(Toggles {
        tab: Tab::Inspector,
        ..Default::default()
    });
    a.sync(m);
    a
}

/// An xterm-like palette for the few named colors the board uses.
fn hex(c: Color, default: &str) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Reset => default.into(),
        Color::Black => "#000000".into(),
        Color::Red => "#cd3131".into(),
        Color::Green => "#0dbc79".into(),
        Color::Yellow => "#e5e510".into(),
        Color::Blue => "#2472c8".into(),
        Color::Magenta => "#bc3fbc".into(),
        Color::Cyan => "#11a8cd".into(),
        Color::Gray => "#cccccc".into(),
        Color::DarkGray => "#666666".into(),
        Color::LightRed => "#f14c4c".into(),
        Color::LightGreen => "#23d18b".into(),
        Color::LightYellow => "#f5f543".into(),
        Color::LightBlue => "#3b8eea".into(),
        Color::LightMagenta => "#d670d6".into(),
        Color::LightCyan => "#29b8db".into(),
        Color::White => "#e5e5e5".into(),
        Color::Indexed(_) => default.into(),
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The buffer as an SVG: a rect per background run, a text element per foreground run, each at
/// its cell's column (so wide glyphs and font fallbacks cannot shift the rest of the line).
pub fn svg(b: &Buffer) -> String {
    const CW: f32 = 8.4;
    const CH: f32 = 17.0;
    let bg0 = hex(theme::BG, "#1e1f2e");
    let fg0 = "#c8cad8".to_string();
    let (w, h) = (b.area.width, b.area.height);
    let mut out = String::new();
    let _ = write!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}" font-family="ui-monospace, 'Cascadia Mono', Menlo, Consolas, 'DejaVu Sans Mono', monospace" font-size="14"><rect width="100%" height="100%" rx="8" fill="{bg0}"/>"#,
        w as f32 * CW + 24.0,
        h as f32 * CH + 24.0,
        w as f32 * CW + 24.0,
        h as f32 * CH + 24.0,
    );
    out.push_str(r#"<g transform="translate(12 12)">"#);
    for y in 0..h {
        let mut x = 0;
        while x < w {
            let c = &b[(x, y)];
            let rev = c.modifier.contains(Modifier::REVERSED);
            let bg = if rev {
                hex(c.fg, &fg0)
            } else {
                hex(c.bg, &bg0)
            };
            let mut n = 1;
            while x + n < w {
                let d = &b[(x + n, y)];
                let dbg = if d.modifier.contains(Modifier::REVERSED) {
                    hex(d.fg, &fg0)
                } else {
                    hex(d.bg, &bg0)
                };
                if dbg != bg {
                    break;
                }
                n += 1;
            }
            if bg != bg0 {
                let _ = write!(
                    out,
                    r#"<rect x="{}" y="{}" width="{}" height="{CH}" fill="{bg}"/>"#,
                    x as f32 * CW,
                    y as f32 * CH,
                    n as f32 * CW
                );
            }
            x += n;
        }
        for x in 0..w {
            let c = &b[(x, y)];
            let sym = c.symbol();
            if sym.trim().is_empty() {
                continue;
            }
            let rev = c.modifier.contains(Modifier::REVERSED);
            let fg = if rev {
                hex(c.bg, &bg0)
            } else {
                hex(c.fg, &fg0)
            };
            let mut attrs = String::new();
            if c.modifier.contains(Modifier::BOLD) {
                attrs.push_str(r#" font-weight="bold""#);
            }
            if c.modifier.contains(Modifier::ITALIC) {
                attrs.push_str(r#" font-style="italic""#);
            }
            if c.modifier.contains(Modifier::DIM) {
                attrs.push_str(r#" opacity="0.55""#);
            }
            if c.modifier.contains(Modifier::UNDERLINED) {
                attrs.push_str(r#" text-decoration="underline""#);
            }
            let _ = write!(
                out,
                r#"<text x="{}" y="{}" fill="{fg}"{attrs}>{}</text>"#,
                x as f32 * CW,
                y as f32 * CH + 13.0,
                esc(sym)
            );
        }
    }
    out.push_str("</g></svg>\n");
    out
}

/// The three shots, with the text of each for a look in the test output.
fn shots() -> Vec<(&'static str, Buffer)> {
    let m = build_model(&demo_inputs(), true, None);
    let im = build_model(&insp_inputs(), true, None);
    vec![
        ("brigade", render(&brigade_app(&m), &m, 190, 42)),
        ("pass", render(&pass_app(&m), &m, 150, 34)),
        ("inspector", render(&insp_app(&im), &im, 160, 30)),
    ]
}

#[test]
#[ignore = "writes docs/img/*.svg: run after a UI change"]
fn write_screenshots() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/img");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, b) in shots() {
        println!("== {name}\n{}", super::tests::text(&b));
        std::fs::write(dir.join(format!("{name}.svg")), svg(&b)).unwrap();
    }
}

#[test]
fn screenshots_draw() {
    for (name, b) in shots() {
        let s = svg(&b);
        assert!(s.starts_with("<svg") && s.ends_with("</svg>\n"), "{name}");
        assert!(!super::tests::text(&b).trim().is_empty(), "{name}");
    }
}
