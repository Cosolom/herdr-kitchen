//! `kitchen answer` / `kitchen open`: deliver a human answer to a waiting agent.

use super::{Ctx, exit};
use crate::herdr::AgentStatus;
use crate::ledger::QKind;

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Option(u8),
    Text(String),
    /// A multiSelect dialog: the options to check (others unchecked) and the text for its
    /// free-text row, then Submit.
    Many {
        options: Vec<u8>,
        text: Option<String>,
    },
}

/// Pause after each key in a multiSelect dialog: Claude Code drops a digit that arrives
/// right behind another (seen in the lab: of `1 3 4` sent at once only `1` toggled).
const KEY_GAP_MS: u64 = if cfg!(test) { 0 } else { 300 };

/// How long to wait for the pane to leave `blocked` after the keys were sent.
pub const DELIVERY_TIMEOUT_MS: u64 = 10_000;

/// One wait of `wait_taken`; between two the screen is read for the dialog's next tab.
const DELIVERY_POLL_MS: u64 = 200;

/// Exit code when the answer was sent but the agent is still waiting.
pub const UNDELIVERED: i32 = 2;

/// Pause between a typed answer and its Enter. Claude Code takes an Enter that arrives
/// right behind a long text for part of a paste and inserts a new line (seen in the lab
/// with a 90-character Russian answer; 500 ms submits it).
const PASTE_SETTLE_MS: u64 = if cfg!(test) { 0 } else { 500 };

/// One wait for a typed text to appear on the screen, and how many of them at most (3 s).
const SHOWN_POLL_MS: u64 = if cfg!(test) { 0 } else { 100 };
const SHOWN_POLLS: usize = 30;

/// How many times Enter is pressed at most for one typed answer.
const MAX_ENTERS: usize = 3;

/// Wait until the agent has drawn the text just typed, then `PASTE_SETTLE_MS` more: a busy
/// Claude Code may draw a long text only after a second, and an Enter sent before that is a new
/// line in the field (found live; seen in the lab with a 220-character answer). A text never
/// seen (the agent folds it) ends the wait too.
fn settle_typed(ctx: &Ctx, pane: &str, text: &str) {
    let bare = |s: &str| {
        s.chars()
            .filter(|c| !c.is_whitespace())
            .collect::<Vec<char>>()
    };
    // The end of the text, without white space: the screen wraps it anywhere.
    let all = bare(text);
    let tail: String = all[all.len().saturating_sub(20)..].iter().collect();
    for _ in 0..SHOWN_POLLS {
        let shown = ctx
            .api
            .read_visible(pane, crate::bus::CAPTURE_LINES)
            .is_ok_and(|s| bare(&s).iter().collect::<String>().contains(&tail));
        if shown {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(SHOWN_POLL_MS));
    }
    std::thread::sleep(std::time::Duration::from_millis(PASTE_SETTLE_MS));
}

/// The new lines at the end of the draft in the dialog's text field.
fn draft_breaks(ctx: &Ctx, agent: &crate::ledger::Agent) -> usize {
    let screen = ctx
        .api
        .read_visible(&agent.pane_id, crate::bus::CAPTURE_LINES)
        .unwrap_or_default();
    match crate::agent::parse_screen(&agent.kind, &screen) {
        crate::dialog::Parsed::Dialog(d) => d.draft_breaks,
        crate::dialog::Parsed::Raw(_) => 0,
    }
}

/// The dialog's free-text field is focused with a draft in it (an earlier answer's Enter
/// became a new line). An unreadable screen counts as no draft.
/// Else the screen rows the draft takes.
fn field_draft(ctx: &Ctx, agent: &crate::ledger::Agent) -> Option<usize> {
    let s = ctx
        .api
        .read_visible(&agent.pane_id, crate::bus::CAPTURE_LINES)
        .ok()?;
    match crate::agent::parse_screen(&agent.kind, &s) {
        crate::dialog::Parsed::Dialog(d) if d.editing => Some(d.draft_rows),
        _ => None,
    }
}

/// The pane shows another dialog than the one `q` was read from (the agent moved on, or the
/// pass is stale): no key may go to it. The old question closes, the screen's dialog goes on
/// the pass, and the answer is refused. A screen with no dialog on it is left to the
/// delivery check, as before.
fn dialog_still_there(
    ctx: &Ctx,
    agent: &crate::ledger::Agent,
    q: &crate::ledger::Question,
) -> anyhow::Result<()> {
    if !matches!(q.kind, QKind::Dialog | QKind::Multi) {
        return Ok(());
    }
    let Some(d) = crate::agent::of(agent).dialog() else {
        return Ok(());
    };
    let Ok(screen) = ctx
        .api
        .read_visible(&agent.pane_id, crate::bus::CAPTURE_LINES)
    else {
        return Ok(());
    };
    let parsed = d.parse(&screen);
    if !matches!(parsed, crate::dialog::Parsed::Dialog(_)) || d.still(&screen, q) {
        return Ok(());
    }
    ctx.ledger.close_question(q.id, "dialog_changed")?;
    let id = ctx.ledger.open_question(crate::bus::new_question(
        q.tenant.clone(),
        agent.id,
        &parsed,
    ))?;
    ctx.ledger.log_event(
        "question_reread",
        &serde_json::json!({"id": q.id, "agent": agent.id, "next": id}),
    )?;
    anyhow::bail!(
        "the dialog changed: {} asks something else now (question #{id}); nothing was sent",
        agent.name
    )
}

