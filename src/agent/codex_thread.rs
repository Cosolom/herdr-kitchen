//! The conversation of a Codex session for the board's thread, from the rollout's
//! `item_completed` events: each is a whole turn or a finished tool call with its output.
//! The rollout's raw `response_item`s say the same with the injected context and the
//! JavaScript Codex wraps its calls in.

use serde_json::Value;

use crate::thread::{Line, Turn, first_line, local_time};

/// Lines of a command's output kept with its call, and the characters kept of each.
const OUTPUT_LINES: usize = 40;
const OUTPUT_WIDTH: usize = 400;

/// The thread lines one rollout line holds.
pub fn parse(raw: &[u8]) -> Vec<Line> {
    // Most of a rollout is not items: skip it unparsed.
    const MARK: &[u8] = b"item_completed";
    if !raw.windows(MARK.len()).any(|w| w == MARK) {
        return vec![];
    }
    let Ok(v) = serde_json::from_slice::<Value>(raw) else {
        return vec![];
    };
    let p = &v["payload"];
    if v["type"] != "event_msg" || p["type"] != "item_completed" {
        return vec![];
    }
    let item = &p["item"];
    let s = |k: &str| item[k].as_str().unwrap_or_default();
    let (turn, text, detail) = match s("type") {
        "UserMessage" => (Turn::In, said(item), None),
        "AgentMessage" => (Turn::Out, said(item), None),
        "CommandExecution" => {
            // `[shell, flag, script]`: the shell is the same for every command.
            let script = item["command"]
                .as_array()
                .and_then(|c| c.last())
                .and_then(Value::as_str)
                .unwrap_or_default();
            (Turn::Tool, call("Shell", script), output(item))
        }
        "FileChange" => (Turn::Tool, call("Edit", &changed(item)), None),
        "McpToolCall" => {
            let tool = format!("{}.{}", s("server"), s("tool"));
            (Turn::Tool, call("MCP", &tool), None)
        }
        "Extension" if s("kind") == "web.search" => (Turn::Tool, call("Search", s("query")), None),
        "Extension" => (Turn::Tool, call(s("kind"), s("query")), None),
        "ContextCompaction" => (Turn::Tool, "Compact".to_string(), None),
        _ => return vec![],
    };
    if text.is_empty() {
        return vec![];
    }
    vec![Line {
        turn,
        text,
        at: local_time(&v),
        detail,
    }]
}

/// The text of a message; a picture in it reads `[image]`.
fn said(item: &Value) -> String {
    let parts: Vec<&str> = item["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| match c["text"].as_str() {
            Some(t) => Some(t.trim()),
            None => c["type"]
                .as_str()
                .filter(|t| t.to_lowercase().contains("image"))
                .map(|_| "[image]"),
        })
        .filter(|t| !t.is_empty())
        .collect();
    parts.join("\n")
}

/// `name · first line of what it was given`.
fn call(name: &str, arg: &str) -> String {
    let arg = clean(&first_line(arg));
    match (name, arg.is_empty()) {
        ("", _) => arg,
        (_, true) => name.to_string(),
        _ => format!("{name} · {arg}"),
    }
}

/// The files of a `FileChange`: `changes` keyed by path, or a list with a `path` each.
fn changed(item: &Value) -> String {
    let paths: Vec<&str> = match &item["changes"] {
        Value::Object(m) => m.keys().map(String::as_str).collect(),
        Value::Array(a) => a.iter().filter_map(|c| c["path"].as_str()).collect(),
        _ => vec![],
    };
    paths.join(", ")
}

/// A command's output as the board can draw it: `exit N` first when it failed, then its last
/// lines without terminal codes. `None`: it succeeded and said nothing.
fn output(item: &Value) -> Option<String> {
    let mut out = vec![];
    match item["exit_code"].as_i64() {
        Some(0) => {}
        Some(n) => out.push(format!("exit {n}")),
        None if item["status"] == "failed" => out.push("failed".to_string()),
        None => {}
    }
    let text = item["aggregated_output"].as_str().unwrap_or_default();
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let above = lines.len().saturating_sub(OUTPUT_LINES);
    if above > 0 {
        out.push(format!("… {above} lines above"));
    }
    out.extend(lines[above..].iter().map(|l| clean(l)));
    let text = out.join("\n");
    (!text.trim().is_empty()).then_some(text)
}

