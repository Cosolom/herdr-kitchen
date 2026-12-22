//! Envelopes a check script emits, and the verdicts they carry.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::config::Job;

/// A check's verdict, ordered from least to most severe (`max` is the worst).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Verdict {
    #[serde(rename = "N/A")]
    NA,
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "WARN")]
    Warn,
    #[serde(rename = "UNKNOWN")]
    Unknown,
    #[serde(rename = "FAIL")]
    Fail,
}

impl Verdict {
    pub fn glyph(self) -> &'static str {
        match self {
            Verdict::NA => "·",
            Verdict::Pass => "✓",
            Verdict::Warn => "▲",
            Verdict::Unknown => "?",
            Verdict::Fail => "✕",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::NA => "N/A",
            Verdict::Pass => "PASS",
            Verdict::Warn => "WARN",
            Verdict::Unknown => "UNKNOWN",
            Verdict::Fail => "FAIL",
        }
    }

    pub fn parse(s: &str) -> Option<Verdict> {
        serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
    }
}

/// How a script's process ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    Timeout,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckResult {
    pub check: String,
    pub verdict: Verdict,
    pub message: String,
    /// The job's `accept` names this verdict for this check: shown, never counted.
    pub accepted: bool,
    /// What is wrong, as the script names it (spec 2026-12-05-kitchen-incident-keys): sorted,
    /// deduplicated. `None`: the result carries no keys (they leave the stored ones as they are).
    pub keys: Option<Vec<String>>,
}

/// A key longer than this ignores its envelope's keys.
pub const KEY_MAX_LEN: usize = 200;
/// An envelope with more keys than this has its keys ignored.
pub const KEYS_PER_ENVELOPE: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub checks: Vec<CheckResult>,
    /// Set when the run itself failed (exit, timeout, unreadable output): check `<job>!run`.
    pub run_failure: Option<CheckResult>,
    /// The job's verdict.
    pub verdict: Verdict,
    /// Remarks for the run's reason that are not a failure (`keys ignored: <check>`).
    pub notes: Vec<String>,
}

/// The job-level check that carries run failures.
pub fn run_check(job_id: &str) -> String {
    format!("{job_id}!run")
}

/// One envelope line; other fields (`collected_at`, `metrics`, `evidence`) stay in the file.
#[derive(Deserialize)]
struct Envelope {
    check: String,
    verdict: Verdict,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    keys: Option<Vec<String>>,
}

/// The first line, at most 200 characters.
fn one_line(s: &str) -> String {
    s.lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .take(200)
        .collect()
}

/// Parse JSON lines; the first bad line gives `"<label>line N: not an envelope"`.
fn parse_lines(text: &str, label: &str) -> (Vec<Envelope>, Option<String>) {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Envelope>(line) {
            Ok(e) => out.push(e),
            Err(_) => return (out, Some(format!("{label}line {}: not an envelope", i + 1))),
        }
    }
    (out, None)
}

/// Where the envelopes are, in order: `<out_dir>/envs.jsonl`; a stdout line
/// `envelopes: <path>` naming a file inside the tenant root or the run directory; stdout JSON
/// lines. Returns the text read (to be copied into the run dir) or the failure reason.
fn envelope_text(
    root: &Path,
    out_dir: &Path,
    stdout: &str,
    truncated: bool,
) -> Result<(String, bool), String> {
    let own = out_dir.join("envs.jsonl");
    if own.is_file() {
        return std::fs::read_to_string(&own)
            .map(|t| (t, false))
            .map_err(|e| format!("reading envs.jsonl: {e}"));
    }
    if let Some(path) = stdout
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix("envelopes:"))
        .map(str::trim)
    {
        let p = Path::new(path);
        let p = if p.is_absolute() {
            p.to_path_buf()
        } else {
            root.join(p)
        };
        let canon = p
            .canonicalize()
            .map_err(|e| format!("envelopes file {path}: {e}"))?;
        let inside = |base: &Path| base.canonicalize().is_ok_and(|b| canon.starts_with(b));
        if !inside(root) && !inside(out_dir) {
            return Err(format!("envelopes outside the tenant: {path}"));
        }
        return std::fs::read_to_string(&canon)
            .map(|t| (t, true))
            .map_err(|e| format!("envelopes file {path}: {e}"));
    }
    if truncated {
        return Err("output cut at 1 MiB".into());
    }
    Ok((stdout.to_string(), true))
}

