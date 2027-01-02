//! `kitchen.toml` configuration: defaults plus one entry per tenant.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// A kind of task's steps (spec 2026-12-10-kitchen-names-and-steps §5.1): `when` tells the
/// sous and the cook when it fits; a step is a string (optional) or `{ title, required }`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepTemplate {
    pub when: String,
    #[serde(deserialize_with = "de_steps")]
    pub steps: Vec<crate::ledger::StepIn>,
}

/// The built-in template without steps.
pub const NO_STEPS: &str = "none";

fn de_steps<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<crate::ledger::StepIn>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Plain(String),
        Full {
            title: String,
            #[serde(default)]
            required: bool,
            /// The work itself: the cook splits it into its own steps before starting it.
            #[serde(default)]
            split: bool,
        },
    }
    Ok(Vec::<Raw>::deserialize(d)?
        .into_iter()
        .map(|r| match r {
            Raw::Plain(title) => crate::ledger::StepIn {
                title,
                required: false,
                split: false,
            },
            Raw::Full {
                title,
                required,
                split,
            } => crate::ledger::StepIn {
                title,
                required,
                split,
            },
        })
        .collect())
}

fn check_templates(t: &std::collections::BTreeMap<String, StepTemplate>) -> anyhow::Result<()> {
    for (name, tpl) in t {
        if name == NO_STEPS {
            anyhow::bail!("step template \"{name}\" is built in (no steps); pick another name");
        }
        if tpl.steps.is_empty() {
            anyhow::bail!("step template \"{name}\" has no steps");
        }
        if tpl.steps.iter().any(|s| s.title.trim().is_empty()) {
            anyhow::bail!("step template \"{name}\" has a step without a title");
        }
    }
    Ok(())
}

/// How much a sous may do without the human.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Autonomy {
    /// Hire cooks only for tasks the human assigned.
    Command,
    /// Post a staffing plan to the pass and hire after approval.
    Plan,
    /// Take tracker tasks on its own, within limits.
    Auto,
}

impl Autonomy {
    pub fn as_str(self) -> &'static str {
        match self {
            Autonomy::Command => "command",
            Autonomy::Plan => "plan",
            Autonomy::Auto => "auto",
        }
    }
}

impl std::str::FromStr for Autonomy {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> anyhow::Result<Self> {
        Ok(match s {
            "command" => Autonomy::Command,
            "plan" => Autonomy::Plan,
            "auto" => Autonomy::Auto,
            other => anyhow::bail!("autonomy must be command, plan or auto (got {other:?})"),
        })
    }
}

/// Settings every tenant inherits unless it overrides them.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Defaults {
    /// Command that launches a sous or cook agent in a pane; unset: the agent's own default.
    pub agent_cmd: Option<Vec<String>>,
    /// Command that launches a cook; falls back to `agent_cmd`. Use it for a lean cook profile.
    pub cook_cmd: Option<Vec<String>>,
    /// Peak context (thousands of tokens) at which a cook must write a retro.
    pub retro_ctx_threshold_k: u32,
    /// Context sizes (thousands of tokens) a cook is warned at, once each, rising; `[]`: never.
    pub ctx_warn_k: Vec<u32>,
    pub autonomy: Autonomy,
    /// What agents do without asking (`hire`, `server-read`, `ship`, `server-write`; spec
    /// 2026-12-31-kitchen-standing-permissions). Empty: they ask about everything.
    pub allow: Vec<crate::allow::Allow>,
    /// Default card style in the TUI: 'a', 'b' or 'c'.
    pub card_style: char,
    /// Event kinds that raise a Herdr notification.
    pub notify: Vec<String>,
    /// Claude Code settings every agent starts with (`--settings`), for the keys the user and
    /// the project leave unset. Absent: Concise output. `{}` turns it off.
    pub agent_settings: toml::Table,
    /// The language of what a human reads (`ru` | `en`); unset: kitchen writes English and
    /// agents follow the human.
    pub language: Option<crate::lang::Lang>,
    /// A notice (`kitchen notice`) unread this long goes to the top of the pass (`4h`).
    pub notice_remind: String,
    /// An order (`kitchen order`) nothing was heard of this long reads "no news", and its sous is
    /// reminded (`4h`; one that waits on somebody else: a day at least).
    pub order_remind: String,
    /// An accepted cook nobody came back to is closed after this long (`4h`; `off`: never).
    pub close_accepted: String,
    /// Step templates every tenant sees (a tenant's own of the same name win).
    pub step_templates: std::collections::BTreeMap<String, StepTemplate>,
    /// Cook profiles besides `full` (a tenant's own of the same name win).
    pub profiles: crate::profiles::Profiles,
    /// The agent the chef, the sous and the cooks run (`claude` when unset), its model and
    /// reasoning effort.
    pub agent: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The cooks' own agent, command, model and effort.
    pub cook: Option<RoleCfg>,
}

/// A role's agent settings (`[defaults.cook]`, `[tenant.cook]`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleCfg {
    pub agent: Option<String>,
    pub cmd: Option<Vec<String>>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// The agent a role runs, its command, model and effort, resolved together (`Config::resolve`).
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub kind: String,
    pub cmd: Vec<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            agent_cmd: None,
            cook_cmd: None,
            retro_ctx_threshold_k: 300,
            ctx_warn_k: vec![300, 350],
            autonomy: Autonomy::Command,
            allow: vec![],
            card_style: 'c',
            notify: ["question", "cook_done", "cook_idle", "check_fail"]
                .map(String::from)
                .to_vec(),
            agent_settings: toml::Table::from_iter([(
                "outputStyle".to_string(),
                toml::Value::String("Concise".into()),
            )]),
            language: None,
            notice_remind: "4h".into(),
            order_remind: "4h".into(),
            close_accepted: "4h".into(),
            step_templates: Default::default(),
            profiles: Default::default(),
            agent: None,
            model: None,
            effort: None,
            cook: None,
        }
    }
}

fn default_priority() -> u32 {
    10
}
fn default_budget() -> f64 {
    50.0
}
fn default_max_cooks() -> u32 {
    3
}

