//! Claude Code hooks kitchen installs into tenant repos: commis rows from the cook's
//! `SubagentStart` / `SubagentStop`, and `Stop` for questions in plain text (`plain_question`).

use std::path::Path;

use serde_json::{Value, json};

use crate::ledger::{Agent, Ledger, Role};

/// Record a subagent of a kitchen cook. The cook is found by the hook's pane
/// (`HERDR_PANE_ID`), else by its Claude session id. Not a cook → nothing to do.
/// Writes are idempotent and tolerate Stop before Start.
pub fn subagent(ledger: &Ledger, pane_id: Option<&str>, payload: &Value) -> anyhow::Result<()> {
    let s = |k: &str| payload.get(k).and_then(Value::as_str);
    let Some(key) = s("agent_id") else {
        return Ok(());
    };
    // Claude Code's own helper agents report an empty type (and only a Stop): not commis.
    let Some(name) = s("agent_type").filter(|t| !t.is_empty()) else {
        return Ok(());
    };
    let Some(cook) = find_cook(ledger, pane_id, s("session_id"))? else {
        return Ok(());
    };
    match s("hook_event_name") {
        Some("SubagentStart") => {
            ledger.commis_start(&cook, key, name)?;
        }
        Some("SubagentStop") => {
            let tokens = s("agent_transcript_path")
                .and_then(|p| crate::transcript::usage_of_file(Path::new(p)))
                .map(|u| u.total_tokens);
            ledger.commis_stop(&cook, key, name, tokens)?;
        }
        _ => {}
    }
    Ok(())
}

fn find_cook(
    ledger: &Ledger,
    pane_id: Option<&str>,
    session: Option<&str>,
) -> anyhow::Result<Option<Agent>> {
    if let Some(p) = pane_id
        && let Some(a) = ledger.agent_by_pane(p)?
    {
        return Ok((a.role == Role::Cook).then_some(a));
    }
    Ok(match session {
        Some(s) => ledger
            .pane_agents()?
            .into_iter()
            .find(|a| a.role == Role::Cook && a.session_id.as_deref() == Some(s)),
        None => None,
    })
}

/// Merge kitchen's hooks into `<root>/.claude/settings.local.json`, keeping
/// everything else. Idempotent: an entry with the same command is not added twice.
pub fn install(root: &Path, exe: &Path) -> anyhow::Result<String> {
    let dir = root.join(".claude");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("settings.local.json");
    let mut v: Value = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e.into()),
    };
    let mut added = 0;
    for (event, kind) in EVENTS {
        let command = format!("\"{}\" hook {kind}", exe.display());
        added += usize::from(add_hook(&mut v, event, &command)?);
    }
    std::fs::write(&path, serde_json::to_string_pretty(&v)? + "\n")?;
    Ok(format!("hooks in {} ({added} added)", path.display()))
}

/// The events kitchen hooks, and the `kitchen hook` each runs.
const EVENTS: [(&str, &str); 3] = [
    ("SubagentStart", "subagent"),
    ("SubagentStop", "subagent"),
    ("Stop", "stop"),
];

/// Add a command hook for `event` unless one with the same command exists.
fn add_hook(v: &mut Value, event: &str, command: &str) -> anyhow::Result<bool> {
    let hooks = v
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("settings are not a JSON object"))?
        .entry("hooks")
        .or_insert_with(|| json!({}));
    let list = hooks
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("`hooks` is not an object"))?
        .entry(event)
        .or_insert_with(|| json!([]));
    let arr = list
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("hooks.{event} is not a list"))?;
    let present = arr.iter().any(|m| {
        m["hooks"]
            .as_array()
            .is_some_and(|hs| hs.iter().any(|h| h["command"] == command))
    });
    if !present {
        arr.push(json!({"hooks": [{"type": "command", "command": command}]}));
    }
    Ok(!present)
}

