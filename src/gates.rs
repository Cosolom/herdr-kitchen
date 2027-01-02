//! Spawn gates: who may hire a cook, and when. Enforced in code, not prompts.

use crate::config::{Autonomy, Config, Tenant};
use crate::ledger::{Agent, Ledger, Role};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Deny {
    #[error("only the sous of this tenant may hire cooks (use --force as a human)")]
    NotSous,
    #[error("tenant is at max_cooks ({0}); close a cook first")]
    MaxCooks(u32),
    /// A scheduled hire never takes the tenant's last free slot: it is the sous's.
    #[error("the last free slot of max_cooks ({0}) is kept for the sous")]
    SousSlot(u32),
    #[error("daily budget spent: ${spent:.2} of ${cap:.2}")]
    Budget { spent: f64, cap: f64 },
    #[error(
        "task {0} is not assigned. Sous: ask the human on the pass with `kitchen propose --task {0} \
         --title \"...\" --why \"...\"` (their \"hire a cook\" assigns it, then run this again; \
         this holds for `--to` too); do not ask them to run `kitchen assign` in a terminal"
    )]
    NotAssigned(String),
    #[error("task {0} is not in an approved plan")]
    NotPlanned(String),
    #[error("ledger: {0}")]
    Ledger(String),
}

/// Assignment source that unlocks a spawn under an autonomy mode.
pub fn assignment_source(mode: Autonomy) -> Option<&'static str> {
    match mode {
        Autonomy::Command => Some("human"),
        Autonomy::Plan => Some("plan"),
        Autonomy::Auto => None,
    }
}

/// The tenant's autonomy now: a runtime override from the ledger, else `kitchen.toml`.
pub fn effective_autonomy(cfg: &Config, ledger: &Ledger, tenant: &Tenant) -> Autonomy {
    ledger
        .autonomy_override(&tenant.id)
        .ok()
        .flatten()
        .unwrap_or_else(|| tenant.autonomy(&cfg.defaults))
}

#[allow(clippy::too_many_arguments)]
pub fn check_spawn(
    cfg: &Config,
    ledger: &Ledger,
    tenant: &Tenant,
    caller: Option<&Agent>,
    task_id: &str,
    force: bool,
    scheduled: bool,
    adopted: bool,
) -> Result<(), Deny> {
    check(
        cfg,
        ledger,
        tenant,
        caller,
        task_id,
        force,
        Kind {
            scheduled,
            adopted,
            needs_slot: true,
        },
    )
}

/// The gates for handing a task to a live cook (`spawn --to`): the sous, the budget and the
/// assignment as for a hire; `max_cooks` only when the cook is done (`needs_slot`), since a
/// busy cook already holds its slot.
pub fn check_handoff(
    cfg: &Config,
    ledger: &Ledger,
    tenant: &Tenant,
    caller: Option<&Agent>,
    task_id: &str,
    force: bool,
    needs_slot: bool,
) -> Result<(), Deny> {
    check(
        cfg,
        ledger,
        tenant,
        caller,
        task_id,
        force,
        Kind {
            scheduled: false,
            adopted: false,
            needs_slot,
        },
    )
}

struct Kind {
    scheduled: bool,
    adopted: bool,
    needs_slot: bool,
}