/// One project managed by its own sous in its own Herdr workspace.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tenant {
    pub id: String,
    /// Herdr workspace label.
    pub workspace: String,
    /// Repository root; cooks run here or in worktrees below it.
    pub root: PathBuf,
    /// Lower number = higher priority on the pass.
    #[serde(default = "default_priority")]
    pub priority: u32,
    #[serde(default = "default_budget")]
    pub daily_budget_usd: f64,
    #[serde(default = "default_max_cooks")]
    pub max_cooks: u32,
    #[serde(default)]
    pub autonomy: Option<Autonomy>,
    /// Replaces `defaults.allow` for this tenant; `[]` asks about everything.
    #[serde(default)]
    pub allow: Option<Vec<crate::allow::Allow>>,
    #[serde(default)]
    pub retro_ctx_threshold_k: Option<u32>,
    /// Replaces `defaults.ctx_warn_k`.
    #[serde(default)]
    pub ctx_warn_k: Option<Vec<u32>>,
    /// Name of the tenant's own tracker skill (youtrack, clickup, ...).
    #[serde(default)]
    pub tracker_skill: Option<String>,
    /// The tracker's standard task prefix (`ACME`): `kitchen assign` turns a bare number into
    /// `ACME-123` (spec 2026-12-12-kitchen-intake). Unset: the sous finds the full id.
    #[serde(default)]
    pub task_prefix: Option<String>,
    /// The board's group: the brigade's top bar can hide a group's tenants (spec
    /// 2026-12-09-kitchen-groups). Display only; nothing else reads it.
    #[serde(default)]
    pub group: Option<String>,
    /// One line about the tenant under its name on the board's cards (`Acme Store · YouTrack`).
    #[serde(default)]
    pub about: Option<String>,
    /// The tenant's full name (`Marketplace`): the board's tenant strip shows it in the full
    /// style (spec 2026-12-14-kitchen-tenant-strip). Default: the id.
    #[serde(default)]
    pub title: Option<String>,
    /// Board badge: up to three letters (default: a three-letter code from the id).
    #[serde(default)]
    pub badge: Option<String>,
    /// Board badge color, `#rrggbb` (default: a palette color by tenant order).
    #[serde(default)]
    pub color: Option<String>,
    /// Optional path to the tenant's checks file (phase 3).
    #[serde(default)]
    pub checks: Option<PathBuf>,
    /// Per-tenant cook launch command; overrides `defaults.cook_cmd`.
    #[serde(default)]
    pub cook_cmd: Option<Vec<String>>,
    /// Script that prints a cook task's subtasks as JSON (argv, run in `root`).
    #[serde(default)]
    pub subtasks_cmd: Option<Vec<String>>,
    /// How often `subtasks_cmd` runs per task (`5m` by default, at least `1m`).
    #[serde(default)]
    pub subtasks_every: Option<String>,
    /// Laid over `defaults.agent_settings` key by key for this tenant's sous and cooks;
    /// `{}` turns them off for this tenant.
    #[serde(default)]
    pub agent_settings: Option<toml::Table>,
    /// Overrides `defaults.language` for this tenant's pass texts and agents.
    #[serde(default)]
    pub language: Option<crate::lang::Lang>,
    /// Overrides `defaults.notice_remind`.
    #[serde(default)]
    pub notice_remind: Option<String>,
    /// Overrides `defaults.order_remind`.
    #[serde(default)]
    pub order_remind: Option<String>,
    /// Overrides `defaults.close_accepted`.
    #[serde(default)]
    pub close_accepted: Option<String>,
    /// Git repos with the tenant's code besides `root`; a trailing `/*` means every direct
    /// subdirectory that is a repo (spec 2026-12-05-kitchen-worktrees §1).
    #[serde(default)]
    pub repos: Vec<String>,
    /// The tenant's own step templates; one named like a default replaces it.
    #[serde(default)]
    pub step_templates: std::collections::BTreeMap<String, StepTemplate>,
    /// The tenant's own cook profiles; one named like a default replaces it.
    #[serde(default)]
    pub profiles: crate::profiles::Profiles,
    /// The agent of this tenant's sous (and cooks, unless `[tenant.cook]` names another), its
    /// model and effort; unset: the defaults'.
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// This tenant's cooks' agent, command, model and effort.
    #[serde(default)]
    pub cook: Option<RoleCfg>,
}

/// The shortest allowed `subtasks_every`.
pub const SUBTASKS_MIN_EVERY: std::time::Duration = std::time::Duration::from_secs(60);
const SUBTASKS_DEFAULT_EVERY: std::time::Duration = std::time::Duration::from_secs(300);

impl Tenant {
    /// How often the subtasks script runs. `load` has already checked the value.
    pub fn subtasks_every(&self) -> std::time::Duration {
        self.subtasks_every
            .as_deref()
            .and_then(|s| crate::inspector::config::parse_duration(s).ok())
            .unwrap_or(SUBTASKS_DEFAULT_EVERY)
    }

    fn check_subtasks(&self) -> anyhow::Result<()> {
        if self.subtasks_cmd.as_ref().is_some_and(|c| c.is_empty()) {
            anyhow::bail!("tenant {}: subtasks_cmd is empty", self.id);
        }
        if let Some(s) = &self.subtasks_every {
            let d = crate::inspector::config::parse_duration(s)
                .map_err(|e| anyhow::anyhow!("tenant {}: subtasks_every: {e:#}", self.id))?;
            if d < SUBTASKS_MIN_EVERY {
                anyhow::bail!("tenant {}: subtasks_every {s:?} is below 1m", self.id);
            }
        }
        Ok(())
    }

    pub fn autonomy(&self, d: &Defaults) -> Autonomy {
        self.autonomy.unwrap_or(d.autonomy)
    }

    pub fn retro_threshold_k(&self, d: &Defaults) -> u32 {
        self.retro_ctx_threshold_k
            .unwrap_or(d.retro_ctx_threshold_k)
    }
}

/// The file's top level. Unknown keys are refused: a typo (`[[tenants]]`) would otherwise load
/// as zero tenants.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    #[serde(default)]
    defaults: Defaults,
    #[serde(default, rename = "tenant")]
    tenants: Vec<Tenant>,
    /// The chef's `[[job]]` tables, parsed by `inspector::config`.
    #[serde(default, rename = "job")]
    _jobs: Option<toml::Value>,
    #[serde(default)]
    prices: Prices,
    #[serde(default)]
    phone: Option<Phone>,
}

/// `[phone]`: the pass as a web page for the author's phone, over Tailscale (`crate::phone`).
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Phone {
    /// The only Tailscale login that gets in.
    pub login: String,
    /// The port on 127.0.0.1 that `tailscale serve` points at.
    #[serde(default = "phone_port")]
    pub port: u16,
}

fn phone_port() -> u16 {
    8790
}

/// What a model costs, USD per million tokens.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub input: f64,
    pub cached_input: f64,
    pub output: f64,
}

/// `[prices."<model>"]`: what kitchen estimates the cost of an agent with, when nothing
/// reports it (Codex). Claude Code's cost comes from its status line.
#[derive(Debug, Clone, Deserialize, PartialEq, Default)]
#[serde(transparent)]
pub struct Prices(pub std::collections::BTreeMap<String, Price>);

impl Prices {
    /// The cost of a session so far; `None` (unknown, not zero) before its first response or
    /// when one of its models has no price.
    pub fn cost(&self, u: &crate::transcript::Usage) -> Option<f64> {
        if u.by_model.is_empty() {
            return None;
        }
        u.by_model.iter().try_fold(0.0, |sum, (model, t)| {
            let p = self.0.get(model)?;
            let usd = t.input as f64 * p.input
                + t.cached as f64 * p.cached_input
                + t.output as f64 * p.output;
            Some(sum + usd / 1e6)
        })
    }
}

/// Loaded `kitchen.toml` plus the home directory it came from.
#[derive(Debug, Clone)]
pub struct Config {
    pub home: PathBuf,
    pub defaults: Defaults,
    pub tenants: Vec<Tenant>,
    pub prices: Prices,
    pub phone: Option<Phone>,
    /// Claude Code's user config directory (`CLAUDE_CONFIG_DIR`, else `~/.claude`); `None`
    /// skips the user settings (tests).
    pub claude_dir: Option<PathBuf>,
}

/// One level of the resolution chain: what it names.
struct Level<'a> {
    agent: Option<&'a str>,
    cmd: Option<&'a [String]>,
    model: Option<&'a str>,
    effort: Option<&'a str>,
}

