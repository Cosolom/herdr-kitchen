//! CLI verbs. Each takes a `Ctx` so it runs the same against Herdr or `FakeHerdr`.

pub mod accept;
pub mod adopt;
pub mod agent;
pub(crate) mod agent_settings;
pub mod answer;
pub mod ask;
pub mod assign;
pub mod autonomy;
pub mod decline;
pub mod done;
pub mod handoff;
pub mod hooks;
pub mod jobs;
pub mod notice;
pub mod order;
pub mod pass;
pub mod plain_question;
pub mod plan;
pub mod propose;
pub mod register;
pub mod rename;
pub mod setup;
pub mod spawn;
pub mod status;
pub mod steps;
pub mod wt;

use std::path::PathBuf;

use crate::config::Config;
use crate::herdr::HerdrApi;
use crate::ledger::{Agent, Ledger};

pub const PREAMBLE: &str = include_str!("../../templates/cook-preamble.md");
pub const RETRO_TEMPLATE: &str = include_str!("../../templates/retro.md");

/// A failure that maps to a specific process exit code.
#[derive(Debug, thiserror::Error)]
#[error("{msg}")]
pub struct ExitError {
    pub code: i32,
    pub msg: String,
}

pub fn exit(code: i32, msg: impl Into<String>) -> anyhow::Error {
    ExitError {
        code,
        msg: msg.into(),
    }
    .into()
}

pub struct Ctx<'a> {
    pub api: &'a dyn HerdrApi,
    pub ledger: &'a Ledger,
    pub cfg: &'a Config,
    /// `HERDR_PANE_ID` of the calling pane, if run inside Herdr.
    pub pane_id: Option<String>,
    pub state_dir: PathBuf,
    /// Where the agents' sessions are found.
    pub lookup: crate::agent::Lookup,
    pub cwd: PathBuf,
    /// Directory of the running `kitchen` binary; prepended to PATH in new panes.
    pub exe_dir: Option<PathBuf>,
}

impl<'a> Ctx<'a> {
    /// The bus acting on its own (inspector): no pane, so it acts as the human would, and
    /// signs what it sends itself.
    pub fn for_bus(
        api: &'a dyn HerdrApi,
        ledger: &'a Ledger,
        cfg: &'a Config,
        state_dir: PathBuf,
    ) -> Ctx<'a> {
        Ctx {
            api,
            ledger,
            cfg,
            pane_id: None,
            state_dir,
            lookup: Default::default(),
            cwd: cfg.home.clone(),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Into::into)),
        }
    }
}

impl Ctx<'_> {
    /// The live kitchen agent bound to the calling pane.
    pub fn caller(&self) -> anyhow::Result<Option<Agent>> {
        match &self.pane_id {
            Some(p) => self.ledger.agent_by_pane(p),
            None => Ok(None),
        }
    }

    /// Who is acting, as an agent's thread labels it: `you` (the human, the board), `chef`,
    /// `sous <tenant>`, or the calling agent's name.
    pub fn sender(&self) -> anyhow::Result<String> {
        Ok(match self.caller()? {
            None => "you".into(),
            Some(a) => sender_of(&a),
        })
    }

    /// Prompt an agent and log it (`prompt` event: agent, sender, text), so the agent's thread
    /// on the board can tell who wrote each turn. An asleep agent (its pane there, Claude gone)
    /// is woken with its own session first, so the text never lands in a bare shell.
    pub fn prompt(&self, to: &Agent, from: &str, text: &str) -> anyhow::Result<()> {
        // An agent that cannot resume needs no session: waking starts it anew with its role.
        let wakes = to.session_id.is_some() || !crate::agent::of(to).resumes();
        if wakes && agent::asleep(self, to)? == Some(true) {
            agent::wake(self, to.id)?;
            crate::herdr::wait_agent_ready(
                self.api,
                &to.pane_id,
                agent::WAKE_WAIT,
                std::time::Duration::from_millis(500),
            )?;
        }
        self.api.agent_prompt(&to.pane_id, text)?;
        log_prompt(self.ledger, to.id, from, text)
    }

    /// `prompt`, or, while the agent waits on a dialog (Herdr refuses a prompt to a blocked
    /// pane), a queued message the bus sends once the dialog is answered (ledger `outbox`).
    /// Behind an earlier queued message it queues too, so they arrive in order.
    pub fn prompt_or_queue(&self, to: &Agent, from: &str, text: &str) -> anyhow::Result<Delivery> {
        let blocked = || {
            self.api
                .snapshot()
                .ok()
                .and_then(|s| s.pane(&to.pane_id).map(|p| p.agent_status))
                == Some(crate::herdr::AgentStatus::Blocked)
        };
        if self.ledger.queued_prompts(Some(to.id))?.is_empty() && !blocked() {
            match self.prompt(to, from, text) {
                Ok(()) => return Ok(Delivery::Sent),
                Err(e) if is_blocked(&e) => {}
                Err(e) => return Err(e),
            }
        }
        self.ledger.queue_prompt(to.id, from, text)?;
        self.ledger.log_event(
            "prompt_queued",
            &serde_json::json!({"agent": to.id, "from": from}),
        )?;
        Ok(Delivery::Queued)
    }

    /// Refuse when called from any kitchen agent's pane. "Human" is a shell without
    /// `HERDR_PANE_ID` or a pane that is not a live kitchen agent (the board, a plain shell).
    pub fn require_human(&self) -> anyhow::Result<()> {
        match self.caller()? {
            Some(a) => anyhow::bail!(
                "only the human can do this (called from {} {})",
                a.role.as_str(),
                a.name
            ),
            None => Ok(()),
        }
    }

    /// Like `require_human`, but the chef may act too: it is the human's delegate in chat.
    pub fn require_human_or_chef(&self) -> anyhow::Result<()> {
        match self.caller()? {
            Some(a) if a.role != crate::ledger::Role::Chef => {
                anyhow::bail!(
                    "only the human can do this (called from {} {})",
                    a.role.as_str(),
                    a.name
                )
            }
            _ => Ok(()),
        }
    }
}

