//! Token usage of a Codex session, read from its rollout; the session's name from Codex's
//! `session_index.jsonl` (a rollout has none).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::transcript::{Usage, gained};

/// Incremental reader of one rollout. Unknown records and broken lines are skipped.
pub struct Reader {
    path: PathBuf,
    offset: u64,
    /// Responses already counted, by `response_id`.
    seen: HashSet<String>,
    usage: Usage,
    name: Name,
}

/// The session's name in the index: the last line of its id wins.
struct Name {
    index: PathBuf,
    id: String,
    /// The index's length and mtime at the last read.
    stamp: Option<(u64, std::time::SystemTime)>,
    title: Option<String>,
}

impl Name {
    fn read(&mut self) -> Option<String> {
        let stamp = std::fs::metadata(&self.index)
            .and_then(|m| Ok((m.len(), m.modified()?)))
            .ok()?;
        if self.stamp != Some(stamp) {
            let text = std::fs::read(&self.index).ok()?;
            self.title = String::from_utf8_lossy(&text)
                .lines()
                .rev()
                .filter(|l| l.contains(&self.id))
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| v["id"].as_str() == Some(&self.id))
                .and_then(|v| v["thread_name"].as_str().map(String::from));
            self.stamp = Some(stamp);
        }
        self.title.clone()
    }
}

impl Reader {
    pub fn new(rollout: PathBuf, index: PathBuf, id: String) -> Self {
        Self {
            path: rollout,
            offset: 0,
            seen: HashSet::new(),
            usage: Usage::default(),
            name: Name {
                index,
                id,
                stamp: None,
                title: None,
            },
        }
    }

    /// The reader of `<home>/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl`.
    pub fn of_rollout(path: &Path) -> Option<Self> {
        let id = path
            .file_stem()?
            .to_str()?
            .strip_prefix("rollout-")?
            .get("YYYY-MM-DDTHH-MM-SS-".len()..)?
            .to_string();
        let home = path.ancestors().nth(5)?;
        Some(Self::new(
            path.to_path_buf(),
            home.join("session_index.jsonl"),
            id,
        ))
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
        self.usage.title = self.name.read();
        Ok(self.usage.clone())
    }

    fn count(&mut self, line: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let p = &v["payload"];
        let n = |v: &Value| v.as_u64().unwrap_or(0);
        match v["type"].as_str() {
            Some("turn_context") => {
                if let Some(m) = p["model"].as_str() {
                    self.usage.model = Some(m.to_string());
                    self.usage.effort = p["effort"].as_str().map(String::from);
                }
            }
            Some("event_msg") if p["type"] == "token_count" && p["info"].is_object() => {
                let info = &p["info"];
                let last = &info["last_token_usage"];
                self.usage.total_tokens = n(&info["total_token_usage"]["total_tokens"]);
                // Right after a compact the input is 0 and the total is the new context.
                let ctx = match n(&last["input_tokens"]) {
                    0 => n(&last["total_tokens"]),
                    input => input,
                };
                self.usage.context(ctx, crate::transcript::stamp_of(&v));
                if let Some(w) = info["model_context_window"].as_u64() {
                    self.usage.window = Some(w);
                }
            }
            Some("token_usage_record") => {
                if let Some(id) = p["response_id"].as_str()
                    && !self.seen.insert(id.to_string())
                {
                    return;
                }
                // Older Codex leaves the model out: the turn's.
                let model = p["model"]
                    .as_str()
                    .or(self.usage.model.as_deref())
                    .unwrap_or("unknown")
                    .to_string();
                let u = &p["usage"];
                let cached = n(&u["cached_input_tokens"]);
                let t = self.usage.by_model.entry(model).or_default();
                t.input += n(&u["input_tokens"]).saturating_sub(cached);
                t.cached += cached;
                t.output += n(&u["output_tokens"]);
            }
            _ => {}
        }
    }
}

