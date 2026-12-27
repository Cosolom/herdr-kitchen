//! Closes cooks whose accepted work nobody came back to, and reminds a sous of finished ones it
//! has not accepted (spec 2026-12-26-kitchen-close-accepted).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};

use super::log;
use crate::commands::handoff::ready;
use crate::config::Config;
use crate::herdr::{AgentStatus, HerdrApi};
use crate::ledger::{Ledger, Rested};
use crate::tui::app::DraftKey;
use crate::tui::drafts::Drafts;

/// A cook not accepted this long after its sous was told of it is brought up again, once.
const REMIND_AFTER: Duration = Duration::from_secs(4 * 3600);

/// True once `wait` has passed since the ledger time `since`; an unreadable time never passes.
fn passed(since: &str, wait: Duration, now: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(since).is_ok_and(|t| {
        now.signed_duration_since(t)
            .to_std()
            .is_ok_and(|gone| gone >= wait)
    })
}

pub(super) fn run(
    api: &dyn HerdrApi,
    ledger: &Ledger,
    cfg: &Config,
    state_dir: &Path,
    now: DateTime<Utc>,
) -> anyhow::Result<()> {
    let mut close = ledger.closable()?;
    close.retain(|c| {
        cfg.tenant(&c.tenant).is_ok()
            && cfg
                .close_accepted(&c.tenant)
                .is_some_and(|wait| passed(&c.since, wait, now))
    });
    let mut late = ledger.unaccepted()?;
    late.retain(|c| passed(&c.since, REMIND_AFTER, now));
    if close.is_empty() && late.is_empty() {
        return Ok(());
    }
    let snap = api.snapshot()?;
    let rests = |c: &Rested| snap.pane(&c.pane_id).is_some_and(|p| ready(p.agent_status));

    let drafts = Drafts::load(state_dir);
    for c in close {
        let looked_at = snap.focused_pane_id.as_deref() == Some(c.pane_id.as_str());
        let written_to = drafts
            .kept
            .iter()
            .any(|k| k.key == DraftKey::Message(c.agent_id));
        if !rests(&c) || looked_at || written_to {
            continue;
        }
        let Some(cook) = ledger.agent(c.agent_id)? else {
            continue;
        };
        match crate::commands::agent::retire(api, ledger, &cook, "accepted") {
            Ok(true) => {
                ledger.log_event(
                    "cook_closed",
                    &serde_json::json!({"agent": c.agent_id, "tenant": c.tenant, "task": c.task_id}),
                )?;
                log(format!(
                    "closed cook {} of {}: {} was accepted",
                    c.name, c.tenant, c.task_id
                ));
            }
            Ok(false) => {} // its tab holds other panes
            Err(e) => log(format!("closing cook {}: {e:#}", c.name)),
        }
    }

    let mut by_tenant: BTreeMap<String, Vec<Rested>> = BTreeMap::new();
    for c in late.into_iter().filter(rests) {
        by_tenant.entry(c.tenant.clone()).or_default().push(c);
    }
    for (tenant, cooks) in by_tenant {
        let Some(sous) = ledger.sous_of(&tenant)? else {
            continue;
        };
        // Herdr refuses a prompt to a pane in a dialog: a later tick says it.
        if snap
            .pane(&sous.pane_id)
            .is_none_or(|p| p.agent_status == AgentStatus::Blocked)
        {
            continue;
        }
        let lines: Vec<String> = cooks
            .iter()
            .map(|c| format!("- {}: {}, pane {}", c.name, c.task_id, c.pane_id))
            .collect();
        let text = format!(
            "Cooks finished over 4 hours ago in {tenant} and are not accepted:\n{}\nFor each: accept it \
             (`kitchen accept --task <ID>`), hand what is missing back to it (`kitchen spawn --to \
             <cook>`), or, if it waits on the human, ask that {}. Kitchen says this once.",
            lines.join("\n"),
            crate::agent::ask_with(&sous.kind)
        );
        match api.agent_prompt(&sous.pane_id, &text) {
            Ok(()) => {
                ledger.mark_accept_reminded(&cooks.iter().map(|c| c.row).collect::<Vec<_>>())?;
                crate::commands::log_prompt(ledger, sous.id, "kitchen", &text)?;
                log(format!(
                    "not accepted: reminded sous {tenant} of {} task(s)",
                    cooks.len()
                ));
            }
            Err(e) => log(format!("not accepted: sous {tenant}: {e:#}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::{NewQuestion, QKind, Role};

    /// A sous `ps` and an idle cook `p1` whose task T-1 is done.
    fn done() -> (Kit, i64) {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let c = k.agent(Role::Cook, "p1");
        k.api.set_status("ps", AgentStatus::Idle);
        k.api.set_status("p1", AgentStatus::Idle);
        k.ledger.create_task("t", "T-1", "one", c).unwrap();
        k.ledger.finish_task(c, "done", None, None, "—").unwrap();
        (k, c)
    }

    fn accepted() -> (Kit, i64) {
        let (k, c) = done();
        k.ledger.accept_task("t", "T-1").unwrap();
        (k, c)
    }

    fn after(k: &Kit, hours: i64) {
        let now = Utc::now() + chrono::Duration::hours(hours);
        run(&k.api, &k.ledger, &k.cfg, k.dir.path(), now).unwrap();
    }

    fn open(k: &Kit, c: i64) -> bool {
        k.ledger.agent(c).unwrap().unwrap().closed_at.is_none()
    }

    #[test]
    fn an_accepted_cook_closes_after_its_time() {
        let (k, c) = accepted();
        after(&k, 3);
        assert!(open(&k, c), "a follow-up may still come");
        after(&k, 5);
        assert!(!open(&k, c));
        assert_eq!(k.api.count("close_tab tab-p1"), 1, "{:#?}", k.api.calls());
        assert_eq!(k.ledger.events_of_kind("cook_closed").unwrap().len(), 1);
        assert_eq!(k.ledger.task_of(c).unwrap().unwrap().status, "done");
    }

    #[test]
    fn off_and_a_tenants_own_time_hold() {
        let (mut k, c) = accepted();
        k.cfg.defaults.close_accepted = "off".into();
        after(&k, 500);
        assert!(open(&k, c));
        k.cfg.tenants[0].close_accepted = Some("1h".into());
        after(&k, 2);
        assert!(!open(&k, c));
    }

    #[test]
    fn a_tenant_gone_from_the_config_is_left_alone() {
        let (mut k, c) = accepted();
        k.cfg.tenants.clear();
        after(&k, 5);
        assert!(open(&k, c));
    }

    #[test]
    fn a_cook_never_accepted_stays() {
        let (k, c) = done();
        after(&k, 500);
        assert!(open(&k, c));
    }

    #[test]
    fn a_kept_cook_stays_until_accepted_again() {
        let (k, c) = accepted();
        k.ledger.keep_cook("t", "T-1", "review pending").unwrap();
        assert_eq!(k.ledger.kept(c).unwrap().as_deref(), Some("review pending"));
        after(&k, 500);
        assert!(open(&k, c));
        k.ledger.accept_task("t", "T-1").unwrap();
        assert_eq!(k.ledger.kept(c).unwrap(), None);
        after(&k, 5);
        assert!(!open(&k, c));
    }

    #[test]
    fn a_pane_at_work_or_looked_at_stays() {
        let (k, c) = accepted();
        for s in [
            AgentStatus::Working,
            AgentStatus::Blocked,
            AgentStatus::Unknown,
        ] {
            k.api.set_status("p1", s);
            after(&k, 5);
            assert!(open(&k, c), "{s:?}");
        }
        k.api.set_status("p1", AgentStatus::Idle);
        k.api.snapshot.borrow_mut().focused_pane_id = Some("p1".into());
        after(&k, 5);
        assert!(open(&k, c), "the human looks at it");
        k.api.snapshot.borrow_mut().focused_pane_id = Some("ps".into());
        after(&k, 5);
        assert!(!open(&k, c));
    }

    #[test]
    fn whatever_waits_on_the_cook_holds_it() {
        // A question.
        let (k, c) = accepted();
        let q = k
            .ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id: c,
                kind: QKind::Dialog,
                text: "ok?".into(),
                options: vec!["yes".into()],
                type_option: None,
                raw: None,
            })
            .unwrap();
        after(&k, 5);
        assert!(open(&k, c), "a question");
        k.ledger.close_question(q, "unblocked").unwrap();
        // A message on its way.
        let m = k.ledger.queue_prompt(c, "human", "one more").unwrap();
        after(&k, 5);
        assert!(open(&k, c), "a queued message");
        k.ledger.mark_prompt_delivered(m).unwrap();
        // A draft on the board.
        let draft = |s: &str| std::fs::write(k.dir.path().join(crate::tui::drafts::FILE), s);
        draft(&format!(
            r#"{{"kept":[{{"key":{{"Message":{c}}},"multiline":true,"text":"half"}}]}}"#
        ))
        .unwrap();
        after(&k, 5);
        assert!(open(&k, c), "a draft");
        draft(r#"{"kept":[]}"#).unwrap();
        // Its next task.
        k.ledger
            .add_handoff("t", c, "T-2", "two", "b.md", "sous t")
            .unwrap();
        after(&k, 5);
        assert!(open(&k, c), "a queued task");
    }

    #[test]
    fn an_unread_notice_holds_its_sender() {
        let (k, c) = accepted();
        let n = k
            .ledger
            .add_notice(&crate::ledger::NewNotice {
                tenant: "t".into(),
                agent_id: c,
                task_id: "T-1".into(),
                title: "look".into(),
                body: "b".into(),
                options: vec![],
                links: vec![],
                remind_after: Duration::from_secs(60),
            })
            .unwrap();
        after(&k, 5);
        assert!(open(&k, c));
        k.ledger.settle_notice(n, None, None).unwrap();
        after(&k, 5);
        assert!(!open(&k, c));
    }

    #[test]
    fn a_shared_tab_stays() {
        let (k, c) = accepted();
        k.api.add_pane("p2", "w1", AgentStatus::Idle);
        for p in &mut k.api.snapshot.borrow_mut().panes {
            if p.pane_id == "p2" {
                p.tab_id = "tab-p1".into();
            }
        }
        after(&k, 5);
        assert!(open(&k, c));
        assert_eq!(k.api.count("close_tab"), 0);
    }

    #[test]
    fn a_sous_is_reminded_once_of_a_cook_it_has_not_accepted() {
        let (k, c) = done();
        let told = || {
            k.api
                .count("agent_prompt ps Cooks finished over 4 hours ago")
        };
        after(&k, 5);
        assert_eq!(told(), 0, "it has not heard of the cook at all yet");
        let rows: Vec<i64> = k
            .ledger
            .finished_unreported()
            .unwrap()
            .iter()
            .map(|f| f.row)
            .collect();
        k.ledger.mark_reported(&rows).unwrap();
        after(&k, 3);
        assert_eq!(told(), 0, "early");
        k.api.set_status("ps", AgentStatus::Blocked);
        after(&k, 5);
        assert_eq!(told(), 0, "in a dialog");
        k.api.set_status("ps", AgentStatus::Idle);
        after(&k, 5);
        after(&k, 9);
        assert_eq!(told(), 1, "{:#?}", k.api.calls());
        assert!(open(&k, c));
        // Handed in again: a new wait, a new reminder.
        k.ledger.refinish_task(c, "done", None, None, "—").unwrap();
        k.ledger.mark_reported(&rows).unwrap();
        after(&k, 5);
        assert_eq!(told(), 2);
    }

    #[test]
    fn the_reminder_waits_from_when_the_sous_was_last_told() {
        let (k, c) = done();
        let told = || {
            k.api
                .count("agent_prompt ps Cooks finished over 4 hours ago")
        };
        let row = k.ledger.finished_unreported().unwrap()[0].row;
        let hours_ago = |h: i64| (Utc::now() - chrono::Duration::hours(h)).to_rfc3339();
        k.ledger.set_task_times(row, &hours_ago(9), &hours_ago(1));
        after(&k, 0);
        assert_eq!(told(), 0, "done long ago, told an hour ago");
        after(&k, 4);
        assert_eq!(told(), 1);
        // Accepted, then at work again: told anew, so a new reminder may come.
        k.ledger.accept_task("t", "T-1").unwrap();
        assert!(k.ledger.lift_acceptance(c).unwrap());
        k.ledger.mark_reported(&[row]).unwrap();
        after(&k, 3);
        assert_eq!(told(), 1, "early");
        after(&k, 5);
        assert_eq!(told(), 2);
    }

    #[test]
    fn looking_for_cooks_to_close_reads_no_history_table_whole() {
        let (mut k, _) = accepted();
        let scans = k.ledger.full_scans(|l| {
            l.closable().unwrap();
            l.unaccepted().unwrap();
        });
        assert!(scans.is_empty(), "{scans:#?}");
    }
}