/// An `ask` (`kitchen ask`): no key goes to the pane. The answer is queued for the session and
/// task the agent asked in, and the bus delivers it to that conversation only. Only an open
/// `ask` takes an answer; one back on the pass is resent, handed or dropped there.
fn answer_ask(
    ctx: &Ctx,
    q: &crate::ledger::Question,
    reply: &Reply,
    desc: &str,
) -> anyhow::Result<String> {
    let label = |n: u8| {
        q.options
            .get(usize::from(n) - 1)
            .cloned()
            .unwrap_or_default()
    };
    let said = match reply {
        Reply::Option(n) => label(*n),
        Reply::Text(t) => t.clone(),
        Reply::Many { options, text } => {
            let picked: Vec<String> = options.iter().map(|&n| label(n)).collect();
            match (picked.is_empty(), text) {
                (false, Some(t)) => format!("{}. {t}", picked.join("; ")),
                (false, None) => picked.join("; "),
                (true, Some(t)) => t.clone(),
                (true, None) => String::new(),
            }
        }
    };
    let title = q.text.lines().next().unwrap_or_default();
    let prompt = format!("Answer to #{} ({title}): {said}", q.id);
    ctx.ledger.answer_ask(q.id, desc, &prompt)?;
    ctx.ledger.log_event(
        "ask_answered",
        &serde_json::json!({"id": q.id, "agent": q.agent_id}),
    )?;
    Ok(format!(
        "#{}: {desc}; the answer goes to the agent once it rests",
        q.id
    ))
}

/// Tenant isolation: an agent pane may only act on its own tenant's questions.
/// The human (no kitchen pane) and the chef may act on any.
pub(crate) fn load_question(ctx: &Ctx, qid: i64) -> anyhow::Result<crate::ledger::Question> {
    let q = ctx
        .ledger
        .question(qid)?
        .ok_or_else(|| anyhow::anyhow!("no question #{qid}"))?;
    if let Some(caller) = ctx.caller()?
        && caller.role != crate::ledger::Role::Chef
        && caller.tenant.as_deref() != Some(q.tenant.as_str())
    {
        anyhow::bail!(
            "question #{qid} belongs to tenant {}; not yours to answer",
            q.tenant
        );
    }
    Ok(q)
}

pub fn answer(ctx: &Ctx, qid: i64, reply: Reply) -> anyhow::Result<String> {
    let q = load_question(ctx, qid)?;
    if !q.status.is_open() {
        anyhow::bail!("question already closed: #{qid}");
    }
    // Its answer is kept; only the human decides what becomes of it, on the pass.
    if q.kind == QKind::Ask && q.status == crate::ledger::QStatus::DeliveryFailed {
        anyhow::bail!(
            "#{qid} was answered and came back undelivered: resend it, hand it to the sous or drop it on the pass"
        );
    }
    if matches!(reply, Reply::Many { .. }) && q.shown_as() != QKind::Multi {
        anyhow::bail!("question #{qid} takes one answer: --option N or --text");
    }
    if q.kind == QKind::Check {
        return crate::inspector::answer::answer_check(ctx, &q, &reply);
    }
    if q.kind == QKind::Proposal {
        return super::propose::answer(ctx, &q, &reply);
    }
    if q.kind == QKind::Raw {
        anyhow::bail!("question #{qid} is a raw screen; answer it in Herdr: `kitchen open {qid}`");
    }
    let agent = ctx
        .ledger
        .agent(q.agent_id)?
        .ok_or_else(|| anyhow::anyhow!("agent #{} of question #{qid} is gone", q.agent_id))?;
    // A multi question takes one option or a text alone as a choice of one.
    let reply = match (q.shown_as(), reply) {
        (QKind::Multi, Reply::Option(n)) => Reply::Many {
            options: vec![n],
            text: None,
        },
        (QKind::Multi, Reply::Text(t)) => Reply::Many {
            options: vec![],
            text: Some(t),
        },
        (_, r) => r,
    };
    let desc = match &reply {
        Reply::Many { options, text } => {
            if options.is_empty() && text.is_none() {
                anyhow::bail!("check at least one option or give a text");
            }
            if let Some(n) = options
                .iter()
                .find(|&&n| n == 0 || n as usize > q.options.len())
            {
                anyhow::bail!("option {n} out of range 1..={}", q.options.len());
            }
            if text.is_some() && q.type_option.is_none() {
                anyhow::bail!("question #{qid} has no free-text option");
            }
            let mut parts = vec![];
            if !options.is_empty() {
                let nums: Vec<String> = options.iter().map(u8::to_string).collect();
                let labels: Vec<&str> = options
                    .iter()
                    .map(|&n| q.options[n as usize - 1].as_str())
                    .collect();
                parts.push(format!(
                    "options {}: {}",
                    nums.join(", "),
                    labels.join("; ")
                ));
            }
            if let Some(t) = text {
                parts.push(format!("text: {t}"));
            }
            parts.join("; ")
        }
        Reply::Option(n) => {
            let i = *n as usize;
            if i == 0 || i > q.options.len() {
                anyhow::bail!("option {n} out of range 1..={}", q.options.len());
            }
            format!("option {n}: {}", q.options[i - 1])
        }
        Reply::Text(t) => {
            if q.type_option.is_none() {
                anyhow::bail!("question #{qid} has no free-text option; answer with --option N");
            }
            format!("text: {t}")
        }
    };
    if q.kind == QKind::Ask {
        return answer_ask(ctx, &q, &reply, &desc);
    }
    dialog_still_there(ctx, &agent, &q)?;
    // Claim the question first so a second answer is refused before any key is sent.
    ctx.ledger.mark_answered(qid, &desc)?;
    let pane = &agent.pane_id;
    let draft = (q.kind == QKind::Dialog)
        .then(|| field_draft(ctx, &agent))
        .flatten();
    // Claude Code's field takes a line break in a typed text for one (seen in the lab,
    // 2026-12-24); in another agent's it could send the answer half way.
    let typed = |t: &str| {
        let t = t.replace("\r\n", "\n");
        if agent.kind == "claude" {
            t
        } else {
            t.replace('\n', " ")
        }
    };
    // For a text typed into a field: the new lines at its end before Enter.
    let mut breaks = None;
    let sent = match &reply {
        Reply::Many { options, text } => submit_multi(
            ctx,
            pane,
            &q,
            options,
            text.as_deref().map(typed).as_deref(),
        ),
        // Digits type into a focused text field: leave it first.
        Reply::Option(n) if draft.is_some() => ctx
            .api
            .send_keys(pane, &["up"])
            .and_then(|_| ctx.api.send_keys(pane, &[&n.to_string()])),
        Reply::Option(n) => ctx.api.send_keys(pane, &[&n.to_string()]),
        Reply::Text(t) => {
            let into_field = if let Some(rows) = draft {
                // The field is focused with a draft: clear it and type in place. One ctrl+u
                // empties a line, the next joins it to the line above.
                let presses = (rows * 2).saturating_sub(1).max(3);
                (0..presses).try_for_each(|_| ctx.api.send_keys(pane, &["ctrl+u"]))
            } else {
                ctx.api
                    .send_keys(pane, &[&q.type_option.unwrap_or_default().to_string()])
            };
            into_field
                .and_then(|_| ctx.api.send_text(pane, &typed(t)))
                .and_then(|_| {
                    // Enter right behind a long text is taken for part of a paste: a new line.
                    settle_typed(ctx, pane, t);
                    breaks = Some(draft_breaks(ctx, &agent));
                    ctx.api.send_keys(pane, &["enter"])
                })
        }
    };
    if let Err(e) = sent {
        ctx.ledger.mark_delivery_failed(qid)?;
        return Err(exit(
            UNDELIVERED,
            format!("could not send the answer: {e:#}"),
        ));
    }
    match wait_taken(ctx, &agent, &q, breaks) {
        Ok(_) => Ok(format!("answered #{qid} ({desc})")),
        Err(_) if submit_answers(ctx, &agent, &q) => Ok(format!(
            "answered #{qid} ({desc}); all answers submitted to {}",
            agent.name
        )),
        Err(e) => {
            // A multi-question dialog stays blocked on its next tab: the answer arrived.
            let answered = ctx.ledger.question(qid)?.unwrap_or(q);
            if let Ok(Some(next)) =
                crate::bus::next_question(ctx.api, ctx.ledger, &agent, &answered)
            {
                return Ok(format!(
                    "answered #{qid} ({desc}); {} asks next: #{next}",
                    agent.name
                ));
            }
            ctx.ledger.mark_delivery_failed(qid)?;
            Err(exit(
                UNDELIVERED,
                format!(
                    "answer sent but {} still waits ({e:#}); #{qid} stays on the pass",
                    agent.name
                ),
            ))
        }
    }
}

