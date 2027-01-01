//! `HerdrClient`: the live implementation of `HerdrApi`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::{Value, json};

use super::transport::{self, connect};
use super::{AgentStatus, Event, HerdrApi, PaneMeta, Snapshot, parse_event_line, parse_snapshot};

/// Source name kitchen uses for every metadata report.
pub const SOURCE: &str = "kitchen";

pub struct HerdrClient {
    socket: PathBuf,
}

impl HerdrClient {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
        }
    }

    /// Resolve the endpoint (see `choose_endpoint`).
    pub fn from_env() -> anyhow::Result<Self> {
        let session = std::env::var("HERDR_SESSION").ok();
        let socket = std::env::var("HERDR_SOCKET_PATH").ok();
        let session = match choose_endpoint(session.as_deref(), socket.as_deref()) {
            Endpoint::Socket(p) => return Ok(Self::new(p)),
            Endpoint::Session(s) => Some(s),
            Endpoint::Default => None,
        };
        let bin = std::env::var_os("HERDR_BIN_PATH").unwrap_or_else(|| "herdr".into());
        let mut cmd = std::process::Command::new(bin);
        if let Some(s) = session {
            cmd.arg("--session").arg(s);
        }
        let out = cmd
            .arg("status")
            .output()
            .context("running `herdr status`")?;
        let text = String::from_utf8_lossy(&out.stdout);
        let socket = socket_from_status(&text)
            .ok_or_else(|| anyhow::anyhow!("no `socket:` line in `herdr status` output"))?;
        Ok(Self::new(socket))
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    fn call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        self.call_within(method, params, transport::READ_TIMEOUT)
    }

    fn call_within(
        &self,
        method: &str,
        params: Value,
        timeout: std::time::Duration,
    ) -> anyhow::Result<Value> {
        let conn = connect(&self.socket)
            .with_context(|| format!("connecting to herdr at {}", self.socket.display()))?;
        transport::call_timeout(conn, method, params, timeout)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Endpoint {
    Session(String),
    Socket(String),
    Default,
}

/// An explicit `HERDR_SESSION` wins over an inherited `HERDR_SOCKET_PATH`: a shell
/// inside a Herdr pane always inherits the live session's socket, and kitchen must
/// never act on the live session when a different one was asked for.
pub fn choose_endpoint(session: Option<&str>, socket: Option<&str>) -> Endpoint {
    match (
        session.filter(|s| !s.is_empty()),
        socket.filter(|s| !s.is_empty()),
    ) {
        (Some(s), _) => Endpoint::Session(s.to_string()),
        (None, Some(p)) => Endpoint::Socket(p.to_string()),
        (None, None) => Endpoint::Default,
    }
}

/// Extract the server socket path from `herdr status` output.
pub fn socket_from_status(text: &str) -> Option<String> {
    let mut in_server = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("server:") {
            in_server = true;
        } else if in_server && let Some(rest) = t.strip_prefix("socket:") {
            return Some(rest.trim().to_string());
        }
    }
    None
}

fn str_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for k in path {
        cur = cur.get(k)?;
    }
    cur.as_str()
}

impl HerdrApi for HerdrClient {
    fn snapshot(&self) -> anyhow::Result<Snapshot> {
        parse_snapshot(&self.call("session.snapshot", json!({}))?)
    }

