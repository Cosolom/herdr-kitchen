//! Kitchen: multi-tenant agent orchestration for Herdr.
//!
//! The binary (`src/main.rs`) is a thin CLI over these modules so that every
//! piece of logic is testable without a running Herdr server.

pub mod agent;
pub mod clipboard;
pub mod config;
pub mod lang;
pub mod herdr;
pub mod ledger;
pub mod dialog;
pub mod logline;
pub mod bus;
pub mod gates;
pub mod plan;
pub mod transcript;
pub mod thread;
pub mod commands;
pub mod tui;
pub mod inspector;
pub mod subtasks;
pub mod maintenance;
pub mod worktrees;
pub mod names;
pub mod intake;

/// `<Cargo version>.<build>`: the reload script numbers its builds (`KITCHEN_BUILD`), so the
/// board and `--version` show which build is running. A plain `cargo build` has no number.
pub fn build_version() -> &'static str {
    static V: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| compose_version(env!("CARGO_PKG_VERSION"), option_env!("KITCHEN_BUILD")));
    &V
}

/// `ledger v17 · 0.2.0.17`: the ledger schema this exe migrates to, then the build version,
/// whose last number stays the build. An exe with a newer schema migrates the live ledger on
/// its first command, and an older one refuses it.
pub fn version() -> &'static str {
    static V: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| format!("ledger v{} · {}", ledger::SCHEMA_VERSION, build_version()));
    &V
}

fn compose_version(pkg: &str, build: Option<&str>) -> String {
    match build.map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) => format!("{pkg}.{b}"),
        None => pkg.to_string(),
    }
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn the_build_number_is_the_fourth_part() {
        assert_eq!(super::compose_version("0.2.0", Some("17")), "0.2.0.17");
        assert_eq!(super::compose_version("0.2.0", None), "0.2.0", "a plain cargo build has none");
        assert_eq!(super::compose_version("0.2.0", Some(" ")), "0.2.0");
        assert!(super::build_version().starts_with(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn the_ledger_schema_leads_and_the_build_stays_last() {
        let v = super::version();
        assert_eq!(v, format!("ledger v{} · {}", crate::ledger::SCHEMA_VERSION, super::build_version()));
    }
}
