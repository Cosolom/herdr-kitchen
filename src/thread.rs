//! The conversation of one agent session, read from its JSONL file for the board's agent
//! thread: the turns people and agents wrote, and one line per tool call. The reader is shared;
//! what a line of the file holds is the agent's (`parse` here is Claude Code's).

use std::path::PathBuf;

/// Lines a thread keeps (the newest).
pub const KEEP: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// Someone wrote to the agent (the human, a sous, the chef, kitchen).
    In,
    /// The agent's own text.
    Out,
    /// A tool call, summarized on one line.
    Tool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub turn: Turn,
    pub text: String,
    /// Local `HH:MM`, empty when the transcript has no timestamp.
    pub at: String,
    /// A tool call's output, shown under its line on a click (Codex's commands; Claude: none).
    pub detail: Option<String>,
}

/// Incremental reader of one transcript's conversation. Only complete lines are consumed; a
/// file shorter than what was read is read again from the start.
#[derive(Debug)]
pub struct Thread {
    path: PathBuf,
    offset: u64,
    lines: Vec<Line>,
    /// The first read's window from the end, in bytes (see `read_tail`).
    tail: u64,
    /// The lines one line of the file holds.
    parse: fn(&[u8]) -> Vec<Line>,
}

/// The first read's window: transcripts reach 150 MB, and parsing one whole kept the thread
/// from showing for seconds.
const TAIL: u64 = 4 << 20;

impl Thread {
    /// A Claude Code transcript's.
    pub fn new(path: PathBuf) -> Self {
        Self::with(path, parse)
    }

