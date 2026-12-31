//! `kitchen status`: the brigade per tenant and the pass, as plain text.

use super::Ctx;

use std::fmt::Write as _;

use crate::ledger::Role;

/// `kitchen profiles`: every trial's numbers so far. Over all tenants, so not for their agents.
pub fn profiles(ctx: &Ctx) -> anyhow::Result<String> {
    ctx.require_human_or_chef()?;
    let lang = ctx.cfg.defaults.language.unwrap_or_default();
    let day = |at: &str| at.get(..10).unwrap_or(at).to_string();
    let mut out = String::new();
    for t in ctx.ledger.trials()? {
        let end = match &t.reported_at {
            Some(at) => format!("reported {}", day(at)),
            None => format!("report due {}", day(&t.due_at)),
        };
        writeln!(out, "{}: since {}, {end}\n", t.profile, day(&t.started_at))?;
        let rows = ctx.ledger.trial_rows(&t.profile)?;
        writeln!(
            out,
            "{}\n",
            crate::profiles::report::text(lang, &t.profile, &rows)
        )?;
    }
    Ok(match out.trim_end() {
        "" => "no profile has been on trial yet".into(),
        o => o.into(),
    })
}

pub fn status(ctx: &Ctx) -> anyhow::Result<String> {
    // Tenant isolation: an agent of one tenant sees only that tenant; the chef and the
    // human see everything.
    let scope = ctx
        .caller()?
        .filter(|a| a.role != Role::Chef)
        .and_then(|a| a.tenant);
    let in_scope = |tenant: Option<&str>| scope.is_none() || scope.as_deref() == tenant;
    let agents: Vec<_> = ctx
        .ledger
        .live_agents()?
        .into_iter()
        .filter(|a| in_scope(a.tenant.as_deref()))
        .collect();
    let mut out = String::new();
    // Agents read status first thing: name the language they write the human's texts in.
    if let Some(l) = ctx.cfg.language(scope.as_deref()) {
        writeln!(
            out,
            "language: {} (write everything the human reads in {})",
            l.name(),
            l.name()
        )?;
    }
    for t in ctx.cfg.tenants.iter().filter(|t| in_scope(Some(&t.id))) {
        let cooks: Vec<_> = agents
            .iter()
            .filter(|a| a.role == Role::Cook && a.tenant.as_deref() == Some(t.id.as_str()))
            .collect();
        writeln!(
            out,
            "{}  [{}]  {}/${:.2} today  cooks {}/{}",
            t.id,
            crate::gates::effective_autonomy(ctx.cfg, ctx.ledger, t).as_str(),
            ctx.ledger
                .spend_today(&t.id, &crate::ledger::local_day())?
                .map_or("$—".to_string(), |v| format!("${v:.2}")),
            t.daily_budget_usd,
            ctx.ledger.active_cooks(&t.id)?,
            t.max_cooks
        )?;
        if let Some(l) = crate::allow::status_line(ctx.cfg.allow(&t.id)) {
            writeln!(out, "  {l}")?;
        }
        // The step templates the sous picks from at hire (`spawn --steps`).
        let tpls = ctx.cfg.templates(&t.id);
        if !tpls.is_empty() {
            let names: Vec<String> = tpls
                .iter()
                .map(|(n, s)| format!("{n} ({})", s.when))
                .collect();
            writeln!(
                out,
                "  templates: {}, {}",
                names.join(", "),
                crate::config::NO_STEPS
            )?;
        }
        if let Some(l) = crate::profiles::status_line(&ctx.cfg.profiles(t)) {
            writeln!(out, "  {l}")?;
        }
        match agents
            .iter()
            .find(|a| a.role == Role::Sous && a.tenant.as_deref() == Some(t.id.as_str()))
        {
            Some(s) => writeln!(
                out,
                "  sous #{} {} {} {}",
                s.id,
                s.pane_id,
                s.state,
                cost(s)
            )?,
            None => writeln!(
                out,
                "  sous: not started (kitchen start-sous --tenant {})",
                t.id
            )?,
        }
        for c in cooks {
            let finished = ctx
                .ledger
                .task_of(c.id)?
                .filter(|t| t.status != "in progress")
                .map(|t| match (t.status.as_str(), t.accepted_at.is_some()) {
                    ("done", false) if c.job.is_none() => " [task done, not accepted]".to_string(),
                    (s, _) => format!(" [task {s}]"),
                })
                .unwrap_or_default();
            let kept = ctx
                .ledger
                .kept(c.id)?
                .map(|why| format!(" [kept: {why}]"))
                .unwrap_or_default();
            let next = ctx
                .ledger
                .queued_handoff(c.id)?
                .map(|h| format!(" → next: {}", h.task_id))
                .unwrap_or_default();
            let profile = ctx
                .ledger
                .profile_of(c.id)?
                .map(|p| format!(" [{p}]"))
                .unwrap_or_default();
            writeln!(
                out,
                "  cook #{} {} {} {} {} {}{profile}{finished}{kept}{next}",
                c.id,
                c.name,
                c.task_id.as_deref().unwrap_or("-"),
                c.title.as_deref().unwrap_or(""),
                c.state,
                cost(c)
            )?;
        }
    }
    if let Some(chef) = agents.iter().find(|a| a.role == Role::Chef) {
        writeln!(out, "chef #{} {} {}", chef.id, chef.pane_id, chef.state)?;
    }
    // Agents whose cost kitchen estimates, on a model `[prices]` does not name.
    let mut unpriced = std::collections::BTreeMap::<&str, Vec<String>>::new();
    for a in &agents {
        if let Some(m) = a.model.as_deref()
            && crate::agent::of(a).estimates_cost()
            && !ctx.cfg.prices.0.contains_key(m)
        {
            unpriced
                .entry(m)
                .or_default()
                .push(format!("#{} {}", a.id, a.name));
        }
    }
    for (model, who) in unpriced {
        writeln!(
            out,
            "no price for {model}: cost and budget do not count {}",
            who.join(", ")
        )?;
    }
    let pass: Vec<_> = ctx
        .ledger
        .open_questions()?
        .into_iter()
        .filter(|q| in_scope(Some(&q.tenant)))
        .collect();
    writeln!(out, "\nTHE PASS ({})", pass.len())?;
    for q in pass {
        let who = agents
            .iter()
            .find(|a| a.id == q.agent_id)
            .map_or("?", |a| a.name.as_str());
        let flag = if q.status.is_open() && q.status != crate::ledger::QStatus::Open {
            " (delivery failed)"
        } else {
            ""
        };
        writeln!(out, "#{} {} › {}{flag}", q.id, q.tenant, who)?;
        for line in q.text.lines() {
            writeln!(out, "    {line}")?;
        }
        for (i, o) in q.options.iter().enumerate() {
            writeln!(out, "    {}) {o}", i + 1)?;
        }
        if let Some(n) = q.type_option {
            // Codex's "No, and tell Codex what to do differently" is an option that takes words.
            let lead = if usize::from(n) <= q.options.len() {
                format!("{n} with words")
            } else {
                format!("{n}) type an answer")
            };
            writeln!(out, "    {lead}: kitchen answer {} --text \"...\"", q.id)?;
        }
        if q.kind == crate::ledger::QKind::Raw {
            writeln!(out, "    (raw screen) kitchen open {}", q.id)?;
        }
    }
    // A sous also sees what the human handed to it ("let sous decide").
    if let Some(me) = ctx.caller()?.filter(|a| a.role == Role::Sous) {
        let mine: Vec<_> = ctx
            .ledger
            .sous_queue()?
            .into_iter()
            .filter(|q| Some(&q.tenant) == me.tenant.as_ref())
            .collect();
        if !mine.is_empty() {
            writeln!(out, "\nYOURS TO DECIDE ({})", mine.len())?;
            for q in mine {
                let who = agents
                    .iter()
                    .find(|a| a.id == q.agent_id)
                    .map_or("?", |a| a.name.as_str());
                writeln!(out, "#{} {} › {who}", q.id, q.tenant)?;
                for line in q.text.lines() {
                    writeln!(out, "    {line}")?;
                }
                for (i, o) in q.options.iter().enumerate() {
                    writeln!(out, "    {}) {o}", i + 1)?;
                }
                writeln!(out, "    reply: kitchen answer {} --option N", q.id)?;
            }
        }
    }
    let unread = ctx.ledger.notices(scope.as_deref(), true)?;
    if !unread.is_empty() {
        writeln!(out, "\nUNREAD NOTICES ({})", unread.len())?;
        for n in &unread {
            writeln!(out, "{}", super::notice::line(ctx, n)?)?;
        }
    }
    let orders = ctx.ledger.open_orders(scope.as_deref())?;
    if !orders.is_empty() {
        writeln!(
            out,
            "\nOPEN ORDERS ({}) · in full: kitchen order list",
            orders.len()
        )?;
        for o in &orders {
            writeln!(out, "{}", super::order::line(o)?)?;
        }
    }
    Ok(out)
}