/// The answer to `q` was a multi-question dialog's last: its Submit step asks nothing new, so
/// press Submit. True once the agent took it. False when the screen is no Submit step, a tab
/// has no answer, or the pane still waits: the caller puts what is on the screen on the pass.
fn submit_answers(ctx: &Ctx, agent: &crate::ledger::Agent, q: &crate::ledger::Question) -> bool {
    let Ok(screen) = ctx
        .api
        .read_visible(&agent.pane_id, crate::bus::CAPTURE_LINES)
    else {
        return false;
    };
    let crate::dialog::Parsed::Dialog(d) = crate::agent::parse_screen(&agent.kind, &screen) else {
        return false;
    };
    if !d.ready_to_submit || ctx.api.send_keys(&agent.pane_id, &["1"]).is_err() {
        return false;
    }
    let step = crate::ledger::Question {
        text: d.title,
        options: d.options,
        type_option: None,
        ..q.clone()
    };
    wait_taken(ctx, agent, &step, None).is_ok()
}

/// Wait until the agent took the answer to `q`: `Ok` once its pane leaves `blocked`. A
/// multi-question dialog stays blocked on its next tab, so the screen is read between short
/// waits: another dialog on it, the same on two reads (not one half drawn), ends the wait
/// early. `Err`: still blocked, there or after `DELIVERY_TIMEOUT_MS`; the caller reads which.
///
/// `breaks`: a text was typed and Enter pressed once, with that many new lines at the text's
/// end before it. One more on the screen is that Enter taken for text, so it is pressed again;
/// without that sign it is not (it could answer the next tab).
fn wait_taken(
    ctx: &Ctx,
    agent: &crate::ledger::Agent,
    q: &crate::ledger::Question,
    breaks: Option<usize>,
) -> anyhow::Result<()> {
    let mut enters = 1;
    let until = [AgentStatus::Idle, AgentStatus::Working, AgentStatus::Done];
    let slice = std::time::Duration::from_millis(DELIVERY_POLL_MS);
    let started = std::time::Instant::now();
    let mut seen = None;
    let mut left = DELIVERY_TIMEOUT_MS / DELIVERY_POLL_MS;
    loop {
        let asked = std::time::Instant::now();
        let e = match ctx
            .api
            .wait_status(&agent.pane_id, &until, DELIVERY_POLL_MS)
        {
            Ok(_) => return Ok(()),
            Err(e) => e,
        };
        left -= 1;
        if left == 0 || started.elapsed().as_millis() >= u128::from(DELIVERY_TIMEOUT_MS) {
            return Err(e);
        }
        // An error that came at once (no timeout) must not spin.
        if !cfg!(test) {
            std::thread::sleep(slice.saturating_sub(asked.elapsed()));
        }
        let now = crate::agent::of(agent).dialog().and_then(|d| {
            let screen = ctx
                .api
                .read_visible(&agent.pane_id, crate::bus::CAPTURE_LINES)
                .ok()?;
            let parsed = d.parse(&screen);
            let crate::dialog::Parsed::Dialog(shown) = &parsed else {
                return None;
            };
            if !d.still(&screen, q) {
                return Some(parsed);
            }
            if breaks.is_some_and(|b| shown.editing && shown.draft_breaks >= b + enters)
                && enters < MAX_ENTERS
                && ctx.api.send_keys(&agent.pane_id, &["enter"]).is_ok()
            {
                enters += 1;
            }
            None
        });
        if now.is_some() && now == seen {
            return Err(e);
        }
        seen = now;
    }
}