/// What became of a message (`Ctx::prompt_or_queue`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    /// The agent waits on a dialog: the bus sends it once the dialog is answered.
    Queued,
}

impl Delivery {
    /// What a command's output adds about a message to the sous: nothing once it is sent.
    pub fn sous_note(self) -> &'static str {
        match self {
            Delivery::Sent => "",
            Delivery::Queued => {
                "; the sous waits on a dialog: the message is queued until it is answered"
            }
        }
    }
}

/// Herdr refused a prompt because the agent waits on a dialog.
pub fn is_blocked(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("agent_blocked")
}

/// How an agent signs the prompts it sends: `chef`, `sous <tenant>`, or its name.
pub fn sender_of(a: &Agent) -> String {
    match a.role {
        crate::ledger::Role::Chef => "chef".into(),
        crate::ledger::Role::Sous => format!("sous {}", a.tenant.as_deref().unwrap_or("?")),
        _ => a.name.clone(),
    }
}

/// The name of an agent's Claude session, as its tab reads: `chef`, `sous@acme`,
/// `ACME-1 seo@acme`. `None` for a commis (it has no session of its own).
pub fn session_name(a: &Agent) -> Option<String> {
    let tenant = a.tenant.as_deref().unwrap_or("?");
    match a.role {
        crate::ledger::Role::Chef => Some("chef".into()),
        crate::ledger::Role::Sous => Some(agent_tab("sous", tenant)),
        crate::ledger::Role::Cook => Some(agent_tab(&a.name, tenant)),
        _ => None,
    }
}

/// A launch line with the session's display name (`--name`), unless it names one already.
pub(crate) fn with_name(line: String, name: &str) -> String {
    let has = line
        .split_whitespace()
        .any(|w| w == "-n" || w == "--name" || w.starts_with("--name="));
    if has {
        line
    } else {
        format!("{line} --name {}", shell_quote(name))
    }
}

/// Record a prompt that reached an agent (see `Ctx::prompt`).
pub fn log_prompt(
    ledger: &crate::ledger::Ledger,
    agent: i64,
    from: &str,
    text: &str,
) -> anyhow::Result<()> {
    ledger.log_event(
        "prompt",
        &serde_json::json!({"agent": agent, "from": from, "text": text}),
    )
}

/// Environment for a pane kitchen opens: kitchen home, tenant, and `kitchen` on PATH.
/// The Herdr tab of a tenant's agent: `<name>@<tenant>` (`sous@acme`, `security@nova`), so
/// Herdr's agent lists and notifications tell tenants apart.
pub fn agent_tab(name: &str, tenant: &str) -> String {
    format!("{name}@{tenant}")
}

pub fn pane_env(ctx: &Ctx, tenant: Option<&str>) -> std::collections::BTreeMap<String, String> {
    let mut env = std::collections::BTreeMap::from([(
        "KITCHEN_HOME".to_string(),
        ctx.cfg.home.display().to_string(),
    )]);
    if let Some(t) = tenant {
        env.insert("KITCHEN_TENANT".into(), t.to_string());
    }
    // Agents and the bus in the pane must open this very ledger: always pass the state dir,
    // absolute (the pane starts elsewhere, and the Herdr server's env may carry another one).
    let state = std::path::absolute(&ctx.state_dir).unwrap_or_else(|_| ctx.state_dir.clone());
    env.insert("KITCHEN_STATE_DIR".into(), state.display().to_string());
    if let Some(dir) = &ctx.exe_dir {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let path = std::env::var("PATH").unwrap_or_default();
        env.insert("PATH".into(), format!("{}{sep}{path}", dir.display()));
    }
    env
}

