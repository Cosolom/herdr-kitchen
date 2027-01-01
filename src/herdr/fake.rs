//! `FakeHerdr`: a scripted `HerdrApi` for tests.
//!
//! Every call is appended to `calls` as a short `"method arg…"` line so tests can
//! assert on what kitchen asked Herdr to do.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;

use super::{
    AgentSession, AgentStatus, Event, HerdrApi, PaneInfo, PaneMeta, Snapshot, TabInfo,
    WorkspaceInfo,
};

#[derive(Default)]
pub struct FakeHerdr {
    pub snapshot: RefCell<Snapshot>,
    pub calls: RefCell<Vec<String>>,
    /// Screen text returned by `read_visible`, per pane.
    pub screens: RefCell<HashMap<String, String>>,
    /// Each `subscribe` pops one batch; when none are left it fails.
    pub event_batches: RefCell<VecDeque<Vec<anyhow::Result<Event>>>>,
    /// Status returned by `wait_status` (default: the first requested status).
    pub wait_result: RefCell<Option<AgentStatus>>,
    /// Delay before each subscribed event is delivered (simulates a live stream).
    pub event_delay: Cell<Option<std::time::Duration>>,
    /// Methods that fail when called (`"tab_create"`, `"send_text"`, `"agent_prompt"`,
    /// `"notify"`, `"close_tab"`). The call is still logged.
    pub fail: RefCell<std::collections::HashSet<&'static str>>,
    /// Snapshots returned before `snapshot` (one per call), e.g. a momentarily incomplete one.
    pub snapshot_script: RefCell<VecDeque<Snapshot>>,
    /// `(pane, key)` → the screen `read_visible` returns once that key was sent to the pane.
    pub after_keys: RefCell<HashMap<(String, String), String>>,
    /// `(pane, key)` → what `wait_status` returns (`wait_result`) once that key was sent.
    pub status_after_keys: RefCell<HashMap<(String, String), AgentStatus>>,
    /// Screens `read_visible` returns before the pane's own, one per read, once a text was sent
    /// (an agent slow to draw it).
    pub after_text: RefCell<VecDeque<String>>,
    text_sent: Cell<bool>,
    next: Cell<u32>,
}

impl FakeHerdr {
    pub fn new() -> Self {
        Self::default()
    }

    fn log(&self, s: String) {
        self.calls.borrow_mut().push(s);
    }

    fn check(&self, method: &str) -> anyhow::Result<()> {
        if self.fail.borrow().contains(method) {
            anyhow::bail!("fake: {method} failed");
        }
        Ok(())
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }

    pub fn count(&self, prefix: &str) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with(prefix))
            .count()
    }

    pub fn add_workspace(&self, id: &str, label: &str) {
        self.snapshot.borrow_mut().workspaces.push(WorkspaceInfo {
            workspace_id: id.into(),
            label: label.into(),
            agent_status: AgentStatus::Unknown,
        });
    }

    pub fn add_pane(&self, pane_id: &str, workspace_id: &str, status: AgentStatus) {
        self.snapshot.borrow_mut().panes.push(PaneInfo {
            pane_id: pane_id.into(),
            workspace_id: workspace_id.into(),
            tab_id: format!("tab-{pane_id}"),
            agent: Some("claude".into()),
            agent_status: status,
            agent_session: None,
            tokens: BTreeMap::new(),
            title: None,
            cwd: None,
        });
    }

    pub fn set_status(&self, pane_id: &str, status: AgentStatus) {
        if let Some(p) = self
            .snapshot
            .borrow_mut()
            .panes
            .iter_mut()
            .find(|p| p.pane_id == pane_id)
        {
            p.agent_status = status;
        }
    }

    pub fn set_agent(&self, pane_id: &str, agent: Option<&str>) {
        if let Some(p) = self
            .snapshot
            .borrow_mut()
            .panes
            .iter_mut()
            .find(|p| p.pane_id == pane_id)
        {
            p.agent = agent.map(String::from);
        }
    }

    /// The Claude session Herdr reports for the pane.
    pub fn set_session(&self, pane_id: &str, kind: &str, value: &str) {
        if let Some(p) = self
            .snapshot
            .borrow_mut()
            .panes
            .iter_mut()
            .find(|p| p.pane_id == pane_id)
        {
            p.agent_session = Some(AgentSession {
                source: "claude".into(),
                kind: kind.into(),
                value: value.into(),
            });
        }
    }

    /// Herdr's `completion_seq` of the pane's agent (its newest finished turn).
    pub fn set_completion(&self, pane_id: &str, seq: u64) {
        let mut s = self.snapshot.borrow_mut();
        s.agents.retain(|a| a.pane_id != pane_id);
        s.agents.push(super::AgentInfo {
            pane_id: pane_id.into(),
            completion_seq: Some(seq),
        });
    }

    pub fn remove_pane(&self, pane_id: &str) {
        self.snapshot
            .borrow_mut()
            .panes
            .retain(|p| p.pane_id != pane_id);
    }

    fn id(&self, prefix: &str) -> String {
        let n = self.next.get() + 1;
        self.next.set(n);
        format!("{prefix}{n}")
    }
}