fn check(
    cfg: &Config,
    ledger: &Ledger,
    tenant: &Tenant,
    caller: Option<&Agent>,
    task_id: &str,
    force: bool,
    kind: Kind,
) -> Result<(), Deny> {
    let Kind {
        scheduled,
        adopted,
        needs_slot,
    } = kind;
    let led = |e: anyhow::Error| Deny::Ledger(format!("{e:#}"));
    // `--force` is the human's (or the chef's) override; a tenant agent never gets it.
    // A scheduled hire (the bus, for a job the author wrote) needs no sous and no assignment.
    let human = caller.is_none_or(|a| a.role == Role::Chef);
    if !(scheduled || (force && human)) {
        let is_sous = caller.is_some_and(|a| {
            a.role == Role::Sous
                && a.tenant.as_deref() == Some(tenant.id.as_str())
                && a.closed_at.is_none()
        });
        if !is_sous {
            return Err(Deny::NotSous);
        }
    }
    if needs_slot {
        let active = ledger.active_cooks(&tenant.id).map_err(led)?;
        if active >= tenant.max_cooks {
            return Err(Deny::MaxCooks(tenant.max_cooks));
        }
        // The bus leaves the last free slot to the sous, unless the tenant has only one.
        if scheduled && tenant.max_cooks > 1 && active + 1 >= tenant.max_cooks {
            return Err(Deny::SousSlot(tenant.max_cooks));
        }
    }
    let spent = ledger
        .spend_today(&tenant.id, &crate::ledger::local_day())
        .map_err(led)?
        .unwrap_or(0.0);
    if spent >= tenant.daily_budget_usd {
        return Err(Deny::Budget {
            spent,
            cap: tenant.daily_budget_usd,
        });
    }
    // An adopted thread: the human named this exact session, in any autonomy mode; the caller
    // consumes that session assignment itself.
    let mode = effective_autonomy(cfg, ledger, tenant);
    if !scheduled
        && !adopted
        && let Some(source) = assignment_source(mode)
        && !ledger
            .has_assignment(&tenant.id, task_id, source)
            .map_err(led)?
    {
        return Err(match mode {
            Autonomy::Plan => Deny::NotPlanned(task_id.into()),
            _ => Deny::NotAssigned(task_id.into()),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::NewAgent;
    use std::path::PathBuf;

    fn cfg(autonomy: Option<Autonomy>) -> Config {
        Config {
            home: PathBuf::from("C:/home"),
            defaults: Default::default(),
            tenants: vec![Tenant {
                id: "t".into(),
                workspace: "t".into(),
                root: PathBuf::from("C:/t"),
                priority: 1,
                daily_budget_usd: 10.0,
                max_cooks: 2,
                autonomy,
                allow: None,
                retro_ctx_threshold_k: None,
                ctx_warn_k: None,
                tracker_skill: None,
                task_prefix: None,
                group: None,
                about: None,
                title: None,
                badge: None,
                color: None,
                checks: None,
                cook_cmd: None,
                subtasks_cmd: None,
                subtasks_every: None,
                agent_settings: None,
                language: None,
                notice_remind: None,
                order_remind: None,
                close_accepted: None,
                repos: vec![],
                step_templates: Default::default(),
                profiles: Default::default(),
                agent: None,
                model: None,
                effort: None,
                cook: None,
            }],
            prices: Default::default(),
            phone: None,
            claude_dir: None,
        }
    }

    fn agent(l: &Ledger, role: Role, tenant: &str, pane: &str) -> Agent {
        let id = l
            .register_agent(NewAgent {
                tenant: Some(tenant.into()),
                role: Some(role),
                pane_id: pane.into(),
                name: pane.into(),
                ..Default::default()
            })
            .unwrap();
        l.agent(id).unwrap().unwrap()
    }

    #[test]
    fn gate_command_mode_requires_assignment() {
        let c = cfg(None);
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        let t = c.tenant("t").unwrap();
        assert_eq!(
            check_spawn(&c, &l, t, Some(&sous), "T-1", false, false, false),
            Err(Deny::NotAssigned("T-1".into()))
        );
        assert_eq!(
            check_spawn(&c, &l, t, Some(&sous), "T-1", false, false, true),
            Ok(()),
            "adopted"
        );
        l.add_assignment("t", "T-1", "human").unwrap();
        assert_eq!(
            check_spawn(&c, &l, t, Some(&sous), "T-1", false, false, false),
            Ok(())
        );
    }

    #[test]
    fn autonomy_override_beats_config() {
        let c = cfg(None);
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        let t = c.tenant("t").unwrap();
        assert_eq!(effective_autonomy(&c, &l, t), Autonomy::Command);
        l.set_autonomy_override("t", Autonomy::Plan).unwrap();
        assert_eq!(effective_autonomy(&c, &l, t), Autonomy::Plan);
        l.add_assignment("t", "T-1", "human").unwrap();
        assert_eq!(
            check_spawn(&c, &l, t, Some(&sous), "T-1", false, false, false),
            Err(Deny::NotPlanned("T-1".into()))
        );
    }

    #[test]
    fn gate_plan_mode_needs_plan_assignment() {
        let c = cfg(Some(Autonomy::Plan));
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        let t = c.tenant("t").unwrap();
        l.add_assignment("t", "T-1", "human").unwrap();
        assert_eq!(
            check_spawn(&c, &l, t, Some(&sous), "T-1", false, false, false),
            Err(Deny::NotPlanned("T-1".into()))
        );
        l.add_assignment("t", "T-1", "plan").unwrap();
        assert_eq!(
            check_spawn(&c, &l, t, Some(&sous), "T-1", false, false, false),
            Ok(())
        );
    }

    #[test]
    fn gate_auto_mode_needs_none() {
        let c = cfg(Some(Autonomy::Auto));
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        assert_eq!(
            check_spawn(
                &c,
                &l,
                c.tenant("t").unwrap(),
                Some(&sous),
                "T-9",
                false,
                false,
                false
            ),
            Ok(())
        );
    }

    #[test]
    fn gate_max_cooks() {
        let c = cfg(Some(Autonomy::Auto));
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        agent(&l, Role::Cook, "t", "p1");
        agent(&l, Role::Cook, "t", "p2");
        assert_eq!(
            check_spawn(
                &c,
                &l,
                c.tenant("t").unwrap(),
                Some(&sous),
                "T-1",
                false,
                false,
                false
            ),
            Err(Deny::MaxCooks(2))
        );
    }

    #[test]
    fn scheduled_hire_leaves_the_last_slot_to_the_sous() {
        let mut c = cfg(None);
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        agent(&l, Role::Cook, "t", "p1");
        let t = c.tenant("t").unwrap().clone();
        assert_eq!(
            check_spawn(&c, &l, &t, None, "job-1", false, true, false),
            Err(Deny::SousSlot(2)),
            "1 of 2 taken"
        );
        l.add_assignment("t", "T-1", "human").unwrap();
        assert_eq!(
            check_spawn(&c, &l, &t, Some(&sous), "T-1", false, false, false),
            Ok(()),
            "the sous gets the last one"
        );
        // max_cooks = 1: the only slot is shared, first come.
        c.tenants[0].max_cooks = 1;
        let l = Ledger::open_memory().unwrap();
        let t = c.tenant("t").unwrap();
        assert_eq!(
            check_spawn(&c, &l, t, None, "job-1", false, true, false),
            Ok(())
        );
        agent(&l, Role::Cook, "t", "p1");
        assert_eq!(
            check_spawn(&c, &l, t, None, "job-1", false, true, false),
            Err(Deny::MaxCooks(1))
        );
    }

    #[test]
    fn handoff_takes_a_slot_only_when_asked() {
        let c = cfg(Some(Autonomy::Auto));
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        agent(&l, Role::Cook, "t", "p1");
        agent(&l, Role::Cook, "t", "p2");
        let t = c.tenant("t").unwrap();
        assert_eq!(
            check_handoff(&c, &l, t, Some(&sous), "T-1", false, false),
            Ok(()),
            "a busy cook keeps its slot"
        );
        assert_eq!(
            check_handoff(&c, &l, t, Some(&sous), "T-1", false, true),
            Err(Deny::MaxCooks(2))
        );
    }

    #[test]
    fn handoff_needs_the_sous_and_an_assignment() {
        let c = cfg(None);
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        let cook = agent(&l, Role::Cook, "t", "p1");
        let t = c.tenant("t").unwrap();
        assert_eq!(
            check_handoff(&c, &l, t, Some(&cook), "T-1", false, false),
            Err(Deny::NotSous)
        );
        assert_eq!(
            check_handoff(&c, &l, t, Some(&sous), "T-1", false, false),
            Err(Deny::NotAssigned("T-1".into()))
        );
        l.add_assignment("t", "T-1", "human").unwrap();
        assert_eq!(
            check_handoff(&c, &l, t, Some(&sous), "T-1", false, false),
            Ok(())
        );
    }

    /// The sous reads this refusal and acts on it: it must lead to `kitchen propose`, not to
    /// the human typing `kitchen assign` in a terminal (found live: acme's sous did just that).
    #[test]
    fn not_assigned_points_the_sous_at_propose() {
        let msg = Deny::NotAssigned("T-1".into()).to_string();
        assert!(msg.contains("kitchen propose --task T-1"), "{msg}");
        assert!(!msg.contains("must run `kitchen assign`"), "{msg}");
    }

    #[test]
    fn budget_ignores_yesterdays_spend() {
        let c = cfg(Some(Autonomy::Auto));
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        l.set_cost(sous.id, 10.0).unwrap();
        l.ensure_spend_baseline(sous.id, "2000-01-01").unwrap();
        // Not created today and no baseline for today yet, then a baseline at $10.
        l.backdate_for_test(sous.id);
        l.ensure_spend_baseline(sous.id, &crate::ledger::local_day())
            .unwrap();
        l.set_cost(sous.id, 10.5).unwrap();
        assert_eq!(
            check_spawn(
                &c,
                &l,
                c.tenant("t").unwrap(),
                Some(&sous),
                "T-1",
                false,
                false,
                false
            ),
            Ok(())
        );
    }

    #[test]
    fn gate_budget() {
        let c = cfg(Some(Autonomy::Auto));
        let l = Ledger::open_memory().unwrap();
        let sous = agent(&l, Role::Sous, "t", "ps");
        l.set_cost(sous.id, 10.5).unwrap();
        assert!(matches!(
            check_spawn(
                &c,
                &l,
                c.tenant("t").unwrap(),
                Some(&sous),
                "T-1",
                false,
                false,
                false
            ),
            Err(Deny::Budget { .. })
        ));
    }

    #[test]
    fn gate_caller_must_be_sous() {
        let mut c = cfg(Some(Autonomy::Auto));
        c.tenants[0].max_cooks = 3; // room for a scheduled hire beside the sous's slot
        let l = Ledger::open_memory().unwrap();
        let t = c.tenant("t").unwrap();
        let cook = agent(&l, Role::Cook, "t", "p1");
        let other_sous = agent(&l, Role::Sous, "u", "pu");
        assert_eq!(
            check_spawn(&c, &l, t, None, "T-1", false, false, false),
            Err(Deny::NotSous)
        );
        assert_eq!(
            check_spawn(&c, &l, t, Some(&cook), "T-1", false, false, false),
            Err(Deny::NotSous)
        );
        assert_eq!(
            check_spawn(&c, &l, t, Some(&other_sous), "T-1", false, false, false),
            Err(Deny::NotSous)
        );
        assert_eq!(
            check_spawn(&c, &l, t, None, "T-1", true, false, false),
            Ok(())
        );
        // a scheduled hire needs neither a sous caller nor an assignment
        assert_eq!(
            check_spawn(&c, &l, t, None, "T-1", false, true, false),
            Ok(())
        );
        // An adopted thread skips the assignment check but still needs the sous.
        assert_eq!(
            check_spawn(&c, &l, t, None, "T-1", false, false, true),
            Err(Deny::NotSous)
        );
    }
}
