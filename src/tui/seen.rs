//! What the author has seen of each agent's finished turns (canvas `Legend`, `Main`,
//! 2026-12-15).
//!
//! Herdr's sidebar keeps its blue "done" badge per client, out of the socket API's reach: the
//! API's `agent_status` may read `idle` while the sidebar still shows `done`. So the board
//! keeps its own record: per pane, the newest `completion_seq` (Herdr's counter of finished
//! turns) the author has seen. A newer one is unread. It is seen once its pane is the one
//! focused in Herdr, or once the board shows the agent's thread (the board then tells Herdr,
//! so its sidebar takes it as seen too).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The file under the state dir the record is kept in, so a restarted board does not lose it.
pub const FILE: &str = "seen.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    /// Pane id → the newest completion the author has seen there.
    panes: BTreeMap<String, u64>,
}

impl Seen {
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

    /// Takes a snapshot's agents (`pane id`, `completion_seq`) and the pane focused in Herdr.
    /// A pane met for the first time counts what it finished so far as seen (a new board does
    /// not light every agent); the focused pane is seen; panes gone are dropped. Returns
    /// whether the record changed.
    pub fn observe(&mut self, agents: &[(String, Option<u64>)], focused: Option<&str>) -> bool {
        let before = self.panes.clone();
        self.panes.retain(|p, _| agents.iter().any(|(a, _)| a == p));
        for (pane, seq) in agents {
            let seq = seq.unwrap_or(0);
            let seen = self.panes.entry(pane.clone()).or_insert(seq);
            if focused == Some(pane.as_str()) && *seen < seq {
                *seen = seq;
            }
        }
        self.panes != before
    }

    /// The unread completion of every pane that has one.
    pub fn unread(&self, agents: &[(String, Option<u64>)]) -> HashMap<String, u64> {
        agents
            .iter()
            .filter_map(|(pane, seq)| {
                let seq = (*seq)?;
                (self.panes.get(pane).is_some_and(|s| *s < seq)).then(|| (pane.clone(), seq))
            })
            .collect()
    }

    /// Marks `seq` on `pane` as seen. Returns whether it was unread.
    pub fn mark(&mut self, pane: &str, seq: u64) -> bool {
        let seen = self.panes.entry(pane.to_string()).or_insert(0);
        if *seen >= seq {
            return false;
        }
        *seen = seq;
        true
    }
}

/// A snapshot's agents as `observe` and `unread` take them.
pub fn agents_of(s: &crate::herdr::Snapshot) -> Vec<(String, Option<u64>)> {
    s.agents
        .iter()
        .map(|a| (a.pane_id.clone(), a.completion_seq))
        .collect()
}

/// Without `pane.mark_seen`: how long the agent's pane keeps Herdr's focus before it goes back
/// to the board, so Herdr's sidebar counts its finish as viewed.
pub const FLICK: std::time::Duration = std::time::Duration::from_millis(150);