impl Config {
    /// The agent, command, model and effort `role` runs with in `tenant` (`None`: the chef).
    /// Levels, most specific first: `[tenant.cook]`, the tenant, `[defaults.cook]`, the defaults
    /// (a sous: the tenant, the defaults; the chef: the defaults). The first level naming an
    /// `agent` fixes the kind (else `claude`). A level's command, model and effort belong to the
    /// agent named at that level or at the nearest less specific one (else `claude`), and count
    /// only for that kind: `[defaults] agent_cmd = ["claude"]` never launches a codex sous.
    pub fn resolve(
        &self,
        role: crate::ledger::Role,
        tenant: Option<&Tenant>,
    ) -> anyhow::Result<Resolved> {
        use crate::ledger::Role;
        let d = &self.defaults;
        let cook = role == Role::Cook;
        fn table(r: Option<&RoleCfg>) -> Option<Level<'_>> {
            r.map(|r| Level {
                agent: r.agent.as_deref(),
                cmd: r.cmd.as_deref(),
                model: r.model.as_deref(),
                effort: r.effort.as_deref(),
            })
        }
        let mut levels: Vec<Level> = Vec::new();
        if role != Role::Chef {
            if let Some(t) = tenant {
                if cook {
                    levels.extend(table(t.cook.as_ref()));
                }
                levels.push(Level {
                    agent: t.agent.as_deref(),
                    cmd: if cook { t.cook_cmd.as_deref() } else { None },
                    model: t.model.as_deref(),
                    effort: t.effort.as_deref(),
                });
            }
            if cook {
                levels.extend(table(d.cook.as_ref()));
            }
        }
        levels.push(Level {
            agent: d.agent.as_deref(),
            cmd: None,
            model: d.model.as_deref(),
            effort: d.effort.as_deref(),
        });
        // The defaults' commands: `cook_cmd` (a cook) before `agent_cmd`, both at the defaults.
        let mut cmds: Vec<(usize, &[String])> = Vec::new();
        for (i, l) in levels.iter().enumerate() {
            cmds.extend(l.cmd.map(|c| (i, c)));
        }
        let last = levels.len() - 1;
        if cook {
            cmds.extend(d.cook_cmd.as_deref().map(|c| (last, c)));
        }
        cmds.extend(d.agent_cmd.as_deref().map(|c| (last, c)));
        // The agent a level's settings belong to.
        let owner = |i: usize| levels[i..].iter().find_map(|l| l.agent).unwrap_or("claude");
        let kind = owner(0).to_string();
        let mine = |i: &usize| owner(*i) == kind;
        let cmd = match cmds.iter().find(|(i, _)| mine(i)) {
            Some((_, c)) => c.to_vec(),
            None => crate::agent::default_cmd(&kind).ok_or_else(|| {
                let who = match tenant {
                    Some(t) if role != Role::Chef => format!("{} of {}", role.as_str(), t.id),
                    _ => "the chef".to_string(),
                };
                anyhow::anyhow!(
                    "{who} runs agent {kind:?}, which has no default command: set its cmd"
                )
            })?,
        };
        let ours: Vec<&Level> = (0..levels.len())
            .filter(|i| mine(i))
            .map(|i| &levels[i])
            .collect();
        let model = ours.iter().find_map(|l| l.model).map(str::to_string);
        let effort = ours.iter().find_map(|l| l.effort).map(str::to_string);
        Ok(Resolved {
            kind: kind.clone(),
            cmd,
            model,
            effort,
        })
    }

    /// The step templates `tenant` sees: the defaults, its own replacing those of a name.
    pub fn templates(&self, tenant: &str) -> std::collections::BTreeMap<String, StepTemplate> {
        let mut out = self.defaults.step_templates.clone();
        if let Some(t) = self.tenants.iter().find(|t| t.id == tenant) {
            out.extend(t.step_templates.clone());
        }
        out
    }

    /// The profiles `tenant`'s cooks may start with besides `full`: the defaults, its own replacing
    /// those of a name, only those for the agent its cooks run.
    pub fn profiles(&self, tenant: &Tenant) -> crate::profiles::Profiles {
        let mut out = self.defaults.profiles.clone();
        out.extend(tenant.profiles.clone());
        let kind = self
            .resolve(crate::ledger::Role::Cook, Some(tenant))
            .map(|r| r.kind)
            .unwrap_or_default();
        out.retain(|_, p| p.agent == kind);
        out
    }

    /// The context sizes a cook of `tenant` is warned at (thousands of tokens, rising).
    pub fn ctx_warn_k(&self, tenant: &str) -> &[u32] {
        self.tenants
            .iter()
            .find(|t| t.id == tenant)
            .and_then(|t| t.ctx_warn_k.as_deref())
            .unwrap_or(&self.defaults.ctx_warn_k)
    }

    /// What `tenant`'s agents do without asking: its own list, else the defaults'.
    pub fn allow(&self, tenant: &str) -> &[crate::allow::Allow] {
        self.tenants
            .iter()
            .find(|t| t.id == tenant)
            .and_then(|t| t.allow.as_deref())
            .unwrap_or(&self.defaults.allow)
    }

    /// The language set for `tenant` (or the defaults'), if any.
    pub fn language(&self, tenant: Option<&str>) -> Option<crate::lang::Lang> {
        tenant
            .and_then(|id| self.tenants.iter().find(|t| t.id == id))
            .and_then(|t| t.language)
            .or(self.defaults.language)
    }

    /// The language kitchen writes `tenant`'s pass texts in (English when unset).
    pub fn lang(&self, tenant: &str) -> crate::lang::Lang {
        self.language(Some(tenant)).unwrap_or_default()
    }

    /// How long a notice of `tenant` may stay unread before it goes to the top of the pass.
    /// `load` has already checked the values.
    pub fn notice_remind(&self, tenant: &str) -> std::time::Duration {
        let own = self.tenants.iter().find(|t| t.id == tenant);
        let set = own
            .and_then(|t| t.notice_remind.as_deref())
            .unwrap_or(&self.defaults.notice_remind);
        parse_remind(set).unwrap_or(std::time::Duration::from_secs(4 * 3600))
    }

    /// How long an order of `tenant` may stay without news. `load` has already checked the values.
    pub fn order_remind(&self, tenant: &str) -> std::time::Duration {
        let own = self.tenants.iter().find(|t| t.id == tenant);
        let set = own
            .and_then(|t| t.order_remind.as_deref())
            .unwrap_or(&self.defaults.order_remind);
        parse_wait("order_remind", set).unwrap_or(std::time::Duration::from_secs(4 * 3600))
    }

    /// How long an accepted cook of `tenant` stays open with nothing to do (`None`: for good).
    /// `load` has already checked the values.
    pub fn close_accepted(&self, tenant: &str) -> Option<std::time::Duration> {
        let own = self.tenants.iter().find(|t| t.id == tenant);
        let set = own
            .and_then(|t| t.close_accepted.as_deref())
            .unwrap_or(&self.defaults.close_accepted);
        parse_close(set).ok().flatten()
    }

    /// The settings kitchen gives an agent of `tenant` (the chef: `None`).
    pub fn agent_settings(
        &self,
        tenant: Option<&Tenant>,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut table = self.defaults.agent_settings.clone();
        match tenant.and_then(|t| t.agent_settings.as_ref()) {
            Some(own) if own.is_empty() => table.clear(),
            Some(own) => table.extend(own.clone()),
            None => {}
        }
        match serde_json::to_value(table) {
            Ok(serde_json::Value::Object(m)) => m,
            _ => serde_json::Map::new(),
        }
    }

    pub fn tenant(&self, id: &str) -> anyhow::Result<&Tenant> {
        self.tenants
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| anyhow::anyhow!("unknown tenant: {id}"))
    }

    /// Tenant whose root contains `dir` (longest match wins).
    pub fn tenant_for_dir(&self, dir: &Path) -> Option<&Tenant> {
        let dir = normalize(dir);
        self.tenants
            .iter()
            .filter(|t| {
                let root = normalize(&t.root);
                dir == root || dir.starts_with(&format!("{root}/"))
            })
            .max_by_key(|t| t.root.as_os_str().len())
    }
}

fn check_ctx_warn(at: &[u32]) -> anyhow::Result<()> {
    anyhow::ensure!(
        at.first() != Some(&0) && at.windows(2).all(|w| w[0] < w[1]),
        "ctx_warn_k {at:?} must rise, from above 0"
    );
    Ok(())
}

/// `notice_remind`: a duration of at most a year.
fn parse_remind(s: &str) -> anyhow::Result<std::time::Duration> {
    parse_wait("notice_remind", s)
}

/// `close_accepted`: a duration of at most a year, or `off`.
fn parse_close(s: &str) -> anyhow::Result<Option<std::time::Duration>> {
    if s.trim() == "off" {
        return Ok(None);
    }
    parse_wait("close_accepted", s).map(Some)
}

