//! Kitchen's agent settings on a launch line: `--settings <file>` with the keys the agent's
//! own settings sources leave unset.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{Ctx, shell_quote};
use crate::config::Tenant;

/// The command to type for `argv`, with kitchen's agent settings for `tenant` (the chef:
/// `None`) added as `--settings <file>`. `dir` is the directory the agent runs in: its
/// `.claude` settings, and the user's, keep the keys they set. An argv that brings its own
/// `--settings`, or nothing left to add, gives the command unchanged.
///
/// A `cook` also starts with prompt suggestions off, whatever the sources say (`--settings`
/// outranks them): nobody types in a cook's pane, and the sous reading it would take the
/// greyed suggestion on the input line for text someone typed.
pub(crate) fn with_settings(
    ctx: &Ctx,
    argv: &[String],
    tenant: Option<&Tenant>,
    dir: &Path,
    cook: bool,
) -> anyhow::Result<String> {
    let line = argv.join(" ");
    if argv
        .iter()
        .any(|a| a == "--settings" || a.starts_with("--settings="))
    {
        return Ok(line);
    }
    let mut wanted = ctx.cfg.agent_settings(tenant);
    let taken = taken_keys(&sources(ctx, argv, dir));
    wanted.retain(|k, _| !taken.contains(k));
    if cook {
        wanted.insert(
            "promptSuggestionEnabled".into(),
            serde_json::Value::Bool(false),
        );
    }
    if wanted.is_empty() {
        return Ok(line);
    }
    let file = write_settings(&ctx.state_dir, &serde_json::to_string_pretty(&wanted)?)?;
    Ok(format!(
        "{line} --settings {}",
        shell_quote(&file.display().to_string())
    ))
}

/// The settings files Claude will load for this launch: `--setting-sources` limits them.
fn sources(ctx: &Ctx, argv: &[String], dir: &Path) -> Vec<PathBuf> {
    let listed =
        argv.iter()
            .enumerate()
            .find_map(|(i, a)| match a.strip_prefix("--setting-sources") {
                Some("") => argv.get(i + 1).cloned(),
                Some(rest) => rest.strip_prefix('=').map(String::from),
                None => None,
            });
    let on = |s: &str| {
        listed
            .as_deref()
            .is_none_or(|l| l.split(',').any(|x| x.trim() == s))
    };
    let mut files = Vec::new();
    if on("user")
        && let Some(user) = &ctx.cfg.claude_dir
    {
        files.push(user.join("settings.json"));
    }
    if on("project") {
        files.push(dir.join(".claude").join("settings.json"));
    }
    if on("local") {
        files.push(dir.join(".claude").join("settings.local.json"));
    }
    files
}

