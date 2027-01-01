//! Herdr socket API: DTOs, the `HerdrApi` trait, and event/snapshot parsing.

pub mod client;
pub mod transport;

#[cfg(any(test, feature = "fake"))]
pub mod fake;

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

/// Agent lifecycle status as reported by Herdr.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    Idle,
    Working,
    Blocked,
    Done,
    #[default]
    #[serde(other)]
    Unknown,
}

impl AgentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentStatus::Idle => "idle",
            AgentStatus::Working => "working",
            AgentStatus::Blocked => "blocked",
            AgentStatus::Done => "done",
            AgentStatus::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AgentSession {
    pub source: String,
    pub kind: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PaneInfo {
    pub pane_id: String,
    pub workspace_id: String,
    #[serde(default)]
    pub tab_id: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub agent_status: AgentStatus,
    #[serde(default)]
    pub agent_session: Option<AgentSession>,
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WorkspaceInfo {
    pub workspace_id: String,
    pub label: String,
    #[serde(default)]
    pub agent_status: AgentStatus,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TabInfo {
    pub tab_id: String,
    pub workspace_id: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct Snapshot {
    #[serde(default)]
    pub panes: Vec<PaneInfo>,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceInfo>,
    #[serde(default)]
    pub tabs: Vec<TabInfo>,
    /// Detected agents (the board reads their finished turns, `tui::seen`).
    #[serde(default)]
    pub agents: Vec<AgentInfo>,
    /// The pane focused in Herdr's UI.
    #[serde(default)]
    pub focused_pane_id: Option<String>,
}

/// An entry of the snapshot's `agents`: what the panes list does not carry.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AgentInfo {
    pub pane_id: String,
    /// Herdr's sequence number of the agent's newest finished turn; none before the first.
    #[serde(default)]
    pub completion_seq: Option<u64>,
}

impl Snapshot {
    pub fn pane(&self, pane_id: &str) -> Option<&PaneInfo> {
        self.panes.iter().find(|p| p.pane_id == pane_id)
    }

    pub fn workspace_by_label(&self, label: &str) -> Option<&WorkspaceInfo> {
        self.workspaces.iter().find(|w| w.label == label)
    }
}

/// A pushed subscription event, reduced to what kitchen reacts to.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    StatusChanged {
        pane_id: String,
        status: AgentStatus,
    },
    PaneCreated {
        pane_id: String,
        workspace_id: String,
    },
    PaneClosed {
        pane_id: String,
    },
    PaneExited {
        pane_id: String,
    },
    /// The server dropped events for this subscriber; resync from a snapshot.
    Lost,
    Other,
}

/// Display-only pane metadata published by kitchen (`source = "kitchen"`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PaneMeta {
    pub pane_id: String,
    /// Agent the metadata applies to. Must be `Some("claude")` on a Claude pane and
    /// `None` on a plain shell pane: Herdr ignores a mismatched agent silently.
    pub agent: Option<String>,
    pub title: Option<String>,
    pub display_agent: Option<String>,
    pub state_labels: BTreeMap<String, String>,
    pub clear_state_labels: bool,
    /// `None` clears a token.
    pub tokens: BTreeMap<String, Option<String>>,
}

/// Everything kitchen needs from Herdr. `HerdrClient` talks to a live server;
/// `FakeHerdr` scripts it in tests.
pub trait HerdrApi {
    fn snapshot(&self) -> anyhow::Result<Snapshot>;
    fn workspace_create(&self, label: &str, cwd: &Path) -> anyhow::Result<String>;
    fn tab_create(
        &self,
        workspace_id: &str,
        label: &str,
        cwd: &Path,
        env: &BTreeMap<String, String>,
    ) -> anyhow::Result<String>;
    fn send_text(&self, pane_id: &str, text: &str) -> anyhow::Result<()>;
    fn send_keys(&self, pane_id: &str, keys: &[&str]) -> anyhow::Result<()>;
    fn read_visible(&self, pane_id: &str, lines: u32) -> anyhow::Result<String>;
    fn report_metadata(&self, meta: &PaneMeta) -> anyhow::Result<()>;
    /// Claim a non-Claude pane as agent `agent` in `state` (`pane.report_agent`); `resume` is
    /// the command Herdr runs in the pane after a restart (a plain command name first).
    fn report_agent(
        &self,
        pane_id: &str,
        agent: &str,
        state: AgentStatus,
        message: Option<&str>,
        resume: Option<&[String]>,
    ) -> anyhow::Result<()>;
    fn notify(&self, title: &str, body: &str) -> anyhow::Result<()>;
    fn agent_prompt(&self, pane_id: &str, text: &str) -> anyhow::Result<()>;
    fn wait_status(
        &self,
        pane_id: &str,
        until: &[AgentStatus],
        timeout_ms: u64,
    ) -> anyhow::Result<AgentStatus>;
    fn focus_pane(&self, pane_id: &str) -> anyhow::Result<()>;
    /// The author saw the pane's finished turns up to `completion_seq` elsewhere: Herdr's
    /// sidebar drops its "done" badge, the focus stays (`pane.mark_seen`). Only the author's
    /// patched Herdr (`kitchen3` on) knows it; the official build returns an error.
    fn mark_seen(&self, pane_id: &str, completion_seq: u64) -> anyhow::Result<()>;
    fn close_tab(&self, tab_id: &str) -> anyhow::Result<()>;
    /// Set a tab's label (`tab.rename`).
    fn tab_rename(&self, tab_id: &str, label: &str) -> anyhow::Result<()>;
    /// Close one pane; Herdr closes its tab when it was the last pane.
    fn close_pane(&self, pane_id: &str) -> anyhow::Result<()>;
    /// Global pane lifecycle events plus status changes for `status_panes`.
    /// Every id in `status_panes` must exist, or Herdr rejects the request.
    fn subscribe(
        &self,
        status_panes: &[String],
    ) -> anyhow::Result<Box<dyn Iterator<Item = anyhow::Result<Event>> + Send>>;
}