impl HerdrApi for FakeHerdr {
    fn snapshot(&self) -> anyhow::Result<Snapshot> {
        self.log("snapshot".into());
        if let Some(s) = self.snapshot_script.borrow_mut().pop_front() {
            return Ok(s);
        }
        Ok(self.snapshot.borrow().clone())
    }

    fn workspace_create(&self, label: &str, _cwd: &Path) -> anyhow::Result<String> {
        self.log(format!("workspace_create {label}"));
        let id = self.id("fw");
        self.add_workspace(&id, label);
        let pane = self.id("fp");
        self.add_pane(&pane, &id, AgentStatus::Unknown);
        Ok(id)
    }

    fn tab_create(
        &self,
        workspace_id: &str,
        label: &str,
        _cwd: &Path,
        env: &BTreeMap<String, String>,
    ) -> anyhow::Result<String> {
        let keys: Vec<&str> = env.keys().map(String::as_str).collect();
        self.log(format!(
            "tab_create {workspace_id} {label} env={}",
            keys.join(",")
        ));
        self.check("tab_create")?;
        let pane = self.id("fp");
        self.add_pane(&pane, workspace_id, AgentStatus::Unknown);
        let tab = format!("tab-{pane}");
        self.snapshot.borrow_mut().tabs.push(TabInfo {
            tab_id: tab,
            workspace_id: workspace_id.into(),
            label: label.into(),
        });
        Ok(pane)
    }

    fn send_text(&self, pane_id: &str, text: &str) -> anyhow::Result<()> {
        self.log(format!("send_text {pane_id} {text}"));
        self.check("send_text")?;
        self.text_sent.set(true);
        // Resuming a session starts Claude in the pane: Herdr then detects it, idle.
        if text.contains(" --resume ") {
            self.set_agent(pane_id, Some("claude"));
            self.set_status(pane_id, AgentStatus::Idle);
        }
        // Starting (or resuming) Codex or another agent in the pane, likewise.
        if let Some(agent @ ("codex" | "opencode")) = text.split_whitespace().next() {
            self.set_agent(pane_id, Some(agent));
            self.set_status(pane_id, AgentStatus::Idle);
        }
        Ok(())
    }

    fn send_keys(&self, pane_id: &str, keys: &[&str]) -> anyhow::Result<()> {
        self.log(format!("send_keys {pane_id} {}", keys.join(" ")));
        for k in keys {
            let key = (pane_id.to_string(), k.to_string());
            if let Some(s) = self.after_keys.borrow().get(&key) {
                self.screens.borrow_mut().insert(pane_id.into(), s.clone());
            }
            if let Some(s) = self.status_after_keys.borrow().get(&key) {
                *self.wait_result.borrow_mut() = Some(*s);
            }
        }
        Ok(())
    }

    /// As Herdr does: the last `lines` lines of the screen.
    fn read_visible(&self, pane_id: &str, lines: u32) -> anyhow::Result<String> {
        self.log(format!("read_visible {pane_id}"));
        if self.text_sent.get()
            && let Some(s) = self.after_text.borrow_mut().pop_front()
        {
            return Ok(s);
        }
        let screens = self.screens.borrow();
        let screen = screens.get(pane_id).map_or("", String::as_str);
        let rows: Vec<&str> = screen.split_inclusive('\n').collect();
        Ok(rows[rows.len().saturating_sub(lines as usize)..].concat())
    }

