//! `kitchen ask`: an agent asks the human on the pass and ends its turn; the answer comes back
//! as a message `Answer to #N` (spec: any agent §5.3). Works for any agent; Claude agents may also
//! use their native `AskUserQuestion` dialog.

use super::Ctx;
use crate::ledger::{NewAsk, QKind, Role};

pub fn ask(
    ctx: &Ctx,
    text: &str,
    options: &[String],
    multi: bool,
    why: Option<&str>,
) -> anyhow::Result<String> {
    let Some(me) = ctx.caller()? else {
        anyhow::bail!("only an agent of the kitchen asks (run it from its pane)");
    };
    if me.role == Role::Commis {
        anyhow::bail!("a commis has no pane of its own; its cook asks");
    }
    let text = text.trim();
    if text.is_empty() {
        anyhow::bail!("say what you ask");
    }
    let options: Vec<String> = options
        .iter()
        .map(|o| o.trim().to_string())
        .filter(|o| !o.is_empty())
        .collect();
    if multi && options.len() < 2 {
        anyhow::bail!("--multi needs at least two --option");
    }
    // The pass picks an option with one digit.
    if options.len() > 9 {
        anyhow::bail!(
            "at most 9 --option; put the rest in the question or let the answer be a text"
        );
    }
    let text = match why.map(str::trim).filter(|w| !w.is_empty()) {
        Some(w) => format!("{text}\n{w}"),
        None => text.to_string(),
    };
    let id = ctx.ledger.open_ask(&NewAsk {
        tenant: crate::bus::logic::tenant_of(&me),
        agent_id: me.id,
        text,
        options,
        multi,
    })?;
    ctx.ledger
        .log_event("ask_filed", &serde_json::json!({"id": id, "agent": me.id}))?;
    Ok(format!(
        "Question #{id} is on the pass. End your turn now; the answer comes as a message \
         \"Answer to #{id}\" (other messages may come first). Withdraw it with `kitchen ask --withdraw {id}`."
    ))
}

/// Withdraw an `ask`: by the agent that asked, or by the human (no kitchen pane).
pub fn withdraw(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    let q = ctx
        .ledger
        .question(id)?
        .filter(|q| q.kind == QKind::Ask)
        .ok_or_else(|| anyhow::anyhow!("no ask #{id}"))?;
    if let Some(me) = ctx.caller()?
        && me.id != q.agent_id
    {
        anyhow::bail!("ask #{id} is not yours to withdraw");
    }
    if !matches!(
        q.status,
        crate::ledger::QStatus::Open
            | crate::ledger::QStatus::Answered
            | crate::ledger::QStatus::DeliveryFailed
    ) {
        anyhow::bail!("ask #{id} is closed already");
    }
    ctx.ledger.withdraw_ask(id, "withdrawn")?;
    ctx.ledger
        .log_event("ask_withdrawn", &serde_json::json!({"id": id}))?;
    Ok(format!("ask #{id} withdrawn"))
}

/// An answer that came back to the pass undelivered (`delivery_failed`): the human's call.
fn undelivered(ctx: &Ctx, id: i64) -> anyhow::Result<crate::ledger::Question> {
    if ctx.caller()?.is_some() {
        anyhow::bail!("an undelivered answer is the human's call");
    }
    ctx.ledger
        .question(id)?
        .filter(|q| q.kind == QKind::Ask && q.status == crate::ledger::QStatus::DeliveryFailed)
        .ok_or_else(|| anyhow::anyhow!("#{id} has no undelivered answer"))
}

/// Send an undelivered answer again, to the agent as it is now; one asked in an earlier task
/// says so (canvas `Pass` prop `ask`).
pub fn resend(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    let q = undelivered(ctx, id)?;
    let note = if q.raw.as_deref() == Some(crate::bus::ASK_MOVED) {
        "\n(asked in an earlier task)"
    } else {
        ""
    };
    ctx.ledger.resend_ask(id, note)?;
    ctx.ledger
        .log_event("ask_resent", &serde_json::json!({"id": id}))?;
    Ok(format!(
        "#{id}: resent; the answer goes to the agent once it rests"
    ))
}

