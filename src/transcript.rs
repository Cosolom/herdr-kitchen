//! Token usage of a Claude Code session, read from its JSONL transcript.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Usage {
    /// Sum over assistant messages of input (incl. cache) + output tokens.
    pub total_tokens: u64,
    /// Largest single-message context (input + cache creation + cache read).
    pub ctx_peak: u64,
    /// Context of the last counted message: the session's current context size.
    pub last_ctx: u64,
    /// The largest context since each moment asked for (`UsageReader::peaks_since`). A message
    /// without a time counts for every one.
    pub peaks: Vec<(DateTime<Utc>, u64)>,
    /// Model of the newest assistant turn (`message.model`, e.g. `claude-opus-5-5`).
    pub model: Option<String>,
    /// Reasoning effort of the newest assistant turn (`effort`); `None` when that turn
    /// carries none (older Claude Code).
    pub effort: Option<String>,
    /// The session's name, from its newest `custom-title` line (`--name`, `/rename`).
    pub title: Option<String>,
    /// The model's context window in tokens, when the transcript reports it (Claude Code's
    /// does not).
    pub window: Option<u64>,
    /// Tokens per model, for agents whose cost kitchen estimates (`[prices]`); empty for
    /// Claude Code, whose cost Herdr reports.
    pub by_model: std::collections::BTreeMap<String, ModelTokens>,
    /// Background work that died with an earlier session, while the agent has not gone on since.
    pub lost: Option<Lost>,
}

/// Background commands a restart of the session killed. Claude Code notes them in the conversation
/// when it resumes, but starts no turn for that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    pub commands: u32,
    /// The time of the newest note, as written.
    pub at: String,
}

/// How many commands the transcript line `v` notes as lost in a restart.
fn lost_in(v: &serde_json::Value) -> Option<u32> {
    let content = v.pointer("/message/content")?;
    let text = content
        .as_str()
        .or_else(|| content.pointer("/0/text")?.as_str())?;
    if !text.starts_with("<task-notification>") {
        return None;
    }
    let (_, rest) = text.split_once("<summary>")?;
    let (summary, _) = rest.split_once("</summary>")?;
    summary
        .contains("finish before the previous session ended")
        .then(|| {
            let first = summary.split_whitespace().next();
            first.and_then(|n| n.parse().ok()).unwrap_or(1)
        })
}

impl Usage {
    /// Count a message's context, sent at `at`.
    pub(crate) fn context(&mut self, ctx: u64, at: Option<DateTime<Utc>>) {
        self.last_ctx = ctx;
        self.ctx_peak = self.ctx_peak.max(ctx);
        for (since, peak) in &mut self.peaks {
            if at.is_none_or(|t| t >= *since) {
                *peak = (*peak).max(ctx);
            }
        }
    }

    /// Everything counted so far is void (the file is read again); the moments asked for stay.
    pub(crate) fn restart(&mut self) {
        let peaks = std::mem::take(&mut self.peaks);
        *self = Self {
            peaks: peaks.into_iter().map(|(t, _)| (t, 0)).collect(),
            ..Self::default()
        };
    }
}

/// The `timestamp` of a transcript line.
pub(crate) fn stamp_of(v: &serde_json::Value) -> Option<DateTime<Utc>> {
    let t = DateTime::parse_from_rfc3339(v.get("timestamp")?.as_str()?).ok()?;
    Some(t.with_timezone(&Utc))
}

/// Tokens a session spent on one model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModelTokens {
    /// Input without its cached part; cache writes count here.
    pub input: u64,
    pub cached: u64,
    pub output: u64,
}

/// What a JSONL file gained since `offset`.
pub(crate) struct Gained {
    buf: Vec<u8>,
    /// Where the last complete line ends.
    complete: usize,
    /// The file is shorter than what was already read: it is read from the start again.
    pub restarted: bool,
}

impl Gained {
    /// The complete lines.
    pub fn lines(&self) -> impl Iterator<Item = &[u8]> {
        self.buf[..self.complete].split(|&b| b == b'\n')
    }
    /// The half-written last line; empty without one.
    pub fn tail(&self) -> &[u8] {
        &self.buf[self.complete..]
    }
}

/// Read what `path` gained since `offset` and move `offset` past its complete lines.
pub(crate) fn gained(path: &Path, offset: &mut u64) -> std::io::Result<Gained> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let restarted = f.metadata()?.len() < *offset;
    if restarted {
        *offset = 0;
    }
    f.seek(SeekFrom::Start(*offset))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let complete = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    *offset += complete as u64;
    Ok(Gained {
        buf,
        complete,
        restarted,
    })
}