    fn report_metadata(&self, meta: &PaneMeta) -> anyhow::Result<()> {
        let tokens: Vec<String> = meta
            .tokens
            .iter()
            .map(|(k, v)| format!("{k}={}", v.as_deref().unwrap_or("-")))
            .collect();
        let labels: Vec<String> = meta
            .state_labels
            .iter()
            .map(|(k, v)| format!("{k}:{v}"))
            .collect();
        self.log(format!(
            "report_metadata {} title={} labels=[{}] {}",
            meta.pane_id,
            meta.title.as_deref().unwrap_or("-"),
            labels.join("|"),
            tokens.join(" ")
        ));
        Ok(())
    }

    fn report_agent(
        &self,
        pane_id: &str,
        agent: &str,
        state: AgentStatus,
        message: Option<&str>,
        resume: Option<&[String]>,
    ) -> anyhow::Result<()> {
        self.log(format!(
            "report_agent {pane_id} {agent} {} msg={} resume={}",
            state.as_str(),
            message.unwrap_or("-"),
            resume.map(|r| r.join(" ")).unwrap_or_else(|| "-".into())
        ));
        // As Herdr's `PaneAgentState`: `done` is its own reading, never a reported state.
        anyhow::ensure!(
            state != AgentStatus::Done,
            "invalid_params: unknown variant `done`"
        );
        self.check("report_agent")
    }

    fn notify(&self, title: &str, body: &str) -> anyhow::Result<()> {
        self.log(format!("notify {title} | {body}"));
        self.check("notify")
    }

    fn agent_prompt(&self, pane_id: &str, text: &str) -> anyhow::Result<()> {
        self.log(format!("agent_prompt {pane_id} {text}"));
        self.check("agent_prompt")?;
        // As Herdr does: no prompt into a pane that waits on a dialog.
        if self
            .snapshot
            .borrow()
            .pane(pane_id)
            .is_some_and(|p| p.agent_status == AgentStatus::Blocked)
        {
            anyhow::bail!(
                "agent_blocked: agent {pane_id} is blocked and requires interactive input"
            );
        }
        Ok(())
    }

    fn wait_status(
        &self,
        pane_id: &str,
        until: &[AgentStatus],
        timeout_ms: u64,
    ) -> anyhow::Result<AgentStatus> {
        self.log(format!("wait_status {pane_id} {timeout_ms}"));
        match *self.wait_result.borrow() {
            Some(s) if until.contains(&s) => Ok(s),
            Some(s) => anyhow::bail!("timeout: still {}", s.as_str()),
            None => Ok(until.first().copied().unwrap_or(AgentStatus::Idle)),
        }
    }

    fn focus_pane(&self, pane_id: &str) -> anyhow::Result<()> {
        self.log(format!("focus_pane {pane_id}"));
        Ok(())
    }

    fn mark_seen(&self, pane_id: &str, completion_seq: u64) -> anyhow::Result<()> {
        self.log(format!("mark_seen {pane_id} {completion_seq}"));
        self.check("mark_seen")
    }

    fn tab_rename(&self, tab_id: &str, label: &str) -> anyhow::Result<()> {
        self.log(format!("tab_rename {tab_id} {label}"));
        self.check("tab_rename")?;
        if let Some(t) = self
            .snapshot
            .borrow_mut()
            .tabs
            .iter_mut()
            .find(|t| t.tab_id == tab_id)
        {
            t.label = label.into();
        }
        Ok(())
    }

    fn close_tab(&self, tab_id: &str) -> anyhow::Result<()> {
        self.log(format!("close_tab {tab_id}"));
        self.check("close_tab")?;
        let mut snap = self.snapshot.borrow_mut();
        snap.panes.retain(|p| p.tab_id != tab_id);
        snap.tabs.retain(|t| t.tab_id != tab_id);
        Ok(())
    }

    fn close_pane(&self, pane_id: &str) -> anyhow::Result<()> {
        self.log(format!("close_pane {pane_id}"));
        self.check("close_pane")?;
        self.snapshot
            .borrow_mut()
            .panes
            .retain(|p| p.pane_id != pane_id);
        Ok(())
    }

    fn subscribe(
        &self,
        status_panes: &[String],
    ) -> anyhow::Result<Box<dyn Iterator<Item = anyhow::Result<Event>> + Send>> {
        self.log(format!("subscribe {}", status_panes.join(",")));
        match self.event_batches.borrow_mut().pop_front() {
            Some(batch) => {
                let delay = self.event_delay.get();
                Ok(Box::new(batch.into_iter().inspect(move |_| {
                    if let Some(d) = delay {
                        std::thread::sleep(d);
                    }
                })))
            }
            None => anyhow::bail!("fake: no more subscriptions"),
        }
    }
}