    fn workspace_create(&self, label: &str, cwd: &Path) -> anyhow::Result<String> {
        let r = self.call(
            "workspace.create",
            json!({"label": label, "cwd": cwd, "focus": false}),
        )?;
        str_at(&r, &["workspace", "workspace_id"])
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("workspace.create returned no workspace_id"))
    }

    fn tab_create(
        &self,
        workspace_id: &str,
        label: &str,
        cwd: &Path,
        env: &BTreeMap<String, String>,
    ) -> anyhow::Result<String> {
        let r = self.call(
            "tab.create",
            json!({"workspace_id": workspace_id, "label": label, "cwd": cwd, "env": env, "focus": false}),
        )?;
        str_at(&r, &["root_pane", "pane_id"])
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("tab.create returned no root pane"))
    }

    fn send_text(&self, pane_id: &str, text: &str) -> anyhow::Result<()> {
        self.call("pane.send_text", json!({"pane_id": pane_id, "text": text}))?;
        Ok(())
    }

    fn send_keys(&self, pane_id: &str, keys: &[&str]) -> anyhow::Result<()> {
        self.call("pane.send_keys", json!({"pane_id": pane_id, "keys": keys}))?;
        Ok(())
    }

    fn read_visible(&self, pane_id: &str, lines: u32) -> anyhow::Result<String> {
        let r = self.call(
            "pane.read",
            json!({"pane_id": pane_id, "source": "visible", "lines": lines, "strip_ansi": true}),
        )?;
        Ok(str_at(&r, &["read", "text"])
            .unwrap_or_default()
            .to_string())
    }

    fn report_metadata(&self, meta: &PaneMeta) -> anyhow::Result<()> {
        let mut p = json!({
            "pane_id": meta.pane_id,
            "source": SOURCE,
            "state_labels": meta.state_labels,
            "clear_state_labels": meta.clear_state_labels,
            "tokens": meta.tokens,
        });
        if let Some(a) = &meta.agent {
            p["agent"] = json!(a);
        }
        if let Some(t) = &meta.title {
            p["title"] = json!(t);
        }
        if let Some(d) = &meta.display_agent {
            p["display_agent"] = json!(d);
        }
        self.call("pane.report_metadata", p)?;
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
        let mut p =
            json!({"pane_id": pane_id, "source": SOURCE, "agent": agent, "state": state.as_str()});
        if let Some(m) = message {
            p["message"] = json!(m);
        }
        if let Some(r) = resume {
            p["resume_argv"] = json!(r);
        }
        self.call("pane.report_agent", p)?;
        Ok(())
    }

    fn notify(&self, title: &str, body: &str) -> anyhow::Result<()> {
        self.call(
            "notification.show",
            json!({"title": title, "body": body, "sound": "request"}),
        )?;
        Ok(())
    }

    fn agent_prompt(&self, pane_id: &str, text: &str) -> anyhow::Result<()> {
        self.call("agent.prompt", json!({"target": pane_id, "text": text}))?;
        Ok(())
    }

    fn wait_status(
        &self,
        pane_id: &str,
        until: &[AgentStatus],
        timeout_ms: u64,
    ) -> anyhow::Result<AgentStatus> {
        let until: Vec<&str> = until.iter().map(|s| s.as_str()).collect();
        // The server holds this request for up to `timeout_ms`.
        let r = self.call_within(
            "agent.wait",
            json!({"target": pane_id, "until": until, "timeout_ms": timeout_ms}),
            std::time::Duration::from_millis(timeout_ms) + transport::READ_TIMEOUT,
        )?;
        let s = str_at(&r, &["agent", "agent_status"])
            .or_else(|| str_at(&r, &["agent_status"]))
            .unwrap_or("unknown");
        Ok(serde_json::from_value(json!(s)).unwrap_or_default())
    }

    fn focus_pane(&self, pane_id: &str) -> anyhow::Result<()> {
        // `pane.focus`, not `agent.focus`: a plain shell (the inspector's run tab) has no agent.
        self.call("pane.focus", json!({"pane_id": pane_id}))?;
        Ok(())
    }

    fn mark_seen(&self, pane_id: &str, completion_seq: u64) -> anyhow::Result<()> {
        self.call(
            "pane.mark_seen",
            json!({"pane_id": pane_id, "completion_seq": completion_seq}),
        )?;
        Ok(())
    }

    fn close_tab(&self, tab_id: &str) -> anyhow::Result<()> {
        self.call("tab.close", json!({"tab_id": tab_id}))?;
        Ok(())
    }

    fn tab_rename(&self, tab_id: &str, label: &str) -> anyhow::Result<()> {
        self.call("tab.rename", json!({"tab_id": tab_id, "label": label}))?;
        Ok(())
    }

    fn close_pane(&self, pane_id: &str) -> anyhow::Result<()> {
        self.call("pane.close", json!({"pane_id": pane_id}))?;
        Ok(())
    }

    fn subscribe(
        &self,
        status_panes: &[String],
    ) -> anyhow::Result<Box<dyn Iterator<Item = anyhow::Result<Event>> + Send>> {
        let mut subs = vec![
            json!({"type": "pane.created"}),
            json!({"type": "pane.closed"}),
            json!({"type": "pane.exited"}),
        ];
        subs.extend(
            status_panes
                .iter()
                .map(|p| json!({"type": "pane.agent_status_changed", "pane_id": p})),
        );
        let mut conn = connect(&self.socket)?;
        transport::send(
            conn.as_mut(),
            "events.subscribe",
            json!({"subscriptions": subs}),
        )?;
        let mut reader = BufReader::new(conn);
        let mut ack = String::new();
        reader.read_line(&mut ack)?;
        transport::decode_response(&ack).context("events.subscribe")?;
        let lines = reader.lines().map(|l| match l {
            Ok(line) => parse_event_line(&line),
            Err(e) => Err(e.into()),
        });
        Ok(Box::new(lines))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_session_beats_inherited_socket() {
        // Inside a Herdr pane HERDR_SOCKET_PATH points at the user's live session;
        // an explicit HERDR_SESSION must still win so lab runs never touch it.
        assert_eq!(
            choose_endpoint(Some("kitchen-lab"), Some(r"C:\live\herdr.sock")),
            Endpoint::Session("kitchen-lab".into())
        );
        assert_eq!(
            choose_endpoint(None, Some(r"C:\live\herdr.sock")),
            Endpoint::Socket(r"C:\live\herdr.sock".into())
        );
        assert_eq!(choose_endpoint(None, None), Endpoint::Default);
        assert_eq!(choose_endpoint(Some(""), None), Endpoint::Default);
    }

    #[test]
    fn socket_from_status_reads_server_socket() {
        let text =
            "client:\n  version: x\n\nserver:\n  status: running\n  socket: C:\\h\\herdr.sock\n";
        assert_eq!(
            socket_from_status(text).as_deref(),
            Some(r"C:\h\herdr.sock")
        );
        assert_eq!(socket_from_status("client:\n"), None);
    }
}