/// Answer a multiSelect dialog from what its screen shows: toggle the rows whose check
/// differs (a digit toggles its row, the cursor stays), type the text (the cursor jumps to
/// the free-text row and checks it), go down to Submit and press Enter only on it (Enter
/// on a row would toggle it).
fn submit_multi(
    ctx: &Ctx,
    pane: &str,
    q: &crate::ledger::Question,
    options: &[u8],
    text: Option<&str>,
) -> anyhow::Result<()> {
    use crate::dialog::{Parsed, parse};
    let gap = || std::thread::sleep(std::time::Duration::from_millis(KEY_GAP_MS));
    let on_screen = || -> anyhow::Result<crate::dialog::Dialog> {
        match parse(&ctx.api.read_visible(pane, crate::bus::CAPTURE_LINES)?) {
            Parsed::Dialog(d) if d.multi && d.options == q.options => Ok(d),
            _ => anyhow::bail!("the dialog is no longer on screen"),
        }
    };
    let d = on_screen()?;
    if text.is_some() && d.typed.is_some() {
        anyhow::bail!("text is already typed in the dialog; answer it in Herdr");
    }
    // The free-text row is checked by typing into it; without a text it is unchecked.
    let free = q.type_option.filter(|_| text.is_none());
    for n in (1..=q.options.len() as u8).chain(free) {
        if options.contains(&n) != d.checked.contains(&n) {
            ctx.api.send_keys(pane, &[&n.to_string()])?;
            gap();
        }
    }
    let mut cursor = d.cursor.unwrap_or(1);
    if let Some(t) = text {
        ctx.api.send_text(pane, t)?;
        settle_typed(ctx, pane, t);
        cursor = q.type_option.unwrap_or(cursor);
    }
    let submit = d.submit_row.unwrap_or(q.options.len() as u8 + 2);
    for _ in cursor..submit {
        ctx.api.send_keys(pane, &["down"])?;
        gap();
    }
    let d = on_screen()?;
    if d.cursor != d.submit_row {
        anyhow::bail!("could not reach Submit (cursor on row {:?})", d.cursor);
    }
    ctx.api.send_keys(pane, &["enter"])
}

