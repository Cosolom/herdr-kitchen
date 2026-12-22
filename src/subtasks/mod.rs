//! A cook task's subtasks from the tenant's tracker: the script's output, its flat view for
//! the board, and the progress it shows. Display data for the human only; no agent reads it.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::inspector::envelope::Exit;

pub mod poller;

/// Ancestors shown before a subtask's title; a deeper chain is cut here.
pub const MAX_DEPTH: usize = 16;

/// A subtask's state. The variant order is the display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SubState {
    InProgress,
    Blocked,
    Review,
    Open,
    Done,
}

impl SubState {
    pub fn as_str(self) -> &'static str {
        match self {
            SubState::InProgress => "in_progress",
            SubState::Blocked => "blocked",
            SubState::Review => "review",
            SubState::Open => "open",
            SubState::Done => "done",
        }
    }

    pub fn parse(s: &str) -> Option<SubState> {
        Some(match s {
            "in_progress" => SubState::InProgress,
            "blocked" => SubState::Blocked,
            "review" => SubState::Review,
            "open" => SubState::Open,
            "done" => SubState::Done,
            _ => return None,
        })
    }

    /// The checkbox: every state has its own, so it never relies on color alone.
    pub fn glyph(self) -> &'static str {
        match self {
            SubState::InProgress => "[~]",
            SubState::Blocked => "[!]",
            SubState::Review => "[?]",
            SubState::Open => "[ ]",
            SubState::Done => "[x]",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SubState::InProgress => "in progress",
            other => other.as_str(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubtaskItem {
    pub id: String,
    pub parent: String,
    pub title: String,
    pub state: SubState,
    pub spent_min: Option<u32>,
    pub closed: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub source: String,
    pub items: Vec<SubtaskItem>,
}

#[derive(Deserialize)]
struct RawOutput {
    #[serde(default)]
    source: Option<String>,
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
struct RawItem {
    id: String,
    parent: String,
    title: String,
    state: String,
    #[serde(default)]
    spent_min: Option<u32>,
    #[serde(default)]
    closed: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

/// Parse the script's stdout for the task `root`. `Err` carries a short message for the board.
pub fn parse_output(stdout: &str, truncated: bool, root: &str) -> Result<Parsed, String> {
    if truncated {
        return Err("output over 1 MB".into());
    }
    let text = stdout.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err("empty output".into());
    }
    let raw: RawOutput = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    let mut seen = HashSet::new();
    let mut items = Vec::with_capacity(raw.items.len());
    for r in raw.items {
        if r.id == root {
            return Err(format!("item {}: the root task is not a subtask", r.id));
        }
        if !seen.insert(r.id.clone()) {
            return Err(format!("duplicate id {}", r.id));
        }
        let state = SubState::parse(&r.state)
            .ok_or_else(|| format!("item {}: unknown state {:?}", r.id, r.state))?;
        items.push(SubtaskItem {
            id: r.id,
            parent: r.parent,
            title: r.title,
            state,
            spent_min: r.spent_min,
            closed: r.closed,
            url: r.url,
        });
    }
    let source = raw
        .source
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "script".into());
    Ok(Parsed { source, items })
}

/// Why a finished run failed, or `None` for exit 0.
pub fn run_error(exit: &Exit, stderr_first: Option<&str>) -> Option<String> {
    match exit {
        Exit::Code(0) => None,
        Exit::Code(n) => Some(match stderr_first {
            Some(line) => format!("exit {n}: {line}"),
            None => format!("exit {n}"),
        }),
        Exit::Timeout => Some("timed out after 60s".into()),
        Exit::Failed(msg) => Some(msg.clone()),
    }
}

/// One row of the flat list: the item's index in `items` and its ancestors below the root,
/// top-down.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatRow {
    pub idx: usize,
    pub path: Vec<String>,
}

/// Items in display order (state, then tracker order) with their ancestor chains.
pub fn flatten(root: &str, items: &[SubtaskItem]) -> Vec<FlatRow> {
    let by_id: HashMap<&str, usize> = items
        .iter()
        .enumerate()
        .map(|(i, it)| (it.id.as_str(), i))
        .collect();
    let mut rows: Vec<FlatRow> = items
        .iter()
        .enumerate()
        .map(|(idx, it)| {
            // Walk up iteratively; stop at the root, a missing id (orphan), a cycle or the cap.
            let mut path = Vec::new();
            let mut seen: HashSet<&str> = HashSet::from([it.id.as_str()]);
            let mut cur = it.parent.as_str();
            while cur != root && path.len() < MAX_DEPTH && seen.insert(cur) {
                let Some(&p) = by_id.get(cur) else { break };
                path.push(items[p].id.clone());
                cur = items[p].parent.as_str();
            }
            path.reverse();
            FlatRow { idx, path }
        })
        .collect();
    rows.sort_by_key(|r| (items[r.idx].state, r.idx));
    rows
}

/// (done, total), parents counted like any item.
pub fn progress(items: &[SubtaskItem]) -> (usize, usize) {
    (
        items.iter().filter(|i| i.state == SubState::Done).count(),
        items.len(),
    )
}

/// An absolute http(s) URL with a host: the only kind a row click opens.
pub fn is_web_url(s: &str) -> bool {
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const SPEC: &str = r#"{"source": "youtrack",
 "items": [
   {"id": "HRB-707", "parent": "HRB-705", "title": "Семантическое ядро", "state": "done",
    "spent_min": 340, "closed": "2026-11-19", "url": "https://yt.example/issue/HRB-707"},
   {"id": "HRB-731", "parent": "HRB-707", "title": "Кластеры по городам", "state": "done",
    "spent_min": 125, "closed": "2026-11-19"}
 ]}"#;

    fn item(id: &str, parent: &str, state: SubState) -> SubtaskItem {
        SubtaskItem {
            id: id.into(),
            parent: parent.into(),
            title: format!("title {id}"),
            state,
            spent_min: None,
            closed: None,
            url: None,
        }
    }

    /// The canvas `seo` list (root HRB-705): 12 items, 7 done.
    pub(crate) fn canvas_sample() -> Vec<SubtaskItem> {
        use SubState::*;
        vec![
            item("HRB-706", "HRB-705", Done),
            item("HRB-707", "HRB-705", Done),
            item("HRB-731", "HRB-707", Done),
            item("HRB-732", "HRB-707", Done),
            item("HRB-708", "HRB-705", Done),
            item("HRB-709", "HRB-705", Done),
            item("HRB-710", "HRB-705", InProgress),
            item("HRB-733", "HRB-710", Done),
            item("HRB-734", "HRB-710", InProgress),
            item("HRB-711", "HRB-705", Review),
            item("HRB-735", "HRB-711", Open),
            item("HRB-737", "HRB-735", Blocked),
        ]
    }

    #[test]
    fn parses_the_spec_example() {
        let p = parse_output(SPEC, false, "HRB-705").unwrap();
        assert_eq!(p.source, "youtrack");
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.items[1].parent, "HRB-707");
        assert_eq!(p.items[1].spent_min, Some(125));
        assert_eq!(
            p.items[0].url.as_deref(),
            Some("https://yt.example/issue/HRB-707")
        );
        assert_eq!(p.items[0].closed.as_deref(), Some("2026-11-19"));
    }

    #[test]
    fn source_defaults_to_script() {
        let p = parse_output(
            r#"{"items":[{"id":"A-1","parent":"R","title":"t","state":"open"}]}"#,
            false,
            "R",
        )
        .unwrap();
        assert_eq!(p.source, "script");
    }

    #[test]
    fn empty_items_is_ok() {
        assert_eq!(
            parse_output(r#"{"items":[]}"#, false, "R").unwrap().items,
            vec![]
        );
    }

    #[test]
    fn empty_stdout_is_an_error() {
        for s in ["", "  \n"] {
            assert!(
                parse_output(s, false, "R")
                    .unwrap_err()
                    .contains("empty output")
            );
        }
    }

    #[test]
    fn bom_and_crlf_parse() {
        assert!(parse_output("\u{feff}{\"items\":[]}\r\n", false, "R").is_ok());
    }

    #[test]
    fn truncated_is_an_error() {
        assert!(
            parse_output(r#"{"items":[]}"#, true, "R")
                .unwrap_err()
                .contains("over 1 MB")
        );
    }

    #[test]
    fn unknown_state_names_the_item() {
        let out = r#"{"items":[{"id":"HRB-9","parent":"R","title":"t","state":"wip"}]}"#;
        assert_eq!(
            parse_output(out, false, "R").unwrap_err(),
            r#"item HRB-9: unknown state "wip""#
        );
    }

    #[test]
    fn duplicate_id_and_root_item_are_rejected() {
        let dup = r#"{"items":[{"id":"HRB-1","parent":"R","title":"a","state":"open"},
                               {"id":"HRB-1","parent":"R","title":"b","state":"open"}]}"#;
        assert!(
            parse_output(dup, false, "R")
                .unwrap_err()
                .contains("duplicate id HRB-1")
        );
        let root = r#"{"items":[{"id":"HRB-705","parent":"X","title":"a","state":"open"}]}"#;
        assert!(
            parse_output(root, false, "HRB-705")
                .unwrap_err()
                .contains("root task")
        );
    }

    #[test]
    fn missing_field_is_rejected() {
        assert!(
            parse_output(
                r#"{"items":[{"id":"A","parent":"R","state":"open"}]}"#,
                false,
                "R"
            )
            .is_err()
        );
        assert!(parse_output(r#"not json"#, false, "R").is_err());
    }

    #[test]
    fn canvas_sample_flattens_and_counts_7_of_12() {
        let items = canvas_sample();
        assert_eq!(progress(&items), (7, 12));
        let rows = flatten("HRB-705", &items);
        let ids: Vec<&str> = rows.iter().map(|r| items[r.idx].id.as_str()).collect();
        assert_eq!(&ids[..3], &["HRB-710", "HRB-734", "HRB-737"]);
        assert_eq!(rows[1].path, vec!["HRB-710".to_string()]);
        assert_eq!(
            rows[2].path,
            vec!["HRB-711".to_string(), "HRB-735".to_string()]
        );
        assert_eq!(items[rows[11].idx].state, SubState::Done);
        assert_eq!(
            rows[0].path,
            Vec::<String>::new(),
            "a first-level child has no prefix"
        );
    }

    #[test]
    fn orphan_gets_no_prefix() {
        let items = vec![item("A-2", "X-1", SubState::Open)];
        assert_eq!(flatten("R", &items)[0].path, Vec::<String>::new());
    }

    #[test]
    fn cycle_and_deep_chain_stay_bounded() {
        let cyc = vec![
            item("A", "B", SubState::Open),
            item("B", "A", SubState::Open),
        ];
        assert_eq!(flatten("R", &cyc).len(), 2);
        let mut deep = vec![item("D0", "R", SubState::Open)];
        for i in 1..1000 {
            deep.push(item(
                &format!("D{i}"),
                &format!("D{}", i - 1),
                SubState::Open,
            ));
        }
        let t = std::time::Instant::now();
        let rows = flatten("R", &deep);
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(rows.len(), 1000);
        assert!(rows.iter().all(|r| r.path.len() <= MAX_DEPTH));
    }

    #[test]
    fn web_urls() {
        for ok in ["https://yt.x/issue/1", "http://a.b", "HTTPS://A.B/x?y#z"] {
            assert!(is_web_url(ok), "{ok}");
        }
        for bad in [
            "file:///c",
            "javascript:alert(1)",
            "/rel",
            "https://",
            "https:// x",
            "https:///p",
            "ftp://a.b",
        ] {
            assert!(!is_web_url(bad), "{bad}");
        }
    }

    #[test]
    fn run_errors() {
        assert_eq!(run_error(&Exit::Code(0), Some("noise")), None);
        assert_eq!(
            run_error(&Exit::Code(1), Some("401 Unauthorized")).as_deref(),
            Some("exit 1: 401 Unauthorized")
        );
        assert_eq!(run_error(&Exit::Code(2), None).as_deref(), Some("exit 2"));
        assert_eq!(
            run_error(&Exit::Timeout, None).as_deref(),
            Some("timed out after 60s")
        );
        assert_eq!(
            run_error(&Exit::Failed("starting bash: not found".into()), None).as_deref(),
            Some("starting bash: not found")
        );
    }

    #[test]
    fn glyphs_and_labels() {
        assert_eq!(SubState::Done.glyph(), "[x]");
        assert_eq!(SubState::InProgress.glyph(), "[~]");
        assert_eq!(SubState::Review.glyph(), "[?]");
        assert_eq!(SubState::Blocked.glyph(), "[!]");
        assert_eq!(SubState::Open.glyph(), "[ ]");
        assert_eq!(SubState::InProgress.label(), "in progress");
    }
}
