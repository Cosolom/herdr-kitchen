//! The pass on a phone (`[phone]` in `kitchen.toml`): a page served on 127.0.0.1, which
//! `tailscale serve` brings to the author's tailnet. The bus runs it in threads of its own.

pub mod items;
pub mod queue;

use std::io::Read as _;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::commands::Ctx;
use crate::config::{Config, Phone};
use crate::ledger::Ledger;
use crate::logline::{Out, emit};
use crate::tui::model::{Model, build_model};
use crate::tui::runtime;
use items::{Do, Tap};
use queue::Queue;

const PAGE: &str = include_str!("page.html");
const ICON: &[u8] = include_bytes!("icon.png");
const MANIFEST: &str = r##"{"name":"kitchen","short_name":"kitchen","start_url":"/","display":"standalone","background_color":"#1b1c26","theme_color":"#1b1c26","icons":[{"src":"/icon.png","sizes":"180x180","type":"image/png"}]}"##;

/// Who calls, as `tailscale serve` says. It drops the header when a caller sends one, and sets
/// none for Funnel and for tagged devices.
const LOGIN: &str = "Tailscale-User-Login";

/// A page of another origin may not send this one without asking first, and is never answered.
const OURS: &str = "X-Kitchen";

/// The longest request body: an answer typed on a phone.
const MAX_BODY: u64 = 64 * 1024;

/// How long a slow client may hold the one server thread is up to the proxy in front of it; a
/// port still taken (the bus restarts) is tried again after this.
const BIND_AGAIN: Duration = Duration::from_secs(3);

type Header<'a> = &'a dyn Fn(&str) -> Option<String>;

pub struct Reply {
    pub status: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
}

impl Reply {
    fn json(v: serde_json::Value) -> Self {
        Reply {
            status: 200,
            kind: "application/json",
            body: v.to_string().into_bytes(),
        }
    }

    fn error(status: u16, text: impl Into<String>) -> Self {
        let text = text.into();
        Reply {
            status,
            ..Reply::json(serde_json::json!({ "error": text }))
        }
    }

    fn file(kind: &'static str, body: &[u8]) -> Self {
        Reply {
            status: 200,
            kind,
            body: body.to_vec(),
        }
    }
}

/// A name of this computer on the tailnet or to itself: not one a web page elsewhere could
/// have pointed at it.
fn own_host(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((n, port)) if port.chars().all(|c| c.is_ascii_digit()) => n,
        _ => host,
    };
    let name = name.to_ascii_lowercase();
    !name.is_empty() && (!name.contains('.') || name.ends_with(".ts.net") || name == "127.0.0.1")
}

/// Why a request is refused, if it is.
fn refused(login: &str, header: Header, acts: bool) -> Option<&'static str> {
    if !header(LOGIN).is_some_and(|l| l.trim().eq_ignore_ascii_case(login)) {
        return Some("not your kitchen: open it over Tailscale, signed in as its owner");
    }
    if !header("Host").is_some_and(|h| own_host(&h)) {
        return Some("unknown host name");
    }
    (acts && header(OURS).is_none()).then_some("not from kitchen's page")
}

fn lock(q: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    q.lock().unwrap_or_else(|e| e.into_inner())
}

fn model(c: &Ctx) -> Model {
    let (inputs, _) = runtime::load_inputs(c.ledger, c.cfg, Some(c.api));
    build_model(&inputs, true, None)
}

