//! `kitchen assign`: the human hands a task to a tenant's sous.

use super::Ctx;

/// `note` describes the task for the sous: needed when `task` is a free-form slug rather
/// than a tracker id.
///
/// Human-only (the chef may act for the human). Always a `human` assignment: `plan`
/// assignments come only from approving a staffing plan on the pass.
pub fn assign(ctx: &Ctx, tenant: &str, task: &str, note: Option<&str>) -> anyhow::Result<String> {
    assign_with(
        ctx,
        &AssignArgs {
            tenant: Some(tenant),
            task,
            note,
            session: None,
            short: None,
            r#ref: None,
        },
    )
}

/// `kitchen assign` options. With `session` (and its cook `name`) the task hands over an
/// existing Claude session; the tenant may then be left out: it is the session's.
#[derive(Clone, Copy)]
pub struct AssignArgs<'a> {
    pub tenant: Option<&'a str>,
    pub task: &'a str,
    pub note: Option<&'a str>,
    pub session: Option<&'a str>,
    /// The adopted cook's short; with `ref` (else the task) it names the cook.
    pub short: Option<&'a str>,
    pub r#ref: Option<&'a str>,
}

/// What the human typed (the board's `A`, `kitchen assign`): a task id goes on as is, a bare
/// number takes the tenant's `task_prefix`, anything else (a link, a phrase) becomes an
/// `intake-N` task the sous resolves (spec 2026-12-12-kitchen-intake).
pub fn assign_typed(ctx: &Ctx, a: &AssignArgs) -> anyhow::Result<String> {
    use crate::intake::Word;
    ctx.require_human_or_chef()?;
    match crate::intake::classify(a.task) {
        Word::Id(_) => assign_with(ctx, a),
        Word::Number(n) => {
            let t = tenant_for(ctx, a)?;
            match &t.task_prefix {
                Some(p) => assign_with(
                    ctx,
                    &AssignArgs {
                        task: &format!("{p}-{n}"),
                        ..*a
                    },
                ),
                None if a.session.is_some() => anyhow::bail!(
                    "tenant {} has no task_prefix: pass the full task id, not {n}, with --session",
                    t.id
                ),
                None => intake(ctx, a, &t.id),
            }
        }
        Word::Other if a.session.is_some() => anyhow::bail!(
            "--session needs a task id or a slug (ACME-123, logs-cleanup), not {:?}",
            a.task
        ),
        Word::Other => intake(ctx, a, &tenant_for(ctx, a)?.id),
    }
}

/// The tenant an assignment goes to: `--tenant`, else the adopted session's.
fn tenant_for<'c>(ctx: &Ctx<'c>, a: &AssignArgs) -> anyhow::Result<&'c crate::config::Tenant> {
    match (a.tenant, a.session) {
        (Some(t), _) => ctx.cfg.tenant(t),
        (None, Some(id)) => super::adopt::tenant_of(ctx.cfg, &super::adopt::locate(ctx, id)?.cwd),
        (None, None) => anyhow::bail!("pass --tenant"),
    }
}

/// Records the typed text as task `intake-N` and asks the sous to make it a real task.
fn intake(ctx: &Ctx, a: &AssignArgs, tenant: &str) -> anyhow::Result<String> {
    let id = ctx.ledger.next_intake(tenant)?;
    let text = match a.note {
        Some(n) if !n.trim().is_empty() => format!("{} {}", a.task, n.trim()),
        _ => a.task.to_string(),
    };
    record(
        ctx,
        &AssignArgs {
            tenant: Some(tenant),
            task: &id,
            note: Some(&text),
            ..*a
        },
        true,
    )
}

pub fn assign_with(ctx: &Ctx, a: &AssignArgs) -> anyhow::Result<String> {
    record(ctx, a, false)
}