/// The board shows `pane`'s thread, whose newest finish is `seq`. Seen only while the author
/// looks at the board: `board` (the board's own pane, if it runs in Herdr) is the pane
/// focused in Herdr. Then Herdr is told (`pane.mark_seen`), so its sidebar takes it as seen
/// too. The official Herdr has no such request: there the focus goes to `pane` for a moment
/// and back to the board. Returns whether it was marked.
pub fn see_on_board(
    api: &dyn crate::herdr::HerdrApi,
    seen: &mut Seen,
    pane: &str,
    seq: u64,
    board: Option<&str>,
    focused: Option<&str>,
    flick: std::time::Duration,
) -> bool {
    if board.is_some_and(|b| focused != Some(b)) || !seen.mark(pane, seq) {
        return false;
    }
    if let Some(b) = board
        && api.mark_seen(pane, seq).is_err()
        && api.focus_pane(pane).is_ok()
    {
        std::thread::sleep(flick);
        let _ = api.focus_pane(b);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::herdr::fake::FakeHerdr;

    #[test]
    fn seen_on_the_board_is_told_to_herdr_and_the_focus_stays() {
        let api = FakeHerdr::new();
        let mut s = Seen::default();
        s.observe(&agents(&[("p1", Some(10))]), None);
        let z = std::time::Duration::ZERO;
        let mut see = || see_on_board(&api, &mut s, "p1", 12, Some("b"), Some("b"), z);
        assert!(see());
        assert!(!see(), "once");
        assert_eq!(api.calls(), ["mark_seen p1 12"]);
    }

    #[test]
    fn without_mark_seen_herdr_focus_flicks_to_the_pane_and_back() {
        let api = FakeHerdr::new();
        api.fail.borrow_mut().insert("mark_seen");
        let mut s = Seen::default();
        s.observe(&agents(&[("p1", Some(10))]), None);
        let z = std::time::Duration::ZERO;
        assert!(see_on_board(
            &api,
            &mut s,
            "p1",
            12,
            Some("b"),
            Some("b"),
            z
        ));
        assert_eq!(
            api.calls(),
            ["mark_seen p1 12", "focus_pane p1", "focus_pane b"]
        );
        assert!(
            !see_on_board(&api, &mut s, "p1", 12, Some("b"), Some("b"), z),
            "once"
        );
        assert_eq!(api.count("focus_pane"), 2);
    }

    #[test]
    fn nothing_is_seen_while_the_author_is_away_from_the_board() {
        let api = FakeHerdr::new();
        let mut s = Seen::default();
        s.observe(&agents(&[("p1", Some(10))]), None);
        let z = std::time::Duration::ZERO;
        assert!(!see_on_board(
            &api,
            &mut s,
            "p1",
            12,
            Some("b"),
            Some("other"),
            z
        ));
        assert_eq!(s.unread(&agents(&[("p1", Some(12))])).len(), 1);
        assert!(api.calls().is_empty(), "never pull the author's screen");
        // A board outside Herdr: seen, no focus to move.
        assert!(see_on_board(&api, &mut s, "p1", 12, None, None, z));
        assert!(api.calls().is_empty());
    }

    fn agents(v: &[(&str, Option<u64>)]) -> Vec<(String, Option<u64>)> {
        v.iter().map(|(p, s)| (p.to_string(), *s)).collect()
    }

    #[test]
    fn a_pane_met_first_is_seen_a_later_finish_is_unread() {
        let mut s = Seen::default();
        assert!(s.observe(&agents(&[("p1", Some(10)), ("p2", None)]), None));
        assert!(
            s.unread(&agents(&[("p1", Some(10)), ("p2", None)]))
                .is_empty(),
            "a new board lights nothing"
        );
        let now = agents(&[("p1", Some(12)), ("p2", Some(11))]);
        assert!(!s.observe(&now, None));
        assert_eq!(
            s.unread(&now),
            [("p1".to_string(), 12), ("p2".to_string(), 11)].into()
        );
    }

    #[test]
    fn the_pane_focused_in_herdr_is_seen() {
        let mut s = Seen::default();
        s.observe(&agents(&[("p1", Some(10))]), None);
        let now = agents(&[("p1", Some(12))]);
        assert!(s.observe(&now, Some("p1")));
        assert!(s.unread(&now).is_empty());
    }

    #[test]
    fn marking_sees_it_once() {
        let mut s = Seen::default();
        s.observe(&agents(&[("p1", Some(10))]), None);
        assert!(s.mark("p1", 12));
        assert!(!s.mark("p1", 12), "already seen: no second flick");
        assert!(s.unread(&agents(&[("p1", Some(12))])).is_empty());
        assert_eq!(
            s.unread(&agents(&[("p1", Some(13))])),
            [("p1".to_string(), 13)].into()
        );
    }

    #[test]
    fn panes_gone_are_dropped_and_the_record_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Seen::default();
        s.observe(&agents(&[("p1", Some(10)), ("p2", Some(5))]), None);
        assert!(s.observe(&agents(&[("p1", Some(10))]), None));
        s.save(dir.path());
        let back = Seen::load(dir.path());
        assert_eq!(back, s);
        assert_eq!(
            back.unread(&agents(&[("p1", Some(11))])),
            [("p1".to_string(), 11)].into(),
            "a finish while the board was down"
        );
    }
}
