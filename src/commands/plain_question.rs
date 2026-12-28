//! The `Stop` hook: a chef, a sous or a cook that ends its turn with a question to the human in plain text
//! is sent back once to ask it with `AskUserQuestion`: only that reaches the pass.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::{Value, json};

use crate::ledger::{Ledger, Role};

/// How much of a transcript's end is read for the turn: they reach 150 MB.
const TAIL: u64 = 4 << 20;

/// What the hook prints: the turn goes on with `reason`. None: the turn may end.
pub fn stop(ledger: &Ledger, pane: Option<&str>, payload: &Value) -> anyhow::Result<Option<Value>> {
    let s = |k: &str| payload.get(k).and_then(Value::as_str);
    // Sent back once already in this turn, or no agent of kitchen's.
    if payload["stop_hook_active"] == true {
        return Ok(None);
    }
    let Some(me) = pane.map(|p| ledger.agent_by_pane(p)).transpose()?.flatten() else {
        return Ok(None);
    };
    if me.role == Role::Commis {
        return Ok(None);
    }
    // A `claude -p` the agent runs has the pane's environment and a session of its own.
    if let (Some(mine), Some(this)) = (&me.session_id, s("session_id"))
        && mine != this
    {
        return Ok(None);
    }
    let turn = s("transcript_path")
        .and_then(|p| tail(Path::new(p)).ok())
        .map(|t| read_turn(&t))
        .unwrap_or_default();
    let last = s("last_assistant_message").unwrap_or(&turn.last_text);
    if turn.from_agent || turn.passed_on || !asks(last) {
        return Ok(None);
    }
    ledger.log_event("plain_question", &json!({"agent": me.id}))?;
    let sous = if me.role == Role::Cook {
        " If it is for your sous, send it with `kitchen message sous --text \"...\"`."
    } else {
        ""
    };
    Ok(Some(json!({"decision": "block", "reason": format!(
        "Your turn ends with a question in plain text. The human does not read this terminal: only \
         a question asked with `AskUserQuestion` reaches the pass. If you need the answer, ask it \
         that way now: one sentence of context, the decision, 2-4 options, any draft in full.{sous} \
         If nothing needs an answer, end your turn again; kitchen does not repeat this."
    )})))
}

#[derive(Debug, Default, PartialEq)]
struct Turn {
    /// Another agent's message opened it.
    from_agent: bool,
    /// It asked through a dialog or kitchen, or wrote to another agent: the text repeats that.
    passed_on: bool,
    last_text: String,
}

fn tail(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// The newest turn of a transcript: from the last message that is no tool result.
fn read_turn(jsonl: &str) -> Turn {
    let mut t = Turn::default();
    for line in jsonl.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["isSidechain"] == true {
            continue;
        }
        let content = &v["message"]["content"];
        let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
        match v["type"].as_str() {
            Some("assistant") => {
                for b in blocks {
                    t.passed_on |= b["type"] == "tool_use" && passes_on(b);
                    if t.last_text.is_empty()
                        && let Some(text) = b["text"].as_str()
                    {
                        t.last_text = text.to_string();
                    }
                }
            }
            Some("user") => {
                if v["origin"]["kind"] == "peer" {
                    t.from_agent = true;
                    return t;
                }
                let result = blocks.iter().any(|b| b["type"] == "tool_result");
                if v["isMeta"] != true && !result {
                    return t;
                }
            }
            _ => {}
        }
    }
    t
}

fn passes_on(tool: &Value) -> bool {
    match tool["name"].as_str() {
        Some("AskUserQuestion" | "SendMessage") => true,
        Some("Bash" | "PowerShell") => {
            let cmd = tool["input"]["command"].as_str().unwrap_or_default();
            ["ask ", "notice ", "propose ", "message ", "jobs report "]
                .iter()
                .any(|c| {
                    cmd.contains(&format!("kitchen {c}"))
                        || cmd.contains(&format!("kitchen.exe {c}"))
                })
        }
        _ => false,
    }
}