/// Records the assignment and tells the sous; `intake`: the note is what the human typed in
/// place of a task id.
fn record(ctx: &Ctx, a: &AssignArgs, intake: bool) -> anyhow::Result<String> {
    ctx.require_human_or_chef()?;
    let task = a.task;
    let adopted = match a.session {
        Some(id) => {
            let short = a
                .short
                .ok_or_else(|| anyhow::anyhow!("--session needs --short"))?;
            let short = crate::names::short(short)?;
            if let Some(r) = a.r#ref {
                crate::names::check_ref(r)?;
            }
            let name = crate::names::compose(a.r#ref.unwrap_or(task), &short);
            let s = super::adopt::locate(ctx, id)?;
            let owner = super::adopt::tenant_of(ctx.cfg, &s.cwd)?;
            if let Some(t) = a.tenant
                && t != owner.id
            {
                anyhow::bail!(
                    "session {id} belongs to tenant {} (cwd {}), not {t}",
                    owner.id,
                    s.cwd.display()
                );
            }
            super::adopt::ensure_free(ctx, id)?;
            if let Some((tenant, task)) = ctx.ledger.pending_session(id)? {
                anyhow::bail!(
                    "session {id} is already assigned to {tenant}/{task}; one session, one cook"
                );
            }
            Some((s, name, owner))
        }
        None => None,
    };
    let t = match (a.tenant, &adopted) {
        (_, Some((_, _, owner))) => *owner,
        (Some(t), None) => ctx.cfg.tenant(t)?,
        (None, None) => anyhow::bail!("pass --tenant"),
    };
    let adopted = adopted.map(|(s, name, _)| (s, name));
    let note = a.note;
    match &adopted {
        Some((s, name)) => ctx
            .ledger
            .add_session_assignment(&t.id, task, &s.id, s.kind, name, &s.cwd)?,
        None => ctx.ledger.add_assignment(&t.id, task, "human")?,
    }
    ctx.ledger.log_event(
        "assigned",
        &serde_json::json!({
            "tenant": t.id, "task": task, "source": "human", "note": note,
            "session": adopted.as_ref().map(|(s, _)| &s.id),
            "name": adopted.as_ref().map(|(_, n)| n),
        }),
    )?;
    let mut out = format!("assigned {task} to {}", t.id);
    if intake {
        out.push_str(" (not a task id: the sous makes it a task)");
    }
    if let Some((s, name)) = &adopted {
        out.push_str(&format!(" (session {}, cook {name})", s.id));
    }
    if let Some(sous) = ctx.ledger.sous_of(&t.id)? {
        let mut msg = match &adopted {
            None if intake => format!(
                "The human assigned something that is not a task id: \"{}\". Kitchen recorded it \
                 as task {task}. Find out what it is (open the link with your tools: a Slack \
                 thread, a Sentry issue, a page), create a tracker task for it per this repo's \
                 rules (no tracker: a short slug), then hire a cook with `kitchen spawn --tenant \
                 {} --task {task} --ref <the new task id> --short \"...\" ...`, or hand it with \
                 `--to <cook>` (also with `--ref`) to a live cook already on this topic. The \
                 assignment is the human's yes: no `kitchen propose`. Not this tenant's work: \
                 `kitchen decline --task {task} --why \"...\"`.",
                note.unwrap_or_default(),
                t.id
            ),
            None => format!(
                "The human assigned {task} to you. Fetch it with your tracker skill, write a brief \
                 file and hire a cook with `kitchen spawn --tenant {} --task {task} ...`, or hand \
                 it with `--to <cook>` to a live cook already on this topic. Not this tenant's \
                 work: `kitchen decline --task {task} --why \"...\"`.",
                t.id
            ),
            Some((s, name)) => format!(
                "The human assigned {task} to you as an existing thread: session {}, cook name \
                 {name}. Do not fetch the task or write a full brief. Optionally write a short \
                 brief (constraints, Knowledge entry points), then run `kitchen spawn --tenant {} \
                 --task {task} --title \"...\" --resume [--prompt-file <brief>]`.",
                s.id, t.id
            ),
        };
        if let Some(n) = note.filter(|_| !intake) {
            msg.push_str(&format!(" Task description from the human: {n}"));
        }
        match ctx.prompt_or_queue(&sous, &ctx.sender()?, &msg) {
            Ok(super::Delivery::Sent) => out.push_str("; sous notified"),
            Ok(super::Delivery::Queued) => out.push_str(
                "; the sous waits on a dialog: the message is queued until it is answered",
            ),
            Err(e) => out.push_str(&format!("; could not prompt the sous: {e:#}")),
        }
    } else {
        out.push_str(&format!(
            "; no sous running (kitchen start-sous --tenant {})",
            t.id
        ));
    }
    if adopted.is_some() {
        out.push_str("; close the old thread before the sous hires");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;

    fn typed(k: &Kit, task: &str, note: Option<&str>) -> anyhow::Result<String> {
        assign_typed(
            &k.ctx(None),
            &AssignArgs {
                tenant: Some("t"),
                task,
                note,
                session: None,
                short: None,
                r#ref: None,
            },
        )
    }

    fn sous_prompt(k: &Kit) -> String {
        k.api
            .calls()
            .into_iter()
            .rfind(|c| c.starts_with("agent_prompt ps"))
            .unwrap_or_default()
    }

    #[test]
    fn a_link_becomes_an_intake_task_the_sous_resolves() {
        let k = Kit::new();
        k.agent(crate::ledger::Role::Sous, "ps");
        let url = "https://x.slack.com/archives/C1/p17?thread_ts=1.2";
        let out = typed(&k, url, Some("openai key alert")).unwrap();
        assert!(out.contains("intake-1"), "{out}");
        assert!(k.ledger.has_assignment("t", "intake-1", "human").unwrap());
        let p = sous_prompt(&k);
        assert!(p.contains("not a task id"), "{p}");
        assert!(
            p.contains(&format!("{url} openai key alert")),
            "the whole text: {p}"
        );
        assert!(p.contains("--task intake-1") && p.contains("--ref"), "{p}");
        // The next one gets the next number.
        typed(&k, "fix", Some("the openai alert")).unwrap();
        assert!(k.ledger.has_assignment("t", "intake-2", "human").unwrap());
    }

    #[test]
    fn a_bare_number_takes_the_tenant_prefix_or_goes_to_intake() {
        let mut k = Kit::new();
        k.agent(crate::ledger::Role::Sous, "ps");
        typed(&k, "123", None).unwrap();
        assert!(
            k.ledger.has_assignment("t", "intake-1", "human").unwrap(),
            "no prefix: the sous finds the id"
        );
        assert!(sous_prompt(&k).contains("123"));
        k.cfg.tenants[0].task_prefix = Some("ACME".into());
        let out = typed(&k, "124", Some("note")).unwrap();
        assert!(out.contains("ACME-124"), "{out}");
        assert!(k.ledger.has_assignment("t", "ACME-124", "human").unwrap());
        assert!(!sous_prompt(&k).contains("not a task id"));
    }

    #[test]
    fn an_adopted_thread_needs_a_task_id() {
        let k = Kit::new();
        let e = assign_typed(
            &k.ctx(None),
            &AssignArgs {
                tenant: Some("t"),
                task: "https://x/y",
                note: None,
                session: Some("s1"),
                short: Some("key alert"),
                r#ref: None,
            },
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("slug"), "{e}");
    }

    #[test]
    fn assign_passes_the_note_to_the_sous() {
        let k = Kit::new();
        k.agent(crate::ledger::Role::Sous, "ps");
        assign(
            &k.ctx(None),
            "t",
            "logs-cleanup",
            Some("Rotate the bot logs weekly"),
        )
        .unwrap();
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("agent_prompt ps")
                    && c.contains("Rotate the bot logs weekly")),
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn an_assignment_to_a_sous_in_a_dialog_waits_for_it() {
        // Found live: acme's sous waited on the pass, the board's `A` said nothing and the
        // note was lost.
        let k = Kit::new();
        let sous = k.agent(crate::ledger::Role::Sous, "ps");
        k.api.set_status("ps", crate::herdr::AgentStatus::Blocked);
        let out = assign(&k.ctx(None), "t", "T-7", Some("fix the docs")).unwrap();
        assert!(out.contains("queued"), "{out}");
        assert!(k.ledger.has_assignment("t", "T-7", "human").unwrap());
        let q = k.ledger.queued_prompts(Some(sous)).unwrap();
        assert_eq!(q.len(), 1);
        assert!(
            q[0].text.contains("T-7") && q[0].text.contains("fix the docs"),
            "{}",
            q[0].text
        );
        assert_eq!(k.api.count("agent_prompt"), 0);
    }

    #[test]
    fn assign_records_assignment_and_prompts_sous() {
        let k = Kit::new();
        k.agent(crate::ledger::Role::Sous, "ps");
        assign(&k.ctx(None), "t", "T-7", None).unwrap();
        assert!(k.ledger.has_assignment("t", "T-7", "human").unwrap());
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("agent_prompt ps") && c.contains("T-7")),
            "{:#?}",
            k.api.calls()
        );
        // The sous may hand it to a cook already on the topic instead of hiring.
        assert!(
            k.api
                .calls()
                .iter()
                .any(|c| c.starts_with("agent_prompt ps") && c.contains("--to <cook>")),
            "{:#?}",
            k.api.calls()
        );
    }

    #[test]
    fn assign_rejects_unknown_tenant() {
        let k = Kit::new();
        assert!(assign(&k.ctx(None), "nope", "T-1", None).is_err());
    }

    #[test]
    fn assign_from_a_tenant_agent_is_refused_but_the_chef_may() {
        let k = Kit::new();
        k.agent(crate::ledger::Role::Sous, "ps");
        k.agent(crate::ledger::Role::Chef, "pc");
        let err = assign(&k.ctx(Some("ps")), "t", "T-1", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("only the human"), "{err}");
        assert!(!k.ledger.has_assignment("t", "T-1", "human").unwrap());
        assign(&k.ctx(Some("pc")), "t", "T-1", None).unwrap();
        assert!(k.ledger.has_assignment("t", "T-1", "human").unwrap());
    }

    /// A transcript for session `id` that ran in the tenant root.
    fn session(k: &Kit, id: &str) {
        let dir = k.dir.path().join("projects").join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let line = serde_json::json!({"cwd": k.cfg.tenants[0].root.to_string_lossy()}).to_string();
        std::fs::write(dir.join(format!("{id}.jsonl")), line).unwrap();
    }

    fn args<'a>(tenant: Option<&'a str>, session: &'a str, short: &'a str) -> AssignArgs<'a> {
        AssignArgs {
            tenant,
            task: "T-9",
            note: None,
            session: Some(session),
            short: Some(short),
            r#ref: None,
        }
    }

    #[test]
    fn adopt_records_the_session_kind() {
        let k = Kit::new();
        session(&k, "s-1");
        assign_with(&k.ctx(None), &args(Some("t"), "s-1", "umbrella")).unwrap();
        assert_eq!(
            k.ledger
                .session_assignment("t", "T-9")
                .unwrap()
                .unwrap()
                .kind,
            "claude"
        );
    }

    #[test]
    fn assign_session_composes_the_name() {
        let k = Kit::new();
        session(&k, "s-1");
        let a = AssignArgs {
            r#ref: Some("X-1"),
            ..args(Some("t"), "s-1", "Umbrella")
        };
        assign_with(&k.ctx(None), &a).unwrap();
        assert_eq!(
            k.ledger
                .session_assignment("t", "T-9")
                .unwrap()
                .unwrap()
                .cook_name,
            "X-1 umbrella"
        );
    }

    #[test]
    fn assign_with_session_stores_it_and_tells_the_sous() {
        let k = Kit::new();
        k.agent(crate::ledger::Role::Sous, "ps");
        session(&k, "s-1");
        let out = assign_with(&k.ctx(None), &args(Some("t"), "s-1", "umbrella")).unwrap();
        assert!(out.contains("close the old thread"), "{out}");
        let a = k
            .ledger
            .session_assignment("t", "T-9")
            .unwrap()
            .expect("row");
        assert_eq!(
            (a.session_id.as_str(), a.cook_name.as_str()),
            ("s-1", "T-9 umbrella")
        );
        assert_eq!(a.cwd, k.cfg.tenants[0].root);
        let calls = k.api.calls();
        let p = calls
            .iter()
            .find(|c| c.starts_with("agent_prompt ps"))
            .expect("sous prompted");
        for s in [
            "existing thread",
            "s-1",
            "umbrella",
            "kitchen spawn --tenant t --task T-9",
            "--resume",
        ] {
            assert!(p.contains(s), "{s}: {p}");
        }
    }

    #[test]
    fn assign_with_session_infers_the_tenant() {
        let k = Kit::new();
        session(&k, "s-1");
        let out = assign_with(&k.ctx(None), &args(None, "s-1", "umbrella")).unwrap();
        assert!(out.contains("to t"), "{out}");
        assert!(k.ledger.session_assignment("t", "T-9").unwrap().is_some());
    }

    #[test]
    fn assign_with_session_refuses_a_tenant_mismatch() {
        let mut k = Kit::new();
        let mut u = k.cfg.tenants[0].clone();
        u.id = "u".into();
        u.root = k.dir.path().join("repo-u");
        k.cfg.tenants.push(u);
        session(&k, "s-1");
        let e = assign_with(&k.ctx(None), &args(Some("u"), "s-1", "umbrella"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("belongs to tenant t"), "{e}");
        assert!(k.ledger.session_assignment("u", "T-9").unwrap().is_none());
    }

    #[test]
    fn assign_with_session_refuses_an_open_session() {
        let k = Kit::new();
        session(&k, "s-1");
        k.api.add_pane("px", "w1", crate::herdr::AgentStatus::Idle);
        k.api.set_session("px", "id", "s-1");
        let e = assign_with(&k.ctx(None), &args(None, "s-1", "umbrella"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("close it first"), "{e}");
    }

    #[test]
    fn assign_refuses_a_session_already_assigned() {
        let k = Kit::new();
        session(&k, "s-1");
        assign_with(&k.ctx(None), &args(None, "s-1", "umbrella")).unwrap();
        let again = AssignArgs {
            task: "T-10",
            ..args(None, "s-1", "other")
        };
        let e = assign_with(&k.ctx(None), &again).unwrap_err().to_string();
        assert!(e.contains("already assigned") && e.contains("T-9"), "{e}");
    }

    #[test]
    fn assign_with_a_bad_cook_name_is_refused() {
        let k = Kit::new();
        session(&k, "s-1");
        let e = assign_with(&k.ctx(None), &args(None, "s-1", "one two three four five"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("--short"), "{e}");
        let a = AssignArgs {
            r#ref: Some("a b"),
            ..args(None, "s-1", "ok")
        };
        let e = assign_with(&k.ctx(None), &a).unwrap_err().to_string();
        assert!(e.contains("--ref"), "{e}");
    }

    #[test]
    fn assign_without_session_needs_a_tenant() {
        let k = Kit::new();
        let a = AssignArgs {
            tenant: None,
            task: "T-9",
            note: None,
            session: None,
            short: None,
            r#ref: None,
        };
        let e = assign_with(&k.ctx(None), &a).unwrap_err().to_string();
        assert!(e.contains("pass --tenant"), "{e}");
    }

    #[test]
    fn assign_with_session_is_refused_from_a_tenant_agent() {
        let k = Kit::new();
        k.agent(crate::ledger::Role::Sous, "ps");
        session(&k, "s-1");
        let e = assign_with(&k.ctx(Some("ps")), &args(None, "s-1", "umbrella"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("only the human"), "{e}");
    }
}