fn parse_wait(key: &str, s: &str) -> anyhow::Result<std::time::Duration> {
    let d =
        crate::inspector::config::parse_duration(s).map_err(|e| anyhow::anyhow!("{key}: {e:#}"))?;
    anyhow::ensure!(d.as_secs() <= 365 * 86400, "{key} {s:?} is over 365d");
    Ok(d)
}

/// Path text with forward slashes and no trailing slash, lower case where the file system
/// ignores case by default (Windows, macOS). Elsewhere the case is kept: the text is also used
/// as a path to run in (`worktrees::repos::Repo::dir`), and on Linux `Projects` is not `projects`.
pub(crate) fn normalize(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = if cfg!(any(windows, target_os = "macos")) {
        s.to_lowercase()
    } else {
        s
    };
    s.trim_end_matches('/').to_string()
}

/// Read `<home>/kitchen.toml`. A missing file is an error; an empty file is valid.
pub fn load(home: &Path) -> anyhow::Result<Config> {
    use anyhow::Context;
    let path = home.join("kitchen.toml");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let file: FileConfig =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    if file.tenants.iter().any(|t| t.id == "chef") {
        anyhow::bail!(
            "{}: tenant id \"chef\" is reserved (it names the chef's jobs)",
            path.display()
        );
    }
    if file
        .tenants
        .iter()
        .any(|t| t.id == crate::commands::setup::ORCHA)
    {
        anyhow::bail!(
            "{}: tenant id \"orcha\" is reserved (it names the chef's questions)",
            path.display()
        );
    }
    // `pause` targets read `T`, `T/JOB`, `T/JOB/CHECK` and `*`.
    if let Some(t) = file
        .tenants
        .iter()
        .find(|t| t.id.contains(['/', '*', '\\', ':']) || t.id.starts_with('.'))
    {
        anyhow::bail!(
            "{}: tenant id \"{}\" may not contain `/`, `*`, `\\` or `:`, nor start with `.`",
            path.display(),
            t.id
        );
    }
    let mut seen = std::collections::HashSet::new();
    for t in &file.tenants {
        if !seen.insert(t.id.as_str()) {
            anyhow::bail!("{}: duplicate tenant id \"{}\"", path.display(), t.id);
        }
        t.check_subtasks()
            .with_context(|| path.display().to_string())?;
        if let Some(p) = &t.task_prefix
            && (p.is_empty() || !p.chars().all(|c| c.is_ascii_alphanumeric()))
        {
            anyhow::bail!(
                "{}: tenant {}: task_prefix {p:?} must be letters and digits (ACME)",
                path.display(),
                t.id
            );
        }
        check_templates(&t.step_templates)
            .and_then(|_| crate::profiles::check(&t.profiles, true))
            .and_then(|_| check_ctx_warn(t.ctx_warn_k.as_deref().unwrap_or_default()))
            .with_context(|| format!("{}: tenant {}", path.display(), t.id))?;
        if let Some(s) = &t.notice_remind {
            parse_remind(s).with_context(|| format!("{}: tenant {}", path.display(), t.id))?;
        }
        if let Some(s) = &t.order_remind {
            parse_wait("order_remind", s)
                .with_context(|| format!("{}: tenant {}", path.display(), t.id))?;
        }
        if let Some(s) = &t.close_accepted {
            parse_close(s).with_context(|| format!("{}: tenant {}", path.display(), t.id))?;
        }
    }
    parse_close(&file.defaults.close_accepted)
        .with_context(|| format!("{}: defaults", path.display()))?;
    parse_remind(&file.defaults.notice_remind)
        .with_context(|| format!("{}: defaults", path.display()))?;
    parse_wait("order_remind", &file.defaults.order_remind)
        .with_context(|| format!("{}: defaults", path.display()))?;
    check_templates(&file.defaults.step_templates)
        .and_then(|_| crate::profiles::check(&file.defaults.profiles, false))
        .and_then(|_| check_ctx_warn(&file.defaults.ctx_warn_k))
        .with_context(|| format!("{}: defaults", path.display()))?;
    if let Some((model, _)) = file.prices.0.iter().find(|(_, p)| {
        [p.input, p.cached_input, p.output]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
    }) {
        anyhow::bail!(
            "{}: prices of {model:?} must be zero or more",
            path.display()
        );
    }
    if let Some(p) = &file.phone
        && (p.login.trim().is_empty() || p.port == 0)
    {
        anyhow::bail!(
            "{}: [phone] needs your Tailscale login and a port",
            path.display()
        );
    }
    Ok(Config {
        home: home.to_path_buf(),
        defaults: file.defaults,
        tenants: file.tenants,
        prices: file.prices,
        phone: file.phone,
        claude_dir: std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".claude"))),
    })
}

/// Runtime state directory (ledger, bus lock, briefs, retros): `KITCHEN_STATE_DIR`, else
/// `<home>/.state`. Deliberately not `HERDR_PLUGIN_STATE_DIR`: plugin hooks, the panes kitchen
/// opens and the human's own shell must all reach the same ledger.
pub fn state_dir(home: &Path) -> PathBuf {
    state_dir_from(home, std::env::var_os("KITCHEN_STATE_DIR"))
}

pub fn state_dir_from(home: &Path, explicit: Option<std::ffi::OsString>) -> PathBuf {
    explicit
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".state"))
}

#[derive(Deserialize)]
struct PluginConfig {
    home: PathBuf,
}

/// Herdr's config directory for this plugin when no plugin env is present
/// (`<config dir>/herdr/plugins/config/herdr-kitchen`).
fn default_plugin_config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| {
        d.join("herdr")
            .join("plugins")
            .join("config")
            .join("herdr-kitchen")
    })
}

/// Locate the kitchen home: `KITCHEN_HOME`, else `home` in the plugin config file
/// (`HERDR_PLUGIN_CONFIG_DIR`, else Herdr's default plugin config directory).
pub fn resolve_home() -> anyhow::Result<PathBuf> {
    resolve_home_from(
        std::env::var_os("KITCHEN_HOME"),
        std::env::var_os("HERDR_PLUGIN_CONFIG_DIR"),
        default_plugin_config_dir(),
    )
}

