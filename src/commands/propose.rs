//! `kitchen propose`: the sous asks the human whether to hire a cook for a task the human
//! gave it in chat (spec `2026-12-09-kitchen-propose-design.md`). The answer on the pass is
//! carried out by kitchen: hire (a `human` assignment), do it yourself, not needed, or words
//! for the sous.

use super::Ctx;
use super::answer::Reply;
use crate::ledger::{NewQuestion, QKind, Question, Role};

/// What a proposal question keeps in its `raw` column.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Proposal {
    pub task: String,
    pub title: String,
    pub why: String,
    /// An existing Claude session to bring back as the cook (a resumed thread): "hire" then
    /// assigns it as `kitchen assign --session` would, named from `ref` (else the task) and
    /// `short`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<String>,
}

pub fn propose(ctx: &Ctx, task: &str, title: &str, why: &str) -> anyhow::Result<String> {
    let p = Proposal {
        task: task.into(),
        title: title.into(),
        why: why.into(),
        session: None,
        short: None,
        r#ref: None,
    };
    propose_with(ctx, &p)
}

pub fn propose_with(ctx: &Ctx, p: &Proposal) -> anyhow::Result<String> {
    propose_or_ask(ctx, p, false)
}

/// `ask`: on the pass even where the human allows hiring (the sous's own idea).
///
/// With `hire` in the tenant's `allow` and `command` autonomy the task is assigned at once, as
/// the human's "hire" would; the question is recorded as answered
/// (spec 2026-12-31-kitchen-standing-permissions).
pub fn propose_or_ask(ctx: &Ctx, p: &Proposal, ask: bool) -> anyhow::Result<String> {
    let sous = match ctx.caller()? {
        Some(a) if a.role == Role::Sous => a,
        _ => anyhow::bail!("only the tenant's sous proposes a cook (run it from the sous pane)"),
    };
    let tenant = sous
        .tenant
        .clone()
        .ok_or_else(|| anyhow::anyhow!("the sous has no tenant"))?;
    let (task, title, why) = (p.task.trim(), p.title.trim(), p.why.trim());
    if !super::safe_token(task) {
        anyhow::bail!("invalid task id {task:?}: use letters, digits and - . _ :");
    }
    if why.is_empty() {
        anyhow::bail!("say why a cook: --why \"...\"");
    }
    // A thread is checked now, so the human is never asked about one that cannot be hired.
    // Isolation: only a session that ran in this sous's tenant.
    let cook = match p.session.as_deref() {
        Some(id) => {
            let short = p
                .short
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("--session needs --short"))?;
            let short = crate::names::short(short)?;
            if let Some(r) = p.r#ref.as_deref() {
                crate::names::check_ref(r)?;
            }
            let s = super::adopt::locate(ctx, id)?;
            let owner = super::adopt::tenant_of(ctx.cfg, &s.cwd)?;
            if owner.id != tenant {
                anyhow::bail!(
                    "session {id} belongs to tenant {} (cwd {}), not {tenant}",
                    owner.id,
                    s.cwd.display()
                );
            }
            if let Some((t, other)) = ctx.ledger.pending_session(id)? {
                anyhow::bail!(
                    "session {id} is already assigned to {t}/{other}; one session, one cook"
                );
            }
            let name = crate::names::compose(p.r#ref.as_deref().unwrap_or(task), &short);
            Some((s, name))
        }
        None => None,
    };
    let allowed = !ask
        && ctx.cfg.allow(&tenant).contains(&crate::allow::Allow::Hire)
        && crate::gates::effective_autonomy(ctx.cfg, ctx.ledger, ctx.cfg.tenant(&tenant)?)
            == crate::config::Autonomy::Command;
    if allowed {
        match &cook {
            // The human is not there to close the old thread and answer again.
            Some((s, _)) => super::adopt::ensure_free(ctx, &s.id)?,
            None if ctx.ledger.has_assignment(&tenant, task, "human")? => {
                return Ok(format!(
                    "{task} is already assigned: {}",
                    hire_it(&tenant, task, false)
                ));
            }
            None => {}
        }
    }
    let lang = ctx.cfg.lang(&tenant);
    let options = lang.proposal_options();
    let thread = cook.as_ref().map(|(s, n)| (s.id.as_str(), n.as_str()));
    let p = Proposal {
        task: task.into(),
        title: title.into(),
        why: why.into(),
        ..p.clone()
    };
    let (qid, new) = ctx.ledger.file_proposal(
        &NewQuestion {
            tenant: tenant.clone(),
            agent_id: sous.id,
            kind: QKind::Proposal,
            text: lang.proposal_text(&tenant, task, title, why, thread),
            type_option: Some(options.len() as u8 + 1),
            options,
            raw: Some(serde_json::to_string(&p)?),
        },
        task,
        |l, qid| {
            l.log_event(
                "proposed",
                &serde_json::json!({
                    "tenant": tenant, "task": task, "question": qid, "allowed": allowed,
                }),
            )?;
            if !allowed {
                return Ok(());
            }
            l.mark_answered(qid, "hire (allowed)")?;
            match &cook {
                Some((s, name)) => {
                    l.add_session_assignment(&tenant, task, &s.id, s.kind, name, &s.cwd)?
                }
                None => l.add_assignment(&tenant, task, "human")?,
            }
            l.log_event(
                "assigned",
                &serde_json::json!({
                    "tenant": tenant, "task": task, "source": "human", "by": "allow",
                    "note": note(&p),
                    "session": cook.as_ref().map(|(s, _)| &s.id),
                    "name": cook.as_ref().map(|(_, n)| n),
                }),
            )
        },
    )?;
    if !new {
        return Ok(format!("{task} is already proposed: pass #{qid}"));
    }
    if allowed {
        return Ok(format!(
            "assigned {task} (the human allows hiring without asking; #{qid} is only the \
             record): {}",
            hire_it(&tenant, task, cook.is_some())
        ));
    }
    Ok(format!(
        "proposed {task}: pass #{qid}. Wait for the answer: \"assigned\" means hire; do no more than a few minutes of work on it meanwhile."
    ))
}