/// Close an undelivered answer's question without sending it.
pub fn drop_answer(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    undelivered(ctx, id)?;
    ctx.ledger.withdraw_ask(id, "dropped")?;
    ctx.ledger
        .log_event("ask_dropped", &serde_json::json!({"id": id}))?;
    Ok(format!("#{id}: dropped"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::{NewAgent, QStatus};

    fn opts() -> Vec<String> {
        vec!["a".into(), "b".into()]
    }

    #[test]
    fn ask_from_a_cook_goes_on_the_pass() {
        let k = Kit::new();
        k.agent(Role::Cook, "p1");
        let out = ask(&k.ctx(Some("p1")), "Which?", &opts(), false, None).unwrap();
        assert!(out.contains("End your turn"), "{out}");
        let q = &k.ledger.open_questions().unwrap()[0];
        assert!(out.contains(&format!("#{}", q.id)), "{out}");
        assert_eq!(
            (q.kind, q.tenant.as_str(), q.owner.as_str(), q.text.as_str()),
            (QKind::Ask, "t", "human", "Which?")
        );
        assert_eq!(q.options, opts());
    }

    #[test]
    fn ask_needs_a_kitchen_pane() {
        let k = Kit::new();
        let e = ask(&k.ctx(None), "Which?", &opts(), false, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("only an agent of the kitchen asks"), "{e}");
    }

    #[test]
    fn the_chefs_ask_takes_the_chef_scope() {
        let k = Kit::new();
        k.api.add_pane("pc", "w0", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(NewAgent {
                role: Some(Role::Chef),
                pane_id: "pc".into(),
                name: "chef".into(),
                ..Default::default()
            })
            .unwrap();
        ask(
            &k.ctx(Some("pc")),
            "Which?",
            &opts(),
            false,
            Some("it matters"),
        )
        .unwrap();
        let q = &k.ledger.open_questions().unwrap()[0];
        assert_eq!(
            (q.tenant.as_str(), q.text.as_str()),
            ("orcha", "Which?\nit matters")
        );
    }

    #[test]
    fn withdraw_by_the_asker_or_the_human_only() {
        let k = Kit::new();
        k.agent(Role::Cook, "p1");
        k.api.add_pane("p9", "w9", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Cook),
                pane_id: "p9".into(),
                name: "other".into(),
                ..Default::default()
            })
            .unwrap();
        ask(&k.ctx(Some("p1")), "one?", &opts(), false, None).unwrap();
        ask(&k.ctx(Some("p1")), "two?", &opts(), false, None).unwrap();
        let ids: Vec<i64> = k
            .ledger
            .open_questions()
            .unwrap()
            .iter()
            .map(|q| q.id)
            .collect();
        assert!(withdraw(&k.ctx(Some("p9")), ids[0]).is_err());
        withdraw(&k.ctx(Some("p1")), ids[0]).unwrap();
        withdraw(&k.ctx(None), ids[1]).unwrap();
        for id in ids {
            assert_eq!(
                k.ledger.question(id).unwrap().unwrap().status,
                QStatus::Closed
            );
        }
    }

    #[test]
    fn an_undelivered_answer_is_resent_or_dropped_by_the_human() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "title", cook).unwrap();
        ask(&k.ctx(Some("p1")), "one?", &opts(), false, None).unwrap();
        ask(&k.ctx(Some("p1")), "two?", &opts(), false, None).unwrap();
        let ids: Vec<i64> = k
            .ledger
            .open_questions()
            .unwrap()
            .iter()
            .map(|q| q.id)
            .collect();
        for &id in &ids {
            crate::commands::answer::answer(
                &k.ctx(None),
                id,
                crate::commands::answer::Reply::Option(1),
            )
            .unwrap();
        }
        assert!(
            resend(&k.ctx(None), ids[0]).is_err(),
            "not back on the pass yet"
        );
        let row = |q: i64| {
            k.ledger
                .queued_prompts(None)
                .unwrap()
                .into_iter()
                .find(|r| r.question_id == Some(q))
                .unwrap()
                .id
        };
        let (r0, r1) = (row(ids[0]), row(ids[1]));
        k.ledger
            .answer_back(r0, ids[0], crate::bus::ASK_MOVED, false)
            .unwrap();
        assert!(k.ledger.mark_sending(r1).unwrap());
        k.ledger
            .answer_back(r1, ids[1], crate::bus::ASK_UNKNOWN, true)
            .unwrap();
        // Maybe delivered: a new answer may not slip past the human's choice.
        let e = crate::commands::answer::answer(
            &k.ctx(None),
            ids[1],
            crate::commands::answer::Reply::Option(2),
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("came back undelivered"), "{e}");
        assert!(k.ledger.queued_prompts(None).unwrap().is_empty());
        assert!(
            resend(&k.ctx(Some("p1")), ids[0]).is_err(),
            "the human's call"
        );
        resend(&k.ctx(None), ids[0]).unwrap();
        let rows = k.ledger.queued_prompts(None).unwrap();
        let moved = rows
            .iter()
            .find(|r| r.text.contains(&format!("#{}", ids[0])))
            .unwrap();
        assert!(
            moved.text.ends_with("\n(asked in an earlier task)"),
            "{}",
            moved.text
        );
        drop_answer(&k.ctx(None), ids[1]).unwrap();
        assert_eq!(
            k.ledger.question(ids[1]).unwrap().unwrap().status,
            QStatus::Closed
        );
        assert_eq!(
            k.ledger.queued_prompts(None).unwrap().len(),
            1,
            "the dropped one's row is gone"
        );
    }

    #[test]
    fn multi_needs_two_options() {
        let k = Kit::new();
        k.agent(Role::Cook, "p1");
        assert!(ask(&k.ctx(Some("p1")), "Which?", &["a".into()], true, None).is_err());
        ask(&k.ctx(Some("p1")), "Which?", &opts(), true, None).unwrap();
        assert!(k.ledger.open_questions().unwrap()[0].multi);
    }

    #[test]
    fn at_most_nine_options() {
        // The pass picks an option with one digit.
        let k = Kit::new();
        k.agent(Role::Cook, "p1");
        let ten: Vec<String> = (1..=10).map(|i| format!("o{i}")).collect();
        let e = ask(&k.ctx(Some("p1")), "Which?", &ten, false, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("at most 9"), "{e}");
        ask(&k.ctx(Some("p1")), "Which?", &ten[..9], false, None).unwrap();
    }
}