/// Answers one request. `poke` wakes the worker once a decision is held.
pub fn route(
    c: &Ctx,
    queue: &Mutex<Queue>,
    login: &str,
    (method, url): (&str, &str),
    header: Header,
    body: &[u8],
    poke: &dyn Fn(),
) -> Reply {
    if let Some(why) = refused(login, header, method != "GET") {
        return Reply::error(403, why);
    }
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let now = Instant::now();
    match (method, path) {
        ("GET", "/") => Reply::file("text/html; charset=utf-8", PAGE.as_bytes()),
        ("GET", "/icon.png") => Reply::file("image/png", ICON),
        ("GET", "/manifest.webmanifest") => {
            Reply::file("application/manifest+json", MANIFEST.as_bytes())
        }
        ("GET", "/api/pass") => {
            let m = model(c);
            let mut q = lock(queue);
            let mut list = items::items(&m);
            list.retain(|i| !q.has(&i.key));
            Reply::json(serde_json::json!({ "items": list, "failed": q.failed(now) }))
        }
        ("GET", "/api/screen") => {
            let Some(qid) = query.strip_prefix("key=q").and_then(|n| n.parse().ok()) else {
                return Reply::error(400, "no such question");
            };
            match runtime::read_screen(c, qid) {
                Ok(s) => Reply::json(serde_json::json!({ "text": s.trim_end() })),
                Err(e) => Reply::error(409, format!("{e:#}")),
            }
        }
        ("POST", "/api/act") => {
            let Ok(tap) = serde_json::from_slice::<Tap>(body) else {
                return Reply::error(400, "cannot read the decision");
            };
            // Refused at once what would be refused in five seconds.
            let held = items::act(&model(c), &tap).and_then(|_| lock(queue).hold(tap, now));
            match held {
                Ok(id) => {
                    poke();
                    let ms = queue::HOLD.as_millis() as u64;
                    Reply::json(serde_json::json!({ "id": id, "undo_ms": ms }))
                }
                Err(e) => Reply::error(409, format!("{e:#}")),
            }
        }
        ("POST", "/api/undo") => {
            let id = serde_json::from_slice::<serde_json::Value>(body)
                .ok()
                .and_then(|v| v["id"].as_u64());
            let undone = id.is_some_and(|id| lock(queue).undo(id));
            Reply::json(serde_json::json!({ "undone": undone }))
        }
        _ => Reply::error(404, "nothing here"),
    }
}

/// Carries out the decisions whose time has come.
pub fn work(c: &Ctx, queue: &Mutex<Queue>, now: Instant) {
    loop {
        let Some((id, tap)) = lock(queue).take_due(now) else {
            return;
        };
        let res = items::act(&model(c), &tap).and_then(|d| match d {
            Do::Act(a) => runtime::execute(c, &a),
            Do::Later { qid, minutes } => crate::commands::pass::snooze(c, qid, minutes),
        });
        let error = res.err().map(|e| format!("{e:#}"));
        if let Some(e) = &error {
            emit(Out::Stderr, &format!("phone: {}: {e}", tap.key));
        }
        lock(queue).done(id, error, Instant::now());
    }
}

/// What a thread needs to act: a ledger connection and a Herdr client of its own.
struct Own {
    api: crate::herdr::client::HerdrClient,
    ledger: Ledger,
}

impl Own {
    fn open(state: &Path) -> anyhow::Result<Self> {
        Ok(Own {
            api: crate::herdr::client::HerdrClient::from_env()?,
            ledger: Ledger::open(&state.join("ledger.sqlite"))?,
        })
    }

    fn ctx<'a>(&'a self, cfg: &'a Config, state: &Path) -> Ctx<'a> {
        Ctx {
            api: &self.api,
            ledger: &self.ledger,
            cfg,
            // The author acts, not an agent's pane.
            pane_id: None,
            state_dir: state.to_path_buf(),
            lookup: Default::default(),
            cwd: cfg.home.clone(),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Into::into)),
        }
    }
}

/// Starts the page's threads if `[phone]` is set. A failure is logged: the bus goes on.
pub fn spawn(cfg: &Config, state: &Path) {
    let Some(phone) = cfg.phone.clone() else {
        return;
    };
    let queue = Arc::new(Mutex::new(Queue::default()));
    let (poke, poked) = channel();
    let (cfg, state) = (Arc::new(cfg.clone()), Arc::new(state.to_path_buf()));
    {
        let (cfg, state, queue) = (cfg.clone(), state.clone(), queue.clone());
        std::thread::spawn(move || match Own::open(&state) {
            Ok(own) => worker(&own.ctx(&cfg, &state), &queue, &poked),
            Err(e) => emit(Out::Stderr, &format!("phone: {e:#}")),
        });
    }
    std::thread::spawn(move || {
        if let Err(e) =
            Own::open(&state).and_then(|own| serve(&own.ctx(&cfg, &state), &queue, &phone, &poke))
        {
            emit(Out::Stderr, &format!("phone: {e:#}"));
        }
    });
}