/// Top-level keys set in `files`; a file that is missing or not a JSON object sets none.
fn taken_keys(files: &[PathBuf]) -> HashSet<String> {
    files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .filter_map(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .filter_map(|v| match v {
            serde_json::Value::Object(m) => Some(m.into_iter().map(|(k, _)| k)),
            _ => None,
        })
        .flatten()
        .collect()
}

/// `<state>/agent-settings/<hash of the text>.json`, absolute. Named by content so concurrent
/// launches never swap files; written aside and renamed so no reader sees half of it.
fn write_settings(state_dir: &Path, text: &str) -> anyhow::Result<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let dir = std::path::absolute(state_dir.join("agent-settings"))?;
    let file = dir.join(format!("{:016x}.json", h.finish()));
    if !file.exists() {
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!("{:016x}.{}.tmp", h.finish(), std::process::id()));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &file)?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::shell_quote;
    use crate::commands::testkit::Kit;
    use std::path::Path;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn put(dir: &Path, name: &str, body: &str) {
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        std::fs::write(dir.join(".claude").join(name), body).unwrap();
    }

    /// The settings file a line points at.
    fn file_of(line: &str) -> std::path::PathBuf {
        let q = line.split_once("--settings ").expect("flag").1;
        std::path::PathBuf::from(q.trim_matches('\''))
    }

    #[test]
    fn the_chef_gets_concise_by_default() {
        let k = Kit::new();
        let home = k.cfg.home.clone();
        let line = with_settings(&k.ctx(None), &argv(&["claude"]), None, &home, false).unwrap();
        let f = file_of(&line);
        assert_eq!(
            line,
            format!(
                "claude --settings {}",
                shell_quote(&f.display().to_string())
            )
        );
        assert!(
            f.is_absolute()
                && f.starts_with(
                    std::path::absolute(k.dir.path().join("state/agent-settings")).unwrap()
                ),
            "{f:?}"
        );
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v, serde_json::json!({"outputStyle": "Concise"}));
        assert_eq!(
            with_settings(&k.ctx(None), &argv(&["claude"]), None, &home, false).unwrap(),
            line
        );
    }

    #[test]
    fn a_key_a_source_sets_is_left_to_it() {
        for name in ["settings.local.json", "settings.json"] {
            let k = Kit::new();
            let root = k.cfg.tenants[0].root.clone();
            put(&root, name, r#"{"outputStyle":"Explanatory"}"#);
            let line = with_settings(
                &k.ctx(None),
                &argv(&["claude"]),
                Some(&k.cfg.tenants[0]),
                &root,
                false,
            )
            .unwrap();
            assert_eq!(line, "claude", "{name}");
        }
        let mut k = Kit::new();
        let user = k.dir.path().join("user-claude");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join("settings.json"), r#"{"outputStyle":"X"}"#).unwrap();
        k.cfg.claude_dir = Some(user);
        let root = k.cfg.tenants[0].root.clone();
        assert_eq!(
            with_settings(&k.ctx(None), &argv(&["claude"]), None, &root, false).unwrap(),
            "claude"
        );
    }

    #[test]
    fn setting_sources_limit_the_taken_keys() {
        let mut k = Kit::new();
        let user = k.dir.path().join("user-claude");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join("settings.json"), r#"{"outputStyle":"X"}"#).unwrap();
        k.cfg.claude_dir = Some(user);
        let root = k.cfg.tenants[0].root.clone();
        for a in [
            argv(&["claude", "--setting-sources", "project,local"]),
            argv(&["claude", "--setting-sources=project,local"]),
        ] {
            let line = with_settings(&k.ctx(None), &a, None, &root, false).unwrap();
            assert!(
                line.starts_with(&format!("{} --settings ", a.join(" "))),
                "{line}"
            );
        }
    }

    #[test]
    fn invalid_settings_files_take_no_keys() {
        let k = Kit::new();
        let root = k.cfg.tenants[0].root.clone();
        put(&root, "settings.local.json", "not json");
        put(&root, "settings.json", r#"["outputStyle"]"#);
        let line = with_settings(&k.ctx(None), &argv(&["claude"]), None, &root, false).unwrap();
        assert!(line.contains("--settings "), "{line}");
    }

    #[test]
    fn an_own_settings_flag_leaves_the_command() {
        let k = Kit::new();
        let root = k.cfg.tenants[0].root.clone();
        for a in [
            argv(&["claude", "--settings", "lean.json"]),
            argv(&["claude", "--settings=x.json"]),
        ] {
            assert_eq!(
                with_settings(&k.ctx(None), &a, None, &root, false).unwrap(),
                a.join(" ")
            );
        }
    }

    #[test]
    fn agent_settings_off_adds_nothing() {
        let mut k = Kit::new();
        k.cfg.defaults.agent_settings = toml::Table::new();
        let root = k.cfg.tenants[0].root.clone();
        let a = argv(&["claude", "--model", "haiku"]);
        assert_eq!(
            with_settings(&k.ctx(None), &a, None, &root, false).unwrap(),
            "claude --model haiku"
        );
        assert!(!k.dir.path().join("state/agent-settings").exists());
    }

    #[test]
    fn different_settings_get_different_files() {
        let mut k = Kit::new();
        k.cfg.tenants[0].agent_settings = Some(toml::Table::from_iter([(
            "outputStyle".to_string(),
            toml::Value::String("E".into()),
        )]));
        let root = k.cfg.tenants[0].root.clone();
        let chef = with_settings(&k.ctx(None), &argv(&["claude"]), None, &root, false).unwrap();
        let t = with_settings(
            &k.ctx(None),
            &argv(&["claude"]),
            Some(&k.cfg.tenants[0]),
            &root,
            false,
        )
        .unwrap();
        assert_ne!(file_of(&chef), file_of(&t));
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(file_of(&t)).unwrap()).unwrap();
        assert_eq!(v, serde_json::json!({"outputStyle": "E"}));
    }

    #[test]
    fn a_cook_starts_without_prompt_suggestions() {
        let mut k = Kit::new();
        let root = k.cfg.tenants[0].root.clone();
        let t = k.cfg.tenants[0].clone();
        let read = |line: &str| -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(file_of(line)).unwrap()).unwrap()
        };
        let cook = with_settings(&k.ctx(None), &argv(&["claude"]), Some(&t), &root, true).unwrap();
        assert_eq!(
            read(&cook),
            serde_json::json!({"outputStyle": "Concise", "promptSuggestionEnabled": false})
        );
        // The sous and the chef keep them: the human types there.
        let sous = with_settings(&k.ctx(None), &argv(&["claude"]), Some(&t), &root, false).unwrap();
        assert_eq!(read(&sous), serde_json::json!({"outputStyle": "Concise"}));
        // Not a preference: a source that sets the key, or agent settings off, keep it for cooks.
        put(
            &root,
            "settings.json",
            r#"{"promptSuggestionEnabled":true}"#,
        );
        k.cfg.defaults.agent_settings = toml::Table::new();
        let cook = with_settings(&k.ctx(None), &argv(&["claude"]), Some(&t), &root, true).unwrap();
        assert_eq!(
            read(&cook),
            serde_json::json!({"promptSuggestionEnabled": false})
        );
    }

    #[test]
    fn shell_quote_doubles_typographic_quotes_for_powershell() {
        if cfg!(windows) {
            // PowerShell takes ‘ ’ ‚ ‛ as single quotes too.
            assert_eq!(shell_quote("it’s ‘a’ ‚b‛ 'c'"), "'it’’s ‘‘a’’ ‚‚b‛‛ ''c'''");
        }
    }
}
