//! Decisions made on the phone, held for a moment so a slip of the thumb can be taken back.
//! They wait here, not on the phone: one locked right after the tap must not lose the answer.

use std::time::{Duration, Instant};

use serde::Serialize;

use super::items::Tap;

/// How long a decision can be taken back.
pub const HOLD: Duration = Duration::from_secs(5);

/// How long the phone is told of a failed decision.
const TELL: Duration = Duration::from_secs(600);

struct Held {
    id: u64,
    tap: Tap,
    due: Instant,
    /// Being carried out: too late to take back, still off the list.
    running: bool,
}

/// A decision that did not work out: the phone says why and gives the text back.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failed {
    pub id: u64,
    pub key: String,
    pub error: String,
    pub text: String,
}

#[derive(Default)]
pub struct Queue {
    last: u64,
    held: Vec<Held>,
    failed: Vec<(Instant, Failed)>,
}

impl Queue {
    /// Holds a decision; refused while another on the same item is on its way.
    pub fn hold(&mut self, tap: Tap, now: Instant) -> anyhow::Result<u64> {
        anyhow::ensure!(
            !self.has(&tap.key),
            "a decision on it is on its way already"
        );
        self.last += 1;
        self.held.push(Held {
            id: self.last,
            tap,
            due: now + HOLD,
            running: false,
        });
        Ok(self.last)
    }

    /// Takes a decision back; false once it is being carried out.
    pub fn undo(&mut self, id: u64) -> bool {
        let n = self.held.len();
        self.held.retain(|h| h.id != id || h.running);
        self.held.len() < n
    }

    /// The oldest decision whose time has come, now being carried out.
    pub fn take_due(&mut self, now: Instant) -> Option<(u64, Tap)> {
        let h = (self.held.iter_mut()).find(|h| !h.running && h.due <= now)?;
        h.running = true;
        Some((h.id, h.tap.clone()))
    }

    /// When the next held decision is to be carried out.
    pub fn next_due(&self) -> Option<Instant> {
        (self.held.iter().filter(|h| !h.running).map(|h| h.due)).min()
    }

    /// A decision carried out, or why it was not.
    pub fn done(&mut self, id: u64, error: Option<String>, now: Instant) {
        let Some(at) = self.held.iter().position(|h| h.id == id) else {
            return;
        };
        let h = self.held.remove(at);
        if let Some(error) = error {
            let failed = Failed {
                id,
                key: h.tap.key,
                error,
                text: h.tap.text,
            };
            self.failed.push((now, failed));
        }
    }

    /// Whether a decision on this item is on its way.
    pub fn has(&self, key: &str) -> bool {
        self.held.iter().any(|h| h.tap.key == key)
    }

    pub fn failed(&mut self, now: Instant) -> Vec<Failed> {
        self.failed.retain(|(at, _)| now < *at + TELL);
        self.failed.iter().map(|(_, f)| f.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::items::What;
    use super::*;

    fn tap(key: &str) -> Tap {
        Tap {
            key: key.into(),
            rev: "r".into(),
            what: What::Answer,
            options: vec![1],
            text: "words".into(),
        }
    }

    #[test]
    fn a_decision_is_held_then_carried_out_once() {
        let (mut q, t) = (Queue::default(), Instant::now());
        let id = q.hold(tap("q1"), t).unwrap();
        assert!(q.has("q1") && !q.has("q2"));
        assert!(q.hold(tap("q1"), t).is_err(), "one at a time");
        assert_eq!(q.take_due(t + HOLD / 2), None);
        assert_eq!(q.next_due(), Some(t + HOLD));
        assert_eq!(q.take_due(t + HOLD), Some((id, tap("q1"))));
        assert_eq!(q.next_due(), None);
        assert_eq!(q.take_due(t + HOLD), None, "once");
        assert!(!q.undo(id), "too late");
        assert!(q.has("q1"), "off the list until it is over");
        q.done(id, None, t);
        assert!(!q.has("q1") && q.failed(t).is_empty());
    }

    #[test]
    fn a_decision_taken_back_is_never_carried_out() {
        let (mut q, t) = (Queue::default(), Instant::now());
        let id = q.hold(tap("q1"), t).unwrap();
        assert!(q.undo(id));
        assert!(!q.undo(id));
        assert!(!q.has("q1"));
        assert_eq!(q.take_due(t + HOLD * 2), None);
        assert!(q.hold(tap("q1"), t).unwrap() > id, "ids are not reused");
    }

    #[test]
    fn a_failure_is_told_with_its_text_for_a_while() {
        let (mut q, t) = (Queue::default(), Instant::now());
        let id = q.hold(tap("q1"), t).unwrap();
        q.take_due(t + HOLD).unwrap();
        q.done(id, Some("no".into()), t);
        let f = q.failed(t);
        assert_eq!((f[0].key.as_str(), f[0].error.as_str()), ("q1", "no"));
        assert_eq!(f[0].text, "words");
        assert!(q.failed(t + TELL).is_empty());
    }
}
