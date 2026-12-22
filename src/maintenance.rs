//! The maintenance marker: `<state>/maintenance` holds the rfc3339 time a reload began.
//! While it is fresh, `ensure` and `open-board` refuse to start the (old) exe mid-swap,
//! and a starting bus treats interrupted runs as maintenance, not as failures.

use std::path::Path;

/// The marker's file name in the state dir.
pub const FILE: &str = "maintenance";

/// A marker older than this is left over from a crashed reload: removed and ignored.
pub const TTL: chrono::Duration = chrono::Duration::minutes(15);

/// Write the marker (now).
pub fn set(state_dir: &Path) -> anyhow::Result<()> {
    // Write aside, then rename: a reader never sees an empty marker (and removes it as garbage).
    std::fs::create_dir_all(state_dir)?;
    let tmp = state_dir.join(format!("{FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, chrono::Utc::now().to_rfc3339())?;
    std::fs::rename(&tmp, state_dir.join(FILE))?;
    Ok(())
}

/// When the marker was set, if it is present and fresh. An expired or unreadable marker is
/// removed.
pub fn since(state_dir: &Path) -> Option<chrono::DateTime<chrono::Utc>> {
    let path = state_dir.join(FILE);
    let text = std::fs::read_to_string(&path).ok()?;
    let at = chrono::DateTime::parse_from_rfc3339(text.trim())
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc));
    match at {
        Some(t) if chrono::Utc::now() - t < TTL => Some(t),
        _ => {
            let _ = std::fs::remove_file(&path);
            None
        }
    }
}

/// True while a fresh marker exists.
pub fn active(state_dir: &Path) -> bool {
    since(state_dir).is_some()
}

/// Remove the marker; a missing one is fine.
pub fn clear(state_dir: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(state_dir.join(FILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!active(dir.path()));
        set(dir.path()).unwrap();
        assert!(active(dir.path()));
        clear(dir.path()).unwrap();
        assert!(!active(dir.path()));
        clear(dir.path()).unwrap();
    }

    #[test]
    fn an_expired_marker_is_removed_and_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let old = chrono::Utc::now() - chrono::Duration::minutes(16);
        std::fs::write(dir.path().join(FILE), old.to_rfc3339()).unwrap();
        assert!(!active(dir.path()));
        assert!(!dir.path().join(FILE).exists());
    }

    #[test]
    fn an_unreadable_marker_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "garbage").unwrap();
        assert!(!active(dir.path()));
        assert!(!dir.path().join(FILE).exists());
    }
}