/// The text ends by asking: a sentence of its last two blocks ends with a question mark, quotes
/// and code left out. An offer ("tell me and I will ...") is no question: nobody waits on it.
fn asks(text: &str) -> bool {
    let mut lines: Vec<String> = vec![];
    let mut fenced = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && !t.starts_with('>') {
            lines.push(unquoted(t));
        }
    }
    let mut blocks = 0;
    let mut in_block = false;
    for l in lines.iter().rev() {
        // A rule or an emptied line parts blocks as an empty one does.
        if !l.chars().any(char::is_alphanumeric) {
            in_block = false;
            continue;
        }
        if !in_block {
            blocks += 1;
            in_block = true;
        }
        if blocks > 2 {
            return false;
        }
        if has_question(l) {
            return true;
        }
    }
    false
}

/// The line without what stands in quotes or backticks (an unclosed one stays) and links.
fn unquoted(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let close = match c {
            '«' => Some('»'),
            '“' => Some('”'),
            '"' | '`' => Some(c),
            _ => None,
        };
        let after = &rest[c.len_utf8()..];
        if let Some(end) = close.and_then(|q| after.find(q).map(|i| i + q.len_utf8())) {
            rest = &after[end..];
        } else if rest.starts_with("http://") || rest.starts_with("https://") {
            rest = &rest[rest.find([' ', ')']).unwrap_or(rest.len())..];
        } else {
            out.push(c);
            rest = after;
        }
    }
    out
}