pub fn resolve_home_from(
    kitchen_home: Option<std::ffi::OsString>,
    plugin_cfg_dir: Option<std::ffi::OsString>,
    default_cfg_dir: Option<PathBuf>,
) -> anyhow::Result<PathBuf> {
    if let Some(h) = kitchen_home {
        return Ok(PathBuf::from(h));
    }
    for dir in [plugin_cfg_dir.map(PathBuf::from), default_cfg_dir]
        .into_iter()
        .flatten()
    {
        let p = dir.join("config.toml");
        if let Ok(text) = std::fs::read_to_string(&p) {
            let pc: PluginConfig = toml::from_str(&text)
                .map_err(|e| anyhow::anyhow!("parsing {}: {e}", p.display()))?;
            return Ok(pc.home);
        }
    }
    anyhow::bail!(
        "kitchen home not configured: set KITCHEN_HOME or `home` in the plugin config.toml"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, body: &str) {
        std::fs::write(dir.join("kitchen.toml"), body).unwrap();
    }

    #[test]
    fn defaults_apply() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            r#"
[[tenant]]
id = "example-tenant"
workspace = "example"
root = "C:/tmp/example"
"#,
        );
        let cfg = load(dir.path()).unwrap();
        let t = cfg.tenant("example-tenant").unwrap();
        assert_eq!(t.autonomy(&cfg.defaults), Autonomy::Command);
        assert_eq!(t.retro_threshold_k(&cfg.defaults), 300);
        assert_eq!(t.max_cooks, 3);
        assert_eq!(cfg.defaults.agent_cmd, None);
        assert_eq!(cfg.defaults.card_style, 'c');
        assert_eq!(cfg.home, dir.path());
    }

    #[test]
    fn the_phone_is_off_unless_it_names_a_login() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "");
        assert_eq!(load(dir.path()).unwrap().phone, None);
        write(dir.path(), "[phone]\nlogin = \"me@example.com\"\n");
        let p = load(dir.path()).unwrap().phone.unwrap();
        assert_eq!((p.login.as_str(), p.port), ("me@example.com", 8790));
        for bad in ["", "login = \" \"\n", "login = \"a\"\nport = 0\n"] {
            write(dir.path(), &format!("[phone]\n{bad}"));
            assert!(load(dir.path()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_unknown_top_level_table_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "[[tenants]]\nid = \"a\"\nworkspace = \"a\"\nroot = \"/tmp/a\"\n",
        );
        let err = load(dir.path()).unwrap_err();
        assert!(format!("{err:#}").contains("tenants"), "{err:#}");
    }

    #[test]
    fn chef_jobs_stay_valid_at_the_top_level() {
        let cfg = loaded(
            "[[tenant]]\nid = \"a\"\nworkspace = \"a\"\nroot = \"/tmp/a\"\n\n[[job]]\nid = \"weekly\"\nschedule = \"mon 10:00\"\nprompt = \"look around\"\n",
        );
        assert_eq!(cfg.tenants.len(), 1);
    }

    /// The blocks SETUP.md gives for Codex: each loads and starts the agents it says.
    #[test]
    fn the_setup_guides_agent_blocks_start_the_agents_they_name() {
        use crate::ledger::Role;
        let root = env!("CARGO_MANIFEST_DIR");
        let guide = std::fs::read_to_string(format!("{root}/SETUP.md"))
            .unwrap()
            .replace("\r\n", "\n");
        for (mark, sous, cook) in [
            ("codex", "codex", "codex"),
            ("claude + codex cooks", "claude", "codex"),
            ("codex + claude cooks", "codex", "claude"),
        ] {
            let block = guide
                .split_once(&format!("<!-- setup: {mark} -->\n```toml\n"))
                .and_then(|(_, rest)| rest.split_once("```"))
                .unwrap_or_else(|| panic!("no block {mark}"))
                .0;
            let dir = tempfile::tempdir().unwrap();
            write(
                dir.path(),
                &format!(
                    "{block}\n[[tenant]]\nid = \"t\"\nworkspace = \"t\"\nroot = \"C:/tmp/t\"\n"
                ),
            );
            let cfg = load(dir.path()).unwrap();
            let t = cfg.tenant("t").unwrap();
            for (role, tenant, kind, model) in [
                (Role::Chef, None, sous, "<chef-model>"),
                (Role::Sous, Some(t), sous, "<chef-model>"),
                (Role::Cook, Some(t), cook, "<cook-model>"),
            ] {
                let r = cfg.resolve(role, tenant).unwrap();
                assert_eq!(r.kind, kind, "{mark}, {role:?}");
                assert_eq!(r.cmd[0], kind, "{mark}, {role:?}");
                let named = r.model.as_deref() == Some(model) || r.cmd.iter().any(|a| a == model);
                assert!(named, "{mark}, {role:?}: {r:?}");
            }
        }
    }

    /// SETUP.md writes `templates/kitchen.example.toml` plus one step-template file: both must
    /// load as shipped.
    #[test]
    fn shipped_templates_load() {
        let root = env!("CARGO_MANIFEST_DIR");
        let base =
            std::fs::read_to_string(format!("{root}/templates/kitchen.example.toml")).unwrap();
        for steps in ["step-templates.en.toml", "step-templates.ru.toml"] {
            let extra = std::fs::read_to_string(format!("{root}/templates/{steps}")).unwrap();
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &format!("{base}\n{extra}"));
            let cfg = load(dir.path()).unwrap_or_else(|e| panic!("{steps}: {e:#}"));
            assert_eq!(
                cfg.tenants
                    .iter()
                    .map(|t| t.id.as_str())
                    .collect::<Vec<_>>(),
                ["acme", "lab"]
            );
            assert!(
                cfg.tenants
                    .iter()
                    .all(|t| t.max_cooks == 2 && t.daily_budget_usd == 50.0)
            );
            assert_eq!(cfg.defaults.autonomy, Autonomy::Command);
            let names: Vec<&str> = cfg
                .defaults
                .step_templates
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(
                names,
                ["bugfix", "config", "feature", "research", "umbrella"],
                "{steps}"
            );
        }
    }

    fn loaded(text: &str) -> Config {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), text);
        load(dir.path()).unwrap()
    }

    const PRICES: &str = "[prices.\"gpt-6.2-astra\"]\ninput = 2\ncached_input = 0.5\noutput = 10\n";

    #[test]
    fn cost_of_tokens_by_model() {
        use crate::transcript::{ModelTokens, Usage};
        let prices = loaded(PRICES).prices;
        let million = ModelTokens {
            input: 1_000_000,
            cached: 1_000_000,
            output: 1_000_000,
        };
        let mut u = Usage::default();
        assert_eq!(prices.cost(&u), None, "nothing spent yet");
        u.by_model.insert("gpt-6.2-astra".into(), million);
        assert_eq!(prices.cost(&u), Some(12.5));
        u.by_model.insert("gpt-9".into(), million);
        assert_eq!(prices.cost(&u), None, "one of its models has no price");
        assert_eq!(loaded("").prices, Prices::default());
    }

    #[test]
    fn a_price_is_whole_and_not_negative() {
        let dir = tempfile::tempdir().unwrap();
        for (body, want) in [
            ("[prices.m]\ninput = 1\noutput = 2\n", "cached_input"),
            (
                "[prices.m]\ninput = 1\ncached_input = -1\noutput = 2\n",
                "zero or more",
            ),
        ] {
            write(dir.path(), body);
            let e = format!("{:#}", load(dir.path()).unwrap_err());
            assert!(e.contains(want), "{e}");
        }
    }

    const T: &str = "[[tenant]]\nid = \"a\"\nworkspace = \"a\"\nroot = \"/tmp/a\"\n";

    fn resolved(cfg: &Config, role: crate::ledger::Role) -> Resolved {
        cfg.resolve(
            role,
            (role != crate::ledger::Role::Chef).then(|| &cfg.tenants[0]),
        )
        .unwrap()
    }

    fn words(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn resolve_without_agent_keys_is_today() {
        use crate::ledger::Role;
        for (text, sous, cook) in [
            (T.to_string(), words(&["claude"]), words(&["claude"])),
            (
                format!(
                    "[defaults]\nagent_cmd = [\"claude\", \"--x\"]\ncook_cmd = [\"lean-claude\"]\n\n{T}"
                ),
                words(&["claude", "--x"]),
                words(&["lean-claude"]),
            ),
            (
                format!("[defaults]\nagent_cmd = [\"claude\", \"--x\"]\n\n{T}"),
                words(&["claude", "--x"]),
                words(&["claude", "--x"]),
            ),
            (
                format!(
                    "[defaults]\ncook_cmd = [\"lean-claude\"]\n\n{T}cook_cmd = [\"claude\", \"--lean\"]\n"
                ),
                words(&["claude"]),
                words(&["claude", "--lean"]),
            ),
        ] {
            let cfg = loaded(&text);
            let r = resolved(&cfg, Role::Cook);
            assert_eq!((r.kind.as_str(), &r.cmd), ("claude", &cook), "{text}");
            for role in [Role::Sous, Role::Chef] {
                let r = resolved(&cfg, role);
                assert_eq!((r.kind.as_str(), &r.cmd), ("claude", &sous), "{text}");
                assert_eq!((r.model, r.effort), (None, None));
            }
        }
    }

    #[test]
    fn resolve_skips_a_command_of_another_kind() {
        let cfg = loaded(&format!(
            "[defaults]\nagent_cmd = [\"claude\", \"--x\"]\n\n{T}agent = \"codex\"\n"
        ));
        for role in [crate::ledger::Role::Sous, crate::ledger::Role::Cook] {
            let r = resolved(&cfg, role);
            assert_eq!((r.kind.as_str(), r.cmd), ("codex", words(&["codex"])));
        }
        assert_eq!(
            resolved(&cfg, crate::ledger::Role::Chef).cmd,
            words(&["claude", "--x"])
        );
    }

    #[test]
    fn resolve_takes_a_command_named_beside_the_agent() {
        let cfg = loaded(&format!(
            "{T}agent = \"codex\"\n[tenant.cook]\ncmd = [\"my-codex\", \"-p\", \"lean\"]\n"
        ));
        let r = resolved(&cfg, crate::ledger::Role::Cook);
        assert_eq!(
            (r.kind.as_str(), r.cmd),
            ("codex", words(&["my-codex", "-p", "lean"]))
        );
    }

    #[test]
    fn resolve_mixed_kitchen() {
        use crate::ledger::Role;
        let text = format!(
            "[defaults.cook]\nagent = \"codex\"\nmodel = \"gpt-6.2-astra\"\n\n{T}\n[[tenant]]\nid = \"b\"\nworkspace = \"b\"\nroot = \"/tmp/b\"\n[tenant.cook]\nagent = \"claude\"\n"
        );
        let cfg = loaded(&text);
        for role in [Role::Chef, Role::Sous] {
            assert_eq!(resolved(&cfg, role).kind, "claude");
        }
        let cook = resolved(&cfg, Role::Cook);
        assert_eq!(
            (cook.kind.as_str(), cook.model.as_deref()),
            ("codex", Some("gpt-6.2-astra"))
        );
        assert_eq!(cook.cmd, words(&["codex"]));
        let b = cfg.resolve(Role::Cook, Some(&cfg.tenants[1])).unwrap();
        assert_eq!(
            (b.kind.as_str(), b.model, b.cmd),
            ("claude", None, words(&["claude"]))
        );
    }

    #[test]
    fn resolve_plain_without_cmd_is_an_error() {
        let cfg = loaded(&format!("{T}agent = \"opencode\"\n"));
        let err = cfg
            .resolve(crate::ledger::Role::Sous, Some(&cfg.tenants[0]))
            .unwrap_err();
        assert!(format!("{err:#}").contains("opencode"), "{err:#}");
        let cfg = loaded(&format!(
            "{T}agent = \"opencode\"\n[tenant.cook]\ncmd = [\"opencode\", \"run\"]\n"
        ));
        let r = resolved(&cfg, crate::ledger::Role::Cook);
        assert_eq!(
            (r.kind.as_str(), r.cmd),
            ("opencode", words(&["opencode", "run"]))
        );
    }

    #[test]
    fn unknown_key_in_a_role_table_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "[defaults.cook]\nagnet = \"codex\"\n");
        let err = load(dir.path()).unwrap_err();
        assert!(format!("{err:#}").contains("agnet"), "{err:#}");
    }

    #[test]
    fn agent_settings_default_to_concise() {
        let concise = serde_json::json!({"outputStyle": "Concise"});
        for text in ["", "[defaults]\nagent_cmd = [\"claude\"]\n"] {
            let cfg = loaded(text);
            assert_eq!(
                serde_json::Value::Object(cfg.agent_settings(None)),
                concise,
                "{text:?}"
            );
        }
    }

    #[test]
    fn empty_agent_settings_turn_it_off() {
        assert!(
            loaded("[defaults]\nagent_settings = {}\n")
                .agent_settings(None)
                .is_empty()
        );
    }

    #[test]
    fn a_tenant_lays_its_agent_settings_over_the_defaults() {
        let cfg = loaded(
            r#"
[defaults]
agent_settings = { outputStyle = "Concise", a = 1 }

[[tenant]]
id = "t"
workspace = "t"
root = "C:/tmp/t"
agent_settings = { outputStyle = "Explanatory" }

[[tenant]]
id = "off"
workspace = "off"
root = "C:/tmp/off"
agent_settings = {}
"#,
        );
        let v = |t: Option<&Tenant>| serde_json::Value::Object(cfg.agent_settings(t));
        assert_eq!(
            v(Some(cfg.tenant("t").unwrap())),
            serde_json::json!({"outputStyle": "Explanatory", "a": 1})
        );
        assert_eq!(
            v(None),
            serde_json::json!({"outputStyle": "Concise", "a": 1})
        );
        assert_eq!(v(Some(cfg.tenant("off").unwrap())), serde_json::json!({}));
    }

    #[test]
    fn tenant_overrides() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            r#"