/// `line` without escape sequences and control characters, tabs as spaces, cut.
fn clean(line: &str) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if n == OUTPUT_WIDTH {
            out.push('…');
            break;
        }
        match c {
            '\u{1b}' => match chars.next() {
                // CSI: up to its final byte.
                Some('[') => {
                    chars.by_ref().find(|c| ('@'..='~').contains(c));
                }
                // OSC (titles, links): up to BEL or ESC \.
                Some(']') => {
                    let end = chars.by_ref().find(|c| matches!(c, '\u{7}' | '\u{1b}'));
                    if end == Some('\u{1b}') {
                        chars.next();
                    }
                }
                _ => {}
            },
            '\t' => {
                out.push_str("    ");
                n += 4;
                n = n.min(OUTPUT_WIDTH);
            }
            c if c.is_control() => {}
            c => {
                out.push(c);
                n += 1;
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub fn item(item: Value) -> String {
        json!({"timestamp": "2026-12-21T18:40:00Z", "type": "event_msg",
            "payload": {"type": "item_completed", "item": item}})
        .to_string()
    }

    pub fn user(text: &str) -> String {
        item(json!({"type": "UserMessage", "content": [{"type": "text", "text": text}]}))
    }

    pub fn command(script: &str, exit: i64, output: &str) -> String {
        item(
            json!({"type": "CommandExecution", "command": ["pwsh.exe", "-Command", script],
            "status": if exit == 0 { "completed" } else { "failed" },
            "aggregated_output": output, "exit_code": exit}),
        )
    }

    fn one(raw: &str) -> Line {
        let mut l = parse(raw.as_bytes());
        assert_eq!(l.len(), 1, "{raw}");
        l.remove(0)
    }

    #[test]
    fn the_items_become_turns() {
        let l = one(&user("Do it.\nThen report."));
        assert_eq!(
            (l.turn, l.text.as_str()),
            (Turn::In, "Do it.\nThen report.")
        );
        assert_eq!(l.at.len(), 5);
        let l = one(&item(
            json!({"type": "AgentMessage", "content": [{"type": "Text", "text": "On it."}]}),
        ));
        assert_eq!((l.turn, l.text.as_str()), (Turn::Out, "On it."));
        let l = one(&command("git status --short\nls", 0, " M a.rs\n"));
        assert_eq!(
            (l.turn, l.text.as_str(), l.detail.as_deref()),
            (Turn::Tool, "Shell · git status --short", Some(" M a.rs"))
        );
        for (i, want) in [
            (
                json!({"type": "Extension", "kind": "web.search", "query": "cookies"}),
                "Search · cookies",
            ),
            (
                json!({"type": "McpToolCall", "server": "gh", "tool": "search"}),
                "MCP · gh.search",
            ),
            (
                json!({"type": "FileChange", "changes": {"src/a.rs": {}, "src/b.rs": {}}}),
                "Edit · src/a.rs, src/b.rs",
            ),
            (json!({"type": "ContextCompaction", "id": "x"}), "Compact"),
        ] {
            let l = one(&item(i));
            assert_eq!((l.turn, l.text.as_str()), (Turn::Tool, want));
            assert_eq!(l.detail, None);
        }
    }

    #[test]
    fn a_failed_command_says_its_exit_code() {
        let d = |raw: &str| one(raw).detail;
        assert_eq!(d(&command("x", 1, "boom")).as_deref(), Some("exit 1\nboom"));
        assert_eq!(d(&command("x", 1, "")).as_deref(), Some("exit 1"));
        assert_eq!(d(&command("x", 0, " \n")), None);
        let killed = item(
            json!({"type": "CommandExecution", "command": ["sh", "-c", "x"],
            "status": "failed", "aggregated_output": "", "exit_code": null}),
        );
        assert_eq!(d(&killed).as_deref(), Some("failed"));
    }

    #[test]
    fn output_is_cleaned_and_cut() {
        let long: String = (1..=100).map(|k| format!("line {k}\r\n")).collect();
        let d = one(&command("x", 0, &long)).detail.unwrap();
        let lines: Vec<&str> = d.lines().collect();
        assert_eq!(lines.len(), OUTPUT_LINES + 1);
        assert_eq!(
            (lines[0], lines[1], lines[40]),
            ("… 60 lines above", "line 61", "line 100")
        );
        let d = one(&command(
            "x",
            0,
            "\u{1b}[31mred\u{1b}[0m\tx\u{1b}]0;title\u{7}y\u{1b}]8;;u\u{1b}\\z\u{8}",
        ));
        assert_eq!(d.detail.as_deref(), Some("red    xyz"));
        let l = one(&command("printf '\u{1b}[31m'\tx", 0, ""));
        assert_eq!(l.text, "Shell · printf ''    x");
        let d = one(&command("x", 0, &"é".repeat(5000))).detail.unwrap();
        assert_eq!(d.chars().count(), OUTPUT_WIDTH + 1);
    }

    #[test]
    fn other_records_are_skipped() {
        for raw in [
            "not json item_completed".to_string(),
            item(json!({"type": "Reasoning", "summary_text": []})),
            item(json!({"type": "FromTheFuture", "text": "x"})),
            item(json!(7)),
            json!({"type": "response_item", "payload": {"type": "message", "role": "user",
                "content": [{"type": "input_text", "text": "<environment_context>"}]}})
            .to_string(),
            user("  "),
        ] {
            assert_eq!(parse(raw.as_bytes()), [], "{raw}");
        }
    }
}
