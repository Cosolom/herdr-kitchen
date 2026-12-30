//! Reminds a sous of orders nothing was heard of for too long (spec 2026-12-30-kitchen-orders,
//! "No news"): once per silent stretch.

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Utc};

use super::log;
use crate::config::Config;
use crate::ledger::{Ledger, Order};

pub(super) fn run(ledger: &Ledger, cfg: &Config, now: DateTime<Utc>) -> anyhow::Result<()> {
    let mut by_tenant: BTreeMap<String, Vec<Order>> = BTreeMap::new();
    for o in ledger.open_orders(None)? {
        let due = o.reminded_at.is_none()
            && cfg.tenant(&o.tenant).is_ok()
            && o.silent(cfg.order_remind(&o.tenant), now).is_some();
        if due {
            by_tenant.entry(o.tenant.clone()).or_default().push(o);
        }
    }
    if by_tenant.is_empty() {
        return Ok(());
    }
    let asking = asking_tasks(ledger)?;
    for (tenant, mut orders) in by_tenant {
        // A cook's question on the pass: the human's turn, not the sous's.
        orders.retain(|o| {
            !o.tasks()
                .any(|t| asking.contains(&(tenant.clone(), t.to_string())))
        });
        let Some(sous) = ledger.sous_of(&tenant)?.filter(|_| !orders.is_empty()) else {
            continue;
        };
        let lines = orders
            .iter()
            .map(|o| Ok(format!("- {}", crate::commands::order::line(o)?)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let text = format!(
            "No news on these orders of the human for hours:\n{}\nFor each: look where it stands and \
             say so (`kitchen order set N --now ...`, `--state` if that changed), or answer it \
             (`kitchen order ready N`). In full: `kitchen order list`. Kitchen says this once.",
            lines.join("\n")
        );
        // Queued, not sent: `deliver_queued` waits for a pane with its agent and no dialog.
        ledger.immediate(|l| {
            for o in &orders {
                l.mark_order_reminded(o.id, &o.changed_at)?;
            }
            l.queue_prompt(sous.id, "kitchen", &text)?;
            Ok(())
        })?;
        log(format!(
            "orders: reminded sous {tenant} of {}",
            orders.len()
        ));
    }
    Ok(())
}

/// (tenant, task) of every cook whose question waits for the human, by kitchen's id and by the
/// tracker number.
fn asking_tasks(ledger: &Ledger) -> anyhow::Result<HashSet<(String, String)>> {
    let mut out = HashSet::new();
    for q in ledger.human_queue()? {
        let Some(t) = ledger.task_of(q.agent_id)? else {
            continue;
        };
        out.extend(t.r#ref.map(|r| (t.tenant.clone(), r)));
        out.insert((t.tenant, t.task_id));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::herdr::{AgentStatus, HerdrApi};
    use crate::ledger::{NewOrder, NewQuestion, OrderChange, OrderState, QKind, Role};

    fn order(k: &Kit) -> i64 {
        k.ledger
            .add_order(&NewOrder {
                tenant: "t",
                title: "Headline variants",
                said: "x",
                task_id: None,
                parts: &[],
            })
            .unwrap()
    }

    /// Runs with every order silent for `hours`; how many prompts went out in all.
    fn after(k: &Kit, hours: i64) -> usize {
        k.ledger.age_orders(hours);
        run(&k.ledger, &k.cfg, Utc::now()).unwrap();
        crate::bus::deliver_queued(&k.api, &k.ledger, &k.api.snapshot().unwrap()).unwrap();
        k.api
            .calls()
            .iter()
            .filter(|c| c.contains("No news on these orders"))
            .count()
    }

    #[test]
    fn a_silent_order_reminds_its_sous_once_a_stretch() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = order(&k);
        assert_eq!(after(&k, 3), 0);
        assert_eq!(after(&k, 5), 1);
        assert_eq!(after(&k, 9), 1, "once");
        let c = OrderChange {
            now: Some("half way"),
            ..Default::default()
        };
        k.ledger.change_order(id, &c, "half way").unwrap();
        assert_eq!(after(&k, 5), 2, "a new stretch");
    }

    #[test]
    fn whom_an_order_waits_on_decides_when() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = order(&k);
        let set = |state| {
            let c = OrderChange {
                state: Some(state),
                waits_on: Some("Sam"),
                ..Default::default()
            };
            k.ledger.change_order(id, &c, "x").unwrap();
        };
        set(OrderState::Asks);
        assert_eq!(after(&k, 100), 0, "the human's turn");
        set(OrderState::Waiting);
        assert_eq!(after(&k, 20), 0);
        assert_eq!(after(&k, 25), 1);
    }

    #[test]
    fn a_sous_in_a_dialog_or_absent_is_asked_later() {
        let k = Kit::new();
        order(&k);
        assert_eq!(after(&k, 5), 0, "no sous");
        k.agent(Role::Sous, "ps");
        k.api.set_status("ps", AgentStatus::Blocked);
        assert_eq!(after(&k, 5), 0);
        k.api.set_status("ps", AgentStatus::Idle);
        assert_eq!(after(&k, 5), 1);
    }

    #[test]
    fn a_cooks_question_on_the_pass_holds_the_reminder() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = order(&k);
        let cook = k.agent(Role::Cook, "pc");
        k.ledger.create_task("t", "T-1", "x", cook).unwrap();
        let c = OrderChange {
            task_id: Some("T-1"),
            ..Default::default()
        };
        k.ledger.change_order(id, &c, "x").unwrap();
        k.ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id: cook,
                kind: QKind::Dialog,
                text: "Pick".into(),
                options: vec!["red".into()],
                type_option: None,
                raw: None,
            })
            .unwrap();
        assert_eq!(after(&k, 9), 0, "the human's turn");
        k.ledger.close_open_questions(cook, "gone").unwrap();
        assert_eq!(after(&k, 9), 1);
    }

    #[test]
    fn a_tenants_own_time_holds_and_a_conversion_is_not_forgotten() {
        let mut k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let id = order(&k);
        k.cfg.tenants[0].order_remind = Some("8h".into());
        assert_eq!(after(&k, 5), 0);
        assert_eq!(after(&k, 9), 1);
        k.ledger
            .convert_order(id, (sous, "make it a task"))
            .unwrap();
        assert_eq!(after(&k, 9), 2);
    }
}
