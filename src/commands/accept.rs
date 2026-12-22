//! `kitchen accept`: the sous accepts a cook's finished task. A cook's `kitchen done` is its
//! own word; the board shows the task done (✓) only once the sous checked the result, updated
//! the tracker and found nothing left open. Work on the cook's pane afterwards lifts the
//! acceptance (the bus), and the cook hands the task in again with another `kitchen done`.

use super::{Ctx, exit};
use crate::ledger::{Accept, Role};

pub fn accept(ctx: &Ctx, task: &str, tenant: Option<&str>) -> anyhow::Result<String> {
    let tenant = match ctx.caller()? {
        Some(a) if a.role == Role::Sous => {
            let own = a
                .tenant
                .clone()
                .ok_or_else(|| anyhow::anyhow!("the sous has no tenant"))?;
            if tenant.is_some_and(|t| t != own) {
                anyhow::bail!("a sous accepts only its own tenant's tasks");
            }
            own
        }
        // The human (a shell) or the chef names the tenant.
        None => tenant
            .ok_or_else(|| anyhow::anyhow!("name the tenant: --tenant T"))?
            .to_string(),
        Some(a) if a.role == Role::Chef => tenant
            .ok_or_else(|| anyhow::anyhow!("name the tenant: --tenant T"))?
            .to_string(),
        Some(_) => anyhow::bail!(
            "only the tenant's sous accepts a cook's task (run it from the sous pane)"
        ),
    };
    ctx.cfg.tenant(&tenant)?;
    // A cook still at work (its summary, more work) is not finished yet.
    if let Some(row) = ctx.ledger.latest_task(&tenant, task)?
        && let Some(id) = row.agent_id
        && let Some(cook) = ctx.ledger.agent(id)?
        && cook.closed_at.is_none()
        && matches!(cook.state.as_str(), "working" | "blocked")
    {
        return Err(exit(
            1,
            format!(
                "{} is at work on {task}; accept once it rests and its summary is in",
                cook.name
            ),
        ));
    }
    match ctx.ledger.accept_task(&tenant, task)? {
        Accept::Accepted { agent_id } => {
            ctx.ledger.log_event(
                "task_accepted",
                &serde_json::json!({"tenant": tenant, "task": task, "agent": agent_id}),
            )?;
            Ok(format!(
                "accepted {task}: the board shows it done; keep the cook for a follow-up or close its tab"
            ))
        }
        Accept::NoTask => Err(exit(1, format!("no task {task} in {tenant}"))),
        Accept::NotDone(status) => Err(exit(
            1,
            format!(
                "{task} is {status}, not done: only a task its cook finished with `kitchen done` is accepted"
            ),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::{Kit, exit_code};

    fn done_cook(k: &Kit) -> i64 {
        k.agent(Role::Sous, "ps");
        let c = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "one", c).unwrap();
        k.ledger.finish_task(c, "done", None, None, "—").unwrap();
        k.ledger.set_state(c, "idle").unwrap();
        c
    }

    #[test]
    fn the_sous_accepts_a_done_task() {
        let k = Kit::new();
        let c = done_cook(&k);
        let out = accept(&k.ctx(Some("ps")), "T-1", None).unwrap();
        assert!(out.contains("accepted T-1"), "{out}");
        assert!(k.ledger.task_of(c).unwrap().unwrap().accepted_at.is_some());
        assert_eq!(k.ledger.events_of_kind("task_accepted").unwrap().len(), 1);
    }

    #[test]
    fn a_cook_or_another_tenant_cannot_accept() {
        let k = Kit::new();
        done_cook(&k);
        assert!(
            accept(&k.ctx(Some("p1")), "T-1", None).is_err(),
            "not the cook itself"
        );
        assert!(
            accept(&k.ctx(Some("ps")), "T-1", Some("u")).is_err(),
            "own tenant only"
        );
        assert!(
            accept(&k.ctx(None), "T-1", None)
                .unwrap_err()
                .to_string()
                .contains("--tenant")
        );
        accept(&k.ctx(None), "T-1", Some("t")).unwrap();
    }

    #[test]
    fn an_unfinished_or_busy_task_is_refused() {
        let k = Kit::new();
        let c = done_cook(&k);
        k.ledger.set_state(c, "working").unwrap();
        let e = accept(&k.ctx(Some("ps")), "T-1", None).unwrap_err();
        assert!(e.to_string().contains("at work"), "{e}");
        k.ledger.set_state(c, "idle").unwrap();
        assert_eq!(
            exit_code(&accept(&k.ctx(Some("ps")), "T-9", None).unwrap_err()),
            Some(1)
        );
        let c2 = k.agent(Role::Cook, "p2");
        k.ledger.create_task("t", "T-2", "two", c2).unwrap();
        let e = accept(&k.ctx(Some("ps")), "T-2", None).unwrap_err();
        assert!(e.to_string().contains("not done"), "{e}");
    }
}