/// Quote one argument for the pane's shell (PowerShell on Windows, POSIX sh elsewhere).
/// PowerShell takes the typographic `‘ ’ ‚ ‛` as single quotes too, so they are doubled.
pub fn shell_quote(s: &str) -> String {
    if cfg!(windows) {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('\'');
        for c in s.chars() {
            if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') {
                out.push(c);
            }
            out.push(c);
        }
        out.push('\'');
        out
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// A value that is safe to type unquoted into a shell (model names and the like).
pub fn safe_token(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._:".contains(c))
}

/// Replace `{key}` placeholders.
pub fn render(template: &str, vars: &[(&str, &str)]) -> String {
    vars.iter().fold(template.to_string(), |acc, (k, v)| {
        acc.replace(&format!("{{{k}}}"), v)
    })
}

#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use crate::config::{Defaults, Tenant};
    use crate::herdr::fake::FakeHerdr;
    use crate::ledger::{NewAgent, Role};

    pub struct Kit {
        pub api: FakeHerdr,
        pub ledger: Ledger,
        pub cfg: Config,
        pub dir: tempfile::TempDir,
    }

    impl Kit {
        pub fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("repo-t");
            std::fs::create_dir_all(&root).unwrap();
            let cfg = Config {
                home: dir.path().join("home"),
                // The thresholds most tests were written with.
                defaults: Defaults {
                    retro_ctx_threshold_k: 200,
                    ctx_warn_k: vec![200, 250],
                    ..Defaults::default()
                },
                tenants: vec![Tenant {
                    id: "t".into(),
                    workspace: "ws-t".into(),
                    root,
                    priority: 1,
                    daily_budget_usd: 10.0,
                    max_cooks: 3,
                    autonomy: None,
                    allow: None,
                    retro_ctx_threshold_k: None,
                    ctx_warn_k: None,
                    tracker_skill: None,
                    task_prefix: None,
                    group: None,
                    about: None,
                    title: None,
                    badge: None,
                    color: None,
                    checks: None,
                    cook_cmd: None,
                    subtasks_cmd: None,
                    subtasks_every: None,
                    agent_settings: None,
                    language: None,
                    notice_remind: None,
                    order_remind: None,
                    close_accepted: None,
                    repos: vec![],
                    step_templates: Default::default(),
                    profiles: Default::default(),
                    agent: None,
                    model: None,
                    effort: None,
                    cook: None,
                }],
                prices: Default::default(),
                phone: None,
                claude_dir: None,
            };
            let api = FakeHerdr::new();
            api.add_workspace("w1", "ws-t");
            Self {
                api,
                ledger: Ledger::open_memory().unwrap(),
                cfg,
                dir,
            }
        }

        pub fn ctx(&self, pane: Option<&str>) -> Ctx<'_> {
            Ctx {
                api: &self.api,
                ledger: &self.ledger,
                cfg: &self.cfg,
                pane_id: pane.map(String::from),
                state_dir: self.dir.path().join("state"),
                lookup: crate::agent::Lookup::under(&self.dir.path().join("projects")),
                cwd: self.cfg.tenants[0].root.clone(),
                exe_dir: None,
            }
        }

        pub fn agent(&self, role: Role, pane: &str) -> i64 {
            self.api
                .add_pane(pane, "w1", crate::herdr::AgentStatus::Idle);
            self.ledger
                .register_agent(NewAgent {
                    tenant: Some("t".into()),
                    role: Some(role),
                    pane_id: pane.into(),
                    name: format!("{}-{pane}", role.as_str()),
                    task_id: (role == Role::Cook).then(|| "T-1".to_string()),
                    ..Default::default()
                })
                .unwrap()
        }
    }

    pub fn exit_code(e: &anyhow::Error) -> Option<i32> {
        e.downcast_ref::<ExitError>().map(|x| x.code)
    }

    #[test]
    fn pane_env_carries_a_custom_state_dir() {
        let k = Kit::new();
        let mut c = k.ctx(None);
        let env = pane_env(&c, None);
        assert_eq!(
            env.get("KITCHEN_STATE_DIR").map(String::as_str),
            Some(c.state_dir.display().to_string().as_str())
        );
        // Always set, even for the default (a server env must not override it), and absolute
        // (the pane starts in another directory).
        c.state_dir = crate::config::state_dir_from(&c.cfg.home, None);
        assert!(pane_env(&c, None).contains_key("KITCHEN_STATE_DIR"));
        c.state_dir = PathBuf::from("rel-state");
        let got = PathBuf::from(pane_env(&c, None)["KITCHEN_STATE_DIR"].clone());
        assert!(
            got.is_absolute() && got.ends_with("rel-state"),
            "{}",
            got.display()
        );
    }

    #[test]
    fn pane_env_puts_kitchen_on_path() {
        let k = Kit::new();
        let mut c = k.ctx(None);
        let env = pane_env(&c, Some("t"));
        assert_eq!(env.get("KITCHEN_TENANT").map(String::as_str), Some("t"));
        assert!(env.contains_key("KITCHEN_HOME"));
        assert!(
            !env.contains_key("PATH"),
            "no exe dir known → PATH untouched"
        );
        c.exe_dir = Some(PathBuf::from("C:/kitchen/bin"));
        let env = pane_env(&c, None);
        let path = env.get("PATH").unwrap();
        assert!(path.starts_with("C:/kitchen/bin"), "{path}");
        assert!(!env.contains_key("KITCHEN_TENANT"));
    }
}