/// Parse one pushed line from an `events.subscribe` connection.
pub fn parse_event_line(line: &str) -> anyhow::Result<Event> {
    let v: Value = serde_json::from_str(line.trim())?;
    if let Some(err) = v.get("error") {
        let code = err.get("code").and_then(Value::as_str).unwrap_or("unknown");
        if code == "events_lost" {
            return Ok(Event::Lost);
        }
        let message = err.get("message").and_then(Value::as_str).unwrap_or("");
        anyhow::bail!(transport::HerdrError {
            code: code.into(),
            message: message.into()
        });
    }
    let name = v
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or("")
        .replace('.', "_");
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    let pane_id = |d: &Value| -> String {
        d.get("pane_id")
            .or_else(|| d.get("pane").and_then(|p| p.get("pane_id")))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Ok(match name.as_str() {
        "pane_agent_status_changed" => Event::StatusChanged {
            pane_id: pane_id(&data),
            status: serde_json::from_value(data.get("agent_status").cloned().unwrap_or_default())
                .unwrap_or_default(),
        },
        "pane_created" => {
            let pane = data.get("pane").unwrap_or(&data);
            Event::PaneCreated {
                pane_id: pane_id(&data),
                workspace_id: pane
                    .get("workspace_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            }
        }
        "pane_closed" => Event::PaneClosed {
            pane_id: pane_id(&data),
        },
        "pane_exited" => Event::PaneExited {
            pane_id: pane_id(&data),
        },
        _ => Event::Other,
    })
}

/// Parse a `session.snapshot` response (`{"result":{"snapshot":{...}}}`) or its inner object.
pub fn parse_snapshot(v: &Value) -> anyhow::Result<Snapshot> {
    let inner = v
        .get("result")
        .unwrap_or(v)
        .get("snapshot")
        .unwrap_or_else(|| v.get("result").unwrap_or(v));
    Ok(serde_json::from_value(inner.clone())?)
}

/// Wait until Herdr has detected an agent in `pane_id` and it is idle or blocked.
/// `agent.wait` fails with `agent_not_found` until detection, so poll the snapshot.
pub fn wait_agent_ready(
    api: &dyn HerdrApi,
    pane_id: &str,
    timeout: std::time::Duration,
    poll: std::time::Duration,
) -> anyhow::Result<AgentStatus> {
    let deadline = std::time::Instant::now() + timeout;
    let mut last = None;
    loop {
        if let Ok(snap) = api.snapshot()
            && let Some(p) = snap.pane(pane_id)
        {
            last = Some(p.agent_status);
            if p.agent.is_some()
                && matches!(
                    p.agent_status,
                    AgentStatus::Idle | AgentStatus::Blocked | AgentStatus::Done
                )
            {
                return Ok(p.agent_status);
            }
        }
        if std::time::Instant::now() >= deadline {
            anyhow::bail!(
                "agent in {pane_id} not ready after {timeout:?} (last status: {})",
                last.map_or("missing", AgentStatus::as_str)
            );
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_close_pane_keeps_the_neighbour() {
        let f = fake::FakeHerdr::new();
        f.add_pane("a", "w1", AgentStatus::Idle);
        f.add_pane("b", "w1", AgentStatus::Idle);
        for p in f.snapshot.borrow_mut().panes.iter_mut() {
            p.tab_id = "tab-x".into();
        }
        f.close_pane("a").unwrap();
        let snap = f.snapshot().unwrap();
        assert!(snap.pane("a").is_none());
        assert!(snap.pane("b").is_some(), "the neighbour survives");
        assert_eq!(f.count("close_pane a"), 1);
        f.close_tab("tab-x").unwrap();
        assert!(f.snapshot().unwrap().pane("b").is_none());
    }

    #[test]
    fn wait_agent_ready_returns_once_detected_and_settled() {
        let f = fake::FakeHerdr::new();
        f.add_pane("p1", "w1", AgentStatus::Idle);
        let ms = std::time::Duration::from_millis;
        assert_eq!(
            wait_agent_ready(&f, "p1", ms(50), ms(1)).unwrap(),
            AgentStatus::Idle
        );
        // After a finished turn Herdr reports `done`; the agent is ready for input.
        f.set_status("p1", AgentStatus::Done);
        assert_eq!(
            wait_agent_ready(&f, "p1", ms(50), ms(1)).unwrap(),
            AgentStatus::Done
        );
        f.set_status("p1", AgentStatus::Working);
        let e = wait_agent_ready(&f, "p1", ms(20), ms(1))
            .unwrap_err()
            .to_string();
        assert!(e.contains("not ready"), "{e}");
        f.set_agent("p1", None);
        f.set_status("p1", AgentStatus::Idle);
        assert!(wait_agent_ready(&f, "p1", ms(20), ms(1)).is_err());
        assert!(wait_agent_ready(&f, "missing", ms(20), ms(1)).is_err());
    }

    #[test]
    fn parses_status_changed_event() {
        let ev = parse_event_line(include_str!(
            "../../tests/fixtures/event_status_changed.json"
        ))
        .unwrap();
        assert_eq!(
            ev,
            Event::StatusChanged {
                pane_id: "w2:p1".into(),
                status: AgentStatus::Blocked
            }
        );
    }

    #[test]
    fn parses_pane_created_event() {
        let ev =
            parse_event_line(include_str!("../../tests/fixtures/event_pane_created.json")).unwrap();
        assert_eq!(
            ev,
            Event::PaneCreated {
                pane_id: "w2:p1".into(),
                workspace_id: "w2".into()
            }
        );
    }

    #[test]
    fn parses_pane_closed_both_spellings() {
        for name in ["pane_closed", "pane.closed"] {
            let line = format!(
                r#"{{"data":{{"pane_id":"w1:p9","type":"pane_closed","workspace_id":"w1"}},"event":"{name}"}}"#
            );
            assert_eq!(
                parse_event_line(&line).unwrap(),
                Event::PaneClosed {
                    pane_id: "w1:p9".into()
                }
            );
        }
    }

    #[test]
    fn events_lost_error_is_lost() {
        let line = r#"{"id":"s1","error":{"code":"events_lost","message":"behind"}}"#;
        assert_eq!(parse_event_line(line).unwrap(), Event::Lost);
    }

    #[test]
    fn other_error_is_err() {
        let line = r#"{"id":"s1","error":{"code":"not_found","message":"pane not found"}}"#;
        let e = parse_event_line(line).unwrap_err().to_string();
        assert!(e.contains("not_found"), "{e}");
    }

    #[test]
    fn unknown_event_is_other() {
        let line = r#"{"data":{"type":"layout_updated"},"event":"layout_updated"}"#;
        assert_eq!(parse_event_line(line).unwrap(), Event::Other);
    }

    #[test]
    fn parses_snapshot_fixture() {
        let v: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/snapshot.json")).unwrap();
        let s = parse_snapshot(&v).unwrap();
        assert_eq!(s.panes.len(), 2);
        let p = s.pane("w1:p4X").unwrap();
        assert_eq!(p.agent_status, AgentStatus::Idle);
        assert_eq!(p.tokens.get("cost").map(String::as_str), Some("$1.25"));
        assert_eq!(
            p.agent_session.as_ref().unwrap().value,
            "00000000-0000-0000-0000-000000000001"
        );
        assert_eq!(
            s.pane("w1:p4R").unwrap().title.as_deref(),
            Some("kitchen bus")
        );
        assert_eq!(s.workspace_by_label("example").unwrap().workspace_id, "w1");
        assert_eq!(s.tabs.len(), 2);
    }

    #[test]
    fn unknown_status_string_is_unknown() {
        let p: PaneInfo =
            serde_json::from_str(r#"{"pane_id":"a","workspace_id":"w","agent_status":"sleeping"}"#)
                .unwrap();
        assert_eq!(p.agent_status, AgentStatus::Unknown);
    }
}
