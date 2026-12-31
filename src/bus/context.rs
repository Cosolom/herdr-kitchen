//! Warns a cook once its context passes each of `ctx_warn_k` (300k and 350k tokens), so it hands
//! the rest over while it still can: `kitchen spawn --to` and the retro gate only speak up at the
//! end.

use super::log;
use crate::config::Config;
use crate::ledger::{Agent, Ledger, Role};

/// What a context of `ctx_k` means for a cook to be warned at `at_k` and last warned at `warned`:
/// the threshold to warn of now, if any, and what to remember.
fn step(at_k: &[u32], ctx_k: u32, warned: u32) -> (Option<u32>, u32) {
    let level = at_k
        .iter()
        .rev()
        .copied()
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

fn text(ctx_k: u32, at: u32, next: Option<u32>) -> String {
    let next = next.map_or("This is the last warning.".to_string(), |k| {
        format!("Kitchen warns again at {k}k.")
    });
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
pub(super) fn warn(ledger: &Ledger, cfg: &Config, agents: &[Agent]) -> anyhow::Result<()> {
    for a in agents.iter().filter(|a| a.role == Role::Cook) {
        let at_k = cfg.ctx_warn_k(a.tenant.as_deref().unwrap_or_default());
        if at_k.is_empty() {
            continue;
        }
        let Some(k) = a.ctx_k.and_then(|k| u32::try_from(k).ok()) else {
            continue;
        };
        if ledger.task_of(a.id)?.is_none_or(|t| t.ended_at.is_some()) {
            continue;
        }
        let warned = ledger.ctx_warned(a.id)?;
        let (due, now) = step(at_k, k, warned);
        if now != warned {
            ledger.immediate(|l| {
                l.set_ctx_warned(a.id, now)?;
                if let Some(at) = due {
                    let next = at_k.iter().copied().find(|t| *t > at);
                    l.queue_prompt(a.id, "kitchen", &text(k, at, next))?;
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
        warn(&k.ledger, &k.cfg, &k.ledger.pane_agents().unwrap()).unwrap();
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
    fn the_thresholds_are_the_configs() {
        let mut k = Kit::new();
        k.cfg.defaults.ctx_warn_k = vec![300, 350];
        let c = cook(&k);
        assert!(at(&k, c, 299).is_empty());
        let w = at(&k, c, 301);
        assert!(
            w[0].contains("over 300k") && w[0].contains("again at 350k"),
            "{w:?}"
        );
        assert!(at(&k, c, 351)[0].contains("last warning"));
        k.cfg.tenants[0].ctx_warn_k = Some(vec![]);
        assert!(at(&k, c, 50).is_empty() && at(&k, c, 400).is_empty(), "off");
    }

    #[test]
    fn only_cooks_are_warned() {
        let k = Kit::new();
        let s = k.agent(Role::Sous, "ps");
        assert!(at(&k, s, 300).is_empty());
    }
}