pub fn open(ctx: &Ctx, qid: i64) -> anyhow::Result<String> {
    let q = load_question(ctx, qid)?;
    let agent = ctx
        .ledger
        .agent(q.agent_id)?
        .ok_or_else(|| anyhow::anyhow!("agent #{} is gone", q.agent_id))?;
    ctx.api.focus_pane(&agent.pane_id)?;
    Ok(format!("focused {} ({})", agent.name, agent.pane_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::{Kit, exit_code};
    use crate::ledger::{NewQuestion, Role};

    fn ask(k: &Kit, agent_id: i64, kind: QKind, type_option: Option<u8>) -> i64 {
        k.ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id,
                kind,
                text: "Pick".into(),
                options: vec!["red".into(), "blue".into()],
                type_option,
                raw: None,
            })
            .unwrap()
    }

    fn kitchen_ask(k: &Kit, agent_id: i64, multi: bool) -> i64 {
        k.ledger
            .open_ask(&crate::ledger::NewAsk {
                tenant: "t".into(),
                agent_id,
                text: "Which?\nit matters".into(),
                options: vec!["a".into(), "b".into(), "c".into()],
                multi,
            })
            .unwrap()
    }

    #[test]
    fn an_ask_is_answered_into_the_outbox_not_the_pane() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = kitchen_ask(&k, a, false);
        answer(&k.ctx(None), q, Reply::Option(2)).unwrap();
        assert!(sent(&k).is_empty(), "{:?}", k.api.calls());
        assert_eq!(k.api.count("agent_prompt"), 0);
        let rows = k.ledger.queued_prompts(None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].question_id, rows[0].text.as_str()),
            (Some(q), format!("Answer to #{q} (Which?): b").as_str())
        );
        assert_eq!(
            k.ledger.question(q).unwrap().unwrap().answer.as_deref(),
            Some("option 2: b")
        );
        // A text is always allowed.
        let q2 = kitchen_ask(&k, a, false);
        answer(&k.ctx(None), q2, Reply::Text("neither".into())).unwrap();
        assert!(
            k.ledger.queued_prompts(None).unwrap()[1]
                .text
                .ends_with("(Which?): neither")
        );
    }

    #[test]
    fn a_multi_ask_takes_several_options_and_a_text() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = kitchen_ask(&k, a, true);
        answer(
            &k.ctx(None),
            q,
            Reply::Many {
                options: vec![1, 3],
                text: Some("and d".into()),
            },
        )
        .unwrap();
        let rows = k.ledger.queued_prompts(None).unwrap();
        assert_eq!(
            rows[0].text,
            format!("Answer to #{q} (Which?): a; c. and d")
        );
        assert!(sent(&k).is_empty());
        // One option of a single-choice ask is not several.
        let q2 = kitchen_ask(&k, a, false);
        assert!(
            answer(
                &k.ctx(None),
                q2,
                Reply::Many {
                    options: vec![1, 2],
                    text: None
                }
            )
            .is_err()
        );
    }

    #[test]
    fn answer_option_sends_digit() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = ask(&k, a, QKind::Dialog, Some(3));
        answer(&k.ctx(None), q, Reply::Option(2)).unwrap();
        assert!(
            k.api.calls().contains(&"send_keys p1 2".to_string()),
            "{:#?}",
            k.api.calls()
        );
        assert!(k.ledger.open_questions().unwrap().is_empty());
    }

    #[test]
    fn answer_text_uses_type_option() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = ask(&k, a, QKind::Dialog, Some(3));
        answer(&k.ctx(None), q, Reply::Text("green please".into())).unwrap();
        let calls: Vec<String> = k
            .api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("send_"))
            .collect();
        assert_eq!(
            calls,
            vec![
                "send_keys p1 3",
                "send_text p1 green please",
                "send_keys p1 enter"
            ]
        );
    }

    /// A Codex cook on p1 whose pane shows its approval menu, and the question it made.
    fn codex_approval() -> (Kit, i64) {
        let screen = crate::agent::codex_dialog::tests::APPROVAL;
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        k.ledger.set_kind(a, "codex").unwrap();
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), screen.into());
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::agent::parse_screen("codex", screen),
            ))
            .unwrap();
        (k, q)
    }

    #[test]
    fn a_codex_approval_is_answered_with_its_digit() {
        let (k, q) = codex_approval();
        answer(&k.ctx(None), q, Reply::Option(1)).unwrap();
        assert_eq!(sent(&k), ["send_keys p1 1"]);
    }

    #[test]
    fn a_no_with_words() {
        let (k, q) = codex_approval();
        answer(&k.ctx(None), q, Reply::Text("use the staging one".into())).unwrap();
        assert_eq!(
            sent(&k),
            [
                "send_keys p1 3",
                "send_text p1 use the staging one",
                "send_keys p1 enter"
            ]
        );
    }

    /// A draft sits in the dialog's text field: a digit would type into it. An option first
    /// leaves the field (`up`); a text clears the draft and types in place.
    #[test]
    fn a_dialog_with_a_draft_is_answered_out_of_its_field() {
        let editing = include_str!("../../tests/fixtures/dialog_editing.txt");
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), editing.into());
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(editing),
            ))
            .unwrap();
        answer(&k.ctx(None), q, Reply::Option(1)).unwrap();
        let sent = |k: &Kit| -> Vec<String> {
            k.api
                .calls()
                .into_iter()
                .filter(|c| c.starts_with("send_"))
                .collect()
        };
        assert_eq!(sent(&k), vec!["send_keys p1 up", "send_keys p1 1"]);

        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), editing.into());
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(editing),
            ))
            .unwrap();
        answer(&k.ctx(None), q, Reply::Text("green".into())).unwrap();
        assert_eq!(
            sent(&k),
            vec![
                "send_keys p1 ctrl+u",
                "send_keys p1 ctrl+u",
                "send_keys p1 ctrl+u",
                "send_text p1 green",
                "send_keys p1 enter"
            ]
        );
    }

    #[test]
    fn a_draft_of_several_lines_is_cleared_whole_and_a_text_keeps_its_lines() {
        let editing = include_str!("../../tests/fixtures/dialog_editing.txt")
            .replace("       33\n", "       33\n       34\n       35\n");
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), editing.clone());
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(&editing),
            ))
            .unwrap();
        answer(&k.ctx(None), q, Reply::Text("one\r\n\ntwo".into())).unwrap();
        let s = sent(&k);
        assert_eq!(s.iter().filter(|c| c.ends_with("ctrl+u")).count(), 7);
        assert!(s.contains(&"send_text p1 one\n\ntwo".to_string()), "{s:?}");
    }

    const EDITING: &str = include_str!("../../tests/fixtures/dialog_editing.txt");
    /// What the fixture's field holds.
    const EDITING_TEXT: &str = "надо исследовать почему на проде dev пакеты и разобраться. такого по хорошему быть не должно 33";

    /// `p1` asks the fixture's question, its field still empty: (question, screen).
    fn empty_field(k: &Kit) -> (i64, String) {
        let (head, _) = EDITING.split_once("  ❯ 3.").unwrap();
        let empty = format!(
            "{head}    3. Type something else\n\n  ↑/↓ to navigate · enter to select · esc to cancel\n"
        );
        let a = k.agent(Role::Cook, "p1");
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), empty.clone());
        *k.api.wait_result.borrow_mut() = Some(AgentStatus::Blocked);
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(&empty),
            ))
            .unwrap();
        (q, empty)
    }

    fn enters(k: &Kit) -> usize {
        k.api.count("send_keys p1 enter")
    }

    /// Claude Code may take a while to draw a long text; an Enter sent before that is a new
    /// line in the field.
    #[test]
    fn enter_waits_until_the_typed_text_is_on_the_screen() {
        let k = Kit::new();
        let (q, empty) = empty_field(&k);
        *k.api.after_text.borrow_mut() = [empty.clone(), empty, EDITING.into()].into();
        k.api
            .status_after_keys
            .borrow_mut()
            .insert(("p1".into(), "enter".into()), AgentStatus::Working);
        answer(&k.ctx(None), q, Reply::Text(EDITING_TEXT.into())).unwrap();
        let calls = k.api.calls();
        let at = |p: &str| calls.iter().position(|c| c.starts_with(p)).unwrap();
        let reads = calls[at("send_text p1")..at("send_keys p1 enter")]
            .iter()
            .filter(|c| c.starts_with("read_visible"))
            .count();
        assert!((3..=4).contains(&reads), "{calls:?}");
        assert_eq!(enters(&k), 1);
    }

    /// The Enter became a new line in the field all the same: it is pressed again, once.
    #[test]
    fn an_enter_that_became_a_new_line_is_pressed_again() {
        let k = Kit::new();
        let (q, _) = empty_field(&k);
        let broken = EDITING.replace("       33\n", "       33\n\n");
        assert_ne!(broken, EDITING);
        // Shown, read again after the pause, then with the new line.
        *k.api.after_text.borrow_mut() = [EDITING.into(), EDITING.into(), broken].into();
        k.api.after_keys.borrow_mut().insert(
            ("p1".into(), "enter".into()),
            include_str!("../../tests/fixtures/dialog_tabs_3.txt").into(),
        );
        let out = answer(&k.ctx(None), q, Reply::Text(EDITING_TEXT.into())).unwrap();
        assert!(out.contains("asks next"), "{out}");
        assert_eq!(enters(&k), 2);
    }

    /// The same question with the answer left in its field is no next question: the answer did
    /// not arrive, and the pass says so on the question itself.
    #[test]
    fn a_draft_left_in_the_field_is_an_undelivered_answer() {
        let k = Kit::new();
        let (q, _) = empty_field(&k);
        k.api
            .after_keys
            .borrow_mut()
            .insert(("p1".into(), "3".into()), EDITING.into());
        let e = answer(&k.ctx(None), q, Reply::Text(EDITING_TEXT.into())).unwrap_err();
        assert_eq!(exit_code(&e), Some(UNDELIVERED));
        let open = k.ledger.open_questions().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, q);
        assert_eq!(enters(&k), 1, "no new line seen, no second Enter");
    }

    #[test]
    fn answer_refuses_closed_question() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = ask(&k, a, QKind::Dialog, Some(3));
        answer(&k.ctx(None), q, Reply::Option(1)).unwrap();
        let before = k.api.count("send_keys");
        let e = answer(&k.ctx(None), q, Reply::Option(2))
            .unwrap_err()
            .to_string();
        assert!(e.contains("question already closed"), "{e}");
        assert_eq!(k.api.count("send_keys"), before);
    }

    #[test]
    fn answer_rejects_out_of_range_option_and_text_without_free_text() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = ask(&k, a, QKind::Dialog, None);
        assert!(answer(&k.ctx(None), q, Reply::Option(5)).is_err());
        assert!(answer(&k.ctx(None), q, Reply::Text("x".into())).is_err());
        assert_eq!(k.api.count("send_"), 0);
        assert_eq!(k.ledger.open_questions().unwrap().len(), 1);
    }

    #[test]
    fn raw_question_must_be_opened() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = ask(&k, a, QKind::Raw, None);
        let e = answer(&k.ctx(None), q, Reply::Option(1))
            .unwrap_err()
            .to_string();
        assert!(e.contains("kitchen open"), "{e}");
        open(&k.ctx(None), q).unwrap();
        assert!(k.api.calls().contains(&"focus_pane p1".to_string()));
    }

    #[test]
    fn a_tenant_pane_cannot_answer_another_tenants_question() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = ask(&k, a, QKind::Dialog, None);
        // A sous of another tenant calls from its pane.
        k.ledger
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("other".into()),
                role: Some(Role::Sous),
                pane_id: "po".into(),
                name: "sous-other".into(),
                ..Default::default()
            })
            .unwrap();
        let e = answer(&k.ctx(Some("po")), q, Reply::Option(1))
            .unwrap_err()
            .to_string();
        assert!(e.contains("belongs to tenant t"), "{e}");
        assert!(open(&k.ctx(Some("po")), q).is_err());
        assert_eq!(k.api.count("send_keys") + k.api.count("focus_pane"), 0);
        // The sous of the same tenant and the human (no kitchen pane) may.
        k.agent(Role::Sous, "ps");
        open(&k.ctx(Some("ps")), q).unwrap();
        answer(&k.ctx(None), q, Reply::Option(1)).unwrap();
    }

    /// A multi-question dialog stays blocked after an answer: it moves to its next tab. The
    /// answer arrived; the next tab's question goes on the pass instead of the old one.
    #[test]
    fn a_tabbed_dialog_moving_on_puts_its_next_question_on_the_pass() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(include_str!("../../tests/fixtures/dialog_tabs_1.txt")),
            ))
            .unwrap();
        // The answer's key moves the dialog to its next tab.
        k.api.screens.borrow_mut().insert(
            "p1".into(),
            include_str!("../../tests/fixtures/dialog_tabs_1.txt").into(),
        );
        k.api.after_keys.borrow_mut().insert(
            ("p1".into(), "1".into()),
            include_str!("../../tests/fixtures/dialog_tabs_3.txt").into(),
        );
        *k.api.wait_result.borrow_mut() = Some(AgentStatus::Blocked);
        let out = answer(&k.ctx(None), q, Reply::Option(1)).unwrap();
        assert!(out.contains("asks next"), "{out}");
        let waited: u64 = k
            .api
            .calls()
            .iter()
            .filter_map(|c| c.strip_prefix("wait_status p1 ")?.parse::<u64>().ok())
            .sum();
        assert!(
            waited > 0 && waited <= 1_000,
            "the next tab is seen at once, not after the whole timeout: {waited} ms"
        );
        let open = k.ledger.open_questions().unwrap();
        assert_eq!(open.len(), 1);
        assert_ne!(open[0].id, q);
        assert!(
            open[0].text.starts_with("«Clients Google Workspace»"),
            "{}",
            open[0].text
        );
        let old = k.ledger.question(q).unwrap().unwrap();
        assert!(!old.status.is_open(), "the answered tab stays off the pass");
        assert!(old.answer.unwrap().starts_with("option 1: Наш"));
    }

    const TAB_LAST: &str = include_str!("../../tests/fixtures/dialog_tabs_v2_2.txt");
    const TAB_SUBMIT: &str = include_str!("../../tests/fixtures/dialog_tabs_v2_submit.txt");

    /// The last tab of a multi-question dialog on `p1`; its answer (`2`) leads to `next`.
    fn last_tab(k: &Kit, next: &str) -> i64 {
        let a = k.agent(Role::Cook, "p1");
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), TAB_LAST.into());
        k.api
            .after_keys
            .borrow_mut()
            .insert(("p1".into(), "2".into()), next.into());
        *k.api.wait_result.borrow_mut() = Some(AgentStatus::Blocked);
        k.ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(TAB_LAST),
            ))
            .unwrap()
    }

    /// Every tab answered: the Submit step asks nothing new, so kitchen presses it itself.
    #[test]
    fn the_submit_step_is_pressed_after_the_last_tab() {
        let k = Kit::new();
        let q = last_tab(&k, TAB_SUBMIT);
        // Submit closes the dialog and the agent goes on.
        k.api
            .status_after_keys
            .borrow_mut()
            .insert(("p1".into(), "1".into()), AgentStatus::Working);
        let out = answer(&k.ctx(None), q, Reply::Option(2)).unwrap();
        assert!(out.contains("all answers submitted"), "{out}");
        assert_eq!(sent(&k), ["send_keys p1 2", "send_keys p1 1"]);
        assert!(k.ledger.open_questions().unwrap().is_empty());
    }

    /// A tab skipped in the pane: whether to submit without it is the human's to say.
    #[test]
    fn the_submit_step_with_an_unanswered_tab_goes_on_the_pass() {
        let k = Kit::new();
        let q = last_tab(&k, &TAB_SUBMIT.replace("Пункт 5 ✔", "Пункт 5  "));
        let out = answer(&k.ctx(None), q, Reply::Option(2)).unwrap();
        assert!(out.contains("asks next"), "{out}");
        assert_eq!(sent(&k), ["send_keys p1 2"]);
        let open = k.ledger.open_questions().unwrap();
        assert!(open[0].text.starts_with("Submit answers?"), "{:?}", open[0]);
    }

    /// Submit pressed and the dialog still there: it goes on the pass, pressed once only.
    #[test]
    fn a_submit_step_that_stays_goes_on_the_pass() {
        let k = Kit::new();
        let q = last_tab(&k, TAB_SUBMIT);
        let out = answer(&k.ctx(None), q, Reply::Option(2)).unwrap();
        assert!(out.contains("asks next"), "{out}");
        assert_eq!(sent(&k), ["send_keys p1 2", "send_keys p1 1"]);
        let open = k.ledger.open_questions().unwrap();
        assert_eq!(open.len(), 1);
        assert!(open[0].text.starts_with("Submit answers?"), "{:?}", open[0]);
    }

    /// Another dialog on screen than the one asked: no key goes to it, and the question is
    /// read again from the screen.
    #[test]
    fn answer_refuses_a_changed_dialog() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let tab1 = include_str!("../../tests/fixtures/dialog_tabs_1.txt");
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(tab1),
            ))
            .unwrap();
        k.api.screens.borrow_mut().insert(
            "p1".into(),
            include_str!("../../tests/fixtures/dialog_tabs_3.txt").into(),
        );
        let e = answer(&k.ctx(None), q, Reply::Option(1))
            .unwrap_err()
            .to_string();
        assert!(e.contains("the dialog changed"), "{e}");
        assert!(sent(&k).is_empty(), "{:?}", k.api.calls());
        let open = k.ledger.open_questions().unwrap();
        assert_eq!(open.len(), 1);
        assert!(
            open[0].text.starts_with("«Clients Google Workspace»"),
            "{}",
            open[0].text
        );
    }

    /// The same dialog still on screen: the answer did not arrive.
    #[test]
    fn the_same_dialog_still_on_screen_stays_undelivered() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let tab1 = include_str!("../../tests/fixtures/dialog_tabs_1.txt");
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(tab1),
            ))
            .unwrap();
        k.api.screens.borrow_mut().insert("p1".into(), tab1.into());
        *k.api.wait_result.borrow_mut() = Some(AgentStatus::Blocked);
        let e = answer(&k.ctx(None), q, Reply::Option(1)).unwrap_err();
        assert_eq!(exit_code(&e), Some(2));
        assert_eq!(k.ledger.open_questions().unwrap()[0].id, q);
    }

    const MULTI: &str = include_str!("../../tests/fixtures/dialog_multi.txt");
    const MULTI_CHECKED: &str = include_str!("../../tests/fixtures/dialog_multi_checked.txt");
    const MULTI_SUBMIT: &str = include_str!("../../tests/fixtures/dialog_multi_submit.txt");

    /// A multiSelect dialog on the pane `p1` as a `multi` question; the first `down` puts
    /// the cursor on Submit (the fake knows no cursor).
    fn multi(k: &Kit, screen: &str) -> i64 {
        let a = k.agent(Role::Cook, "p1");
        k.api
            .screens
            .borrow_mut()
            .insert("p1".into(), screen.into());
        k.api
            .after_keys
            .borrow_mut()
            .insert(("p1".into(), "down".into()), MULTI_SUBMIT.into());
        let q = k
            .ledger
            .open_question(crate::bus::new_question(
                "t".into(),
                a,
                &crate::dialog::parse(screen),
            ))
            .unwrap();
        assert_eq!(k.ledger.question(q).unwrap().unwrap().kind, QKind::Multi);
        q
    }

    fn sent(k: &Kit) -> Vec<String> {
        k.api
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("send_"))
            .collect()
    }

    /// Digits toggle rows and leave the cursor (row 1) in place; then down to Submit, Enter.
    #[test]
    fn a_multi_answer_checks_its_options_then_submits() {
        let k = Kit::new();
        let q = multi(&k, MULTI);
        let out = answer(
            &k.ctx(None),
            q,
            Reply::Many {
                options: vec![1, 3],
                text: None,
            },
        )
        .unwrap();
        assert!(
            out.contains("options 1, 3: alpha — first; gamma — third"),
            "{out}"
        );
        let downs = vec!["send_keys p1 down"; 4];
        let want: Vec<&str> = ["send_keys p1 1", "send_keys p1 3"]
            .into_iter()
            .chain(downs)
            .chain(["send_keys p1 enter"])
            .collect();
        assert_eq!(sent(&k), want);
        assert!(k.ledger.open_questions().unwrap().is_empty());
    }

    /// Rows already checked in the pane are left alone or unchecked: the screen decides.
    #[test]
    fn a_multi_answer_toggles_only_what_differs_on_screen() {
        let k = Kit::new();
        let q = multi(&k, MULTI_CHECKED);
        answer(
            &k.ctx(None),
            q,
            Reply::Many {
                options: vec![3],
                text: None,
            },
        )
        .unwrap();
        let s = sent(&k);
        assert_eq!(s[0], "send_keys p1 1", "{s:?}");
        assert_eq!(s[1], "send_keys p1 down", "{s:?}");
        assert_eq!(s.last().unwrap(), "send_keys p1 enter");
    }

    /// Typed text jumps into the free-text row (cursor on it): one row above Submit.
    #[test]
    fn a_multi_answer_with_text_types_it_then_submits() {
        let k = Kit::new();
        let q = multi(&k, MULTI);
        let out = answer(
            &k.ctx(None),
            q,
            Reply::Many {
                options: vec![2],
                text: Some("delta".into()),
            },
        )
        .unwrap();
        assert!(out.contains("text: delta"), "{out}");
        assert_eq!(
            sent(&k),
            vec![
                "send_keys p1 2",
                "send_text p1 delta",
                "send_keys p1 down",
                "send_keys p1 enter"
            ]
        );
    }

    /// One option or a text alone (the CLI's `--option N`, the box's text) works too.
    #[test]
    fn a_single_option_or_text_answers_a_multi_question() {
        let k = Kit::new();
        let q = multi(&k, MULTI);
        answer(&k.ctx(None), q, Reply::Option(2)).unwrap();
        assert_eq!(sent(&k)[0], "send_keys p1 2");
        let k = Kit::new();
        let q = multi(&k, MULTI);
        answer(&k.ctx(None), q, Reply::Text("x".into())).unwrap();
        assert_eq!(sent(&k)[0], "send_text p1 x");
    }

    /// Never Enter off Submit: Enter on a row toggles it. The question goes back on the pass.
    #[test]
    fn a_multi_answer_that_cannot_reach_submit_presses_no_enter() {
        let k = Kit::new();
        let q = multi(&k, MULTI);
        k.api.after_keys.borrow_mut().clear();
        let e = answer(
            &k.ctx(None),
            q,
            Reply::Many {
                options: vec![1],
                text: None,
            },
        )
        .unwrap_err();
        assert_eq!(exit_code(&e), Some(2));
        assert!(
            !sent(&k).contains(&"send_keys p1 enter".to_string()),
            "{:?}",
            sent(&k)
        );
        assert_eq!(k.ledger.open_questions().unwrap()[0].id, q);
    }

    #[test]
    fn a_multi_answer_needs_a_choice_in_range() {
        let k = Kit::new();
        let q = multi(&k, MULTI);
        assert!(
            answer(
                &k.ctx(None),
                q,
                Reply::Many {
                    options: vec![],
                    text: None
                }
            )
            .is_err()
        );
        assert!(
            answer(
                &k.ctx(None),
                q,
                Reply::Many {
                    options: vec![4],
                    text: None
                }
            )
            .is_err()
        );
        assert_eq!(k.api.count("send_"), 0);
        // Several options on a single-select dialog are refused.
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = ask(&k, a, QKind::Dialog, Some(3));
        assert!(
            answer(
                &k.ctx(None),
                q,
                Reply::Many {
                    options: vec![1, 2],
                    text: None
                }
            )
            .is_err()
        );
    }

    #[test]
    fn undelivered_answer_is_flagged_and_exits_2() {
        let k = Kit::new();
        let a = k.agent(Role::Cook, "p1");
        let q = ask(&k, a, QKind::Dialog, None);
        *k.api.wait_result.borrow_mut() = Some(AgentStatus::Blocked);
        let e = answer(&k.ctx(None), q, Reply::Option(1)).unwrap_err();
        assert_eq!(exit_code(&e), Some(2));
        assert_eq!(
            k.ledger.open_questions().unwrap().len(),
            1,
            "stays on the pass"
        );
    }
}
