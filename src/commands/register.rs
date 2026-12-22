//! `kitchen register`: bind the calling pane as a sous or the chef.

use super::Ctx;
use crate::ledger::{NewAgent, Role};

pub fn register(ctx: &Ctx, role: &str, tenant: Option<&str>) -> anyhow::Result<String> {
    let pane = ctx.pane_id.clone().ok_or_else(|| {
        anyhow::anyhow!("must run inside a Herdr pane (HERDR_PANE_ID is not set)")
    })?;
    let role = Role::parse(role)?;
    let tenant = match role {
        Role::Sous => Some(match tenant {
            Some(t) => ctx.cfg.tenant(t)?.id.clone(),
            None => ctx
                .cfg
                .tenant_for_dir(&ctx.cwd)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "no tenant root contains {}; pass --tenant",
                        ctx.cwd.display()
                    )
                })?
                .id
                .clone(),
        }),
        Role::Chef => None,
        Role::Cook | Role::Commis => {
            anyhow::bail!("only a sous or the chef registers; cooks are hired with `kitchen spawn`")
        }
    };
    let name = match &tenant {
        Some(t) => format!("sous-{t}"),
        None => "chef".to_string(),
    };
    let id = ctx.ledger.register_agent(NewAgent {
        tenant: tenant.clone(),
        role: Some(role),
        pane_id: pane,
        name,
        ..Default::default()
    })?;
    Ok(match tenant {
        Some(t) => format!("registered {} #{id} for {t}", role.as_str()),
        None => format!("registered {} #{id}", role.as_str()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;

    #[test]
    fn register_sous_infers_tenant_from_cwd() {
        let k = Kit::new();
        let out = register(&k.ctx(Some("ps")), "sous", None).unwrap();
        assert!(out.contains("registered sous #"), "{out}");
        let s = k.ledger.sous_of("t").unwrap().unwrap();
        assert_eq!(s.pane_id, "ps");
        // Idempotent for the same pane.
        register(&k.ctx(Some("ps")), "sous", Some("t")).unwrap();
        assert_eq!(k.ledger.live_agents().unwrap().len(), 1);
    }

    #[test]
    fn register_requires_pane_and_valid_role() {
        let k = Kit::new();
        assert!(register(&k.ctx(None), "sous", Some("t")).is_err());
        assert!(register(&k.ctx(Some("p")), "cook", Some("t")).is_err());
        assert!(register(&k.ctx(Some("p")), "sous", Some("nope")).is_err());
        register(&k.ctx(Some("pc")), "chef", None).unwrap();
        assert_eq!(k.ledger.chef().unwrap().unwrap().role, Role::Chef);
    }
}