/// Default location of Claude Code transcripts.
pub fn default_projects_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".claude")
        .join("projects")
}

/// Path of `<projects_dir>/*/<session_id>.jsonl`, if it exists.
pub fn find(session_id: &str, projects_dir: &Path) -> Option<PathBuf> {
    if session_id.is_empty() || session_id.contains(['/', '\\', '*', '?']) {
        return None;
    }
    let pattern = projects_dir.join("*").join(format!("{session_id}.jsonl"));
    glob::glob(&pattern.to_string_lossy())
        .ok()?
        .flatten()
        .next()
}

/// Path of a subagent's transcript, `<projects_dir>/*/<session_id>/subagents/agent-<key>.jsonl`
/// (`key` is the hook's `agent_id`), if it exists.
pub fn find_subagent(session_id: &str, key: &str, projects_dir: &Path) -> Option<PathBuf> {
    let unsafe_part = |s: &str| s.is_empty() || s.contains(['/', '\\', '*', '?', '[', ']']);
    if unsafe_part(session_id) || unsafe_part(key) {
        return None;
    }
    let pattern = projects_dir
        .join("*")
        .join(session_id)
        .join("subagents")
        .join(format!("agent-{key}.jsonl"));
    glob::glob(&pattern.to_string_lossy())
        .ok()?
        .flatten()
        .next()
}

/// Find `<projects_dir>/*/<session_id>.jsonl` and sum its usage.
pub fn usage(session_id: &str, projects_dir: &Path) -> Option<Usage> {
    usage_of_file(&find(session_id, projects_dir)?)
}

/// Usage of a whole transcript file, including a final line without a newline.
pub fn usage_of_file(path: &Path) -> Option<Usage> {
    let mut c = Cursor::new(path.to_path_buf());
    c.read(true).ok()
}

impl crate::agent::UsageReader for Cursor {
    fn advance(&mut self) -> std::io::Result<Usage> {
        Cursor::advance(self)
    }
    fn read_all(&mut self) -> std::io::Result<Usage> {
        self.read(true)
    }
    fn peaks_since(&mut self, since: &[DateTime<Utc>]) {
        self.usage.peaks = since.iter().map(|t| (*t, 0)).collect();
    }
}

/// Incremental reader of one transcript. Claude Code writes one line per content
/// block, each repeating its message's `usage`, so a message counts once by `message.id`.
/// Only complete lines are consumed; a half-written last line is read again next time.
#[derive(Debug)]
pub struct Cursor {
    path: PathBuf,
    offset: u64,
    seen: std::collections::HashSet<String>,
    usage: Usage,
}

