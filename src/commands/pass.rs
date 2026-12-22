//! Pass actions besides answering: `kitchen delegate` (let sous decide) and `kitchen snooze`.

use super::Ctx;
use super::answer::load_question;
use crate::ledger::QKind;

/// Hand an open dialog to the tenant's sous. The owner changes only after the sous got
/// the prompt, so a failed delivery leaves the question with the human.
pub fn delegate(ctx: &Ctx, qid: i64) -> anyhow::Result<String> {
    ctx.require_human_or_chef()?;
    let q = load_question(ctx, qid)?;
    if !q.status.is_open() {
        anyhow::bail!("question #{qid} is closed");
    }
    // An `ask` takes a text, so it is handed to the sous with or without options.
    let ask = q.kind == QKind::Ask;
    if !ask && (!matches!(q.kind, QKind::Dialog | QKind::Multi) || q.options.is_empty()) {
        anyhow::bail!(
            "only dialogs with options can be delegated; open it in Herdr: `kitchen open {qid}`"
        );
    }
    if q.owner == "sous" {
        anyhow::bail!("question #{qid} is already with the sous");
    }
    let sous = ctx
        .ledger
        .sous_of(&q.tenant)?
        .ok_or_else(|| anyhow::anyhow!("no live sous in {}; answer it yourself", q.tenant))?;
    if sous.id == q.agent_id {
        anyhow::bail!("the sous asked it; answer it yourself");
    }
    let asker = ctx.ledger.agent(q.agent_id)?;
    let who = asker.as_ref().map_or("?", |a| a.name.as_str());
    let task = asker
        .as_ref()
        .and_then(|a| a.task_id.as_deref())
        .unwrap_or("-");
    let options: Vec<String> = q
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| format!("{}. {o}", i + 1))
        .collect();
    let how = if q.shown_as() == QKind::Multi {
        format!(
            "Several answers: reply with `kitchen answer {qid} --option N --option M` (each option to check)."
        )
    } else if ask && q.options.is_empty() {
        format!("Reply with `kitchen answer {qid} --text \"...\"`.")
    } else if ask {
        format!("Reply with `kitchen answer {qid} --option N` or `--text \"...\"`.")
    } else {
        format!("Reply with `kitchen answer {qid} --option N`.")
    };
    let text = format!(
        "Question #{qid} from {who} ({task}) is yours to decide:\n{}\n{}\n{how}",
        q.text,
        options.join("\n")
    );
    ctx.prompt(&sous, &ctx.sender()?, &text)?;
    ctx.ledger.set_owner(qid, "sous")?;
    ctx.ledger.log_event(
        "delegated",
        &serde_json::json!({"question": qid, "sous": sous.id}),
    )?;
    Ok(format!("#{qid} handed to {}", sous.name))
}

pub fn snooze(ctx: &Ctx, qid: i64, minutes: i64) -> anyhow::Result<String> {
    ctx.require_human_or_chef()?;
    if minutes <= 0 {
        anyhow::bail!("minutes must be positive");
    }
    let q = load_question(ctx, qid)?;
    if !q.status.is_open() {
        anyhow::bail!("question #{qid} is closed");
    }
    ctx.ledger.snooze(qid, minutes)?;
    Ok(format!("#{qid} snoozed for {minutes}m"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::{NewQuestion, QKind, Role};

    fn ask(k: &Kit, agent_id: i64, kind: QKind) -> i64 {
        k.ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id,
                kind,
                text: "Block the IPs?\nThree hosts hammer /login.".into(),
                options: if kind == QKind::Dialog {
                    vec!["yes".into(), "no".into()]
                } else {
                    vec![]
                },
                type_option: None,
                raw: None,
            })
            .unwrap()
    }

    #[test]
    fn delegate_moves_owner_after_prompt() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let qid = ask(&k, cook, QKind::Dialog);
        delegate(&k.ctx(None), qid).unwrap();
        assert_eq!(k.ledger.question(qid).unwrap().unwrap().owner, "sous");
        let prompt = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("agent_prompt ps"))
            .unwrap();
        assert!(
            prompt.contains(&format!(
                "Question #{qid} from cook-p1 (T-1) is yours to decide"
            )),
            "{prompt}"
        );
        assert!(
            prompt.contains("1. yes") && prompt.contains("2. no"),
            "{prompt}"
        );
        assert!(
            prompt.contains(&format!("kitchen answer {qid} --option N")),
            "{prompt}"
        );
    }

    #[test]
    fn an_ask_without_options_can_be_handed_to_the_sous() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let qid = k
            .ledger
            .open_ask(&crate::ledger::NewAsk {
                tenant: "t".into(),
                agent_id: cook,
                text: "Which branch?".into(),
                options: vec![],
                multi: false,
            })
            .unwrap();
        delegate(&k.ctx(None), qid).unwrap();
        assert_eq!(k.ledger.question(qid).unwrap().unwrap().owner, "sous");
        let prompt = k
            .api
            .calls()
            .into_iter()
            .find(|c| c.starts_with("agent_prompt ps"))
            .unwrap();
        assert!(
            prompt.contains(&format!("kitchen answer {qid} --text")),
            "{prompt}"
        );
    }

    #[test]
    fn delegate_keeps_owner_when_prompt_fails() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let qid = ask(&k, cook, QKind::Dialog);
        k.api.fail.borrow_mut().insert("agent_prompt");
        assert!(delegate(&k.ctx(None), qid).is_err());
        assert_eq!(k.ledger.question(qid).unwrap().unwrap().owner, "human");
    }

    #[test]
    fn delegate_refuses_raw() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let qid = ask(&k, cook, QKind::Raw);
        let err = delegate(&k.ctx(None), qid).unwrap_err().to_string();
        assert!(err.contains("open it in Herdr"), "{err}");
        assert_eq!(k.api.count("agent_prompt"), 0);
    }

    #[test]
    fn delegate_refuses_when_asker_is_the_sous() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let qid = ask(&k, sous, QKind::Dialog);
        let err = delegate(&k.ctx(None), qid).unwrap_err().to_string();
        assert!(err.contains("the sous asked it"), "{err}");
    }

    #[test]
    fn delegate_refuses_without_live_sous() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let qid = ask(&k, cook, QKind::Dialog);
        let err = delegate(&k.ctx(None), qid).unwrap_err().to_string();
        assert!(err.contains("no live sous"), "{err}");
    }

    #[test]
    fn delegate_and_snooze_are_not_for_tenant_agents() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let qid = ask(&k, cook, QKind::Dialog);
        assert!(delegate(&k.ctx(Some("p1")), qid).is_err());
        assert!(snooze(&k.ctx(Some("p1")), qid, 30).is_err());
    }

    #[test]
    fn snooze_sets_until() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let qid = ask(&k, cook, QKind::Raw);
        snooze(&k.ctx(None), qid, 30).unwrap();
        assert!(
            k.ledger
                .question(qid)
                .unwrap()
                .unwrap()
                .snooze_until
                .is_some()
        );
        assert!(k.ledger.human_queue().unwrap().is_empty());
        assert!(
            snooze(&k.ctx(None), qid, 0).is_err(),
            "minutes must be positive"
        );
    }
}
