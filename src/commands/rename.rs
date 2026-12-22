//! `kitchen rename`: a cook takes the name `<ref> <short>` (spec
//! 2026-12-10-kitchen-names-and-steps §4). The cook itself, or its tenant's sous with
//! `--cook`: for a cook that learns its tracker number late, and for cooks named before v15.

use super::{Ctx, exit};
use crate::herdr::{HerdrApi, PaneMeta};
use crate::ledger::Role;

/// Rename the cook's tab (`<name>@<tenant>`) and its pane title. Best effort: the ledger
/// already holds the name.
pub fn retitle(api: &dyn HerdrApi, pane: &str, name: &str, tenant: &str) {
    let tab = api
        .snapshot()
        .ok()
        .and_then(|s| s.pane(pane).map(|p| p.tab_id.clone()));
    if let Some(tab) = tab {
        let _ = api.tab_rename(&tab, &super::agent_tab(name, tenant));
    }
    let _ = api.report_metadata(&PaneMeta {
        pane_id: pane.to_string(),
        title: Some(name.to_string()),
        display_agent: Some(format!("cook {name}")),
        ..Default::default()
    });
}

pub fn rename(
    ctx: &Ctx,
    r#ref: Option<&str>,
    short: &str,
    cook: Option<&str>,
) -> anyhow::Result<String> {
    let caller = ctx.caller()?;
    // The live cook `name` (its full name or its ref), of `tenant` or of any tenant (`None`).
    let find =
        |name: &str, tenant: Option<&Option<String>>| -> anyhow::Result<crate::ledger::Agent> {
            let mut found: Vec<_> = ctx
                .ledger
                .live_agents()?
                .into_iter()
                .filter(|c| {
                    c.role == Role::Cook
                        && tenant.is_none_or(|t| &c.tenant == t)
                        && !c.pane_id.starts_with("starting:")
                        && crate::names::matches(&c.name, name)
                })
                .collect();
            match found.len() {
                1 => Ok(found.remove(0)),
                0 => Err(exit(super::spawn::DENIED, format!("no live cook {name}"))),
                _ => {
                    let names: Vec<_> = found
                        .iter()
                        .map(|c| format!("{} ({})", c.name, c.tenant.as_deref().unwrap_or("-")))
                        .collect();
                    anyhow::bail!(
                        "{name} names several live cooks: {}; pass the full name",
                        names.join(", ")
                    )
                }
            }
        };
    let target = match (caller.as_ref().map(|c| c.role), cook) {
        (Some(Role::Cook), None) => caller.expect("a cook"),
        // The sous: its own tenant's cooks only.
        (Some(Role::Sous), Some(name)) => find(name, Some(&caller.expect("a sous").tenant))?,
        // The human (no kitchen pane) or the chef: any tenant's cook.
        (None | Some(Role::Chef), Some(name)) => find(name, None)?,
        (Some(Role::Cook), Some(_)) => anyhow::bail!("a cook renames only itself: drop --cook"),
        (_, None) => anyhow::bail!("name the cook: --cook <name or ref>"),
        _ => anyhow::bail!("only a cook (itself), its sous, the chef or the human renames a cook"),
    };
    let short = crate::names::short(short)?;
    if let Some(r) = r#ref {
        crate::names::check_ref(r)?;
    }
    // Without --ref the task keeps the number it has; without one, its id leads, as at hire.
    let row = ctx.ledger.open_task_row(target.id)?;
    let stored = match row {
        Some(row) => ctx.ledger.task_names(row)?.0,
        None => None,
    };
    let r#ref = r#ref.map(str::to_string).or(stored);
    let open = ctx
        .ledger
        .task_of(target.id)?
        .filter(|t| t.ended_at.is_none())
        .map(|t| t.task_id);
    let lead = r#ref
        .clone()
        .or(open)
        .or_else(|| target.task_id.clone())
        .unwrap_or_else(|| target.name.clone());
    let name = crate::names::compose(&lead, &short);
    ctx.ledger.immediate(|l| {
        l.rename_agent(target.id, &name)?;
        if let Some(row) = row {
            l.set_task_names(row, r#ref.as_deref(), &short)?;
        }
        Ok(())
    })?;
    ctx.ledger.log_event(
        "cook_renamed",
        &serde_json::json!({"agent": target.id, "from": target.name, "to": name}),
    )?;
    retitle(
        ctx.api,
        &target.pane_id,
        &name,
        target.tenant.as_deref().unwrap_or_default(),
    );
    Ok(format!("cook #{} {} is now {name}", target.id, target.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;

    #[test]
    fn rename_by_the_cook_itself() {
        let k = Kit::new();
        let c = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", c).unwrap();
        let out = rename(&k.ctx(Some("p1")), Some("ACME-3609"), "CrowdSec bans", None).unwrap();
        assert!(out.contains("ACME-3609 crowdsec-bans"), "{out}");
        assert_eq!(
            k.ledger.agent(c).unwrap().unwrap().name,
            "ACME-3609 crowdsec-bans"
        );
        let row = k.ledger.open_task_row(c).unwrap().unwrap();
        assert_eq!(
            k.ledger.task_names(row).unwrap(),
            (Some("ACME-3609".into()), Some("crowdsec-bans".into()))
        );
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("tab_rename") && c.ends_with(" ACME-3609 crowdsec-bans@t")),
            "{:?}",
            k.api.calls()
        );
    }

    #[test]
    fn rename_without_ref_keeps_the_stored_ref() {
        let k = Kit::new();
        let c = k.agent(Role::Cook, "p1");
        k.ledger
            .create_task("t", "fix-emergency-channel", "x", c)
            .unwrap();
        let row = k.ledger.open_task_row(c).unwrap().unwrap();
        k.ledger
            .set_task_names(row, Some("ACME-3609"), "crowdsec")
            .unwrap();
        rename(&k.ctx(Some("p1")), None, "crowdsec unban", None).unwrap();
        assert_eq!(
            k.ledger.agent(c).unwrap().unwrap().name,
            "ACME-3609 crowdsec-unban"
        );
        assert_eq!(
            k.ledger.task_names(row).unwrap().0.as_deref(),
            Some("ACME-3609")
        );
    }

    #[test]
    fn rename_by_the_sous() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let c = k.agent(Role::Cook, "p1");
        k.ledger.rename_agent(c, "checkout").unwrap();
        k.ledger.create_task("t", "MRK-524", "x", c).unwrap();
        rename(&k.ctx(Some("ps")), None, "chad edits", Some("checkout")).unwrap();
        assert_eq!(
            k.ledger.agent(c).unwrap().unwrap().name,
            "MRK-524 chad-edits",
            "no ref: the task id leads"
        );
        // The sous must name the cook.
        let e = rename(&k.ctx(Some("ps")), None, "x", None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("--cook"), "{e}");
    }

    #[test]
    fn rename_refuses_another_tenants_sous_and_others() {
        let k = Kit::new();
        let c = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", c).unwrap();
        k.api.add_pane("pu", "w1", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Sous),
                pane_id: "pu".into(),
                name: "sous-u".into(),
                ..Default::default()
            })
            .unwrap();
        let e = rename(&k.ctx(Some("pu")), None, "x", Some("cook-p1"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("no live cook"), "{e}");
        assert_eq!(k.ledger.agent(c).unwrap().unwrap().name, "cook-p1");
    }

    /// The author renames live cooks from his shell or the chef (2026-12-10: the live renames
    /// had to run as each sous).
    #[test]
    fn the_human_renames_any_tenants_cook() {
        let k = Kit::new();
        let c = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "MRK-524", "x", c).unwrap();
        let e = rename(&k.ctx(None), None, "x", None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("--cook"), "{e}");
        rename(&k.ctx(None), None, "chad edits", Some("cook-p1")).unwrap();
        assert_eq!(
            k.ledger.agent(c).unwrap().unwrap().name,
            "MRK-524 chad-edits"
        );
    }

    #[test]
    fn an_ambiguous_cook_lists_the_names() {
        let k = Kit::new();
        for (pane, name) in [("p1", "X-1 a"), ("p2", "X-1 b")] {
            let c = k.agent(Role::Cook, pane);
            k.ledger.rename_agent(c, name).unwrap();
        }
        let e = rename(&k.ctx(None), None, "x", Some("X-1"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("X-1 a") && e.contains("X-1 b"), "{e}");
    }
}