/// Turn a finished script into per-check results and the job's verdict. Run failures (exit,
/// timeout, unreadable output, no envelopes) become an `UNKNOWN` on `<job>!run`; envelopes
/// read from elsewhere are copied to `<out_dir>/envs.jsonl`.
pub fn read_outcome(
    job: &Job,
    exit: &Exit,
    root: &Path,
    out_dir: &Path,
    stdout: &str,
    truncated: bool,
) -> Outcome {
    let mut reasons: Vec<String> = Vec::new();
    match exit {
        Exit::Code(0) => {}
        Exit::Code(n) => reasons.push(format!("exit {n}")),
        Exit::Timeout => reasons.push(format!("timeout after {}s", job.timeout.as_secs())),
        Exit::Failed(e) => reasons.push(one_line(e)),
    }
    let mut envelopes = Vec::new();
    match envelope_text(root, out_dir, stdout, truncated) {
        Err(e) => reasons.push(e),
        Ok((text, copy)) => {
            let label = if copy { "" } else { "envs.jsonl " };
            let (envs, bad) = parse_lines(&text, label);
            if let Some(b) = bad {
                reasons.push(b);
            }
            if copy && !envs.is_empty() {
                let _ = std::fs::write(out_dir.join("envs.jsonl"), &text);
            }
            envelopes = envs;
        }
    }
    if envelopes.is_empty() && reasons.is_empty() {
        reasons.push("no envelopes".into());
    }

    let mut checks: Vec<CheckResult> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for e in envelopes {
        let accepted = job.accept.get(&e.check) == Some(&e.verdict);
        let message = one_line(e.message.as_deref().unwrap_or(""));
        let keys = e.keys.filter(|k| {
            let ok =
                k.len() <= KEYS_PER_ENVELOPE && k.iter().all(|x| x.chars().count() <= KEY_MAX_LEN);
            if !ok {
                let note = format!("keys ignored: {}", e.check);
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            ok
        });
        // The keys of the check's bad, counted envelopes, in any order of the lines.
        let keys = keys.filter(|_| {
            !accepted && matches!(e.verdict, Verdict::Fail | Verdict::Unknown | Verdict::Warn)
        });
        let i = match checks.iter().position(|c| c.check == e.check) {
            Some(i) => {
                let c = &mut checks[i];
                if e.verdict > c.verdict {
                    (c.verdict, c.message, c.accepted) = (e.verdict, message, accepted);
                }
                i
            }
            None => {
                checks.push(CheckResult {
                    check: e.check,
                    verdict: e.verdict,
                    message,
                    accepted,
                    keys: None,
                });
                checks.len() - 1
            }
        };
        if let Some(k) = keys {
            let all = checks[i].keys.get_or_insert_with(Vec::new);
            all.extend(k);
            all.sort();
            all.dedup();
        }
    }
    for x in &job.expects {
        if !checks.iter().any(|c| &c.check == x) {
            checks.push(CheckResult {
                check: x.clone(),
                verdict: Verdict::Unknown,
                message: "missing: expected but not reported".into(),
                accepted: false,
                keys: None,
            });
        }
    }
    let run_failure = (!reasons.is_empty()).then(|| CheckResult {
        check: run_check(&job.id),
        verdict: Verdict::Unknown,
        message: one_line(&reasons.join("; ")),
        accepted: false,
        keys: None,
    });
    let verdict = checks
        .iter()
        .filter(|c| !c.accepted)
        .chain(run_failure.iter())
        .map(|c| c.verdict)
        .max()
        .unwrap_or(Verdict::Pass);
    Outcome {
        checks,
        run_failure,
        verdict,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::config::parse_jobs;

    fn job(id: &str, extra: &str) -> Job {
        parse_jobs(&format!(
            "[[job]]\nid = \"{id}\"\ncommand = [\"x\"]\nschedule = \"every 1h\"\n{extra}\n"
        ))
        .unwrap()
        .remove(0)
    }

    fn env(check: &str, verdict: &str) -> String {
        format!(
            r#"{{"check":"{check}","verdict":"{verdict}","collected_at":"2026-11-23T09:00:00Z","metrics":{{}},"evidence":[],"message":"{check} is {verdict}"}}"#
        )
    }

    struct Dirs {
        _t: tempfile::TempDir,
        root: std::path::PathBuf,
        out: std::path::PathBuf,
    }

    fn dirs() -> Dirs {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("tenant");
        let out = root
            .join(".kitchen")
            .join("runs")
            .join("j")
            .join("20261123-090000-1");
        std::fs::create_dir_all(&out).unwrap();
        Dirs { root, out, _t: t }
    }

    fn read(j: &Job, exit: Exit, d: &Dirs, stdout: &str) -> Outcome {
        read_outcome(j, &exit, &d.root, &d.out, stdout, false)
    }

    fn verdict_of(o: &Outcome, check: &str) -> Verdict {
        o.checks.iter().find(|c| c.check == check).unwrap().verdict
    }

    #[test]
    fn job_verdict_is_worst_of_its_checks() {
        let d = dirs();
        let out = [
            env("a", "PASS"),
            env("b", "WARN"),
            env("c", "FAIL"),
            env("d", "N/A"),
        ]
        .join("\n");
        let o = read(&job("j", ""), Exit::Code(0), &d, &out);
        assert_eq!(o.verdict, Verdict::Fail);
        assert_eq!(o.checks.len(), 4);
        assert!(o.run_failure.is_none());
    }

    #[test]
    fn all_na_is_na() {
        let d = dirs();
        let o = read(
            &job("j", ""),
            Exit::Code(0),
            &d,
            &[env("a", "N/A"), env("b", "N/A")].join("\n"),
        );
        assert_eq!(o.verdict, Verdict::NA);
    }

    #[test]
    fn duplicate_check_counts_once_worst() {
        let d = dirs();
        let o = read(
            &job("j", ""),
            Exit::Code(0),
            &d,
            &[env("disk", "PASS"), env("disk", "FAIL")].join("\n"),
        );
        assert_eq!(o.checks.len(), 1);
        assert_eq!(verdict_of(&o, "disk"), Verdict::Fail);
    }

    #[test]
    fn file_wins_over_stdout() {
        let d = dirs();
        std::fs::write(d.out.join("envs.jsonl"), env("a", "PASS")).unwrap();
        let o = read(&job("j", ""), Exit::Code(0), &d, &env("a", "FAIL"));
        assert_eq!(o.verdict, Verdict::Pass);
    }

    #[test]
    fn stdout_envelopes_are_copied_to_the_run_dir() {
        let d = dirs();
        read(&job("j", ""), Exit::Code(0), &d, &env("a", "PASS"));
        assert!(
            std::fs::read_to_string(d.out.join("envs.jsonl"))
                .unwrap()
                .contains("\"a\"")
        );
    }

    #[test]
    fn envelopes_line_points_to_the_file() {
        let d = dirs();
        let elsewhere = d.root.join("x");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(
            elsewhere.join("envs.jsonl"),
            [env("a", "PASS"), env("b", "WARN")].join("\n"),
        )
        .unwrap();
        let stdout = format!(
            "== host ==\nall good\nenvelopes: {}\n",
            elsewhere.join("envs.jsonl").display()
        );
        let o = read(&job("j", ""), Exit::Code(0), &d, &stdout);
        assert!(o.run_failure.is_none(), "{o:?}");
        assert_eq!(o.verdict, Verdict::Warn);
        assert!(
            std::fs::read_to_string(d.out.join("envs.jsonl"))
                .unwrap()
                .contains("\"b\"")
        );
    }

    #[test]
    fn envelopes_line_outside_root_and_run_dir_is_unknown() {
        let d = dirs();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("envs.jsonl"), env("a", "PASS")).unwrap();
        let stdout = format!("envelopes: {}\n", other.path().join("envs.jsonl").display());
        let o = read(&job("j", ""), Exit::Code(0), &d, &stdout);
        let f = o.run_failure.unwrap();
        assert!(f.message.contains("outside the tenant"), "{}", f.message);
        assert_eq!(o.verdict, Verdict::Unknown);
    }

    #[test]
    fn nonzero_exit_is_a_run_failure() {
        let d = dirs();
        let o = read(&job("server", ""), Exit::Code(2), &d, "");
        let f = o.run_failure.unwrap();
        assert_eq!(
            (f.check.as_str(), f.verdict),
            ("server!run", Verdict::Unknown)
        );
        assert!(f.message.contains("exit 2"), "{}", f.message);
        assert_eq!(o.verdict, Verdict::Unknown);
    }

    #[test]
    fn timeout_no_envelopes_and_truncation_are_run_failures() {
        let d = dirs();
        let j = job("j", "");
        let msg = |o: Outcome| o.run_failure.unwrap().message;
        assert!(msg(read(&j, Exit::Timeout, &d, "")).contains("timeout"));
        assert!(msg(read(&j, Exit::Code(0), &d, "")).contains("no envelopes"));
        let cut = read_outcome(&j, &Exit::Code(0), &d.root, &d.out, &env("a", "PASS"), true);
        assert!(msg(cut).contains("cut at 1 MiB"));
        assert!(
            msg(read(&j, Exit::Failed("no such program".into()), &d, ""))
                .contains("no such program")
        );
    }

    #[test]
    fn garbage_line_is_a_run_failure_with_line_number() {
        let d = dirs();
        let o = read(
            &job("j", ""),
            Exit::Code(0),
            &d,
            &format!("{}\nhello\n", env("a", "PASS")),
        );
        assert!(
            o.run_failure
                .unwrap()
                .message
                .contains("line 2: not an envelope")
        );
        assert_eq!(o.verdict, Verdict::Unknown);
    }

    #[test]
    fn missing_expected_check_is_unknown_and_never_accepted() {
        let d = dirs();
        let j = job(
            "j",
            "expects = [\"a\", \"b\"]\naccept = { b = \"UNKNOWN\" }",
        );
        let o = read(&j, Exit::Code(0), &d, &env("a", "PASS"));
        let b = o.checks.iter().find(|c| c.check == "b").unwrap();
        assert_eq!(b.verdict, Verdict::Unknown);
        assert!(b.message.contains("missing"));
        assert!(!b.accepted);
        assert_eq!(o.verdict, Verdict::Unknown);
    }

    #[test]
    fn accepted_verdict_does_not_count() {
        let d = dirs();
        let j = job("j", "accept = { \"awin.activity\" = \"UNKNOWN\" }");
        let o = read(
            &j,
            Exit::Code(0),
            &d,
            &[env("awin.activity", "UNKNOWN"), env("ads", "PASS")].join("\n"),
        );
        assert_eq!(o.verdict, Verdict::Pass);
        assert!(
            o.checks
                .iter()
                .find(|c| c.check == "awin.activity")
                .unwrap()
                .accepted
        );
        let d = dirs(); // a new run, a new run directory
        let o = read(
            &j,
            Exit::Code(0),
            &d,
            &[env("awin.activity", "FAIL"), env("ads", "PASS")].join("\n"),
        );
        assert_eq!(o.verdict, Verdict::Fail);
    }

    #[test]
    fn message_is_one_line() {
        let d = dirs();
        let long = "x".repeat(300);
        let line = r#"{"check":"a","verdict":"FAIL","message":"first\nsecond"}"#;
        let line2 = format!(r#"{{"check":"b","verdict":"FAIL","message":"{long}"}}"#);
        let o = read(
            &job("j", ""),
            Exit::Code(0),
            &d,
            &format!("{line}\n{line2}"),
        );
        assert_eq!(
            o.checks.iter().find(|c| c.check == "a").unwrap().message,
            "first"
        );
        assert_eq!(
            o.checks
                .iter()
                .find(|c| c.check == "b")
                .unwrap()
                .message
                .chars()
                .count(),
            200
        );
    }

    fn keyed(check: &str, verdict: &str, keys: &[&str]) -> String {
        format!(
            r#"{{"check":"{check}","verdict":"{verdict}","message":"m","keys":{}}}"#,
            serde_json::to_string(keys).unwrap()
        )
    }

    fn keys_of(o: &Outcome, check: &str) -> Option<Vec<String>> {
        o.checks
            .iter()
            .find(|c| c.check == check)
            .unwrap()
            .keys
            .clone()
    }

    fn s(v: &[&str]) -> Option<Vec<String>> {
        Some(v.iter().map(|x| x.to_string()).collect())
    }

    #[test]
    fn keys_are_read_and_sorted() {
        let d = dirs();
        let o = read(
            &job("j", ""),
            Exit::Code(0),
            &d,
            &keyed("a", "FAIL", &["b", "a", "b"]),
        );
        assert_eq!(keys_of(&o, "a"), s(&["a", "b"]));
    }

    #[test]
    fn no_keys_field_is_none() {
        let d = dirs();
        let o = read(&job("j", ""), Exit::Code(0), &d, &env("a", "FAIL"));
        assert_eq!(keys_of(&o, "a"), None);
    }

    #[test]
    fn duplicate_envelopes_union_bad_keys_in_any_order() {
        let j = job("j", "");
        let run = |lines: [String; 2]| {
            let d = dirs();
            read(&j, Exit::Code(0), &d, &lines.join("\n"))
        };
        let ab = run([keyed("a", "FAIL", &["A"]), keyed("a", "FAIL", &["B"])]);
        let ba = run([keyed("a", "FAIL", &["B"]), keyed("a", "FAIL", &["A"])]);
        assert_eq!(keys_of(&ab, "a"), s(&["A", "B"]));
        assert_eq!(keys_of(&ba, "a"), s(&["A", "B"]));
        let uf = run([keyed("a", "UNKNOWN", &["A"]), keyed("a", "FAIL", &["B"])]);
        assert_eq!(verdict_of(&uf, "a"), Verdict::Fail);
        assert_eq!(keys_of(&uf, "a"), s(&["A", "B"]));
        let fp = run([keyed("a", "FAIL", &["A"]), keyed("a", "PASS", &["B"])]);
        assert_eq!(keys_of(&fp, "a"), s(&["A"]));
        let pf = run([keyed("a", "PASS", &["B"]), keyed("a", "FAIL", &["A"])]);
        assert_eq!(keys_of(&pf, "a"), s(&["A"]));
    }

    #[test]
    fn accepted_envelope_keys_are_dropped() {
        let d = dirs();
        let o = read(
            &job("j", "accept = { a = \"FAIL\" }"),
            Exit::Code(0),
            &d,
            &keyed("a", "FAIL", &["A"]),
        );
        assert_eq!(keys_of(&o, "a"), None);
    }

    #[test]
    fn oversized_keys_are_ignored() {
        let d = dirs();
        let long = "k".repeat(KEY_MAX_LEN + 1);
        let o = read(
            &job("j", ""),
            Exit::Code(0),
            &d,
            &keyed("a", "FAIL", &[long.as_str(), "B"]),
        );
        assert_eq!(keys_of(&o, "a"), None);
        assert!(o.run_failure.is_none(), "{o:?}");
        assert!(
            o.notes.iter().any(|n| n.contains("keys ignored: a")),
            "{:?}",
            o.notes
        );
        let d = dirs();
        let many: Vec<String> = (0..=KEYS_PER_ENVELOPE).map(|i| i.to_string()).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let o = read(&job("j", ""), Exit::Code(0), &d, &keyed("a", "FAIL", &many));
        assert_eq!(keys_of(&o, "a"), None);
        assert!(
            o.notes.iter().any(|n| n.contains("keys ignored: a")),
            "{:?}",
            o.notes
        );
    }

    #[test]
    fn glyphs_and_names() {
        assert_eq!(
            [
                Verdict::Pass,
                Verdict::Warn,
                Verdict::Fail,
                Verdict::Unknown,
                Verdict::NA
            ]
            .map(Verdict::glyph),
            ["✓", "▲", "✕", "?", "·"]
        );
        assert_eq!(Verdict::NA.as_str(), "N/A");
        assert_eq!(Verdict::Unknown.as_str(), "UNKNOWN");
    }
}