impl Cursor {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            offset: 0,
            seen: Default::default(),
            usage: Usage::default(),
        }
    }

    /// Read lines appended since the last call and return the running totals.
    /// A file shorter than what was already read is recounted from the start.
    pub fn advance(&mut self) -> std::io::Result<Usage> {
        self.read(false)
    }

    fn read(&mut self, include_tail: bool) -> std::io::Result<Usage> {
        let g = gained(&self.path, &mut self.offset)?;
        if g.restarted {
            self.seen.clear();
            self.usage.restart();
        }
        for line in g.lines() {
            self.count(line);
        }
        if include_tail {
            self.count(g.tail());
        }
        Ok(self.usage.clone())
    }

    fn count(&mut self, line: &[u8]) {
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else {
            return;
        };
        if v.get("type").and_then(serde_json::Value::as_str) == Some("custom-title") {
            if let Some(t) = v.get("customTitle").and_then(serde_json::Value::as_str) {
                self.usage.title = Some(t.to_string());
            }
            return;
        }
        if v.get("type").and_then(serde_json::Value::as_str) == Some("user") {
            if let Some(n) = lost_in(&v) {
                let before = self.usage.lost.take().map_or(0, |l| l.commands);
                let at = v.get("timestamp").and_then(serde_json::Value::as_str);
                self.usage.lost = Some(Lost {
                    commands: before + n,
                    at: at.unwrap_or_default().to_string(),
                });
            }
            return;
        }
        let Some(usage) = v.pointer("/message/usage") else {
            return;
        };
        self.usage.lost = None;
        // A synthetic turn (an API error Claude Code writes itself) names no real model.
        if let Some(model) = v
            .pointer("/message/model")
            .and_then(serde_json::Value::as_str)
            && !model.starts_with('<')
        {
            self.usage.model = Some(model.to_string());
            self.usage.effort = v
                .get("effort")
                .and_then(serde_json::Value::as_str)
                .map(String::from);
        }
        if let Some(id) = v.pointer("/message/id").and_then(serde_json::Value::as_str)
            && !self.seen.insert(id.to_string())
        {
            return;
        }
        let n = |k: &str| {
            usage
                .get(k)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        let ctx =
            n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens");
        self.usage.context(ctx, stamp_of(&v));
        self.usage.total_tokens += ctx + n("output_tokens");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(ctx_parts: (u64, u64, u64), output: u64) -> String {
        serde_json::json!({
            "type": "assistant",
            "message": {"usage": {
                "input_tokens": ctx_parts.0,
                "cache_creation_input_tokens": ctx_parts.1,
                "cache_read_input_tokens": ctx_parts.2,
                "output_tokens": output
            }}
        })
        .to_string()
    }

    #[test]
    fn usage_sums_and_peaks() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("C--example");
        std::fs::create_dir_all(&proj).unwrap();
        let body = [
            r#"{"type":"user","message":{"content":"hi"}}"#.to_string(),
            line((10, 490, 500), 10),
            "not json".to_string(),
            line((0, 1000, 2000), 20),
        ]
        .join("\n");
        std::fs::write(proj.join("sess-1.jsonl"), body).unwrap();
        let u = usage("sess-1", dir.path()).unwrap();
        assert_eq!(u.ctx_peak, 3000);
        assert_eq!(u.total_tokens, 1000 + 10 + 3000 + 20);
    }

    fn mline(id: &str, ctx_parts: (u64, u64, u64), output: u64) -> String {
        serde_json::json!({
            "type": "assistant",
            "message": {"id": id, "usage": {
                "input_tokens": ctx_parts.0,
                "cache_creation_input_tokens": ctx_parts.1,
                "cache_read_input_tokens": ctx_parts.2,
                "output_tokens": output
            }}
        })
        .to_string()
    }

    #[test]
    fn usage_counts_each_message_id_once() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("C--example");
        std::fs::create_dir_all(&proj).unwrap();
        let body = [
            mline("m1", (10, 490, 500), 10),
            mline("m1", (10, 490, 500), 10),
            mline("m2", (0, 1000, 2000), 20),
        ]
        .join("\n");
        std::fs::write(proj.join("sess-2.jsonl"), body).unwrap();
        let u = usage("sess-2", dir.path()).unwrap();
        assert_eq!(u.total_tokens, 1010 + 3020);
        assert_eq!(u.ctx_peak, 3000);
        assert_eq!(u.last_ctx, 3000);
    }

    #[test]
    fn cursor_skips_half_written_line() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("s.jsonl");
        let m1 = mline("m1", (10, 490, 500), 10);
        let m2 = mline("m2", (0, 1000, 2000), 20);
        let (head, tail) = m2.split_at(m2.len() / 2);
        std::fs::write(&f, format!("{m1}\n{head}")).unwrap();
        let mut c = Cursor::new(f.clone());
        assert_eq!(c.advance().unwrap().total_tokens, 1010);
        std::fs::write(&f, format!("{m1}\n{head}{tail}\n")).unwrap();
        let u = c.advance().unwrap();
        assert_eq!(u.total_tokens, 1010 + 3020);
        assert_eq!(u.last_ctx, 3000);
    }

    #[test]
    fn cursor_recounts_after_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("s.jsonl");
        let m1 = mline("m1", (10, 490, 500), 10);
        let m2 = mline("m2", (0, 1000, 2000), 20);
        std::fs::write(&f, format!("{m1}\n{m2}\n")).unwrap();
        let mut c = Cursor::new(f.clone());
        assert_eq!(c.advance().unwrap().total_tokens, 1010 + 3020);
        std::fs::write(&f, format!("{m1}\n")).unwrap();
        let u = c.advance().unwrap();
        assert_eq!(u.total_tokens, 1010);
        assert_eq!(u.ctx_peak, 1000);
    }

    #[test]
    fn model_and_effort_come_from_the_newest_turn() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("s.jsonl");
        let turn = |id: &str, model: &str, effort: Option<&str>| {
            let mut v = serde_json::json!({
                "type": "assistant",
                "message": {"id": id, "model": model, "usage": {"input_tokens": 1, "output_tokens": 1}}
            });
            if let Some(e) = effort {
                v["effort"] = e.into();
            }
            v.to_string()
        };
        std::fs::write(
            &f,
            format!("{}\n", turn("m1", "claude-opus-5-5", Some("high"))),
        )
        .unwrap();
        let mut c = Cursor::new(f.clone());
        let u = c.advance().unwrap();
        assert_eq!(
            (u.model.as_deref(), u.effort.as_deref()),
            (Some("claude-opus-5-5"), Some("high"))
        );
        // `/model` switched: the next turn names the new model and effort.
        let body = [
            turn("m1", "claude-opus-5-5", Some("high")),
            turn("m2", "claude-sonnet-5-5", Some("low")),
            // An API error is written as a synthetic turn: not a model.
            turn("m3", "<synthetic>", None),
        ]
        .join("\n");
        std::fs::write(&f, format!("{body}\n")).unwrap();
        let u = c.advance().unwrap();
        assert_eq!(
            (u.model.as_deref(), u.effort.as_deref()),
            (Some("claude-sonnet-5-5"), Some("low"))
        );
        // An older Claude Code writes no effort: the model alone.
        std::fs::write(
            &f,
            format!("{body}\n{}\n", turn("m4", "claude-haiku-5-5", None)),
        )
        .unwrap();
        let u = c.advance().unwrap();
        assert_eq!(
            (u.model.as_deref(), u.effort.as_deref()),
            (Some("claude-haiku-5-5"), None)
        );
    }

    #[test]
    fn title_is_the_newest_custom_title() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("s.jsonl");
        let title = |t: &str| {
            serde_json::json!({"type": "custom-title", "customTitle": t, "sessionId": "s"})
                .to_string()
        };
        std::fs::write(&f, format!("{}\n", line((1, 0, 0), 1))).unwrap();
        let mut c = Cursor::new(f.clone());
        assert_eq!(c.advance().unwrap().title, None, "no name yet");
        std::fs::write(
            &f,
            format!(
                "{}\n{}\n{}\n",
                line((1, 0, 0), 1),
                title("T-1 a@t"),
                title("T-2 b@t")
            ),
        )
        .unwrap();
        assert_eq!(c.advance().unwrap().title.as_deref(), Some("T-2 b@t"));
    }

    /// What Claude Code writes on a resume for background work that died with the session.
    fn lost_note(summary: &str, at: &str) -> String {
        serde_json::json!({"type": "user", "timestamp": at, "message": {"role": "user", "content":
            format!("<task-notification>\n<task-id>b1</task-id>\n<status>stopped</status>\n\
                <summary>{summary}</summary>\n<note>No completion record was found.</note>\n\
                </task-notification>")}})
        .to_string()
    }

    const ONE: &str = "Background shell command didn't finish before the previous session ended";
    const THREE: &str = "3 background shell command tasks didn't finish before the previous \
                         session ended. Task ids: b1, b2, b3";

    fn lost_of(lines: &[String]) -> Option<Lost> {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("s.jsonl");
        std::fs::write(&f, lines.join("\n") + "\n").unwrap();
        Cursor::new(f).advance().unwrap().lost
    }

    #[test]
    fn commands_lost_in_a_restart_count_until_the_next_turn() {
        let turn = mline("m1", (1, 0, 0), 1);
        let lost = |commands, at: &str| {
            Some(Lost {
                commands,
                at: at.into(),
            })
        };
        assert_eq!(lost_of(std::slice::from_ref(&turn)), None);
        assert_eq!(
            lost_of(&[turn.clone(), lost_note(ONE, "t1")]),
            lost(1, "t1")
        );
        assert_eq!(
            lost_of(&[turn.clone(), lost_note(ONE, "t1"), lost_note(THREE, "t2")]),
            lost(4, "t2")
        );
        // A slash command (`/rename` from the bus) is no turn.
        let rename =
            r#"{"type":"user","message":{"content":"<command-name>/rename</command-name>"}}"#;
        assert_eq!(
            lost_of(&[lost_note(ONE, "t1"), rename.to_string()]),
            lost(1, "t1")
        );
        assert_eq!(
            lost_of(&[lost_note(ONE, "t1"), mline("m2", (1, 0, 0), 1)]),
            None,
            "the agent went on"
        );
    }

    #[test]
    fn other_notices_and_quotes_are_no_lost_commands() {
        let done = lost_note("Background command \"tests\" completed (exit code 0)", "t1");
        let quote = serde_json::json!({"type": "user", "message": {"content":
            format!("The log said: <task-notification> {ONE}")}})
        .to_string();
        let queued = serde_json::json!({"type": "queue-operation", "operation": "enqueue",
            "content": format!("<task-notification>\n<summary>{ONE}</summary>")})
        .to_string();
        assert_eq!(lost_of(&[done, quote, queued]), None);
    }

    #[test]
    fn usage_missing_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(usage("nope", dir.path()), None);
    }
}
