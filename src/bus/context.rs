//! Warns a cook once its context passes 200k and 250k tokens, so it hands the rest over while it
//! still can: `kitchen spawn --to` and the retro gate only speak up at the end.

use super::log;
use crate::ledger::{Agent, Ledger, Role};

/// Context sizes (k tokens) a cook is warned at, once each.
const WARN_AT_K: [u32; 2] = [200, 250];

/// What a context of `ctx_k` means for a cook last warned at `warned`: the threshold to warn of
/// now, if any, and what to remember.
fn step(ctx_k: u32, warned: u32) -> (Option<u32>, u32) {
    let level = WARN_AT_K
        .into_iter()
        .rev()
        .find(|t| ctx_k >= *t)
        .unwrap_or(0);
    if level > warned {
        return (Some(level), level);
    }
    // Compacted (or a new session): count anew. A small dip below the threshold is neither, and
    // 0 is a turn that reported no usage.
    if ctx_k > 0 && ctx_k * 4 < warned * 3 {
        return (None, level);
    }
    (None, warned)
}

fn text(ctx_k: u32, at: u32, last: bool) -> String {
    let next = if last {
        "This is the last warning."
    } else {
        "Kitchen warns once more at 250k."
    };
    format!(
        "Your context is at {ctx_k}k tokens (over {at}k). Take on nothing new: 1) finish the step you \
         are on; 2) write down the state where the next cook finds it (the task's notes or the \
         repo's docs, `kitchen steps`, a commit): what is done, what is left, traps, branch and \
         worktree; 3) hand the rest over: `kitchen message sous --text \"<what is left and where \
         the notes are>\"`, so your sous hires a fresh cook for it. If what is left is only a small step, \
         finish it and run `kitchen done`. {next}"
    )
}

/// Queue the warnings due; `deliver_queued` sends them (a cook in a dialog gets its own later).
/// `agents`: as read before this tick's samples.
pub(super) fn warn(ledger: &Ledger, agents: &[Agent]) -> anyhow::Result<()> {
    for a in agents.iter().filter(|a| a.role == Role::Cook) {
        let Some(k) = ledger
            .agent(a.id)?
            .and_then(|a| a.ctx_k)
            .and_then(|k| u32::try_from(k).ok())
        else {
            continue;
        };
        if ledger.task_of(a.id)?.is_none_or(|t| t.ended_at.is_some()) {
            continue;
        }
        let warned = ledger.ctx_warned(a.id)?;
        let (due, now) = step(k, warned);
        if now != warned {
            ledger.immediate(|l| {
                l.set_ctx_warned(a.id, now)?;
                if let Some(at) = due {
                    let last = at == WARN_AT_K[WARN_AT_K.len() - 1];
                    l.queue_prompt(a.id, "kitchen", &text(k, at, last))?;
                }
                Ok(())
            })?;
        }
        if let Some(at) = due {
            log(format!("context of cook {}: {k}k, over {at}k", a.name));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;

    fn cook(k: &Kit) -> i64 {
        let c = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "one", c).unwrap();
        c
    }

    /// The warnings queued once the cook's context is `ctx_k`.
    fn at(k: &Kit, cook: i64, ctx_k: u32) -> Vec<String> {
        k.ledger.set_usage(cook, 1, ctx_k, ctx_k).unwrap();
        let before = k.ledger.queued_prompts(None).unwrap().len();
        warn(&k.ledger, &k.ledger.pane_agents().unwrap()).unwrap();
        let q = k.ledger.queued_prompts(None).unwrap();
        q.into_iter().skip(before).map(|q| q.text).collect()
    }

    #[test]
    fn each_threshold_warns_once() {
        let k = Kit::new();
        let c = cook(&k);
        assert!(at(&k, c, 199).is_empty());
        let w = at(&k, c, 203);
        assert_eq!(w.len(), 1);
        assert!(
            w[0].contains("203k") && w[0].contains("kitchen message sous"),
            "{w:?}"
        );
        assert!(at(&k, c, 230).is_empty());
        assert!(
            at(&k, c, 198).is_empty() && at(&k, c, 201).is_empty(),
            "a dip"
        );
        assert_eq!(at(&k, c, 251).len(), 1);
        assert!(
            at(&k, c, 0).is_empty() && at(&k, c, 300).is_empty(),
            "a turn with no usage"
        );
    }

    #[test]
    fn a_jump_past_both_warns_once() {
        let k = Kit::new();
        let c = cook(&k);
        assert_eq!(at(&k, c, 260).len(), 1);
        assert!(at(&k, c, 270).is_empty());
    }

    #[test]
    fn after_a_compact_the_thresholds_count_anew() {
        let k = Kit::new();
        let c = cook(&k);
        at(&k, c, 260);
        assert!(at(&k, c, 50).is_empty());
        assert_eq!(at(&k, c, 200).len(), 1);
        assert_eq!(at(&k, c, 250).len(), 1);
    }

    #[test]
    fn a_task_begun_over_a_threshold_is_warned() {
        let k = Kit::new();
        let c = cook(&k);
        at(&k, c, 210);
        k.ledger.finish_task(c, "done", None, None, "—").unwrap();
        assert!(at(&k, c, 255).is_empty(), "no task to hand over");
        k.ledger.start_next_task(c, "T-2", "two").unwrap();
        assert_eq!(at(&k, c, 255).len(), 1);
    }

    #[test]
    fn only_cooks_are_warned() {
        let k = Kit::new();
        let s = k.agent(Role::Sous, "ps");
        assert!(at(&k, s, 300).is_empty());
    }
}