fn worker(c: &Ctx, queue: &Mutex<Queue>, poked: &Receiver<()>) {
    while poked.recv().is_ok() {
        // Each decision on its own time: one sent a moment later does not wait a whole turn.
        loop {
            let Some(due) = lock(queue).next_due() else {
                break;
            };
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            work(c, queue, Instant::now());
        }
    }
}

fn serve(c: &Ctx, queue: &Mutex<Queue>, phone: &Phone, poke: &Sender<()>) -> anyhow::Result<()> {
    let mut told = false;
    let listener = loop {
        match std::net::TcpListener::bind(("127.0.0.1", phone.port)) {
            Ok(l) => break l,
            Err(e) => {
                if !std::mem::replace(&mut told, true) {
                    emit(
                        Out::Stderr,
                        &format!("phone: port {}: {e}; trying again", phone.port),
                    );
                }
                std::thread::sleep(BIND_AGAIN);
            }
        }
    };
    emit(
        Out::Stdout,
        &format!("phone: the pass on http://127.0.0.1:{}", phone.port),
    );
    listen(listener, c, queue, &phone.login, poke)
}

fn listen(
    listener: std::net::TcpListener,
    c: &Ctx,
    queue: &Mutex<Queue>,
    login: &str,
    poke: &Sender<()>,
) -> anyhow::Result<()> {
    let server = tiny_http::Server::from_listener(listener, None)
        .map_err(|e| anyhow::anyhow!("cannot serve: {e}"))?;
    for mut req in server.incoming_requests() {
        let headers = req.headers().to_vec();
        let header = |name: &str| {
            headers
                .iter()
                .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
                .map(|h| h.value.as_str().to_string())
        };
        let (method, url) = (req.method().to_string(), req.url().to_string());
        let mut body = Vec::new();
        // Nothing is read from a caller who is refused.
        let reply = if refused(login, &header, false).is_none()
            && (req.as_reader().take(MAX_BODY + 1).read_to_end(&mut body)).is_err()
        {
            Reply::error(400, "cannot read the request")
        } else if body.len() as u64 > MAX_BODY {
            Reply::error(413, "too long")
        } else {
            let to = (method.as_str(), url.as_str());
            route(c, queue, login, to, &header, &body, &|| {
                let _ = poke.send(());
            })
        };
        let mut res = tiny_http::Response::from_data(reply.body).with_status_code(reply.status);
        for (k, v) in [
            ("Content-Type", reply.kind),
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
            ("Referrer-Policy", "no-referrer"),
            (
                "Content-Security-Policy",
                "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
                 img-src 'self'; connect-src 'self'; manifest-src 'self'; \
                 base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            ),
        ] {
            if let Ok(h) = tiny_http::Header::from_bytes(k, v) {
                res.add_header(h);
            }
        }
        let _ = req.respond(res);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::{NewQuestion, QKind, Role};

    const ME: &str = "me@example.com";

    fn headers(extra: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |n| {
            (extra.iter())
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, v)| v.to_string())
        }
    }

    const MINE: &[(&str, &str)] = &[
        (LOGIN, "Me@example.com"),
        ("Host", "pc.tail1.ts.net"),
        (OURS, "1"),
    ];

    fn ask(k: &Kit) -> i64 {
        let sous = k.agent(Role::Sous, "ps");
        k.ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id: sous,
                kind: QKind::Raw,
                text: "Screen".into(),
                options: vec![],
                type_option: None,
                raw: None,
            })
            .unwrap()
    }

    fn json(r: &Reply) -> serde_json::Value {
        serde_json::from_slice(&r.body).unwrap()
    }

    #[test]
    fn only_the_owner_over_tailscale_gets_in() {
        let ok = |h: &'static [(&'static str, &'static str)], acts| {
            refused(ME, &headers(h), acts).is_none()
        };
        assert!(ok(MINE, true));
        assert!(ok(&[(LOGIN, ME), ("Host", "pc:8790")], false));
        // No header (Funnel, a tagged device, a program here), someone else of the tailnet.
        assert!(!ok(&[("Host", "pc.tail1.ts.net"), (OURS, "1")], false));
        assert!(!ok(&[(LOGIN, "you@example.com"), ("Host", "pc")], false));
        // A name somebody pointed at this computer.
        assert!(!ok(&[(LOGIN, ME), ("Host", "evil.example.com")], false));
        assert!(!ok(
            &[(LOGIN, ME), ("Host", "evil.ts.net.example.com")],
            false
        ));
        assert!(!ok(&[(LOGIN, ME)], false));
        // Acting takes the page's own header.
        assert!(!ok(&[(LOGIN, ME), ("Host", "pc")], true));
    }

    #[test]
    fn a_decision_leaves_the_list_at_once_and_is_carried_out_later() {
        let k = Kit::new();
        let qid = ask(&k);
        let c = k.ctx(None);
        let queue = Mutex::new(Queue::default());
        let call = |method: &str, url: &str, body: serde_json::Value| {
            let body = body.to_string();
            let h = headers(MINE);
            route(&c, &queue, ME, (method, url), &h, body.as_bytes(), &|| {})
        };
        let pass = || json(&call("GET", "/api/pass", serde_json::Value::Null));
        let item = pass()["items"][0].clone();
        assert_eq!(item["key"], format!("q{qid}"));
        let tap = serde_json::json!({ "key": item["key"], "rev": item["rev"], "what": "later" });

        // Taken back: on the list again, nothing done.
        let id = json(&call("POST", "/api/act", tap.clone()))["id"].clone();
        assert_eq!(pass()["items"].as_array().unwrap().len(), 0);
        let undo = call("POST", "/api/undo", serde_json::json!({ "id": id }));
        assert_eq!(json(&undo)["undone"], true);
        assert_eq!(pass()["items"].as_array().unwrap().len(), 1);

        // Left alone: carried out once its time has come, not before.
        call("POST", "/api/act", tap.clone());
        let snoozed = || {
            let q = k.ledger.question(qid).unwrap().unwrap();
            q.snooze_until.is_some()
        };
        work(&c, &queue, Instant::now());
        assert!(!snoozed());
        work(&c, &queue, Instant::now() + queue::HOLD);
        assert!(snoozed());
        let after = pass();
        assert_eq!(after["items"].as_array().unwrap().len(), 0);
        assert_eq!(after["failed"].as_array().unwrap().len(), 0);

        // Gone from the pass: refused at once.
        let r = call("POST", "/api/act", tap);
        assert_eq!(r.status, 409);
    }

    #[test]
    fn a_decision_that_failed_meanwhile_is_told() {
        let k = Kit::new();
        let qid = ask(&k);
        let c = k.ctx(None);
        let queue = Mutex::new(Queue::default());
        let i = items::items(&model(&c)).remove(0);
        let tap = Tap {
            key: i.key.clone(),
            rev: i.rev,
            what: items::What::Later,
            options: vec![],
            text: String::new(),
        };
        lock(&queue).hold(tap, Instant::now()).unwrap();
        k.ledger.mark_answered(qid, "at the computer").unwrap();
        work(&c, &queue, Instant::now() + queue::HOLD);
        let f = lock(&queue).failed(Instant::now());
        assert_eq!(f[0].key, i.key);
        assert!(f[0].error.contains("not on the pass"), "{}", f[0].error);
    }

    #[test]
    fn unknown_paths_and_bad_bodies_are_refused() {
        let k = Kit::new();
        let c = k.ctx(None);
        let queue = Mutex::new(Queue::default());
        let status = |m: &str, u: &str, h: &'static [(&'static str, &'static str)]| {
            route(&c, &queue, ME, (m, u), &headers(h), b"{", &|| {}).status
        };
        assert_eq!(status("GET", "/", MINE), 200);
        assert_eq!(status("GET", "/", &[]), 403);
        assert_eq!(status("GET", "/../kitchen.toml", MINE), 404);
        assert_eq!(status("POST", "/api/act", MINE), 400);
        assert_eq!(status("GET", "/api/screen?key=n1", MINE), 400);
        assert_eq!(status("GET", "/api/screen?key=q99", MINE), 409);
    }

    /// The page with a few questions on http://127.0.0.1:8971, to look at in a browser that
    /// sends `Tailscale-User-Login: me@example.com`. Decisions are held, never carried out.
    #[test]
    #[ignore = "serves until it is stopped"]
    fn phone_demo() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let ask = |agent_id, kind, text: &str, options: &[&str], type_option| {
            k.ledger
                .open_question(NewQuestion {
                    tenant: "t".into(),
                    agent_id,
                    kind,
                    text: text.into(),
                    options: options.iter().map(|s| s.to_string()).collect(),
                    type_option,
                    raw: None,
                })
                .unwrap();
        };
        let screen = "● Bash(whois 203.0.113.7)\n  ⎿ netname: EXAMPLE-NET\n".repeat(6);
        k.api.screens.borrow_mut().insert("p1".into(), screen);
        ask(
            k.agent(Role::Cook, "p1"),
            QKind::Dialog,
            "Block three addresses on the shop's server?\n\n- `203.0.113.7`: 4100 tries on /login\n- `198.51.100.4`: 900 tries\n- `192.0.2.9`: **a customer's office**, maybe",
            &[
                "Block all three (Recommended) — For a week, then they are let in again",
                "Only the first two — The office stays",
                "Block none",
            ],
            Some(4),
        );
        ask(
            k.agent(Role::Cook, "p2"),
            QKind::Multi,
            "Which old bugs do I file?",
            &["The cart loses a coupon", "Slow search", "A typo on About"],
            Some(4),
        );
        ask(
            k.agent(Role::Cook, "p3"),
            QKind::Dialog,
            &format!(
                "Send this letter?\n\n{}",
                "A line of the letter that goes on for a while.\n".repeat(30)
            ),
            &["Yes", "No"],
            None,
        );
        ask(
            k.agent(Role::Cook, "p4"),
            QKind::Raw,
            "Do you trust this folder?",
            &[],
            None,
        );
        k.ledger
            .add_notice(&crate::ledger::NewNotice {
                tenant: "t".into(),
                agent_id: sous,
                task_id: "T-7".into(),
                title: "The new checkout is live".into(),
                body: "Nothing to decide.".into(),
                options: vec![],
                links: vec!["https://example.com/checkout".into()],
                remind_after: Duration::from_secs(3600),
            })
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:8971").unwrap();
        let queue = Mutex::new(Queue::default());
        listen(listener, &k.ctx(None), &queue, ME, &channel().0).unwrap();
    }

    /// The page over a real socket, as `tailscale serve` asks for it.
    #[test]
    fn the_page_is_served_over_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let k = Kit::new();
            let queue = Mutex::new(Queue::default());
            listen(listener, &k.ctx(None), &queue, ME, &channel().0).unwrap();
        });
        let get = |login: &str| {
            use std::io::Write as _;
            let mut s = std::net::TcpStream::connect(at).unwrap();
            write!(
                s,
                "GET / HTTP/1.1\r\nHost: pc.tail1.ts.net\r\n{LOGIN}: {login}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        let page = get(ME);
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.contains("Content-Security-Policy") && page.contains("the pass"));
        let no = get("you@example.com");
        assert!(
            no.starts_with("HTTP/1.1 403") && !no.contains("the pass"),
            "{no}"
        );
    }
}