[defaults]
retro_ctx_threshold_k = 150

[[tenant]]
id = "t"
workspace = "t"
root = "C:/tmp/t"
autonomy = "auto"
retro_ctx_threshold_k = 120
"#,
        );
        let cfg = load(dir.path()).unwrap();
        let t = cfg.tenant("t").unwrap();
        assert_eq!(t.autonomy(&cfg.defaults), Autonomy::Auto);
        assert_eq!(t.retro_threshold_k(&cfg.defaults), 120);
    }

    const LEAN: &str = "when = \"code only\"\nargs = [\"--lean\"]\n";

    #[test]
    fn context_warnings_are_config() {
        let t = |id: &str, extra: &str| {
            format!(
                "[[tenant]]\nid = \"{id}\"\nworkspace = \"{id}\"\nroot = \"C:/tmp/{id}\"\n{extra}\n"
            )
        };
        let cfg = loaded(&t("a", ""));
        assert_eq!(cfg.ctx_warn_k("a"), [300, 350]);
        assert_eq!(cfg.defaults.retro_ctx_threshold_k, 300);
        let cfg = loaded(&format!(
            "[defaults]\nctx_warn_k = [100]\n{}{}",
            t("a", ""),
            t("b", "ctx_warn_k = []")
        ));
        assert_eq!(cfg.ctx_warn_k("a"), [100]);
        assert!(cfg.ctx_warn_k("b").is_empty(), "[] turns them off");
        for bad in ["[350, 300]", "[300, 300]", "[0]"] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &t("a", &format!("ctx_warn_k = {bad}")));
            let e = format!("{:#}", load(dir.path()).unwrap_err());
            assert!(e.contains("ctx_warn_k"), "{e}");
        }
    }

    #[test]
    fn a_tenants_profile_replaces_the_default_of_its_name() {
        let t = |id: &str, extra: &str| {
            format!(
                "[[tenant]]\nid = \"{id}\"\nworkspace = \"{id}\"\nroot = \"C:/tmp/{id}\"\n{extra}\n"
            )
        };
        let cfg = loaded(&format!(
            "[defaults.profiles.lean]\n{LEAN}trial = \"7d\"\n{}{}{}",
            t("a", ""),
            t(
                "b",
                "[tenant.profiles.lean]\nwhen = \"b\"\nargs = [\"--b\"]"
            ),
            t("c", "agent = \"codex\""),
        ));
        let of = |id: &str| cfg.profiles(cfg.tenant(id).unwrap());
        assert_eq!(of("a")["lean"].args, ["--lean"]);
        assert_eq!(
            of("a")["lean"].trial(),
            Some(std::time::Duration::from_secs(7 * 86_400))
        );
        assert_eq!(of("b")["lean"].args, ["--b"]);
        assert!(of("c").is_empty(), "arguments of another agent");
        assert_eq!(
            crate::profiles::status_line(&of("a")).as_deref(),
            Some("profiles: full (default), lean (code only)")
        );
        assert_eq!(crate::profiles::status_line(&of("c")), None);
    }

    #[test]
    fn a_broken_profile_is_refused() {
        let tenant = "[[tenant]]\nid = \"a\"\nworkspace = \"a\"\nroot = \"C:/tmp/a\"\n";
        for (text, says) in [
            (format!("[defaults.profiles.full]\n{LEAN}"), "built in"),
            (
                "[defaults.profiles.lean]\nwhen = \"x\"\nargs = []\n".into(),
                "no args",
            ),
            (
                "[defaults.profiles.lean]\nwhen = \" \"\nargs = [\"a\"]\n".into(),
                "when",
            ),
            (
                format!("[defaults.profiles.lean]\n{LEAN}trial = \"5m\"\n"),
                "trial",
            ),
            (
                format!("{tenant}[tenant.profiles.lean]\n{LEAN}trial = \"7d\"\n"),
                "[defaults.profiles.lean]",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &text);
            let e = format!("{:#}", load(dir.path()).unwrap_err());
            assert!(e.contains(says), "{says}: {e}");
        }
    }

    #[test]
    fn a_tenants_allow_replaces_the_defaults() {
        use crate::allow::Allow;
        let tenant = |id: &str, extra: &str| {
            format!(
                "[[tenant]]\nid = \"{id}\"\nworkspace = \"{id}\"\nroot = \"C:/tmp/{id}\"\n{extra}\n"
            )
        };
        let cfg = loaded(&format!(
            "[defaults]\nallow = [\"hire\", \"server-read\", \"ship\", \"server-write\"]\n{}{}{}",
            tenant("a", ""),
            tenant("b", "allow = [\"hire\"]"),
            tenant("c", "allow = []"),
        ));
        assert_eq!(cfg.allow("a"), Allow::ALL);
        assert_eq!(cfg.allow("b"), [Allow::Hire]);
        assert!(cfg.allow("c").is_empty(), "an empty list turns it off");
        assert!(
            loaded(&tenant("a", "")).allow("a").is_empty(),
            "off by default"
        );
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &tenant("a", "allow = [\"root\"]"));
        let e = format!("{:#}", load(dir.path()).unwrap_err());
        assert!(e.contains("root") && e.contains("server-read"), "{e}");
    }

    /// SETUP.md explains each permission by its name and gives the sets as a block that loads.
    #[test]
    fn the_setup_guide_offers_every_permission() {
        let guide =
            std::fs::read_to_string(format!("{}/SETUP.md", env!("CARGO_MANIFEST_DIR"))).unwrap();
        for a in crate::allow::Allow::ALL {
            assert!(guide.contains(&format!("| `{}` |", a.name())), "{a:?}");
        }
        let line = guide
            .lines()
            .find(|l| l.starts_with("allow = ["))
            .expect("an example");
        let cfg = loaded(&format!("[defaults]\n{line}\n"));
        assert_eq!(cfg.defaults.allow, crate::allow::Allow::ALL);
    }

    #[test]
    fn bad_autonomy_errors() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            r#"
