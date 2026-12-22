//! Drafts and stashes outlive the board (2026-12-20): a box's text kept with Esc, stashed with
//! Ctrl+S, or still open in the box is written to `<state>/drafts.json` as it changes, and a
//! restarted board (a reload, a Herdr restart) reads it back. A reload closes the board's pane,
//! so nothing after the loop runs: the file is written as the drafts change, not on quit.
//!
//! The text is kept as sent: a long paste's token comes back as its text.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::app::DraftKey;

/// The file under the state dir the drafts are kept in.
pub const FILE: &str = "drafts.json";

/// One kept text: whom it is for, whether it is a stash, and the text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Kept {
    pub key: DraftKey,
    #[serde(default)]
    pub stash: bool,
    pub multiline: bool,
    pub text: String,
}

/// Every kept text, sorted, so two snapshots of the same drafts compare equal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drafts {
    pub kept: Vec<Kept>,
}

impl Drafts {
    pub fn load(state_dir: &Path) -> Self {
        std::fs::read_to_string(state_dir.join(FILE))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, state_dir: &Path) {
        if let Ok(s) = serde_json::to_string(self) {
            let _ = std::fs::write(state_dir.join(FILE), s);
        }
    }

    /// Writes the drafts when they differ from the last written ones.
    pub fn save_changed(&self, state_dir: &Path, saved: &mut Drafts) -> bool {
        if self == saved {
            return false;
        }
        self.save(state_dir);
        saved.clone_from(self);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::{App, Input, Toggles};
    use crate::tui::editor::Editor;

    #[test]
    fn drafts_stashes_and_the_open_box_outlive_the_board() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(Toggles::default());
        // A message parked with Esc, a chef text stashed with Ctrl+S, an answer still open.
        app.open(Input::Message {
            agent: 8,
            text: Editor::with_text(true, "half a\nthought"),
        });
        app.park();
        app.open(Input::Chef(Editor::with_text(true, "later")));
        app.stash_flip();
        app.park();
        app.open(Input::Answer {
            qid: 3,
            text: Editor::with_text(false, "typing"),
        });
        let mut saved = Drafts::load(dir.path());
        assert!(app.drafts_snapshot().save_changed(dir.path(), &mut saved));
        assert!(
            !app.drafts_snapshot().save_changed(dir.path(), &mut saved),
            "nothing changed, nothing written"
        );

        // A new board reads them back: the open box's text as its draft.
        let mut back = App::new(Toggles::default());
        back.restore_drafts(Drafts::load(dir.path()));
        assert_eq!(
            back.draft(&DraftKey::Message(8))
                .map(Editor::text)
                .as_deref(),
            Some("half a\nthought")
        );
        assert_eq!(
            back.stash(&DraftKey::Chef).map(Editor::text).as_deref(),
            Some("later")
        );
        assert_eq!(
            back.draft(&DraftKey::Answer(3))
                .map(Editor::text)
                .as_deref(),
            Some("typing")
        );
        assert_eq!(back.drafts_snapshot(), app.drafts_snapshot());

        // Sent: the draft is gone from the file too.
        back.open(Input::Message {
            agent: 8,
            text: Editor::new(true),
        });
        back.open(Input::None);
        let mut saved2 = Drafts::load(dir.path());
        assert!(back.drafts_snapshot().save_changed(dir.path(), &mut saved2));
        assert!(
            Drafts::load(dir.path())
                .kept
                .iter()
                .all(|k| k.key != DraftKey::Message(8))
        );
    }

    #[test]
    fn a_broken_file_reads_as_no_drafts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "{not json").unwrap();
        assert_eq!(Drafts::load(dir.path()), Drafts::default());
    }
}