/// Kitchen's hook commands in a settings object.
fn kitchen_hooks(v: &Value) -> Vec<(String, String)> {
    let mut out = vec![];
    for (event, kind) in EVENTS {
        let ours = format!(" hook {kind}");
        for m in v["hooks"][event].as_array().into_iter().flatten() {
            for h in m["hooks"].as_array().into_iter().flatten() {
                if let Some(c) = h["command"]
                    .as_str()
                    .filter(|c| c.ends_with(&ours) && c.to_lowercase().contains("kitchen"))
                {
                    out.push((event.to_string(), c.to_string()));
                }
            }
        }
    }
    out
}

/// A git worktree does not carry the untracked `.claude/settings.local.json`, so cooks in a
/// worktree would run without kitchen's hooks. Copy it over; a worktree that already has its
/// own keeps it, with kitchen's hooks merged in.
pub fn copy_local_settings(root: &Path, worktree: &Path) -> anyhow::Result<()> {
    let src = root.join(".claude").join("settings.local.json");
    let dst = worktree.join(".claude").join("settings.local.json");
    if !src.exists() {
        return Ok(());
    }
    if !dst.exists() {
        std::fs::create_dir_all(worktree.join(".claude"))?;
        std::fs::copy(&src, &dst)?;
        return Ok(());
    }
    let wanted = kitchen_hooks(&serde_json::from_str(&std::fs::read_to_string(&src)?)?);
    if wanted.is_empty() {
        return Ok(());
    }
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&dst)?)?;
    let mut changed = false;
    for (event, command) in wanted {
        changed |= add_hook(&mut v, &event, &command)?;
    }
    if changed {
        std::fs::write(&dst, serde_json::to_string_pretty(&v)? + "\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{Ledger, NewAgent, Role};

    const START: &str = include_str!("../../tests/fixtures/hook_subagent_start.json");
    const STOP: &str = include_str!("../../tests/fixtures/hook_subagent_stop.json");

    fn cook(l: &Ledger) -> i64 {
        l.register_agent(NewAgent {
            tenant: Some("t".into()),
            role: Some(Role::Cook),
            pane_id: "p1".into(),
            name: "fixer".into(),
            ..Default::default()
        })
        .unwrap()
    }

    fn json(s: &str) -> serde_json::Value {
        serde_json::from_str(s).unwrap()
    }

    fn commis(l: &Ledger) -> Vec<crate::ledger::Agent> {
        let mut st = l.all_commis_for_test();
        st.sort_by_key(|a| a.id);
        st
    }

    #[test]
    fn start_then_stop_records_commis() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l);
        subagent(&l, Some("p1"), &json(START)).unwrap();
        let live: Vec<_> = l
            .live_agents()
            .unwrap()
            .into_iter()
            .filter(|a| a.role == Role::Commis)
            .collect();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].parent_id, Some(c));
        assert_eq!(live[0].name, "general-purpose");
        assert_eq!(live[0].pane_id, "commis:p1:a7c4c83d9bdc7f4cd");
        subagent(&l, Some("p1"), &json(STOP)).unwrap();
        let all = commis(&l);
        assert_eq!(all.len(), 1);
        assert!(all[0].closed_at.is_some());
    }

    #[test]
    fn stop_without_start_inserts_closed() {
        let l = Ledger::open_memory().unwrap();
        cook(&l);
        subagent(&l, Some("p1"), &json(STOP)).unwrap();
        let all = commis(&l);
        assert_eq!(all.len(), 1);
        assert!(all[0].closed_at.is_some());
    }

    #[test]
    fn internal_subagent_without_type_is_ignored() {
        // Interactive Claude Code fires SubagentStop for its own helper agents: no Start,
        // another agent_id, empty agent_type (seen in the kitchen-lab run, 2026-11-21).
        let l = Ledger::open_memory().unwrap();
        cook(&l);
        let mut p = json(STOP);
        p["agent_id"] = "a66853c52095c4486".into();
        p["agent_type"] = "".into();
        subagent(&l, Some("p1"), &p).unwrap();
        assert!(commis(&l).is_empty());
    }

    #[test]
    fn repeated_start_is_one_row() {
        let l = Ledger::open_memory().unwrap();
        cook(&l);
        subagent(&l, Some("p1"), &json(START)).unwrap();
        subagent(&l, Some("p1"), &json(START)).unwrap();
        assert_eq!(commis(&l).len(), 1);
    }

    #[test]
    fn finds_the_cook_by_session_when_the_pane_is_unknown() {
        let l = Ledger::open_memory().unwrap();
        let c = cook(&l);
        l.set_session(c, "35a5b879-58c0-43fe-89db-f616c8801ea6")
            .unwrap();
        subagent(&l, None, &json(START)).unwrap();
        assert_eq!(commis(&l)[0].parent_id, Some(c));
    }

    #[test]
    fn unknown_pane_is_noop() {
        let l = Ledger::open_memory().unwrap();
        subagent(&l, Some("p9"), &json(START)).unwrap();
        assert!(commis(&l).is_empty());
        let sous = l
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Sous),
                pane_id: "ps".into(),
                name: "sous".into(),
                ..Default::default()
            })
            .unwrap();
        subagent(&l, Some("ps"), &json(START)).unwrap();
        assert!(
            commis(&l).is_empty(),
            "only cooks have commis (sous {sous})"
        );
    }

    #[test]
    fn install_hooks_merges_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(
            claude.join("settings.local.json"),
            r#"{"permissions":{"allow":["Bash(ls)"]},"hooks":{"SubagentStart":[{"hooks":[{"type":"command","command":"other"}]}]}}"#,
        )
        .unwrap();
        let exe = std::path::Path::new("C:/k/kitchen.exe");
        install(dir.path(), exe).unwrap();
        install(dir.path(), exe).unwrap();
        let v: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(claude.join("settings.local.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(v["permissions"]["allow"][0], "Bash(ls)");
        let cmds = |ev: &str| -> Vec<String> {
            v["hooks"][ev]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|m| m["hooks"].as_array().unwrap().iter())
                .map(|h| h["command"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            cmds("SubagentStart"),
            vec![
                "other".to_string(),
                "\"C:/k/kitchen.exe\" hook subagent".into()
            ]
        );
        assert_eq!(
            cmds("SubagentStop"),
            vec!["\"C:/k/kitchen.exe\" hook subagent".to_string()]
        );
        assert_eq!(cmds("Stop"), vec!["\"C:/k/kitchen.exe\" hook stop"]);
    }

    #[test]
    fn reused_worktree_with_own_settings_gets_the_hooks_merged() {
        let dir = tempfile::tempdir().unwrap();
        let (root, wt) = (dir.path().join("root"), dir.path().join("wt"));
        std::fs::create_dir_all(wt.join(".claude")).unwrap();
        install(&root, std::path::Path::new("C:/k/kitchen.exe")).unwrap();
        std::fs::write(wt.join(".claude/settings.local.json"), r#"{"b":2}"#).unwrap();
        copy_local_settings(&root, &wt).unwrap();
        let v: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(wt.join(".claude/settings.local.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(v["b"], 2, "local settings kept");
        assert_eq!(
            v["hooks"]["SubagentStop"][0]["hooks"][0]["command"],
            "\"C:/k/kitchen.exe\" hook subagent"
        );
        assert_eq!(
            v["hooks"]["Stop"][0]["hooks"][0]["command"],
            "\"C:/k/kitchen.exe\" hook stop"
        );
    }

    #[test]
    fn worktree_gets_local_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (root, wt) = (dir.path().join("root"), dir.path().join("wt"));
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(root.join(".claude/settings.local.json"), r#"{"a":1}"#).unwrap();
        copy_local_settings(&root, &wt).unwrap();
        assert_eq!(
            std::fs::read_to_string(wt.join(".claude/settings.local.json")).unwrap(),
            r#"{"a":1}"#
        );
        std::fs::write(wt.join(".claude/settings.local.json"), r#"{"b":2}"#).unwrap();
        copy_local_settings(&root, &wt).unwrap();
        assert_eq!(
            std::fs::read_to_string(wt.join(".claude/settings.local.json")).unwrap(),
            r#"{"b":2}"#,
            "kept"
        );
    }
}