[[tenant]]
id = "t"
workspace = "t"
root = "C:/tmp/t"
autonomy = "yolo"
"#,
        );
        let err = format!("{:#}", load(dir.path()).unwrap_err());
        assert!(err.contains("autonomy"), "{err}");
    }

    #[test]
    fn tenant_for_dir_matches_root_case_and_slash_insensitive() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            r#"
[[tenant]]
id = "a"
workspace = "a"
root = "~/projects/a"

[[tenant]]
id = "b"
workspace = "b"
root = "~/projects/a/b"
"#,
        );
        let cfg = load(dir.path()).unwrap();
        // Case is ignored only where the file system ignores it (`normalize`).
        let probe = if cfg!(any(windows, target_os = "macos")) {
            r"~\PROJECTS\a\b\src"
        } else {
            r"~\projects\a\b\src"
        };
        let hit = cfg.tenant_for_dir(Path::new(probe)).unwrap();
        assert_eq!(hit.id, "b");
        assert_eq!(
            cfg.tenant_for_dir(Path::new("~/projects/a/x")).unwrap().id,
            "a"
        );
        assert!(cfg.tenant_for_dir(Path::new("C:/other")).is_none());
    }

    #[test]
    fn tenant_for_dir_respects_path_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            r#"
[[tenant]]
id = "app"
workspace = "app"
root = "C:/tenant/app"
"#,
        );
        let cfg = load(dir.path()).unwrap();
        assert!(
            cfg.tenant_for_dir(Path::new("C:/tenant/application"))
                .is_none()
        );
        assert_eq!(
            cfg.tenant_for_dir(Path::new("C:/tenant/app")).unwrap().id,
            "app"
        );
        assert_eq!(
            cfg.tenant_for_dir(Path::new("C:/tenant/app/")).unwrap().id,
            "app"
        );
    }

    #[test]
    fn state_dir_ignores_plugin_state_dir() {
        let home = Path::new("C:/kitchen-home");
        // Plugin hooks, bus/sous/cook panes and the human's shell must share one ledger.
        assert_eq!(state_dir_from(home, None), home.join(".state"));
        assert_eq!(
            state_dir_from(home, Some("X:/st".into())),
            PathBuf::from("X:/st")
        );
    }

    #[test]
    fn resolve_home_falls_back_to_default_plugin_config() {
        let dir = tempfile::tempdir().unwrap();
        let default_cfg = dir.path().join("herdr-kitchen");
        std::fs::create_dir_all(&default_cfg).unwrap();
        std::fs::write(
            default_cfg.join("config.toml"),
            "home = \"C:/kitchen-home\"\n",
        )
        .unwrap();
        // Explicit KITCHEN_HOME wins.
        assert_eq!(
            resolve_home_from(Some("K:/h".into()), None, Some(default_cfg.clone())).unwrap(),
            PathBuf::from("K:/h")
        );
        // A plain shell (no Herdr plugin env) still finds the home through the default config dir.
        assert_eq!(
            resolve_home_from(None, None, Some(default_cfg.clone())).unwrap(),
            PathBuf::from("C:/kitchen-home")
        );
        let missing = dir.path().join("nope");
        assert!(resolve_home_from(None, Some(missing.into()), None).is_err());
    }

    #[test]
    fn tenant_named_chef_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "[[tenant]]\nid = \"chef\"\nworkspace = \"c\"\nroot = \"C:/tmp/c\"\n",
        );
        let err = format!("{:#}", load(dir.path()).unwrap_err());
        assert!(err.contains("\"chef\" is reserved"), "{err}");
    }

    /// The chef's questions carry the scope `orcha`: a tenant of that id would see and take them.
    #[test]
    fn tenant_named_orcha_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "[[tenant]]\nid = \"orcha\"\nworkspace = \"o\"\nroot = \"C:/tmp/o\"\n",
        );
        let err = format!("{:#}", load(dir.path()).unwrap_err());
        assert!(err.contains("\"orcha\" is reserved"), "{err}");
    }

    #[test]
    fn tenant_id_with_a_slash_or_star_is_refused() {
        // `pause` targets read `T`, `T/JOB`, `*`: such an id would name another target.
        // It names a folder too (`.state/roles/<id>/`): no way out of it.
        // (`a\\\\b` is `a\b` once TOML reads it.)
        for id in ["a/b", "*", "..", ".", "a\\\\b", "c:x"] {
            let dir = tempfile::tempdir().unwrap();
            write(
                dir.path(),
                &format!("[[tenant]]\nid = \"{id}\"\nworkspace = \"c\"\nroot = \"C:/tmp/c\"\n"),
            );
            let err = format!("{:#}", load(dir.path()).unwrap_err());
            assert!(err.contains("may not contain"), "{id}: {err}");
        }
    }

    #[test]
    fn step_templates_merge() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "[defaults.step_templates.bugfix]\nwhen = \"a bug\"\nsteps = [\"fix\", { title = \"deploy\", required = true }]\n\n\
             [[tenant]]\nid = \"t\"\nworkspace = \"t\"\nroot = \"C:/tmp/t\"\n\
             [tenant.step_templates.bugfix]\nwhen = \"t's bug\"\nsteps = [\"x\"]\n\
             [tenant.step_templates.docs]\nwhen = \"docs\"\nsteps = [\"write\"]\n\n\
             [[tenant]]\nid = \"u\"\nworkspace = \"u\"\nroot = \"C:/tmp/u\"\n",
        );
        let cfg = load(dir.path()).unwrap();
        let t = cfg.templates("t");
        assert_eq!(t.keys().collect::<Vec<_>>(), ["bugfix", "docs"]);
        assert_eq!(t["bugfix"].when, "t's bug");
        let u = cfg.templates("u");
        assert_eq!(u.keys().collect::<Vec<_>>(), ["bugfix"]);
        let steps: Vec<(&str, bool)> = u["bugfix"]
            .steps
            .iter()
            .map(|s| (s.title.as_str(), s.required))
            .collect();
        assert_eq!(steps, [("fix", false), ("deploy", true)]);
        assert!(
            cfg.templates("nobody").contains_key("bugfix"),
            "an unknown tenant gets the defaults"
        );
    }

    #[test]
    fn step_template_rejects() {
        for (body, name) in [
            (
                "[defaults.step_templates.empty]\nwhen = \"x\"\nsteps = []\n",
                "empty",
            ),
            (
                "[defaults.step_templates.none]\nwhen = \"x\"\nsteps = [\"a\"]\n",
                "none",
            ),
            (
                "[defaults.step_templates.blank]\nwhen = \"x\"\nsteps = [\"\"]\n",
                "blank",
            ),
            (
                "[[tenant]]\nid = \"t\"\nworkspace = \"t\"\nroot = \"C:/tmp/t\"\n[tenant.step_templates.bad]\nwhen = \"x\"\nsteps = [{ title = \" \" }]\n",
                "bad",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), body);
            let err = format!("{:#}", load(dir.path()).unwrap_err());
            assert!(err.contains(name), "{name}: {err}");
        }
    }

    /// Found in the 2026-12-10 lab: `agent_cmd` in a tenant was ignored and the cook ran on
    /// the default model. An unknown key is an error that names it.
    #[test]
    fn unknown_keys_in_a_tenant_or_the_defaults_are_refused() {
        for (body, key) in [
            (
                tenant_toml("agent_cmd = [\"claude\", \"--model\", \"haiku\"]"),
                "agent_cmd",
            ),
            ("[defaults]\nmax_cook = 2\n".to_string(), "max_cook"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &body);
            let err = format!("{:#}", load(dir.path()).unwrap_err());
            assert!(err.contains(key), "{key}: {err}");
        }
    }

    fn tenant_toml(extra: &str) -> String {
        format!(
            "[[tenant]]\nid = \"nova\"\nworkspace = \"nova\"\nroot = \"C:/tmp/nova\"\n{extra}\n"
        )
    }

    #[test]
    fn subtasks_keys_parse() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &tenant_toml("subtasks_cmd = [\"bash\", \"s.sh\"]\nsubtasks_every = \"10m\""),
        );
        let cfg = load(dir.path()).unwrap();
        let t = cfg.tenant("nova").unwrap();
        assert_eq!(
            t.subtasks_cmd.as_deref(),
            Some(&["bash".to_string(), "s.sh".to_string()][..])
        );
        assert_eq!(t.subtasks_every(), std::time::Duration::from_secs(600));
        write(dir.path(), &tenant_toml(""));
        let cfg = load(dir.path()).unwrap();
        assert_eq!(
            cfg.tenant("nova").unwrap().subtasks_every(),
            std::time::Duration::from_secs(300)
        );
    }

    #[test]
    fn subtasks_every_below_a_minute_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &tenant_toml("subtasks_cmd = [\"x\"]\nsubtasks_every = \"30s\""),
        );
        let err = format!("{:#}", load(dir.path()).unwrap_err());
        assert!(err.contains("subtasks_every"), "{err}");
    }

    #[test]
    fn notice_remind_is_the_tenants_else_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let hours = |text: &str| {
            write(dir.path(), text);
            load(dir.path()).map(|c| c.notice_remind("nova").as_secs() / 3600)
        };
        let own = tenant_toml("notice_remind = \"2h\"");
        assert_eq!(hours(&tenant_toml("")).unwrap(), 4);
        assert_eq!(hours(&own).unwrap(), 2);
        let dflt = |t: &str| format!("[defaults]\nnotice_remind = \"1d\"\n{t}");
        assert_eq!(hours(&dflt(&tenant_toml(""))).unwrap(), 24);
        assert_eq!(hours(&dflt(&own)).unwrap(), 2);
        for bad in ["soon", "0h", "99999999d"] {
            let e = hours(&tenant_toml(&format!("notice_remind = \"{bad}\""))).unwrap_err();
            assert!(format!("{e:#}").contains("notice_remind"), "{e:#}");
        }
    }

    #[test]
    fn order_remind_is_the_tenants_else_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let hours = |text: &str| {
            write(dir.path(), text);
            load(dir.path()).map(|c| c.order_remind("nova").as_secs() / 3600)
        };
        assert_eq!(hours(&tenant_toml("")).unwrap(), 4);
        assert_eq!(hours(&tenant_toml("order_remind = \"2h\"")).unwrap(), 2);
        let dflt = format!("[defaults]\norder_remind = \"1d\"\n{}", tenant_toml(""));
        assert_eq!(hours(&dflt).unwrap(), 24);
        for bad in [
            tenant_toml("order_remind = \"soon\""),
            dflt.replace("1d", "0h"),
        ] {
            let e = hours(&bad).unwrap_err();
            assert!(format!("{e:#}").contains("order_remind"), "{e:#}");
        }
    }

    #[test]
    fn close_accepted_is_the_tenants_else_the_defaults_or_off() {
        let dir = tempfile::tempdir().unwrap();
        let hours = |text: &str| {
            write(dir.path(), text);
            load(dir.path()).map(|c| c.close_accepted("nova").map(|d| d.as_secs() / 3600))
        };
        assert_eq!(hours(&tenant_toml("")).unwrap(), Some(4));
        let off = tenant_toml("close_accepted = \"off\"");
        assert_eq!(hours(&off).unwrap(), None);
        let dflt = |t: &str| format!("[defaults]\nclose_accepted = \"off\"\n{t}");
        assert_eq!(hours(&dflt(&tenant_toml(""))).unwrap(), None);
        let own = tenant_toml("close_accepted = \"1d\"");
        assert_eq!(hours(&dflt(&own)).unwrap(), Some(24));
        for bad in ["never", "0h", "99999999d"] {
            let e = hours(&tenant_toml(&format!("close_accepted = \"{bad}\""))).unwrap_err();
            assert!(format!("{e:#}").contains("close_accepted"), "{e:#}");
        }
    }

    #[test]
    fn empty_subtasks_cmd_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &tenant_toml("subtasks_cmd = []"));
        let err = format!("{:#}", load(dir.path()).unwrap_err());
        assert!(err.contains("subtasks_cmd"), "{err}");
    }

    #[test]
    fn task_prefix_is_letters_and_digits() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &tenant_toml("task_prefix = \"ACME\""));
        assert_eq!(
            load(dir.path()).unwrap().tenants[0].task_prefix.as_deref(),
            Some("ACME")
        );
        write(dir.path(), &tenant_toml("task_prefix = \"ACME-\""));
        let err = format!("{:#}", load(dir.path()).unwrap_err());
        assert!(err.contains("task_prefix"), "{err}");
    }

    #[test]
    fn duplicate_tenant_ids_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let one = "[[tenant]]\nid = \"acme\"\nworkspace = \"a\"\nroot = \"C:/a\"\n";
        let two = "[[tenant]]\nid = \"acme\"\nworkspace = \"b\"\nroot = \"C:/b\"\n";
        write(dir.path(), &format!("{one}{two}"));
        let err = format!("{:#}", load(dir.path()).unwrap_err());
        assert!(err.contains("duplicate tenant id \"acme\""), "{err}");
    }

    #[test]
    fn unknown_tenant_errors() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "");
        let cfg = load(dir.path()).unwrap();
        let err = cfg.tenant("nope").unwrap_err().to_string();
        assert_eq!(err, "unknown tenant: nope");
    }
}
