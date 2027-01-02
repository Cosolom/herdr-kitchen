//! Tests against a live Herdr server. Run only against the isolated lab session:
//!
//! ```text
//! herdr --session kitchen-lab server        # in another terminal
//! HERDR_SESSION=kitchen-lab cargo test --test lab -- --ignored --test-threads=1
//! ```
//!
//! Run serially: the tests share the `lab-probe` workspace.

use kitchen::herdr::HerdrApi;
use kitchen::herdr::client::HerdrClient;

fn lab() -> HerdrClient {
    assert_eq!(
        std::env::var("HERDR_SESSION").as_deref(),
        Ok("kitchen-lab"),
        "lab tests must run with HERDR_SESSION=kitchen-lab"
    );
    let c = HerdrClient::from_env().expect("lab herdr session");
    assert!(
        c.socket().to_string_lossy().contains("kitchen-lab"),
        "refusing to run lab tests against {}",
        c.socket().display()
    );
    c
}

fn herdr(args: &[&str]) -> String {
    let out = std::process::Command::new("herdr")
        .arg("--session")
        .arg("kitchen-lab")
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A pane that exists in the lab session (creates workspace `lab-probe` if needed).
fn lab_pane(api: &HerdrClient) -> String {
    let snap = api.snapshot().unwrap();
    let ws = match snap.workspace_by_label("lab-probe") {
        Some(w) => w.workspace_id.clone(),
        None => api
            .workspace_create("lab-probe", &std::env::temp_dir())
            .unwrap(),
    };
    let snap = api.snapshot().unwrap();
    match snap.panes.iter().find(|p| p.workspace_id == ws) {
        Some(p) => p.pane_id.clone(),
        None => api
            .tab_create(&ws, "probe", &std::env::temp_dir(), &Default::default())
            .unwrap(),
    }
}

#[test]
#[ignore]
fn lab_subscribe_sees_status_change() {
    use kitchen::herdr::{AgentStatus, Event};
    let api = lab();
    let pane = lab_pane(&api);
    let mut events = api.subscribe(std::slice::from_ref(&pane)).unwrap();
    herdr(&[
        "pane",
        "report-agent",
        &pane,
        "--source",
        "lab-probe",
        "--agent",
        "probe",
        "--state",
        "blocked",
    ]);
    let mut seen = false;
    for ev in events.by_ref().take(5) {
        if let Ok(Event::StatusChanged {
            pane_id,
            status: AgentStatus::Blocked,
        }) = ev
        {
            assert_eq!(pane_id, pane);
            seen = true;
            break;
        }
    }
    herdr(&[
        "pane",
        "release-agent",
        &pane,
        "--source",
        "lab-probe",
        "--agent",
        "probe",
    ]);
    assert!(seen, "expected a blocked StatusChanged event");
}

/// Directory the lab Claude runs in (already trusted by earlier spikes).
fn lab_cwd() -> std::path::PathBuf {
    std::env::var_os("KITCHEN_LAB_CWD")
        .map(Into::into)
        .unwrap_or_else(|| std::env::temp_dir().join("kitchen-lab-cwd"))
}

/// Start `claude --model haiku` in a new tab of `lab-probe`; returns (pane, tab).
fn lab_claude(api: &HerdrClient) -> (String, String) {
    lab_claude_in(api, &lab_cwd(), &Default::default())
}

fn lab_claude_in(
    api: &HerdrClient,
    cwd: &std::path::Path,
    env: &std::collections::BTreeMap<String, String>,
) -> (String, String) {
    lab_claude_with(api, cwd, env, "claude --model haiku")
}

fn lab_claude_with(
    api: &HerdrClient,
    cwd: &std::path::Path,
    env: &std::collections::BTreeMap<String, String>,
    cmd: &str,
) -> (String, String) {
    use kitchen::herdr::AgentStatus;
    std::fs::create_dir_all(cwd).unwrap();
    lab_pane(api); // ensures the workspace
    let ws = api
        .snapshot()
        .unwrap()
        .workspace_by_label("lab-probe")
        .unwrap()
        .workspace_id
        .clone();
    let pane = api.tab_create(&ws, "lab-cook", cwd, env).unwrap();
    api.send_text(&pane, cmd).unwrap();
    api.send_keys(&pane, &["enter"]).unwrap();
    let ready = |api: &HerdrClient| {
        kitchen::herdr::wait_agent_ready(
            api,
            &pane,
            std::time::Duration::from_secs(90),
            std::time::Duration::from_millis(500),
        )
        .unwrap()
    };
    if ready(api) == AgentStatus::Blocked {
        // First run in this folder: accept the trust prompt.
        api.send_keys(&pane, &["down", "enter"]).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        ready(api);
    }
    let tab = api.snapshot().unwrap().pane(&pane).unwrap().tab_id.clone();
    (pane, tab)
}

#[test]
#[ignore]
fn lab_bus_sees_block() {
    use kitchen::ledger::{Ledger, NewAgent, QKind, Role};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let api = lab();
    let (pane, tab) = lab_claude(&api);
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger.sqlite");
    let ledger = Ledger::open(&db).unwrap();
    ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();

    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let bus = {
        let stop = stop.clone();
        let db = db.clone();
        let lock = dir.path().join("bus.lock");
        std::thread::spawn(move || {
            let api = HerdrClient::from_env().unwrap();
            let ledger = Ledger::open(&db).unwrap();
            let opts = kitchen::bus::BusOpts {
                tick: Duration::from_secs(1),
                ..Default::default()
            };
            kitchen::bus::run(&api, &ledger, &lock, &stop, &opts).unwrap();
        })
    };

    api.agent_prompt(
        &pane,
        "Use the AskUserQuestion tool now to ask me 'Pick a color' with options 'red' and 'blue'. Do nothing else.",
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    let q = loop {
        if let Some(q) = ledger.open_questions().unwrap().into_iter().next() {
            break q;
        }
        assert!(
            Instant::now() < deadline,
            "no question filed: {}",
            api.read_visible(&pane, 30).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(300));
    };
    assert_eq!(q.kind, QKind::Dialog);
    assert_eq!(q.options.len(), 2, "{q:?}");

    api.send_keys(&pane, &["1"]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ledger.open_questions().unwrap().is_empty()
        || ledger.has_open_question(q.agent_id).unwrap()
    {
        assert!(
            Instant::now() < deadline,
            "question not closed after answer"
        );
        std::thread::sleep(Duration::from_millis(300));
    }

    stop.store(true, Ordering::Relaxed);
    bus.join().unwrap();
    api.close_tab(&tab).unwrap();
}

/// A long typed answer reaches a tabbed dialog (its Enter was once taken for part of a
/// paste: a new line in the field), and a dialog left with a draft in its field is still
/// answered by number.
#[test]
#[ignore]
fn lab_text_answer_and_a_draft_in_the_field() {
    use kitchen::commands::answer::{Reply, answer};
    use kitchen::dialog::{Parsed, parse};
    use kitchen::ledger::{Ledger, NewAgent, Role};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    let (pane, tab) = lab_claude_in(&api, &lab_cwd(), &home_env(&cfg));
    let ledger = Ledger::open(&cfg.home.join(".state").join("ledger.sqlite")).unwrap();
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    api.agent_prompt(
        &pane,
        "Call AskUserQuestion once with TWO questions. Q1 header 'Color': 'Pick a color' options 'red', 'blue'. \
         Q2 header 'Size': 'Pick a size' options 'small', 'big'. Do nothing else.",
    )
    .unwrap();
    let screen_dialog = |want: &dyn Fn(&kitchen::dialog::Dialog) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let s = api.read_visible(&pane, 30).unwrap();
            if let Parsed::Dialog(d) = parse(&s)
                && want(&d)
            {
                return (s, d);
            }
            assert!(Instant::now() < deadline, "no such dialog on screen:\n{s}");
            std::thread::sleep(Duration::from_millis(500));
        }
    };
    let (s, d) = screen_dialog(&|d| d.type_option == Some(3) && !d.editing);
    let q = ledger
        .open_question(kitchen::bus::new_question("lab".into(), cook, &parse(&s)))
        .unwrap();
    // Long, and the first text this Claude draws: it takes longer than the pause before Enter.
    let text = "надо исследовать почему на проде dev пакеты и разобраться. такого по хорошему быть не должно. \
                у обычных людей будет другая структура и мы не должны ориентироваться что директория импорта будет определенной структуры";
    let out = answer(&ctx(&api, &ledger, &cfg, None), q, Reply::Text(text.into())).unwrap();
    assert!(out.contains("asks next"), "{out} (first tab: {})", d.title);

    // A draft left in the field. No Enter: whether one right behind the text becomes a new line
    // or submits depends on how fast Claude Code draws.
    api.send_keys(&pane, &["3"]).unwrap();
    api.send_text(&pane, text).unwrap();
    let (s, d) = screen_dialog(&|d| d.editing);
    assert!(d.body.contains("typed, not sent"), "{d:?}");
    for q in ledger.open_questions().unwrap() {
        ledger.mark_answered(q.id, "lab").unwrap();
    }
    let q = ledger
        .open_question(kitchen::bus::new_question("lab".into(), cook, &parse(&s)))
        .unwrap();
    let out = answer(&ctx(&api, &ledger, &cfg, None), q, Reply::Option(1)).unwrap();
    // Every tab answered: kitchen presses the Submit step itself.
    assert!(out.contains("all answers submitted"), "{out}");
    let bare = |s: &str| s.split_whitespace().collect::<String>();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        // The answers as Claude Code lists them, the typed one whole.
        let s = api.read_visible(&pane, 60).unwrap();
        if bare(&s).contains(&bare(text)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the text is not in the answers:\n{s}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    api.close_tab(&tab).unwrap();
}
/// `pane.mark_seen` (the patched Herdr, `kitchen3` on): a finished turn's "done" leaves the
/// sidebar of a real client while the focus stays. The client runs in a lab pane of its own,
/// and its screen is read there. Needs no agent.
#[test]
#[ignore]
fn lab_mark_seen_clears_the_sidebar() {
    use kitchen::herdr::AgentStatus;
    use std::time::{Duration, Instant};
    let api = lab();
    let ws = api
        .workspace_create("lab-seen", &std::env::temp_dir())
        .unwrap();
    let tab = |name: &str| {
        api.tab_create(&ws, name, &std::env::temp_dir(), &Default::default())
            .unwrap()
    };
    let (client, agent, focus) = (tab("client"), tab("agent"), tab("focus"));
    api.focus_pane(&focus).unwrap();
    // Wide, so the client draws its sidebar; the size holds while this process lives.
    let mut wide = std::process::Command::new("herdr")
        .args(["--session", "kitchen-lab", "terminal", "session", "control"])
        .args([&client, "--takeover", "--cols", "160", "--rows", "45"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    // Herdr releases a reported agent whose shell is idle.
    herdr(&["pane", "run", &agent, "ping -n 120 127.0.0.1"]);
    let clean = "Get-ChildItem Env:HERDR_* | Remove-Item; herdr --session kitchen-lab";
    herdr(&["pane", "run", &client, clean]);
    std::thread::sleep(Duration::from_secs(4));
    // The sidebar's `● lab-seen · agent` row up to the name: the dot with its color codes.
    let dot = || {
        let screen = herdr(&["pane", "read", &client, "--source", "visible", "--ansi"]);
        let row = screen
            .lines()
            .rfind(|l| l.contains("lab-seen") && l.contains('·') && l.contains("agent"))?;
        Some(row[..row.find("lab-seen")?].to_string())
    };
    // The dot once it has changed from `before`.
    let changed = |before: Option<&String>| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match dot() {
                Some(d) if before != Some(&d) => return d,
                d => assert!(
                    Instant::now() < deadline,
                    "still {d:?} in:\n{}",
                    api.read_visible(&client, 60).unwrap()
                ),
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    let report = |s| {
        api.report_agent(&agent, "seenprobe", s, None, None)
            .unwrap()
    };
    report(AgentStatus::Working);
    let working = changed(None);
    report(AgentStatus::Idle);
    let done = changed(Some(&working));
    let seq = |api: &HerdrClient| {
        let s = api.snapshot().unwrap();
        assert_eq!(s.focused_pane_id.as_deref(), Some(focus.as_str()));
        let a = s.agents.iter().find(|a| a.pane_id == agent).unwrap();
        a.completion_seq.unwrap()
    };
    let newest = seq(&api);
    api.mark_seen(&agent, newest - 1).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(dot().as_ref(), Some(&done), "a newer finish stays done");
    api.mark_seen(&agent, newest).unwrap();
    let idle = changed(Some(&done));
    println!("working {working:?}\ndone {done:?}\nidle {idle:?}");
    assert_ne!(idle, working);
    assert_eq!(seq(&api), newest, "the board still reads the finish");
    // The next finish is announced again.
    report(AgentStatus::Working);
    assert_eq!(changed(Some(&idle)), working);
    report(AgentStatus::Idle);
    assert_eq!(changed(Some(&working)), done);
    wide.kill().unwrap();
    wide.wait().unwrap();
    herdr(&["workspace", "close", &ws]);
}

/// A session started with `--name` is named in its transcript; `/rename` typed through
/// `agent.prompt` into a resting Claude renames it (what the bus does after `kitchen rename`).
#[test]
#[ignore]
fn lab_rename_a_resting_session() {
    use std::time::{Duration, Instant};
    let api = lab();
    let (pane, tab) = lab_claude_with(
        &api,
        &lab_cwd(),
        &Default::default(),
        "claude --model haiku --name 'lab one@lab'",
    );
    api.agent_prompt(&pane, "Reply with the single word ok.")
        .unwrap();
    let title_is = |want: &str| {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let session = api
                .snapshot()
                .unwrap()
                .pane(&pane)
                .and_then(|p| p.agent_session.clone())
                .map(|s| s.value);
            let title = session
                .and_then(|s| {
                    kitchen::transcript::find(&s, &kitchen::transcript::default_projects_dir())
                })
                .and_then(|f| kitchen::transcript::usage_of_file(&f))
                .and_then(|u| u.title);
            if title.as_deref() == Some(want) {
                return;
            }
            assert!(Instant::now() < deadline, "title {title:?}, want {want}");
            std::thread::sleep(Duration::from_millis(500));
        }
    };
    title_is("lab one@lab");
    kitchen::herdr::wait_agent_ready(
        &api,
        &pane,
        Duration::from_secs(60),
        Duration::from_millis(500),
    )
    .unwrap();
    api.agent_prompt(&pane, "/rename lab two@lab").unwrap();
    title_is("lab two@lab");
    api.close_tab(&tab).unwrap();
}

/// The board's restart (`R`) types `/clear` and then the kitchen skill: Herdr must report the
/// new session on the pane (the bus records it as the agent's session), and the pane must rest
/// again before the skill goes in. Prints the new session's title (kept or not: the bus
/// renames a resting agent whose session is named otherwise).
#[test]
#[ignore]
fn lab_clear_reports_a_new_session() {
    use std::time::{Duration, Instant};
    let api = lab();
    let (pane, tab) = lab_claude_with(
        &api,
        &lab_cwd(),
        &Default::default(),
        "claude --model haiku --name 'lab clear@lab'",
    );
    api.agent_prompt(&pane, "Reply with the single word ok.")
        .unwrap();
    let session = || {
        api.snapshot()
            .unwrap()
            .pane(&pane)
            .and_then(|p| p.agent_session.clone())
            .map(|s| s.value)
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let first = loop {
        if let Some(s) = session() {
            break s;
        }
        assert!(Instant::now() < deadline, "no session reported");
        std::thread::sleep(Duration::from_millis(500));
    };
    kitchen::herdr::wait_agent_ready(
        &api,
        &pane,
        Duration::from_secs(60),
        Duration::from_millis(500),
    )
    .unwrap();
    api.agent_prompt(&pane, "/clear").unwrap();
    std::thread::sleep(kitchen::commands::agent::CLEAR_SETTLE);
    kitchen::herdr::wait_agent_ready(
        &api,
        &pane,
        Duration::from_secs(30),
        Duration::from_millis(250),
    )
    .unwrap();
    // The skill's stand-in: a prompt right after the clear must land.
    api.agent_prompt(&pane, "Reply with the single word two.")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let second = loop {
        match session() {
            Some(s) if s != first => break s,
            _ => {}
        }
        assert!(
            Instant::now() < deadline,
            "session still {first} after /clear"
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    let title = kitchen::transcript::find(&second, &kitchen::transcript::default_projects_dir())
        .and_then(|f| kitchen::transcript::usage_of_file(&f))
        .and_then(|u| u.title);
    eprintln!("after /clear: session {first} -> {second}, title {title:?}");
    api.close_tab(&tab).unwrap();
}

/// The inspector's ⏎ opens a run tab, a plain shell: focusing it must not need an agent
/// (`agent.focus` answered `agent_not_found` there).
#[test]
#[ignore]
fn lab_focus_plain_shell_pane() {
    let api = lab();
    let pane = lab_pane(&api);
    let ws = api
        .snapshot()
        .unwrap()
        .pane(&pane)
        .unwrap()
        .workspace_id
        .clone();
    let shell = api
        .tab_create(&ws, "run", &std::env::temp_dir(), &Default::default())
        .unwrap();
    let res = api.focus_pane(&shell);
    let got = herdr(&["pane", "get", &shell]);
    let tab = api.snapshot().unwrap().pane(&shell).unwrap().tab_id.clone();
    api.close_tab(&tab).unwrap();
    res.unwrap();
    assert!(
        got.contains("\"focused\": true") || got.contains("\"focused\":true"),
        "{got}"
    );
}

#[test]
#[ignore]
fn lab_ping() {
    let snap = lab().snapshot().unwrap();
    let _ = snap.workspaces.len();
}

/// A throwaway kitchen home with one tenant `lab` (workspace `lab-probe`, root `root`).
fn lab_cfg(home: &std::path::Path, root: &std::path::Path) -> kitchen::config::Config {
    std::fs::create_dir_all(home).unwrap();
    std::fs::write(
        home.join("kitchen.toml"),
        format!(
            "[[tenant]]\nid = \"lab\"\nworkspace = \"lab-probe\"\nroot = {:?}\nautonomy = \"plan\"\n",
            root.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    kitchen::config::load(home).unwrap()
}

/// Pane environment that points kitchen at the throwaway home and its state.
fn home_env(cfg: &kitchen::config::Config) -> std::collections::BTreeMap<String, String> {
    std::collections::BTreeMap::from([
        ("KITCHEN_HOME".to_string(), cfg.home.display().to_string()),
        (
            "KITCHEN_STATE_DIR".to_string(),
            cfg.home.join(".state").display().to_string(),
        ),
    ])
}

fn ctx<'a>(
    api: &'a HerdrClient,
    ledger: &'a kitchen::ledger::Ledger,
    cfg: &'a kitchen::config::Config,
    pane: Option<&str>,
) -> kitchen::commands::Ctx<'a> {
    kitchen::commands::Ctx {
        api,
        ledger,
        cfg,
        pane_id: pane.map(String::from),
        state_dir: cfg.home.join(".state"),
        lookup: Default::default(),
        cwd: cfg.home.clone(),
        exe_dir: None,
    }
}

/// A cook's session is left with a command in the background and resumed by a plain `claude
/// --resume`, as Herdr does it: the bus tells the cook, and the cook goes on by itself.
#[test]
#[ignore]
fn lab_lost_background_command() {
    use kitchen::ledger::{Ledger, NewAgent, Role};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    let claude = "claude --model haiku --allowedTools Bash";
    let (pane, tab) = lab_claude_with(&api, &lab_cwd(), &home_env(&cfg), claude);
    let db = cfg.home.join(".state").join("ledger.sqlite");
    let ledger = Ledger::open(&db).unwrap();
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    ledger.create_task("lab", "LAB-1", "probe", cook).unwrap();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let bus = {
        let (stop, db, lock) = (
            stop.clone(),
            db.clone(),
            cfg.home.join(".state").join("bus.lock"),
        );
        std::thread::spawn(move || {
            let api = HerdrClient::from_env().unwrap();
            let ledger = Ledger::open(&db).unwrap();
            let opts = kitchen::bus::BusOpts {
                tick: Duration::from_secs(1),
                ..Default::default()
            };
            kitchen::bus::run(&api, &ledger, &lock, &stop, &opts).unwrap();
        })
    };
    let wait = |what: &str, ok: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(40);
        while !ok() {
            assert!(
                Instant::now() < deadline,
                "{what}:\n{}",
                api.read_visible(&pane, 40).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(500));
        }
    };
    let session = || ledger.agent(cook).unwrap().unwrap().session_id;
    let transcript = || {
        let projects = kitchen::transcript::default_projects_dir();
        session()
            .and_then(|s| kitchen::transcript::find(&s, &projects))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default()
    };
    api.agent_prompt(
        &pane,
        "Start `sleep 300 && echo finished` as a background command (run_in_background), say the \
         word STARTED and end your turn. If you later learn that it died, do not start it again: say \
         the word NOTICED instead.",
    )
    .unwrap();
    let said = |word: &str| {
        transcript().lines().any(|l| {
            l.contains("\"type\":\"assistant\"")
                && l.contains("\"type\":\"text\"")
                && l.contains(word)
        })
    };
    wait("not started", &|| said("STARTED"));
    std::thread::sleep(Duration::from_secs(2));
    let told = || {
        let sent = ledger.prompts_to(cook).unwrap();
        sent.iter()
            .filter(|(_, t)| t.contains("died with it"))
            .count()
    };
    assert_eq!(told(), 0, "nothing is lost yet");
    api.send_text(&pane, "/exit").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    api.send_keys(&pane, &["enter"]).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    // With a command in the background Claude Code may ask whether to leave.
    let asleep = || {
        let snap = api.snapshot().unwrap();
        snap.pane(&pane).is_some_and(|p| p.agent.is_none())
    };
    if !asleep() {
        println!("{}", api.read_visible(&pane, 40).unwrap());
        api.send_keys(&pane, &["enter"]).unwrap();
    }
    wait("still running", &asleep);
    api.send_text(&pane, &format!("{claude} --resume {}", session().unwrap()))
        .unwrap();
    api.send_keys(&pane, &["enter"]).unwrap();
    wait("the cook was not told", &|| told() == 1);
    wait("the cook did not go on", &|| said("NOTICED"));
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(told(), 1, "once");
    println!("{}", api.read_visible(&pane, 40).unwrap());
    stop.store(true, Ordering::Relaxed);
    bus.join().unwrap();
    api.close_tab(&tab).unwrap();
}

/// A `full` and a `lean` cook hired for the same task: what each starts with (printed: run with
/// `--nocapture`), and that the lean one has its session, the cook skill and Chrome. Needs
/// `KITCHEN_LAB_LEAN`, the lean settings file; `KITCHEN_LAB_MODEL` (default haiku). Spends quota.
#[test]
#[ignore]
fn lab_cook_profiles() {
    use kitchen::ledger::Ledger;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let lean = std::env::var("KITCHEN_LAB_LEAN").expect("KITCHEN_LAB_LEAN: the lean settings");
    let model = std::env::var("KITCHEN_LAB_MODEL").unwrap_or_else(|_| "haiku".into());
    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(lab_cwd()).unwrap();
    let mut cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    cfg.tenants[0].autonomy = Some(kitchen::config::Autonomy::Auto);
    cfg.defaults.profiles.insert(
        "lean".into(),
        toml::from_str(&format!(
            "when = \"lab\"\nargs = [\"--setting-sources\", \"project,local\", \"--settings\", {lean:?}, \
             \"--strict-mcp-config\", \"--chrome\"]\nrules = \"Speak Russian to the human.\""
        ))
        .unwrap(),
    );
    let db = cfg.home.join(".state").join("ledger.sqlite");
    let ledger = Ledger::open(&db).unwrap();
    lab_pane(&api); // ensures the workspace
    let mut c = ctx(&api, &ledger, &cfg, None);
    c.exe_dir = std::path::Path::new(env!("CARGO_BIN_EXE_kitchen"))
        .parent()
        .map(Into::into);
    kitchen::commands::setup::install_skills(&c, "lab").unwrap();
    let brief = dir.path().join("brief.md");
    std::fs::write(
        &brief,
        "Change nothing. Answer on one line, from what your session was given, with yes or no for \
         each: `skill kitchen-cook: _, superpowers skills: _, Chrome tools (mcp__claude-in-chrome): _, \
         artifact tools (mcp__claude-artifacts): _, Playwright tools: _`. Then run `kitchen done`.",
    )
    .unwrap();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let bus = {
        let (stop, db, lock) = (
            stop.clone(),
            db.clone(),
            cfg.home.join(".state").join("bus.lock"),
        );
        std::thread::spawn(move || {
            let api = HerdrClient::from_env().unwrap();
            let ledger = Ledger::open(&db).unwrap();
            let opts = kitchen::bus::BusOpts {
                tick: Duration::from_secs(1),
                ..Default::default()
            };
            kitchen::bus::run(&api, &ledger, &lock, &stop, &opts).unwrap();
        })
    };
    // Both at once: they do not touch each other.
    for (task, profile) in [("LAB-1", "full"), ("LAB-2", "lean")] {
        let out = kitchen::commands::spawn::spawn(
            &c,
            &kitchen::commands::spawn::SpawnArgs {
                tenant: "lab".into(),
                task: task.into(),
                title: "probe".into(),
                r#ref: None,
                short: profile.into(),
                steps: None,
                prompt_file: Some(brief.clone()),
                worktree: false,
                model: Some(model.clone()),
                profile: Some(profile.into()),
                allow_commis: false,
                force: true,
                resume: false,
                to: None,
            },
        )
        .unwrap();
        println!("{out}");
    }
    let cooks = ledger.live_agents().unwrap();
    let screen = |pane: &str| api.read_visible(pane, 60).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(75);
    let done = |id: i64| ledger.task_of(id).unwrap().unwrap().ended_at.is_some();
    while !cooks.iter().all(|a| done(a.id)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
    }
    std::thread::sleep(Duration::from_secs(3)); // the bus samples the last turn
    let mut failed = vec![];
    for a in &cooks {
        let now = ledger.agent(a.id).unwrap().unwrap();
        let first = now
            .session_id
            .as_deref()
            .and_then(|s| {
                let projects = dirs::home_dir()?.join(".claude").join("projects");
                let text =
                    std::fs::read_to_string(kitchen::transcript::find(s, &projects)?).ok()?;
                text.lines()
                    .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                    .find_map(|v| {
                        let u = v.pointer("/message/usage")?;
                        let n = |k: &str| u.get(k).and_then(|n| n.as_u64()).unwrap_or(0);
                        Some(
                            n("input_tokens")
                                + n("cache_read_input_tokens")
                                + n("cache_creation_input_tokens"),
                        )
                    })
            })
            .unwrap_or(0);
        println!(
            "== {}: first turn {first} tokens, profile {:?}, session {:?}\n{}",
            a.name,
            ledger.profile_of(a.id).unwrap(),
            now.session_id,
            screen(&a.pane_id)
        );
        if !done(a.id) || first == 0 {
            failed.push(a.name.clone());
        }
        if let Some(p) = api.snapshot().unwrap().pane(&a.pane_id) {
            api.close_tab(&p.tab_id).unwrap();
        }
    }
    stop.store(true, Ordering::Relaxed);
    bus.join().unwrap();
    assert!(failed.is_empty(), "not finished: {failed:?}");
}

/// The board's answer path (worker `execute`) unblocks a live Claude dialog.
#[test]
#[ignore]
fn lab_answer_through_tui_execute() {
    use kitchen::ledger::{Ledger, NewAgent, Role};
    use kitchen::tui::app::Act;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    // The pane gets the throwaway home: whatever the Claude in it runs stays in the lab.
    let (pane, tab) = lab_claude_in(&api, &lab_cwd(), &home_env(&cfg));
    let db = cfg.home.join(".state").join("ledger.sqlite");
    let ledger = Ledger::open(&db).unwrap();
    ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let bus = {
        let (stop, db, lock) = (
            stop.clone(),
            db.clone(),
            cfg.home.join(".state").join("bus.lock"),
        );
        std::thread::spawn(move || {
            let api = HerdrClient::from_env().unwrap();
            let ledger = Ledger::open(&db).unwrap();
            let opts = kitchen::bus::BusOpts {
                tick: Duration::from_secs(1),
                ..Default::default()
            };
            kitchen::bus::run(&api, &ledger, &lock, &stop, &opts).unwrap();
        })
    };
    api.agent_prompt(
        &pane,
        "Use the AskUserQuestion tool now to ask me 'Pick a color' with options 'red' and 'blue'. Do nothing else.",
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    let q = loop {
        if let Some(q) = ledger.human_queue().unwrap().into_iter().next() {
            break q;
        }
        assert!(
            Instant::now() < deadline,
            "no question filed: {}",
            api.read_visible(&pane, 30).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(300));
    };
    let out = kitchen::tui::runtime::execute(
        &ctx(&api, &ledger, &cfg, None),
        &Act::Answer {
            qid: q.id,
            reply: kitchen::commands::answer::Reply::Option(2),
        },
    )
    .unwrap();
    assert!(out.contains("answered"), "{out}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while ledger.has_open_question(q.agent_id).unwrap() {
        assert!(
            Instant::now() < deadline,
            "question not closed after the board's answer"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
    stop.store(true, Ordering::Relaxed);
    bus.join().unwrap();
    api.close_tab(&tab).unwrap();
}

/// `kitchen ask` end to end (spec: any agent §5.3): a Claude cook asks through the CLI, the
/// human answers, the bus delivers `Answer to #N` into the cook's pane once it rests.
#[test]
#[ignore]
fn lab_ask_round_trip() {
    use kitchen::ledger::{Ledger, NewAgent, QKind, QStatus, Role};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    // The pane runs this build's `kitchen` against the throwaway home.
    let mut env = home_env(&cfg);
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_kitchen"))
        .parent()
        .unwrap()
        .to_path_buf();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    env.insert("PATH".into(), path.to_string_lossy().into_owned());
    let (pane, tab) = lab_claude_with(
        &api,
        &lab_cwd(),
        &env,
        "claude --model haiku --allowedTools \"Bash(kitchen:*)\"",
    );
    let db = cfg.home.join(".state").join("ledger.sqlite");
    let ledger = Ledger::open(&db).unwrap();
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let bus = {
        let (stop, db, lock) = (
            stop.clone(),
            db.clone(),
            cfg.home.join(".state").join("bus.lock"),
        );
        std::thread::spawn(move || {
            let api = HerdrClient::from_env().unwrap();
            let ledger = Ledger::open(&db).unwrap();
            let opts = kitchen::bus::BusOpts {
                tick: Duration::from_secs(1),
                ..Default::default()
            };
            kitchen::bus::run(&api, &ledger, &lock, &stop, &opts).unwrap();
        })
    };
    api.agent_prompt(
        &pane,
        "Run this shell command exactly, then end your turn and wait: \
         kitchen ask \"Pick a color\" --option red --option blue",
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    let q = loop {
        if let Some(q) = ledger
            .human_queue()
            .unwrap()
            .into_iter()
            .find(|q| q.kind == QKind::Ask)
        {
            break q;
        }
        assert!(
            Instant::now() < deadline,
            "no ask filed: {}",
            api.read_visible(&pane, 30).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    assert_eq!((q.agent_id, q.text.as_str()), (cook, "Pick a color"));
    let out = kitchen::commands::answer::answer(
        &ctx(&api, &ledger, &cfg, None),
        q.id,
        kitchen::commands::answer::Reply::Option(2),
    )
    .unwrap();
    assert!(out.contains("once it rests"), "{out}");
    // The bus's own records first (closed, then the prompt logged a moment later), then the
    // pane: the answer must be in the agent's conversation, not only in the ledger.
    let answer = format!("Answer to #{} (Pick a color): blue", q.id);
    let deadline = Instant::now() + Duration::from_secs(120);
    while !ledger
        .prompts_to(cook)
        .unwrap()
        .iter()
        .any(|(_, t)| t.starts_with(&answer))
    {
        assert!(
            Instant::now() < deadline,
            "answer not delivered: {:?}",
            ledger.question(q.id).unwrap()
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    assert_eq!(
        ledger.question(q.id).unwrap().unwrap().status,
        QStatus::Closed
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let screen = api.read_visible(&pane, 60).unwrap_or_default();
        if screen.contains(&format!("Answer to #{}", q.id)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the answer is not in the pane:\n{screen}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    stop.store(true, Ordering::Relaxed);
    bus.join().unwrap();
    api.close_tab(&tab).unwrap();
}

/// Plan submit → approve 2 of 3 on the live session: assignments, gates and delivery.
#[test]
#[ignore]
fn lab_plan_approve_two_of_three() {
    use kitchen::commands::plan;
    use kitchen::ledger::{Decision, Ledger, NewAgent, Role};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    let (pane, tab) = lab_claude_in(&api, &lab_cwd(), &home_env(&cfg));
    let ledger = Ledger::open(&cfg.home.join(".state").join("ledger.sqlite")).unwrap();
    let sous_id = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Sous),
            pane_id: pane.clone(),
            name: "sous-lab".into(),
            ..Default::default()
        })
        .unwrap();
    let file = dir.path().join("plan.toml");
    std::fs::write(
        &file,
        "[[item]]\ntask = \"L-1\"\nshort = \"one\"\n[[item]]\ntask = \"L-2\"\nshort = \"two\"\n\
         [[item]]\ntask = \"L-3\"\nshort = \"three\"\n",
    )
    .unwrap();
    let out = plan::submit(&ctx(&api, &ledger, &cfg, Some(&pane)), &file).unwrap();
    let qid: i64 = out
        .trim_start_matches("plan #")
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let out = plan::decide(
        &ctx(&api, &ledger, &cfg, None),
        qid,
        Decision::Approve(vec![1, 2]),
    )
    .unwrap();
    assert!(
        out.contains("approved 2 of 3") && !out.contains("not delivered"),
        "{out}"
    );
    let sous = ledger.agent(sous_id).unwrap().unwrap();
    let t = cfg.tenant("lab").unwrap();
    for (task, ok) in [("L-1", true), ("L-2", true), ("L-3", false)] {
        let gate =
            kitchen::gates::check_spawn(&cfg, &ledger, t, Some(&sous), task, false, false, false);
        assert_eq!(gate.is_ok(), ok, "{task}: {gate:?}");
    }
    api.close_tab(&tab).unwrap();
}

/// A cook in a git worktree runs a subagent: the installed hook records a commis row.
#[test]
#[ignore]
fn lab_commis_row_from_worktree_cook() {
    use kitchen::ledger::{Ledger, NewAgent, Role};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str], cwd: &std::path::Path| {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"], &repo);
    std::fs::write(repo.join("a.txt"), "hi").unwrap();
    git(&["add", "."], &repo);
    git(
        &[
            "-c",
            "user.email=lab@example.com",
            "-c",
            "user.name=lab",
            "commit",
            "-qm",
            "init",
        ],
        &repo,
    );
    let cfg = lab_cfg(&dir.path().join("home"), &repo);
    kitchen::commands::hooks::install(&repo, std::path::Path::new(env!("CARGO_BIN_EXE_kitchen")))
        .unwrap();
    let wt = dir.path().join("wt");
    git(
        &[
            "worktree",
            "add",
            "-q",
            wt.to_str().unwrap(),
            "-b",
            "lab-commis",
        ],
        &repo,
    );
    kitchen::commands::hooks::copy_local_settings(&repo, &wt).unwrap();

    let (pane, tab) = lab_claude_in(&api, &wt, &home_env(&cfg));
    let ledger = Ledger::open(&cfg.home.join(".state").join("ledger.sqlite")).unwrap();
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "lab-cook".into(),
            ..Default::default()
        })
        .unwrap();
    api.agent_prompt(
        &pane,
        "Use the Task tool with the general-purpose subagent to list the files here, then stop.",
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(150);
    loop {
        let commis = ledger.commis_of_live_cooks().unwrap();
        let done = |c: &&kitchen::ledger::Agent| c.parent_id == Some(cook) && c.closed_at.is_some();
        if commis
            .iter()
            .any(|c| done(&c) && c.name == "general-purpose")
        {
            // Claude Code's own helper agents (empty type) must not show up as commis.
            assert!(commis.iter().all(|c| !c.name.is_empty()), "{commis:?}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no finished commis row; see {}",
            cfg.home.join(".state").join("hooks.log").display()
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    api.close_tab(&tab).unwrap();
}

/// An image paste from the board's message box: the clipboard's image is saved to a file and
/// the message carries its path, which a live Claude reads (spec
/// 2026-12-12-kitchen-image-paste, "One way for every box").
#[test]
#[ignore]
fn lab_image_paste() {
    use kitchen::commands::agent::message;
    use kitchen::ledger::{Ledger, NewAgent, Role};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    let (pane, tab) = lab_claude_in(&api, &lab_cwd(), &home_env(&cfg));
    let ledger = Ledger::open(&cfg.home.join(".state").join("ledger.sqlite")).unwrap();
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    // A red 64x64 bitmap in the clipboard.
    let ps = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
              $b = New-Object System.Drawing.Bitmap 64,64; \
              $g = [System.Drawing.Graphics]::FromImage($b); $g.Clear([System.Drawing.Color]::Red); $g.Dispose(); \
              [System.Windows.Forms.Clipboard]::SetImage($b)";
    let ok = std::process::Command::new("powershell")
        .args(["-NoProfile", "-STA", "-Command", ps])
        .status()
        .unwrap();
    assert!(ok.success(), "clipboard");
    let c = ctx(&api, &ledger, &cfg, None);
    let img = kitchen::clipboard::save_image(&dir.path().join("images")).unwrap();
    let text = format!(
        "[image: {}] what color is this image? answer in one word, upper case",
        img.display()
    );
    message(&c, cook, &text).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        // The visible screen can hold only blank rows under the answer: read the scrollback.
        let s = herdr(&["pane", "read", &pane, "--lines", "80"]);
        // The answer may come in the user's language (a global CLAUDE.md): `● Red`, `● КРАСНЫЙ`.
        let low = s.to_lowercase();
        if low.contains("● red") || low.contains("● красн") {
            break;
        }
        assert!(Instant::now() < deadline, "no answer:\n{s}");
        std::thread::sleep(Duration::from_millis(500));
    }
    api.close_tab(&tab).unwrap();
}

/// A multiSelect AskUserQuestion answered from the pass: a row checked by hand in the
/// pane is unchecked, two options and a text go, Submit is pressed; the agent reads them.
#[test]
#[ignore]
fn lab_multi_select_answer() {
    use kitchen::commands::answer::{Reply, answer};
    use kitchen::dialog::{Parsed, parse};
    use kitchen::ledger::{Ledger, NewAgent, QKind, Role};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    let (pane, tab) = lab_claude_in(&api, &lab_cwd(), &home_env(&cfg));
    let ledger = Ledger::open(&cfg.home.join(".state").join("ledger.sqlite")).unwrap();
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    api.agent_prompt(
        &pane,
        "Call AskUserQuestion once with ONE question, multiSelect true, header 'Bugs': 'Which to file?' \
         options 'alpha' (desc 'first'), 'beta' (desc 'second'), 'gamma' (desc 'third'). Do nothing else.",
    )
    .unwrap();
    let screen_until = |want: &dyn Fn(&str) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let s = api.read_visible(&pane, 30).unwrap();
            if want(&s) {
                return s;
            }
            assert!(Instant::now() < deadline, "not on screen:\n{s}");
            std::thread::sleep(Duration::from_millis(500));
        }
    };
    let multi = |s: &str| matches!(parse(s), Parsed::Dialog(d) if d.multi);
    let s = screen_until(&multi);
    // Checked by hand in Herdr before the answer.
    api.send_keys(&pane, &["2"]).unwrap();
    screen_until(&|s| matches!(parse(s), Parsed::Dialog(d) if d.checked == vec![2]));
    let q = ledger
        .open_question(kitchen::bus::new_question("lab".into(), cook, &parse(&s)))
        .unwrap();
    assert_eq!(ledger.question(q).unwrap().unwrap().kind, QKind::Multi);
    let reply = Reply::Many {
        options: vec![1, 3],
        text: Some("delta".into()),
    };
    let out = answer(&ctx(&api, &ledger, &cfg, None), q, reply).unwrap();
    assert!(out.contains("options 1, 3"), "{out}");
    // The tool result: `· <question, maybe translated> → alpha, gamma, delta`.
    let answered = |l: &str| l.contains(" → ") && l.contains("alpha");
    let s = screen_until(&|s| s.lines().any(answered));
    let line = s.lines().find(|l| answered(l)).unwrap();
    assert!(
        line.contains("alpha") && line.contains("gamma") && line.contains("delta"),
        "{line}"
    );
    assert!(!line.contains("beta"), "{line}");
    api.close_tab(&tab).unwrap();
}

/// A multiSelect tab of a tabbed dialog: its Submit row is `Next`; the answer moves the
/// dialog to its next tab, whose question goes on the pass.
#[test]
#[ignore]
fn lab_multi_select_tab_answer() {
    use kitchen::commands::answer::{Reply, answer};
    use kitchen::dialog::{Parsed, parse};
    use kitchen::ledger::{Ledger, NewAgent, QKind, Role};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    let (pane, tab) = lab_claude_in(&api, &lab_cwd(), &home_env(&cfg));
    let ledger = Ledger::open(&cfg.home.join(".state").join("ledger.sqlite")).unwrap();
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    api.agent_prompt(
        &pane,
        "Call AskUserQuestion once with TWO questions. Q1 multiSelect true, header 'Bugs': 'Which to file?' \
         options 'alpha', 'beta'. Q2 header 'Size': 'Pick a size' options 'small', 'big'. Do nothing else.",
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    let s = loop {
        let s = api.read_visible(&pane, 30).unwrap();
        if matches!(parse(&s), Parsed::Dialog(d) if d.multi) {
            break s;
        }
        assert!(Instant::now() < deadline, "no multiselect tab:\n{s}");
        std::thread::sleep(Duration::from_millis(500));
    };
    let q = ledger
        .open_question(kitchen::bus::new_question("lab".into(), cook, &parse(&s)))
        .unwrap();
    assert_eq!(ledger.question(q).unwrap().unwrap().kind, QKind::Multi);
    let out = answer(
        &ctx(&api, &ledger, &cfg, None),
        q,
        Reply::Many {
            options: vec![1, 2],
            text: None,
        },
    )
    .unwrap();
    assert!(out.contains("asks next"), "{out}");
    let next = ledger.open_questions().unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].kind, QKind::Dialog, "{:?}", next[0]);
    assert!(
        next[0].options.iter().any(|o| o.starts_with("small")),
        "{:?}",
        next[0].options
    );
    api.close_tab(&tab).unwrap();
}

/// A multi-line text pasted into the board's box stays in it whole: on Windows the paste
/// reaches the board as keys, and its first line break once sent the box (the rest went to
/// the board's hotkeys). The chef's first-message box on the top row, a lab home with no chef.
#[test]
#[ignore]
fn lab_paste_into_the_board() {
    // A paste of three lines or more shows as its token, which counts all its lines.
    let (s, _) = paste_into_the_board("Нік, доброго дня!\r\rПершій рядок листа.\rДякую!");
    assert!(
        s.contains("[Pasted text #1 +4 lines]"),
        "the paste is not whole in the box:\n{s}"
    );
}

/// A paste longer than what the console hands over at once (found live: 2000-key pastes ran as
/// hotkeys and closed the board).
#[test]
#[ignore]
fn lab_long_paste_into_the_board() {
    let lines: Vec<String> = (1..=80)
        .map(|i| format!("{i}. Рядок — «quit», “quote” • q - v, l; b\\h [x] 🙂 {i}"))
        .collect();
    let (s, log) = paste_into_the_board(&lines.join("\r"));
    println!("board.log:\n{log}\n{s}");
    assert!(
        s.contains("[Pasted text #1 +80 lines]"),
        "the paste is not whole in the box:\n{s}\n{log}"
    );
}

/// Opens a board in the lab, its first-message box for the chef, and sends `text` there: the
/// screen once the paste's token shows (20 s at most: a long paste takes seconds to arrive) and
/// the board's log.
fn paste_into_the_board(text: &str) -> (String, String) {
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    lab_pane(&api); // ensures the workspace
    let ws = api
        .snapshot()
        .unwrap()
        .workspace_by_label("lab-probe")
        .unwrap()
        .workspace_id
        .clone();
    let pane = api
        .tab_create(&ws, "lab-board", &cfg.home, &home_env(&cfg))
        .unwrap();
    let tab = api.snapshot().unwrap().pane(&pane).unwrap().tab_id.clone();
    api.send_text(&pane, &format!("& '{}' tui", env!("CARGO_BIN_EXE_kitchen")))
        .unwrap();
    api.send_keys(&pane, &["enter"]).unwrap();
    let screen_until = |what: &str, want: &dyn Fn(&str) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let s = api.read_visible(&pane, 60).unwrap();
            if want(&s) {
                return s;
            }
            assert!(Instant::now() < deadline, "{what}:\n{s}");
            std::thread::sleep(Duration::from_millis(300));
        }
    };
    screen_until("no board", &|s| s.contains("brigade") && s.contains("LAB"));
    std::thread::sleep(Duration::from_secs(1));
    api.send_keys(&pane, &["i"]).unwrap();
    // The panel's hint `i write to the chef` gives way to the open box.
    screen_until("no chef box", &|s| {
        s.contains("to the chef") && !s.contains("i write to the chef")
    });
    api.send_text(&pane, text).unwrap();
    let sent = Instant::now();
    let s = loop {
        std::thread::sleep(Duration::from_millis(500));
        let s = api.read_visible(&pane, 60).unwrap();
        if s.contains("[Pasted text") || sent.elapsed() > Duration::from_secs(20) {
            println!("after {:?}", sent.elapsed());
            break s;
        }
    };
    api.close_tab(&tab).unwrap();
    let log = std::fs::read_to_string(cfg.home.join(".state").join("board.log"));
    let log = log.unwrap_or_default();
    assert!(s.contains("to the chef"), "the box closed:\n{s}\n{log}");
    (s, log)
}

/// An image pasted into the pass's answer box: the board saves it to a file and the answer
/// typed into the dialog carries its path; the agent reads it. Run from a shell that shares
/// the desktop's clipboard (a sandboxed shell sees another one).
#[test]
#[ignore]
fn lab_image_path_in_a_dialog_answer() {
    use kitchen::commands::answer::{Reply, answer};
    use kitchen::dialog::{Parsed, parse};
    use kitchen::ledger::{Ledger, NewAgent, Role};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    let (pane, tab) = lab_claude_in(&api, &lab_cwd(), &home_env(&cfg));
    let ledger = Ledger::open(&cfg.home.join(".state").join("ledger.sqlite")).unwrap();
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    api.agent_prompt(
        &pane,
        "Call AskUserQuestion once with ONE question, header 'Color': 'What color is it?' \
         options 'blue' (desc 'b'), 'green' (desc 'g'). Do nothing else.",
    )
    .unwrap();
    let screen_until = |want: &dyn Fn(&str) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let s = api.read_visible(&pane, 30).unwrap();
            if want(&s) {
                return s;
            }
            assert!(Instant::now() < deadline, "not on screen:\n{s}");
            std::thread::sleep(Duration::from_millis(500));
        }
    };
    let s = screen_until(&|s| matches!(parse(s), Parsed::Dialog(_)));
    let q = ledger
        .open_question(kitchen::bus::new_question("lab".into(), cook, &parse(&s)))
        .unwrap();
    let ps = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
              $b = New-Object System.Drawing.Bitmap 64,64; \
              $g = [System.Drawing.Graphics]::FromImage($b); $g.Clear([System.Drawing.Color]::Red); $g.Dispose(); \
              [System.Windows.Forms.Clipboard]::SetImage($b)";
    let ok = std::process::Command::new("powershell")
        .args(["-NoProfile", "-STA", "-Command", ps])
        .status()
        .unwrap();
    assert!(ok.success(), "clipboard");
    let img = kitchen::clipboard::save_image(&dir.path().join("images")).unwrap();
    let text = format!(
        "[image: {}] what color is the image? one word",
        img.display()
    );
    answer(&ctx(&api, &ledger, &cfg, None), q, Reply::Text(text)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let s = herdr(&["pane", "read", &pane, "--lines", "80"]).to_lowercase();
        // The answer may come in the user's language (a global CLAUDE.md).
        if s.contains("● red") || s.contains("● красн") {
            break;
        }
        assert!(Instant::now() < deadline, "no answer:\n{s}");
        std::thread::sleep(Duration::from_millis(500));
    }
    api.close_tab(&tab).unwrap();
}

/// A Codex cook end to end (spec: any agent §5.5), launched with the adapter's own line: it
/// asks with `kitchen ask`, gets the answer, reports `done`; its tokens and context are in the
/// ledger. Spends the Codex quota of whoever runs it.
#[test]
#[ignore]
fn lab_codex_cook() {
    use kitchen::agent::AgentKind;
    use kitchen::ledger::{Ledger, NewAgent, QKind, Role};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let api = lab();
    let dir = tempfile::tempdir().unwrap();
    let cfg = lab_cfg(&dir.path().join("home"), &lab_cwd());
    // The pane runs this build's `kitchen` against the throwaway home.
    let mut env = home_env(&cfg);
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_kitchen"))
        .parent()
        .unwrap()
        .to_path_buf();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    env.insert("PATH".into(), path.to_string_lossy().into_owned());
    let db = cfg.home.join(".state").join("ledger.sqlite");
    let ledger = Ledger::open(&db).unwrap();
    let codex = kitchen::agent::codex::Codex;
    let line = codex
        .line(
            &ctx(&api, &ledger, &cfg, None),
            &kitchen::agent::Launch {
                role: Role::Cook,
                tenant: cfg.tenants.first(),
                cmd: &codex.default_cmd().unwrap(),
                name: "probe@lab",
                dir: &lab_cwd(),
                model: None,
                effort: Some("low"),
                resume: None,
                first: None,
            },
        )
        .unwrap();
    let (pane, tab) = lab_claude_with(&api, &lab_cwd(), &env, &line);
    let cook = ledger
        .register_agent(NewAgent {
            tenant: Some("lab".into()),
            role: Some(Role::Cook),
            pane_id: pane.clone(),
            name: "probe".into(),
            ..Default::default()
        })
        .unwrap();
    ledger.set_kind(cook, "codex").unwrap();
    ledger.create_task("lab", "LAB-1", "probe", cook).unwrap();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let bus = {
        let (stop, db, lock) = (
            stop.clone(),
            db.clone(),
            cfg.home.join(".state").join("bus.lock"),
        );
        std::thread::spawn(move || {
            let api = HerdrClient::from_env().unwrap();
            let ledger = Ledger::open(&db).unwrap();
            let opts = kitchen::bus::BusOpts {
                tick: Duration::from_secs(1),
                ..Default::default()
            };
            kitchen::bus::run(&api, &ledger, &lock, &stop, &opts).unwrap();
        })
    };
    let wait = |what: &str, ok: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(180);
        while !ok() {
            assert!(
                Instant::now() < deadline,
                "{what}:\n{}",
                api.read_visible(&pane, 40).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(500));
        }
    };
    api.agent_prompt(
        &pane,
        "Run this shell command exactly, then end your turn and wait for the answer: \
         kitchen ask \"Pick a color\" --option red --option blue. When the answer comes, name \
         the color and run: kitchen done",
    )
    .unwrap();
    let asked = || {
        let open = ledger.human_queue().unwrap();
        open.into_iter().find(|q| q.kind == QKind::Ask)
    };
    wait("no ask filed", &|| asked().is_some());
    kitchen::commands::answer::answer(
        &ctx(&api, &ledger, &cfg, None),
        asked().unwrap().id,
        kitchen::commands::answer::Reply::Option(2),
    )
    .unwrap();
    wait("the task is not done", &|| {
        ledger.task_of(cook).unwrap().unwrap().status == "done"
    });
    wait("no tokens in the ledger", &|| {
        let a = ledger.agent(cook).unwrap().unwrap();
        a.tokens > Some(0) && a.ctx_peak_k > Some(0) && a.model.is_some()
    });
    stop.store(true, Ordering::Relaxed);
    bus.join().unwrap();
    api.close_tab(&tab).unwrap();
}
