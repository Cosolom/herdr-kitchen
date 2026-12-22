//! `kitchen autonomy`: switch a tenant's autonomy at runtime (human-only).

use super::Ctx;
use crate::config::Autonomy;

pub fn set(ctx: &Ctx, tenant: &str, mode: Autonomy) -> anyhow::Result<String> {
    ctx.require_human()?;
    let t = ctx.cfg.tenant(tenant)?;
    let before = crate::gates::effective_autonomy(ctx.cfg, ctx.ledger, t);
    ctx.ledger.set_autonomy_override(&t.id, mode)?;
    Ok(format!(
        "{}: autonomy {} → {}",
        t.id,
        before.as_str(),
        mode.as_str()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::Role;

    #[test]
    fn autonomy_switch_is_logged_and_human_only() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.agent(Role::Chef, "pc");
        for pane in ["ps", "pc"] {
            let err = set(&k.ctx(Some(pane)), "t", Autonomy::Auto)
                .unwrap_err()
                .to_string();
            assert!(err.contains("only the human"), "{err}");
        }
        let out = set(&k.ctx(None), "t", Autonomy::Plan).unwrap();
        assert_eq!(out, "t: autonomy command → plan");
        assert_eq!(
            k.ledger.autonomy_override("t").unwrap(),
            Some(Autonomy::Plan)
        );
        assert_eq!("auto".parse::<Autonomy>().unwrap(), Autonomy::Auto);
        assert!("lazy".parse::<Autonomy>().is_err());
    }
}