/// `$1.25`; `$—` when an agent other than Claude has no known cost.
fn cost(a: &crate::ledger::Agent) -> String {
    if a.kind != "claude" && a.cost_usd == 0.0 {
        "$—".into()
    } else {
        format!("${:.2}", a.cost_usd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names_agents_without_a_price() {
        let mut k = Kit::new();
        let c = k.agent(Role::Cook, "p1");
        k.ledger.set_kind(c, "codex").unwrap();
        let out = status(&k.ctx(None)).unwrap();
        assert!(!out.contains("no price"), "no model known yet: {out}");
        k.ledger.set_model(c, "gpt-6.2-astra", None).unwrap();
        let line = format!("no price for gpt-6.2-astra: cost and budget do not count #{c} cook-p1");
        let out = status(&k.ctx(None)).unwrap();
        assert!(out.contains(&line) && out.contains("$—"), "{out}");
        k.cfg.prices.0.insert(
            "gpt-6.2-astra".into(),
            crate::config::Price {
                input: 1.0,
                cached_input: 1.0,
                output: 1.0,
            },
        );
        k.ledger.set_cost(c, 0.5).unwrap();
        let out = status(&k.ctx(None)).unwrap();
        assert!(!out.contains("no price") && out.contains("$0.50"), "{out}");
    }
    use crate::commands::testkit::Kit;
    use crate::ledger::{NewQuestion, QKind, Role};

    #[test]
    fn status_lists_brigade_and_pass() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let c = k.agent(Role::Cook, "p1");
        k.ledger.set_cost(c, 1.25).unwrap();
        k.ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id: c,
                kind: QKind::Dialog,
                text: "Pick a color".into(),
                options: vec!["red".into(), "blue".into()],
                type_option: Some(3),
                raw: None,
            })
            .unwrap();
        let out = status(&k.ctx(None)).unwrap();
        assert!(out.contains("t  [command]"), "{out}");
        assert!(out.contains("sous #"), "{out}");
        assert!(out.contains("cook #") && out.contains("$1.25"), "{out}");
        assert!(out.contains("THE PASS"), "{out}");
        assert!(
            out.contains("Pick a color") && out.contains("1) red") && out.contains("2) blue"),
            "{out}"
        );
        assert!(out.contains("3) type an answer"), "{out}");
    }

    #[test]
    fn status_lists_templates() {
        let mut k = Kit::new();
        assert!(
            !status(&k.ctx(None)).unwrap().contains("templates:"),
            "none configured"
        );
        let tpl: crate::config::StepTemplate =
            toml::from_str("when = \"a bug in code\"\nsteps = [\"fix\"]").unwrap();
        k.cfg.defaults.step_templates.insert("bugfix".into(), tpl);
        let out = status(&k.ctx(None)).unwrap();
        assert!(
            out.contains("  templates: bugfix (a bug in code), none"),
            "{out}"
        );
    }

    #[test]
    fn status_lists_profiles_and_marks_a_cooks_own() {
        let mut k = Kit::new();
        assert!(!status(&k.ctx(None)).unwrap().contains("profiles:"));
        let p = toml::from_str("when = \"code only\"\nargs = [\"--lean\"]").unwrap();
        k.cfg.defaults.profiles.insert("lean".into(), p);
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.set_profile(cook, Some("lean")).unwrap();
        let out = status(&k.ctx(None)).unwrap();
        assert!(
            out.contains("  profiles: full (default), lean (code only)"),
            "{out}"
        );
        assert!(
            out.contains("$0.00 [lean]") || out.contains(" [lean]"),
            "{out}"
        );
    }

    #[test]
    fn profiles_prints_a_trial_but_not_to_a_tenants_agent() {
        let k = Kit::new();
        assert!(profiles(&k.ctx(None)).unwrap().contains("no profile"));
        let cook = k.agent(Role::Cook, "p1");
        let week = std::time::Duration::from_secs(7 * 86_400);
        k.ledger.take_turn(cook, "t", "lean", week).unwrap();
        k.ledger.create_task("t", "T-1", "x", cook).unwrap();
        let out = profiles(&k.ctx(None)).unwrap();
        assert!(
            out.starts_with("lean: since ") && out.contains("report due"),
            "{out}"
        );
        assert!(out.contains("Still at work: 1 and 0"), "{out}");
        assert!(profiles(&k.ctx(Some("p1"))).is_err());
    }

    #[test]
    fn status_names_what_is_allowed() {
        let mut k = Kit::new();
        assert!(!status(&k.ctx(None)).unwrap().contains("allowed"));
        k.cfg.defaults.allow = crate::allow::Allow::ALL.to_vec();
        let out = status(&k.ctx(None)).unwrap();
        assert!(
            out.contains("\n  allowed without asking: hire, server-read, ship, server-write\n"),
            "{out}"
        );
    }

    #[test]
    fn status_names_the_language() {
        let mut k = Kit::new();
        assert!(!status(&k.ctx(None)).unwrap().contains("language:"));
        k.cfg.tenants[0].language = Some(crate::lang::Lang::Ru);
        k.agent(Role::Sous, "ps");
        // The chef (no tenant) follows the defaults; the sous its tenant.
        assert!(!status(&k.ctx(None)).unwrap().contains("language:"));
        let out = status(&k.ctx(Some("ps"))).unwrap();
        assert!(
            out.starts_with("language: Russian (write everything the human reads in Russian)"),
            "{out}"
        );
        k.cfg.defaults.language = Some(crate::lang::Lang::En);
        assert!(
            status(&k.ctx(None))
                .unwrap()
                .starts_with("language: English")
        );
    }

    #[test]
    fn status_from_a_sous_shows_only_its_tenant() {
        let mut k = Kit::new();
        let mut u = k.cfg.tenants[0].clone();
        u.id = "u".into();
        u.workspace = "ws-u".into();
        k.cfg.tenants.push(u);
        k.agent(Role::Sous, "ps");
        k.agent(Role::Chef, "pc");
        let ct = k.agent(Role::Cook, "p1");
        k.api.add_pane("pu", "w1", crate::herdr::AgentStatus::Idle);
        let cu = k
            .ledger
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Cook),
                pane_id: "pu".into(),
                name: "cook-u".into(),
                ..Default::default()
            })
            .unwrap();
        for (tenant, agent_id, text) in [("t", ct, "secret of t"), ("u", cu, "secret of u")] {
            k.ledger
                .open_question(NewQuestion {
                    tenant: tenant.into(),
                    agent_id,
                    kind: QKind::Raw,
                    text: text.into(),
                    options: vec![],
                    type_option: None,
                    raw: None,
                })
                .unwrap();
        }
        let sous = status(&k.ctx(Some("ps"))).unwrap();
        assert!(sous.contains("secret of t"), "{sous}");
        assert!(
            !sous.contains("secret of u") && !sous.contains("cook-u"),
            "{sous}"
        );
        for pane in [None, Some("pc")] {
            let all = status(&k.ctx(pane)).unwrap();
            assert!(
                all.contains("secret of t") && all.contains("secret of u"),
                "{all}"
            );
        }
    }

    #[test]
    fn sous_sees_the_questions_delegated_to_it() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let c = k.agent(Role::Cook, "p1");
        let q = k
            .ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id: c,
                kind: QKind::Dialog,
                text: "Deploy now?".into(),
                options: vec!["yes".into(), "no".into()],
                type_option: None,
                raw: None,
            })
            .unwrap();
        k.ledger.set_owner(q, "sous").unwrap();
        let out = status(&k.ctx(Some("ps"))).unwrap();
        assert!(
            out.contains("YOURS TO DECIDE") && out.contains("Deploy now?"),
            "{out}"
        );
        assert!(
            out.contains(&format!("kitchen answer {q} --option N")),
            "{out}"
        );
    }

    #[test]
    fn finished_cook_frees_its_slot_in_status() {
        let k = Kit::new();
        let c = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", c).unwrap();
        assert!(status(&k.ctx(None)).unwrap().contains("cooks 1/3"));
        k.ledger.finish_task(c, "done", None, None, "—").unwrap();
        let out = status(&k.ctx(None)).unwrap();
        assert!(out.contains("cooks 0/3"), "{out}");
        assert!(out.contains("[task done, not accepted]"), "{out}");
        k.ledger.accept_task("t", "T-1").unwrap();
        assert!(status(&k.ctx(None)).unwrap().contains("[task done]"));
    }

    #[test]
    fn status_lists_open_orders() {
        let k = Kit::new();
        assert!(!status(&k.ctx(None)).unwrap().contains("ORDERS"));
        k.ledger
            .add_order(&crate::ledger::NewOrder {
                tenant: "t",
                title: "Headline variants",
                said: "x",
                task_id: None,
                parts: &["one".into()],
            })
            .unwrap();
        let out = status(&k.ctx(None)).unwrap();
        assert!(out.contains("OPEN ORDERS (1)"), "{out}");
        assert!(out.contains("#1 t › new · 0/1"), "{out}");
    }

    #[test]
    fn status_shows_a_cooks_queued_task() {
        let k = Kit::new();
        let c = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", c).unwrap();
        k.ledger
            .add_handoff("t", c, "T-2", "y", "b.md", "sous t")
            .unwrap();
        let out = status(&k.ctx(None)).unwrap();
        assert!(out.contains(" → next: T-2"), "{out}");
    }
}