/// A `?` that ends a sentence: a word before it, then the end, a space or closing marks.
fn has_question(line: &str) -> bool {
    line.match_indices('?').any(|(i, _)| {
        let word = line[..i]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || ")*_»”\"!?".contains(c));
        let after = line[i + 1..].trim_start_matches(['?', '!', '*', '_', ')', '.']);
        word && after.chars().next().is_none_or(char::is_whitespace)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;

    #[test]
    fn a_text_that_ends_by_asking() {
        for t in [
            "Done.\n\nShall I merge it?",
            "Готово.\n\n👉 **Делаем так, или что-то поправить?**",
            "Two answers needed:\n1. Merge it?\n2. Which name do you want? I suggest `x`.",
            "Merge now? If not, I wait.\n\nThe tests are green.",
        ] {
            assert!(asks(t), "{t}");
        }
    }

    #[test]
    fn a_text_that_does_not() {
        for t in [
            "",
            "Done. All green.",
            "**Why did it fail?**\n\nThe lock.\n\nFixed it.\n\nPushed.",
            "Done.\n\nThe button now reads \"Send it?\" and «Отправить?».",
            "Done.\n\n```\nshall we?\n```",
            "The letter:\n\n> Can you come on Friday?",
            "See https://x.test/a?b=1 and `a?.b`, or a?b.",
            "If you tell me, I can also do the docs.",
            "Verdict: ✕ ?",
        ] {
            assert!(!asks(t), "{t}");
        }
    }

    fn user(text: &str) -> Value {
        json!({"type": "user", "message": {"content": text}})
    }
    fn tool(name: &str, input: Value) -> Value {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": name, "input": input}]}})
    }
    fn result() -> Value {
        json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "ok"}]}})
    }

    /// The hook on a cook whose turn is `lines` and ends with "Merge it?".
    fn hook(k: &Kit, lines: &[Value], active: bool, session: &str) -> Option<Value> {
        let path = k.dir.path().join("s1.jsonl");
        let mut all: Vec<String> = lines.iter().map(Value::to_string).collect();
        let end = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Merge it?"}]}});
        all.push(end.to_string());
        std::fs::write(&path, all.join("\n")).unwrap();
        let payload = json!({"hook_event_name": "Stop", "session_id": session,
            "transcript_path": path, "stop_hook_active": active});
        stop(&k.ledger, Some("p1"), &payload).unwrap()
    }

    fn kit() -> Kit {
        let k = Kit::new();
        let c = k.agent(Role::Cook, "p1");
        k.ledger.set_session(c, "s1").unwrap();
        k
    }

    #[test]
    fn a_plain_question_is_sent_back_once() {
        let k = kit();
        let turn = [
            user("do it"),
            tool("Bash", json!({"command": "ls"})),
            result(),
        ];
        let out = hook(&k, &turn, false, "s1").expect("sent back");
        assert_eq!(out["decision"], "block");
        let why = out["reason"].as_str().unwrap();
        assert!(
            why.contains("AskUserQuestion") && why.contains("message sous"),
            "{why}"
        );
        assert_eq!(hook(&k, &turn, true, "s1"), None, "once a turn");
        assert_eq!(
            hook(&k, &turn, false, "other"),
            None,
            "a `claude -p` of its own"
        );
    }

    #[test]
    fn a_question_already_passed_on_ends_the_turn() {
        let k = kit();
        let cmd = |c: &str| tool("Bash", json!({"command": c}));
        for t in [
            tool("AskUserQuestion", json!({})),
            cmd("kitchen ask \"Merge?\""),
            cmd("kitchen message sous --text x"),
            tool("SendMessage", json!({})),
        ] {
            assert_eq!(
                hook(&k, &[user("do it"), t.clone(), result()], false, "s1"),
                None,
                "{t}"
            );
        }
        // In an earlier turn it does not count.
        let turns = [cmd("kitchen ask \"x\""), result(), user("go on")];
        assert!(hook(&k, &turns, false, "s1").is_some());
    }

    #[test]
    fn an_answer_to_another_agent_is_left_alone() {
        let k = kit();
        let mut m = user("Another Claude session sent a message");
        m["isMeta"] = json!(true);
        m["origin"] = json!({"kind": "peer"});
        assert_eq!(hook(&k, &[m], false, "s1"), None);
    }

    #[test]
    fn only_kitchens_own_sessions_are_sent_back() {
        let k = Kit::new();
        let p = json!({"session_id": "s", "last_assistant_message": "Merge it?"});
        assert_eq!(stop(&k.ledger, None, &p).unwrap(), None);
        assert_eq!(stop(&k.ledger, Some("p9"), &p).unwrap(), None);
        k.agent(Role::Sous, "ps");
        assert!(stop(&k.ledger, Some("ps"), &p).unwrap().is_some());
        // The chef's own session, not another one in its home (its own pane, or `claude -p`).
        let chef = k.agent(Role::Chef, "pc");
        k.ledger.set_session(chef, "s").unwrap();
        let out = stop(&k.ledger, Some("pc"), &p).unwrap().expect("sent back");
        assert!(!out["reason"].as_str().unwrap().contains("message sous"));
        assert_eq!(stop(&k.ledger, Some("p9"), &p).unwrap(), None);
        let other = json!({"session_id": "x", "last_assistant_message": "Merge it?"});
        assert_eq!(stop(&k.ledger, Some("pc"), &other).unwrap(), None);
    }

    /// Prints how many turns of the transcripts under `$KITCHEN_TRANSCRIPTS` end by asking.
    #[test]
    #[ignore = "reads real transcripts"]
    fn measure_plain_questions() {
        let dir = std::env::var("KITCHEN_TRANSCRIPTS").unwrap();
        let (mut turns, mut hits) = (0, vec![]);
        for f in glob::glob(&format!("{dir}/*.jsonl")).unwrap().flatten() {
            let text = std::fs::read_to_string(f).unwrap_or_default();
            let mut so_far = String::new();
            let mut end = |so_far: &str| {
                let t = read_turn(so_far);
                if !t.last_text.is_empty() {
                    turns += 1;
                    if !t.from_agent && !t.passed_on && asks(&t.last_text) {
                        hits.push(t.last_text);
                    }
                }
            };
            for line in text.lines() {
                let v: Value = serde_json::from_str(line).unwrap_or_default();
                let tool = v["message"]["content"][0]["type"] == "tool_result";
                if v["type"] == "user" && !tool && v["isMeta"] != true && !so_far.is_empty() {
                    end(&so_far);
                    so_far.clear();
                }
                so_far.push_str(line);
                so_far.push('\n');
            }
            end(&so_far);
        }
        println!("{} of {turns} turns end by asking", hits.len());
        for h in hits.iter().take(25) {
            let tail: Vec<char> = h.chars().rev().take(220).collect();
            println!("--- {}", tail.iter().rev().collect::<String>());
        }
    }
}