/// What the sous does with an assignment it got at once.
fn hire_it(tenant: &str, task: &str, thread: bool) -> String {
    if thread {
        format!(
            "bring the thread back now with `kitchen spawn --tenant {tenant} --task {task} \
             --title \"...\" --resume [--prompt-file <brief>]`."
        )
    } else {
        format!(
            "write a brief and staff it now with `kitchen spawn --tenant {tenant} --task {task} \
             ...`, or `--to <cook>` for a live cook already on this topic."
        )
    }
}

/// The assignment's note: the proposal's title and why.
fn note(p: &Proposal) -> String {
    if p.title.is_empty() {
        p.why.clone()
    } else {
        format!("{} — {}", p.title, p.why)
    }
}

/// The human's answer to a proposal. Recorded first; the sous is told after.
pub fn answer(ctx: &Ctx, q: &Question, reply: &Reply) -> anyhow::Result<String> {
    let p: Proposal = serde_json::from_str(q.raw.as_deref().unwrap_or_default())
        .map_err(|e| anyhow::anyhow!("question #{} holds no proposal: {e}", q.id))?;
    let task = &p.task;
    let (desc, text) = match reply {
        Reply::Option(1) => {
            let note = note(&p);
            // Assign first: a refused hire (say, the old thread still open) leaves the
            // question on the pass to answer again.
            let out = super::assign::assign_with(
                ctx,
                &super::assign::AssignArgs {
                    tenant: Some(&q.tenant),
                    task,
                    note: Some(&note),
                    session: p.session.as_deref(),
                    short: p.short.as_deref(),
                    r#ref: p.r#ref.as_deref(),
                },
            )?;
            ctx.ledger.mark_answered(q.id, "hire")?;
            return Ok(format!("#{}: hire; {out}", q.id));
        }
        Reply::Option(2) => (
            "do it yourself".to_string(),
            format!("The human answered your proposal of {task}: do it yourself, no cook."),
        ),
        Reply::Option(3) => (
            "not needed".to_string(),
            format!("The human answered your proposal of {task}: not needed. Drop it."),
        ),
        Reply::Text(t) => (
            format!("to sous: {t}"),
            format!("The human answered your proposal of {task}: {t}"),
        ),
        Reply::Option(n) => anyhow::bail!("option {n} out of range 1..=3"),
        Reply::Many { .. } => {
            anyhow::bail!("question #{} takes one answer: --option N or --text", q.id)
        }
    };
    ctx.ledger.mark_answered(q.id, &desc)?;
    let sous = ctx
        .ledger
        .agent(q.agent_id)?
        .filter(|a| a.closed_at.is_none())
        .or(ctx.ledger.sous_of(&q.tenant)?);
    let Some(sous) = sous else {
        return Ok(format!(
            "#{}: {desc}; no live sous in {} to tell",
            q.id, q.tenant
        ));
    };
    match ctx.prompt_or_queue(&sous, &ctx.sender()?, &text) {
        Ok(super::Delivery::Sent) => Ok(format!("#{}: {desc}; sous {} is told", q.id, q.tenant)),
        Ok(queued) => Ok(format!("#{}: {desc}{}", q.id, queued.sous_note())),
        Err(e) => {
            ctx.ledger.mark_delivery_failed(q.id)?;
            Err(e.context(format!("prompting sous {}", q.tenant)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::QStatus;

    fn proposed(k: &Kit) -> i64 {
        k.agent(Role::Sous, "ps");
        let out = propose(
            &k.ctx(Some("ps")),
            "T-7",
            "Fix the export",
            "touches three modules, an hour or more",
        )
        .unwrap();
        assert!(out.starts_with("proposed T-7: pass #"), "{out}");
        k.ledger
            .human_queue()
            .unwrap()
            .into_iter()
            .find(|q| q.kind == QKind::Proposal)
            .expect("on the pass")
            .id
    }

    #[test]
    fn only_the_sous_proposes() {
        let k = Kit::new();
        assert!(
            propose(&k.ctx(None), "T-7", "x", "y")
                .unwrap_err()
                .to_string()
                .contains("only the tenant's sous")
        );
        k.agent(Role::Cook, "p1");
        assert!(
            propose(&k.ctx(Some("p1")), "T-7", "x", "y").is_err(),
            "not a cook"
        );
        k.agent(Role::Sous, "ps");
        assert!(
            propose(&k.ctx(Some("ps")), "T-7", "x", " ")
                .unwrap_err()
                .to_string()
                .contains("--why")
        );
        assert!(
            propose(&k.ctx(Some("ps")), "T 7", "x", "y").is_err(),
            "a task id is one token"
        );
    }

    #[test]
    fn a_proposal_goes_on_the_pass_once() {
        let k = Kit::new();
        let qid = proposed(&k);
        let q = k.ledger.question(qid).unwrap().unwrap();
        assert_eq!(
            q.text,
            "sous t proposes a cook: T-7 Fix the export — touches three modules, an hour or more"
        );
        assert_eq!(
            q.options,
            vec!["Hire a cook", "Do it yourself", "Not needed"]
        );
        assert_eq!((q.owner.as_str(), q.type_option), ("human", Some(4)));
        let again = propose(&k.ctx(Some("ps")), "T-7", "Fix the export", "again").unwrap();
        assert_eq!(again, format!("T-7 is already proposed: pass #{qid}"));
        assert_eq!(k.ledger.events_of_kind("proposed").unwrap().len(), 1);
        assert!(
            !k.ledger.has_open_question(q.agent_id).unwrap(),
            "the sous's pane is not blocked by it"
        );
    }

    #[test]
    fn hire_assigns_the_task_as_the_human() {
        let k = Kit::new();
        let qid = proposed(&k);
        let out = crate::commands::answer::answer(&k.ctx(None), qid, Reply::Option(1)).unwrap();
        assert!(out.starts_with(&format!("#{qid}: hire; ")), "{out}");
        assert!(k.ledger.has_assignment("t", "T-7", "human").unwrap());
        let q = k.ledger.question(qid).unwrap().unwrap();
        assert_eq!(
            (q.status, q.answer.as_deref()),
            (QStatus::Answered, Some("hire"))
        );
        assert_eq!(
            k.api.count("send_keys"),
            0,
            "nothing is typed into the sous pane"
        );
        // The sous then hires it: the gate sees the human's assignment.
        let t = k.cfg.tenant("t").unwrap();
        let sous = k.ledger.sous_of("t").unwrap().unwrap();
        assert_eq!(
            crate::gates::check_spawn(
                &k.cfg,
                &k.ledger,
                t,
                Some(&sous),
                "T-7",
                false,
                false,
                false
            ),
            Ok(())
        );
    }

    #[test]
    fn the_other_answers_tell_the_sous() {
        for (reply, desc, says) in [
            (
                Reply::Option(2),
                "do it yourself",
                "do it yourself, no cook",
            ),
            (Reply::Option(3), "not needed", "not needed. Drop it."),
            (
                Reply::Text("ask Nick first".into()),
                "to sous: ask Nick first",
                "T-7: ask Nick first",
            ),
        ] {
            let k = Kit::new();
            let qid = proposed(&k);
            crate::commands::answer::answer(&k.ctx(None), qid, reply).unwrap();
            let q = k.ledger.question(qid).unwrap().unwrap();
            assert_eq!(
                (q.status, q.answer.as_deref()),
                (QStatus::Answered, Some(desc))
            );
            assert!(!k.ledger.has_assignment("t", "T-7", "human").unwrap());
            assert!(
                k.api
                    .calls()
                    .iter()
                    .any(|c| c.starts_with("agent_prompt ps") && c.contains(says)),
                "{:#?}",
                k.api.calls()
            );
        }
    }

    #[test]
    fn an_answer_for_a_sous_in_a_dialog_is_queued() {
        let k = Kit::new();
        let qid = proposed(&k);
        k.api.set_status("ps", crate::herdr::AgentStatus::Blocked);
        let out = crate::commands::answer::answer(&k.ctx(None), qid, Reply::Option(2)).unwrap();
        assert!(out.contains("queued"), "{out}");
        assert_eq!(k.ledger.queued_prompts(None).unwrap().len(), 1);
        assert_eq!(
            k.ledger.question(qid).unwrap().unwrap().status,
            QStatus::Answered
        );
    }

    /// A transcript for session `id` that ran in the root of the kit's tenant `t`.
    fn session(k: &Kit, id: &str) {
        let dir = k.dir.path().join("projects").join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let line = serde_json::json!({"cwd": k.cfg.tenants[0].root.to_string_lossy()}).to_string();
        std::fs::write(dir.join(format!("{id}.jsonl")), line).unwrap();
    }

    fn thread(session: &str, short: &str) -> Proposal {
        Proposal {
            task: "dia-reviews".into(),
            title: "".into(),
            why: "bring back the cook".into(),
            session: Some(session.into()),
            short: Some(short.into()),
            r#ref: Some("ACME-3651".into()),
        }
    }

    #[test]
    fn hire_on_a_thread_proposal_hands_over_the_session() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        session(&k, "s-1");
        let out = propose_with(&k.ctx(Some("ps")), &thread("s-1", "stock flip")).unwrap();
        assert!(out.starts_with("proposed dia-reviews: pass #"), "{out}");
        let q = k
            .ledger
            .human_queue()
            .unwrap()
            .into_iter()
            .find(|q| q.kind == QKind::Proposal)
            .unwrap();
        assert!(
            q.text
                .contains("existing thread s-1, cook ACME-3651 stock-flip"),
            "{}",
            q.text
        );
        let out = crate::commands::answer::answer(&k.ctx(None), q.id, Reply::Option(1)).unwrap();
        assert!(out.contains("session s-1"), "{out}");
        let a = k
            .ledger
            .session_assignment("t", "dia-reviews")
            .unwrap()
            .expect("a session assignment");
        assert_eq!(
            (a.session_id.as_str(), a.cook_name.as_str()),
            ("s-1", "ACME-3651 stock-flip")
        );
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("agent_prompt ps") && c.contains("--resume")),
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn a_thread_proposal_is_checked_when_filed() {
        let mut k = Kit::new();
        let mut u = k.cfg.tenants[0].clone();
        u.id = "u".into();
        u.root = k.dir.path().join("repo-u");
        k.cfg.tenants.push(u);
        k.agent(Role::Sous, "ps");
        session(&k, "s-1");
        let no_short = Proposal {
            short: None,
            ..thread("s-1", "x")
        };
        assert!(
            propose_with(&k.ctx(Some("ps")), &no_short)
                .unwrap_err()
                .to_string()
                .contains("--short")
        );
        assert!(
            propose_with(&k.ctx(Some("ps")), &thread("nope", "x")).is_err(),
            "an unknown session"
        );
        // Another tenant's sous may not take this tenant's thread.
        k.api.add_pane("pu", "w2", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Sous),
                pane_id: "pu".into(),
                name: "sous-u".into(),
                ..Default::default()
            })
            .unwrap();
        let e = propose_with(&k.ctx(Some("pu")), &thread("s-1", "x"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("belongs to tenant t"), "{e}");
        assert!(k.ledger.human_queue().unwrap().is_empty());
    }

    fn allowed() -> Kit {
        let mut k = Kit::new();
        k.cfg.defaults.allow = vec![crate::allow::Allow::Hire];
        k.agent(Role::Sous, "ps");
        k
    }

    #[test]
    fn with_hire_allowed_a_proposal_is_assigned_at_once() {
        let k = allowed();
        let ctx = k.ctx(Some("ps"));
        let out = propose(&ctx, "T-7", "Fix the export", "an hour").unwrap();
        assert!(
            out.starts_with("assigned T-7") && out.contains("kitchen spawn --tenant t --task T-7"),
            "{out}"
        );
        assert!(
            k.ledger.human_queue().unwrap().is_empty(),
            "not on the pass"
        );
        let q = k.ledger.question(1).unwrap().unwrap();
        assert_eq!(
            (q.status, q.answer.as_deref()),
            (QStatus::Answered, Some("hire (allowed)")),
            "the record stays"
        );
        let e = &k.ledger.events_of_kind("proposed").unwrap()[0];
        assert!(format!("{e:?}").contains("allowed"), "{e:?}");
        assert_eq!(k.ledger.events_of_kind("assigned").unwrap().len(), 1);
        let sous = k.ledger.sous_of("t").unwrap().unwrap();
        let t = k.cfg.tenant("t").unwrap();
        assert_eq!(
            crate::gates::check_spawn(
                &k.cfg,
                &k.ledger,
                t,
                Some(&sous),
                "T-7",
                false,
                false,
                false
            ),
            Ok(())
        );
        assert_eq!(k.api.count("agent_prompt"), 0, "the sous reads the output");

        // Again before the hire: the same assignment, not a second one.
        let again = propose(&ctx, "T-7", "Fix the export", "an hour").unwrap();
        assert!(again.starts_with("T-7 is already assigned"), "{again}");
        assert_eq!(k.ledger.events_of_kind("assigned").unwrap().len(), 1);
    }

    #[test]
    fn ask_puts_an_allowed_hire_on_the_pass() {
        let k = allowed();
        let p = Proposal {
            task: "T-7".into(),
            title: "My idea".into(),
            why: "nobody asked for it".into(),
            session: None,
            short: None,
            r#ref: None,
        };
        let out = propose_or_ask(&k.ctx(Some("ps")), &p, true).unwrap();
        assert!(out.starts_with("proposed T-7: pass #"), "{out}");
        assert!(!k.ledger.has_assignment("t", "T-7", "human").unwrap());
        // The human has not answered it: proposing it again without --ask is no way around.
        let out = propose_with(&k.ctx(Some("ps")), &p).unwrap();
        assert!(out.starts_with("T-7 is already proposed"), "{out}");
        assert!(!k.ledger.has_assignment("t", "T-7", "human").unwrap());
    }

    #[test]
    fn hire_is_for_command_autonomy_only() {
        let k = allowed();
        k.ledger
            .set_autonomy_override("t", crate::config::Autonomy::Plan)
            .unwrap();
        let out = propose(&k.ctx(Some("ps")), "T-7", "x", "y").unwrap();
        assert!(out.starts_with("proposed T-7: pass #"), "{out}");
    }

    #[test]
    fn an_allowed_thread_is_handed_over_unless_it_is_open() {
        let k = allowed();
        session(&k, "s-1");
        k.api.add_pane("px", "w1", crate::herdr::AgentStatus::Idle);
        k.api.set_session("px", "id", "s-1");
        let e = propose_with(&k.ctx(Some("ps")), &thread("s-1", "stock flip"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("close it first"), "{e}");
        assert!(k.ledger.question(1).unwrap().is_none(), "nothing recorded");

        k.api.set_agent("px", None);
        let out = propose_with(&k.ctx(Some("ps")), &thread("s-1", "stock flip")).unwrap();
        assert!(out.contains("--resume"), "{out}");
        let a = k
            .ledger
            .session_assignment("t", "dia-reviews")
            .unwrap()
            .expect("a session assignment");
        assert_eq!(
            (a.session_id.as_str(), a.cook_name.as_str()),
            ("s-1", "ACME-3651 stock-flip")
        );
    }

    #[test]
    fn a_failed_hire_leaves_the_proposal_open() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        session(&k, "s-1");
        propose_with(&k.ctx(Some("ps")), &thread("s-1", "flip")).unwrap();
        let q = k
            .ledger
            .human_queue()
            .unwrap()
            .into_iter()
            .find(|q| q.kind == QKind::Proposal)
            .unwrap();
        // The old thread is still open: the hire is refused and the question stays.
        k.api.add_pane("px", "w1", crate::herdr::AgentStatus::Idle);
        k.api.set_session("px", "id", "s-1");
        assert!(crate::commands::answer::answer(&k.ctx(None), q.id, Reply::Option(1)).is_err());
        assert_eq!(
            k.ledger.question(q.id).unwrap().unwrap().status,
            QStatus::Open
        );
    }

    #[test]
    fn insert_question_refuses_a_proposal() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let q = NewQuestion {
            tenant: "t".into(),
            agent_id: sous,
            kind: QKind::Proposal,
            text: "x".into(),
            options: vec![],
            type_option: None,
            raw: None,
        };
        assert!(k.ledger.open_question(q).is_err());
    }
}