impl crate::agent::UsageReader for Reader {
    fn advance(&mut self) -> std::io::Result<Usage> {
        self.read(false)
    }
    fn read_all(&mut self) -> std::io::Result<Usage> {
        self.read(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::UsageReader;
    use crate::agent::codex::tests::{ID, ROLLOUT, rollout};
    use crate::transcript::ModelTokens;

    fn lines(n: usize) -> String {
        ROLLOUT.lines().take(n).map(|l| format!("{l}\n")).collect()
    }

    fn reader(home: &Path, body: &str) -> (PathBuf, Reader) {
        let p = rollout(home, "2026-12-21", ID, body);
        let r = Reader::of_rollout(&p).unwrap();
        (p, r)
    }

    #[test]
    fn usage_of_a_rollout() {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut r) = reader(dir.path(), ROLLOUT);
        let u = r.advance().unwrap();
        assert_eq!(
            u,
            Usage {
                total_tokens: 5060,
                ctx_peak: 3000,
                last_ctx: 900,
                peaks: vec![],
                model: Some("gpt-6.3-astra".into()),
                effort: Some("low".into()),
                title: None,
                window: Some(258_400),
                lost: None,
                by_model: [
                    (
                        "gpt-6.2-astra".to_string(),
                        ModelTokens {
                            input: 600 + 2000 + 200,
                            cached: 400 + 1000 + 3000,
                            output: 50 + 100 + 200,
                        }
                    ),
                    (
                        "gpt-6.3-astra".to_string(),
                        ModelTokens {
                            input: 900,
                            cached: 0,
                            output: 10,
                        }
                    ),
                ]
                .into(),
            }
        );
    }

    #[test]
    fn the_peak_survives_a_compact() {
        let dir = tempfile::tempdir().unwrap();
        // Up to the token count right after the compact.
        let (_, mut r) = reader(dir.path(), &lines(13));
        let u = r.advance().unwrap();
        assert_eq!((u.ctx_peak, u.last_ctx), (3000, 800));
    }

    #[test]
    fn a_half_written_line_waits() {
        let dir = tempfile::tempdir().unwrap();
        let whole = lines(8);
        let cut = whole.len() - 40;
        let (p, mut r) = reader(dir.path(), &whole[..cut]);
        assert_eq!(r.advance().unwrap().total_tokens, 1050);
        std::fs::write(&p, &whole).unwrap();
        assert_eq!(r.advance().unwrap().total_tokens, 4150);
        assert_eq!(r.advance().unwrap().total_tokens, 4150);
        // A final line without its newline counts for a reader of the whole file.
        std::fs::write(&p, whole.trim_end()).unwrap();
        let mut whole_file = Reader::of_rollout(&p).unwrap();
        assert_eq!(whole_file.read_all().unwrap().total_tokens, 4150);
    }

    #[test]
    fn unknown_records_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let odd = "{\"type\":\"from_the_future\",\"payload\":7}\nnot json\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":null}}\n[]\n";
        let (_, mut r) = reader(dir.path(), &format!("{}{odd}", lines(8)));
        assert_eq!(r.advance().unwrap().total_tokens, 4150);
    }

    #[test]
    fn a_repeated_response_counts_once() {
        let dir = tempfile::tempdir().unwrap();
        let record = ROLLOUT.lines().nth(4).unwrap();
        let (_, mut r) = reader(dir.path(), &format!("{}{record}\n", lines(5)));
        let u = r.advance().unwrap();
        assert_eq!(u.by_model["gpt-6.2-astra"].output, 50);
    }

    #[test]
    fn a_shorter_rollout_is_recounted() {
        let dir = tempfile::tempdir().unwrap();
        let (p, mut r) = reader(dir.path(), ROLLOUT);
        r.advance().unwrap();
        std::fs::write(&p, lines(6)).unwrap();
        let u = r.advance().unwrap();
        assert_eq!((u.total_tokens, u.ctx_peak), (1050, 1000));
        assert_eq!(u.by_model.len(), 1);
    }

    #[test]
    fn the_name_follows_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join("session_index.jsonl");
        let line = |id: &str, n: &str| format!("{{\"id\":\"{id}\",\"thread_name\":\"{n}\"}}\n");
        let mut body = line(ID, "old") + &line("another", "x");
        std::fs::write(&index, &body).unwrap();
        let (_, mut r) = reader(dir.path(), ROLLOUT);
        assert_eq!(r.advance().unwrap().title.as_deref(), Some("old"));
        body += &line(ID, "seo@t");
        std::fs::write(&index, &body).unwrap();
        assert_eq!(r.advance().unwrap().title.as_deref(), Some("seo@t"));
    }
}