    pub fn with(path: PathBuf, parse: fn(&[u8]) -> Vec<Line>) -> Self {
        Self {
            path,
            offset: 0,
            lines: vec![],
            tail: TAIL,
            parse,
        }
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The first read of a long transcript: the newest `KEEP` lines, from a window at the end
    /// that grows fourfold until it holds them or reaches the start. A window's first line,
    /// cut by it, is skipped.
    fn read_tail(&mut self, f: &mut std::fs::File, len: u64) -> std::io::Result<()> {
        use std::io::{Read, Seek, SeekFrom};
        let mut window = self.tail.max(1);
        while window < len {
            let start = len - window;
            f.seek(SeekFrom::Start(start))?;
            let mut buf = Vec::new();
            f.read_to_end(&mut buf)?;
            let complete = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
            let first = buf[..complete]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(complete, |i| i + 1);
            let mut lines = vec![];
            for raw in buf[first..complete].split(|&b| b == b'\n') {
                lines.extend((self.parse)(raw));
            }
            if lines.len() >= KEEP {
                lines.drain(..lines.len() - KEEP);
                self.lines = lines;
                self.offset = start + complete as u64;
                return Ok(());
            }
            window = window.saturating_mul(4);
        }
        Ok(())
    }

    /// Read what was appended since the last call; return the whole thread.
    pub fn advance(&mut self) -> std::io::Result<&[Line]> {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(&self.path)?;
        let len = f.metadata()?.len();
        if len < self.offset {
            *self = Self {
                tail: self.tail,
                ..Self::with(self.path.clone(), self.parse)
            };
        }
        if self.offset == 0 {
            self.read_tail(&mut f, len)?;
        }
        f.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        let complete = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        for raw in buf[..complete].split(|&b| b == b'\n') {
            self.lines.extend((self.parse)(raw));
        }
        self.offset += complete as u64;
        if self.lines.len() > KEEP {
            self.lines.drain(..self.lines.len() - KEEP);
        }
        Ok(&self.lines)
    }
}

/// The local `HH:MM` of a line's `timestamp`, empty without one.
pub(crate) fn local_time(v: &serde_json::Value) -> String {
    v.get("timestamp")
        .and_then(serde_json::Value::as_str)
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// The first line of what a tool was given, cut to a readable length.
pub(crate) fn first_line(s: &str) -> String {
    let line = s.trim_start().lines().next().unwrap_or("").trim_end();
    line.chars().take(160).collect()
}

/// The thread lines one transcript line holds (none for bookkeeping, meta, subagent,
/// thinking and tool-result lines).
fn parse(raw: &[u8]) -> Vec<Line> {
    use serde_json::Value;
    let Ok(v) = serde_json::from_slice::<Value>(raw) else {
        return vec![];
    };
    let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    if flag("isSidechain") || flag("isMeta") {
        return vec![];
    }
    let at = local_time(&v);
    let line = |turn, text: String| Line {
        turn,
        text,
        at: at.clone(),
        detail: None,
    };
    let content = v.pointer("/message/content");
    let texts = |content: Option<&Value>| -> Vec<String> {
        match content {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(items)) => items
                .iter()
                .filter(|i| i.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|i| i.get("text").and_then(Value::as_str).map(String::from))
                .collect(),
            _ => vec![],
        }
    };
    let incoming = |ts: Vec<String>| -> Vec<Line> {
        ts.into_iter()
            .filter_map(|t| user_text(&t))
            .map(|t| line(Turn::In, t))
            .collect()
    };
    match v.get("type").and_then(Value::as_str) {
        Some("user") => incoming(texts(content)),
        // A message typed while the agent works: Claude Code hands it over mid-turn and logs
        // it as a `queued_command` attachment, never as a user turn.
        Some("attachment") => {
            let a = v.get("attachment");
            let field = |k: &str| a.and_then(|a| a.get(k)).and_then(Value::as_str);
            if field("type") != Some("queued_command")
                || field("commandMode").is_some_and(|m| m != "prompt")
            {
                return vec![];
            }
            incoming(texts(a.and_then(|a| a.get("prompt"))))
        }
        Some("assistant") => content
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|i| match i.get("type").and_then(Value::as_str) {
                Some("text") => i
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(|t| line(Turn::Out, t.to_string())),
                Some("tool_use") => Some(line(Turn::Tool, tool_summary(i))),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

/// What a person sees of a user turn: a slash command as `/name`, other harness markup
/// (`<system-reminder>`, `<local-command-stdout>`, ...) not at all.
fn user_text(t: &str) -> Option<String> {
    let unwrapped = unwrap_pastes(t);
    let t = unwrapped.trim();
    if let Some(start) = t.find("<command-name>") {
        let rest = &t[start + "<command-name>".len()..];
        return rest
            .find("</command-name>")
            .map(|end| rest[..end].trim().to_string());
    }
    if t.is_empty() || t.starts_with('<') {
        return None;
    }
    Some(t.to_string())
}

/// The text without the `<pasted_content id="..">` / `</pasted_content id="..">` lines
/// Claude Code wraps a paste typed in the pane in: the paste is what the person wrote.
fn unwrap_pastes(t: &str) -> String {
    if !t.contains("pasted_content") {
        return t.to_string();
    }
    let tag = |l: &str| {
        let l = l.trim();
        (l.starts_with("<pasted_content") || l.starts_with("</pasted_content")) && l.ends_with('>')
    };
    t.lines().filter(|l| !tag(l)).collect::<Vec<_>>().join("\n")
}

/// `Name · first line of its main argument`, cut to a readable length.
fn tool_summary(item: &serde_json::Value) -> String {
    let name = item
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("tool");
    let input = item.get("input");
    let arg = [
        "command",
        "file_path",
        "pattern",
        "url",
        "description",
        "prompt",
        "query",
        "path",
        "skill",
    ]
    .iter()
    .find_map(|k| {
        input
            .and_then(|i| i.get(k))
            .and_then(serde_json::Value::as_str)
    })
    .map(|s| s.lines().next().unwrap_or("").trim().to_string())
    .unwrap_or_default();
    let arg: String = arg.chars().take(160).collect();
    if arg.is_empty() {
        name.to_string()
    } else {
        format!("{name} · {arg}")
    }
}

/// Who wrote each incoming turn: the sender of the logged prompt with the same text (each
/// prompt matches one turn, the oldest unmatched first), else `you` (typed in the agent's
/// pane). `None` for the agent's own lines and tool calls.
pub fn senders(lines: &[Line], prompts: &[(String, String)]) -> Vec<Option<String>> {
    let mut used = vec![false; prompts.len()];
    lines
        .iter()
        .map(|l| {
            if l.turn != Turn::In {
                return None;
            }
            let text = l.text.trim();
            let hit = prompts
                .iter()
                .enumerate()
                .position(|(i, (_, p))| !used[i] && p.trim() == text);
            Some(match hit {
                Some(i) => {
                    used[i] = true;
                    prompts[i].0.clone()
                }
                None => "you".to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(path: &std::path::Path, lines: &[serde_json::Value], tail: &str) {
        let mut s: String = lines.iter().map(|l| format!("{l}\n")).collect();
        s.push_str(tail);
        std::fs::write(path, s).unwrap();
    }

    fn user(text: serde_json::Value) -> serde_json::Value {
        json!({"type": "user", "isSidechain": false, "timestamp": "2026-11-22T09:05:00Z", "message": {"role": "user", "content": text}})
    }

    fn assistant(content: serde_json::Value) -> serde_json::Value {
        json!({"type": "assistant", "isSidechain": false, "timestamp": "2026-11-22T09:06:00Z", "message": {"role": "assistant", "content": content}})
    }

    #[test]
    fn a_long_transcript_is_read_from_its_tail_to_the_same_thread() {
        // Transcripts reach 150 MB; the thread keeps 500 lines. Reading from the end in a
        // growing window must give what a read from the start gives, then go on as before.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let mut lines = vec![];
        for k in 0..(KEEP + 300) {
            lines.push(user(json!(format!("turn {k}"))));
            // Bulk the thread does not show: it makes the window grow.
            lines.push(user(
                json!([{"type": "tool_result", "content": "x".repeat(300)}]),
            ));
        }
        write(&p, &lines, "");
        let whole: Vec<String> = Thread::new(p.clone())
            .advance()
            .unwrap()
            .iter()
            .map(|l| l.text.clone())
            .collect();
        let mut t = Thread {
            tail: 1024,
            ..Thread::new(p.clone())
        };
        let tail: Vec<String> = t
            .advance()
            .unwrap()
            .iter()
            .map(|l| l.text.clone())
            .collect();
        assert_eq!(tail.len(), KEEP);
        assert_eq!(tail, whole);
        assert_eq!(tail.first().map(String::as_str), Some("turn 300"));
        // Appended after: read as before.
        lines.push(user(json!("one more")));
        write(&p, &lines, "");
        assert_eq!(
            t.advance().unwrap().last().map(|l| l.text.as_str()),
            Some("one more")
        );
    }

    #[test]
    fn reads_turns_and_tool_calls_and_skips_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let mut meta = user(json!([{"type": "text", "text": "Base directory for this skill"}]));
        meta["isMeta"] = json!(true);
        let mut side = assistant(json!([{"type": "text", "text": "a subagent talking"}]));
        side["isSidechain"] = json!(true);
        write(
            &p,
            &[
                json!({"type": "queue-operation"}),
                user(json!("check the logs")),
                meta,
                assistant(json!([
                    {"type": "thinking", "thinking": "hmm"},
                    {"type": "text", "text": "On it."},
                    {"type": "tool_use", "name": "Bash", "input": {"command": "grep -c POST access.log\nwc -l"}}
                ])),
                user(json!([{"type": "tool_result", "content": "1263"}])),
                side,
                assistant(
                    json!([{"type": "tool_use", "name": "Read", "input": {"file_path": "C:\\app\\README.md"}}]),
                ),
                user(json!([{"type": "text", "text": "and the error log"}])),
            ],
            "",
        );
        let mut t = Thread::new(p);
        let got: Vec<(Turn, String)> = t
            .advance()
            .unwrap()
            .iter()
            .map(|l| (l.turn, l.text.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (Turn::In, "check the logs".into()),
                (Turn::Out, "On it.".into()),
                (Turn::Tool, "Bash · grep -c POST access.log".into()),
                (Turn::Tool, "Read · C:\\app\\README.md".into()),
                (Turn::In, "and the error log".into()),
            ]
        );
        assert_eq!(t.lines()[0].at.len(), 5, "local HH:MM: {}", t.lines()[0].at);
    }

    #[test]
    fn slash_commands_show_as_the_command_and_system_text_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        write(
            &p,
            &[
                user(json!(
                    "<command-message>kitchen-chef</command-message>\n<command-name>/kitchen-chef</command-name>"
                )),
                user(json!("<local-command-stdout>ok</local-command-stdout>")),
                user(json!([{"type": "text", "text": "<system-reminder>x</system-reminder>"}])),
            ],
            "",
        );
        let got: Vec<String> = Thread::new(p)
            .advance()
            .unwrap()
            .iter()
            .map(|l| l.text.clone())
            .collect();
        assert_eq!(got, vec!["/kitchen-chef".to_string()]);
    }

    #[test]
    fn a_pasted_text_shows_without_its_wrapper() {
        // Claude Code logs a paste typed in the pane wrapped in `<pasted_content id=..>`;
        // found live: such a turn was missing from the board's thread.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        write(
            &p,
            &[
                user(json!(
                    "\n\n<pasted_content id=\"da82\">\nis it not in the docs?\nHi team,\n\n* one\n</pasted_content id=\"da82\">\n"
                )),
                user(json!(
                    "before\n<pasted_content id=\"a1\">\npasted\n</pasted_content id=\"a1\">\nafter"
                )),
            ],
            "",
        );
        let got: Vec<String> = Thread::new(p)
            .advance()
            .unwrap()
            .iter()
            .map(|l| l.text.clone())
            .collect();
        assert_eq!(
            got,
            vec![
                "is it not in the docs?\nHi team,\n\n* one".to_string(),
                "before\npasted\nafter".to_string()
            ]
        );
    }

    #[test]
    fn a_message_sent_while_the_agent_works_shows() {
        // Claude Code logs a message typed while the agent works as an `attachment` of type
        // `queued_command`, not as a user turn; found live: market MRK-570's thread lacked it.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let queued = |prompt: serde_json::Value, mode: &str| {
            json!({"type": "attachment", "isSidechain": false, "timestamp": "2026-12-20T18:37:32Z",
                   "attachment": {"type": "queued_command", "prompt": prompt, "commandMode": mode,
                                  "origin": {"kind": "human"}}})
        };
        write(
            &p,
            &[
                json!({"type": "queue-operation", "operation": "remove", "content": "weekly 25 then 20"}),
                queued(
                    json!([{"type": "text", "text": "weekly 25 then 20"}]),
                    "prompt",
                ),
                queued(json!("and the spec"), "prompt"),
                queued(
                    json!("<task-notification>done</task-notification>"),
                    "task-notification",
                ),
                json!({"type": "attachment", "attachment": {"type": "edited_text_file", "filename": "a.md"}}),
            ],
            "",
        );
        let got: Vec<(Turn, String)> = Thread::new(p)
            .advance()
            .unwrap()
            .iter()
            .map(|l| (l.turn, l.text.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (Turn::In, "weekly 25 then 20".into()),
                (Turn::In, "and the spec".into())
            ]
        );
    }

    #[test]
    fn a_half_written_line_waits_and_a_truncated_file_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let half = user(json!("second")).to_string();
        write(&p, &[user(json!("first"))], &half[..10]);
        let mut t = Thread::new(p.clone());
        assert_eq!(t.advance().unwrap().len(), 1);
        write(&p, &[user(json!("first")), user(json!("second"))], "");
        assert_eq!(t.advance().unwrap().len(), 2);
        write(&p, &[user(json!("new"))], "");
        let got: Vec<String> = t
            .advance()
            .unwrap()
            .iter()
            .map(|l| l.text.clone())
            .collect();
        assert_eq!(got, vec!["new".to_string()], "shorter file: read again");
    }

    #[test]
    fn keeps_only_the_newest_lines() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let many: Vec<_> = (0..KEEP + 20)
            .map(|i| user(json!(format!("m{i}"))))
            .collect();
        write(&p, &many, "");
        let mut t = Thread::new(p);
        let lines = t.advance().unwrap();
        assert_eq!(lines.len(), KEEP);
        assert_eq!(lines.last().unwrap().text, format!("m{}", KEEP + 19));
    }

    #[test]
    fn labels_match_logged_prompts_in_order_and_the_rest_is_you() {
        let line = |t: &str| Line {
            turn: Turn::In,
            text: t.into(),
            at: String::new(),
            detail: None,
        };
        let lines = vec![
            line("Read C:\\b\\1.md and follow it."),
            Line {
                turn: Turn::Out,
                text: "ok".into(),
                at: String::new(),
                detail: None,
            },
            line("typed in the pane"),
            line("from the board"),
        ];
        let prompts = vec![
            (
                "sous t".to_string(),
                "Read C:\\b\\1.md and follow it.".to_string(),
            ),
            ("you".to_string(), "from the board".to_string()),
        ];
        assert_eq!(
            senders(&lines, &prompts),
            vec![
                Some("sous t".to_string()),
                None,
                Some("you".to_string()),
                Some("you".to_string())
            ]
        );
    }
}
