//! `kitchen notice`: a sous or a cook puts information in front of the human on the pass and
//! learns when it was read (spec 2026-12-23-kitchen-notice). Nobody waits on it.

use std::fmt::Write as _;
use std::path::Path;

use super::Ctx;
use crate::ledger::{NewNotice, Notice, NoticeState, OrderState, Role};

/// The longest body: the board draws it whole.
const MAX_BODY: usize = 64 * 1024;

pub struct Send<'a> {
    pub task: &'a str,
    pub title: &'a str,
    /// Relative to the caller's directory.
    pub body_file: &'a Path,
    pub options: &'a [String],
    pub links: &'a [String],
}

pub fn send(ctx: &Ctx, s: &Send) -> anyhow::Result<String> {
    let me = ctx
        .caller()?
        .filter(|a| matches!(a.role, Role::Sous | Role::Cook))
        .ok_or_else(|| anyhow::anyhow!("only a sous or a cook sends a notice, from its pane"))?;
    let tenant = me
        .tenant
        .clone()
        .ok_or_else(|| anyhow::anyhow!("{} has no tenant", me.name))?;
    let task_id = one_line("--task", s.task)?;
    let title = one_line("--title", s.title)?;
    let options = s
        .options
        .iter()
        .map(|o| one_line("--option", o))
        .collect::<anyhow::Result<Vec<_>>>()?;
    // The pass picks an option with one digit.
    anyhow::ensure!(options.len() <= 9, "at most 9 --option");
    let links = s
        .links
        .iter()
        .map(|l| {
            let l = one_line("--link", l)?;
            let web = l.starts_with("https://") || l.starts_with("http://");
            anyhow::ensure!(
                web && !l.contains(|c: char| c.is_whitespace() || c.is_control()),
                "--link {l:?} is not an http(s) URL"
            );
            Ok(l)
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let body = read_body(ctx, "--body-file", s.body_file)?;
    let id = ctx.ledger.add_notice(&NewNotice {
        remind_after: ctx.cfg.notice_remind(&tenant),
        tenant,
        agent_id: me.id,
        task_id,
        title,
        body,
        options,
        links,
    })?;
    ctx.ledger.log_event(
        "notice_sent",
        &serde_json::json!({"id": id, "agent": me.id}),
    )?;
    Ok(format!(
        "Notice #{id} is on the pass. Do not wait for it: a message comes when the human reads or answers it."
    ))
}

/// `v` trimmed, refused when empty or on several lines.
pub(super) fn one_line(what: &str, v: &str) -> anyhow::Result<String> {
    let v = v.trim();
    anyhow::ensure!(!v.is_empty(), "{what} is empty");
    anyhow::ensure!(!v.contains(['\n', '\r']), "{what} must be one line");
    Ok(v.to_string())
}

/// The text of `file` (given with `flag`), relative to the caller's directory.
pub(super) fn read_body(ctx: &Ctx, flag: &str, file: &Path) -> anyhow::Result<String> {
    let path = ctx.cwd.join(file);
    let body = std::fs::read_to_string(&path)
        .map_err(|e| anyhow::anyhow!("{flag} {}: {e}", path.display()))?;
    anyhow::ensure!(!body.trim().is_empty(), "the {flag} file is empty");
    anyhow::ensure!(
        body.len() <= MAX_BODY,
        "the {flag} file is over {} KB; put the summary there and link the rest",
        MAX_BODY / 1024
    );
    Ok(body.trim_end().to_string())
}

/// The human read it.
pub fn read(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    settle(ctx, id, None, None)
}

/// The human picked an option (1-based), wrote a text, or both.
pub fn answer(
    ctx: &Ctx,
    id: i64,
    option: Option<u8>,
    text: Option<&str>,
) -> anyhow::Result<String> {
    let text = text.map(str::trim).filter(|t| !t.is_empty());
    anyhow::ensure!(
        option.is_some() || text.is_some(),
        "give --option N or --text"
    );
    settle(ctx, id, option, text)
}

fn settle(ctx: &Ctx, id: i64, option: Option<u8>, text: Option<&str>) -> anyhow::Result<String> {
    // The sender must be able to trust "the human read it": not even the chef settles one.
    ctx.require_human()?;
    let n = ctx
        .ledger
        .notice(id)?
        .ok_or_else(|| anyhow::anyhow!("no notice #{id}"))?;
    let label = option
        .map(|o| {
            usize::from(o)
                .checked_sub(1)
                .and_then(|i| n.options.get(i))
                .map(String::as_str)
                .ok_or_else(|| anyhow::anyhow!("option {o} out of range 1..={}", n.options.len()))
        })
        .transpose()?;
    let which = format!("notice #{id} ({})", n.title);
    let (kept, said) = match (label, text) {
        (Some(l), Some(t)) => (
            Some(format!("{l}: {t}")),
            format!("The human chose '{l}' on {which}: {t}"),
        ),
        (Some(l), None) => (
            Some(l.to_string()),
            format!("The human chose '{l}' on {which}."),
        ),
        (None, Some(t)) => (
            Some(t.to_string()),
            format!("The human answered {which}: {t}"),
        ),
        (None, None) => (None, format!("The human read {which}.")),
    };
    // The answer of an order: the ledger settles the order with it.
    let order = match n.order_id {
        Some(o) => ctx
            .ledger
            .order(o)?
            .filter(|o| o.closed_at.is_none() && o.state == OrderState::Ready),
        None => None,
    };
    let said = match (&order, &kept) {
        (Some(o), None) => format!("{said} Order #{} is closed.", o.id),
        (Some(o), Some(_)) => format!("{said}\nOrder #{} goes on.", o.id),
        (None, _) => said,
    };
    // A cook is often closed by the time its notice is read: its tenant's sous hears instead.
    let sender = ctx.ledger.agent(n.agent_id)?;
    let live = sender.as_ref().filter(|a| a.closed_at.is_none());
    let (to, said) = match live {
        Some(a) => (Some(a.clone()), said),
        None => {
            let who = sender.as_ref().map_or("?", |a| a.name.as_str());
            (
                ctx.ledger.sous_of(&n.tenant)?,
                format!("{said}\n(sent by {who} on {}, closed since)", n.task_id),
            )
        }
    };
    ctx.ledger.settle_notice(
        id,
        kept.as_deref(),
        to.as_ref().map(|a| (a.id, said.as_str())),
    )?;
    ctx.ledger.log_event(
        "notice_settled",
        &serde_json::json!({"id": id, "answer": kept, "told": to.as_ref().map(|a| a.id)}),
    )?;
    crate::bus::wake(&ctx.state_dir);
    let done = if kept.is_some() { "answered" } else { "read" };
    Ok(match to {
        Some(a) => format!("notice #{id} {done}; {} will hear of it", a.name),
        None => format!(
            "notice #{id} {done}; nobody to tell: its sender closed and {} has no live sous",
            n.tenant
        ),
    })
}

/// An agent sees its own tenant's notices, the chef and the human all.
pub fn list(ctx: &Ctx, unread: bool) -> anyhow::Result<String> {
    let scope = ctx
        .caller()?
        .filter(|a| a.role != Role::Chef)
        .map(|a| a.tenant.unwrap_or_default());
    let all = ctx.ledger.notices(scope.as_deref(), unread)?;
    if all.is_empty() {
        return Ok(if unread {
            "no unread notices"
        } else {
            "no notices"
        }
        .into());
    }
    let mut out = String::new();
    for n in &all {
        writeln!(out, "{}", line(ctx, n)?)?;
    }
    Ok(out.trim_end().to_string())
}

/// `#3 acme › sous ACME-1 · unread since 2026-12-23T10:00 · The thread is answered`.
pub(crate) fn line(ctx: &Ctx, n: &Notice) -> anyhow::Result<String> {
    let who = ctx
        .ledger
        .agent(n.agent_id)?
        .map_or("?".to_string(), |a| a.name);
    let settled = || minute(n.settled_at.as_deref().unwrap_or_default());
    let state = match n.state {
        NoticeState::Unread => format!("unread since {}", minute(&n.created_at)),
        NoticeState::Read => format!("read {}", settled()),
        NoticeState::Answered => format!(
            "answered {}: {}",
            settled(),
            n.answer.as_deref().unwrap_or_default()
        ),
    };
    Ok(format!(
        "#{} {} › {who} {} · {} · {state}",
        n.id, n.tenant, n.task_id, n.title
    ))
}

/// A timestamp as the human's clock reads it.
pub(super) fn minute(t: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(t).map_or_else(
        |_| "?".into(),
        |t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::NewAgent;

    /// Post a notice from `pane`; its number.
    fn post(k: &Kit, pane: &str, options: &[&str]) -> i64 {
        std::fs::write(k.cfg.tenants[0].root.join("n.md"), "**done**\n- one\n").unwrap();
        let options: Vec<String> = options.iter().map(|o| o.to_string()).collect();
        send(
            &k.ctx(Some(pane)),
            &Send {
                task: "T-1",
                title: "The thread is answered",
                body_file: Path::new("n.md"),
                options: &options,
                links: &["https://example.com/x".into()],
            },
        )
        .unwrap();
        k.ledger.notices(None, false).unwrap()[0].id
    }

    fn queued(k: &Kit) -> Vec<(i64, String)> {
        let rows = k.ledger.queued_prompts(None).unwrap();
        rows.into_iter().map(|r| (r.agent_id, r.text)).collect()
    }

    #[test]
    fn a_notice_is_no_question_and_blocks_nobody() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let id = post(&k, "ps", &[]);
        let n = k.ledger.notice(id).unwrap().unwrap();
        assert_eq!((n.agent_id, n.state), (sous, NoticeState::Unread));
        assert_eq!(n.body, "**done**\n- one");
        assert_eq!(n.links, ["https://example.com/x"]);
        assert!(k.ledger.open_questions().unwrap().is_empty());
        assert!(k.ledger.pass_counts().unwrap().human.is_empty());
        assert!(k.ledger.to_notify().unwrap().is_empty());
    }

    #[test]
    fn only_a_sous_or_a_cook_sends_and_bad_input_is_refused() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        std::fs::write(k.cfg.tenants[0].root.join("n.md"), "x").unwrap();
        std::fs::write(k.cfg.tenants[0].root.join("empty.md"), " \n").unwrap();
        let try_send = |pane: Option<&str>, title: &str, file: &str, opts: usize, link: &str| {
            let options = vec!["o".to_string(); opts];
            send(
                &k.ctx(pane),
                &Send {
                    task: "T-1",
                    title,
                    body_file: Path::new(file),
                    options: &options,
                    links: &[link.into()],
                },
            )
        };
        let ok = "https://e.com";
        assert!(try_send(None, "t", "n.md", 0, ok).is_err(), "no pane");
        assert!(try_send(Some("ps"), "a\nb", "n.md", 0, ok).is_err());
        assert!(try_send(Some("ps"), "t", "empty.md", 0, ok).is_err());
        assert!(try_send(Some("ps"), "t", "missing.md", 0, ok).is_err());
        assert!(try_send(Some("ps"), "t", "n.md", 10, ok).is_err());
        assert!(try_send(Some("ps"), "t", "n.md", 0, "file:///etc").is_err());
        assert!(k.ledger.notices(None, false).unwrap().is_empty());
        try_send(Some("ps"), "t", "n.md", 9, ok).unwrap();
    }

    #[test]
    fn reading_tells_the_sender_once() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let id = post(&k, "ps", &[]);
        read(&k.ctx(None), id).unwrap();
        let n = k.ledger.notice(id).unwrap().unwrap();
        assert_eq!(n.state, NoticeState::Read);
        assert!(n.settled_at.is_some());
        let told = (
            sous,
            format!("The human read notice #{id} (The thread is answered)."),
        );
        assert_eq!(queued(&k), [told]);
        assert!(read(&k.ctx(None), id).is_err(), "once");
        assert_eq!(queued(&k).len(), 1);
    }

    #[test]
    fn an_answer_carries_the_option_and_the_text() {
        let k = Kit::new();
        k.agent(Role::Cook, "pc");
        let said = |option, text| {
            let id = post(&k, "pc", &["Wait", "Ask again"]);
            answer(&k.ctx(None), id, option, text).unwrap();
            let text = queued(&k).pop().unwrap().1;
            text.replace(&format!("#{id} (The thread is answered)"), "N")
        };
        assert_eq!(
            said(Some(2), None),
            "The human chose 'Ask again' on notice N."
        );
        assert_eq!(
            said(Some(1), Some("till Monday")),
            "The human chose 'Wait' on notice N: till Monday"
        );
        assert_eq!(said(None, Some("ok")), "The human answered notice N: ok");
        let id = post(&k, "pc", &["Wait"]);
        assert!(answer(&k.ctx(None), id, Some(0), None).is_err());
        assert!(answer(&k.ctx(None), id, Some(2), None).is_err());
        assert!(answer(&k.ctx(None), id, None, Some("  ")).is_err());
        assert_eq!(
            k.ledger.notice(id).unwrap().unwrap().state,
            NoticeState::Unread
        );
    }

    #[test]
    fn no_agent_settles_a_notice() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.agent(Role::Chef, "ph");
        let id = post(&k, "ps", &[]);
        for pane in ["ps", "ph"] {
            assert!(read(&k.ctx(Some(pane)), id).is_err(), "{pane}");
        }
    }

    #[test]
    fn a_closed_cooks_answer_goes_to_its_sous() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "pc");
        let id = post(&k, "pc", &["Wait"]);
        let orphan = post(&k, "pc", &["Wait"]);
        k.ledger.close_agent(cook, "done").unwrap();
        let out = read(&k.ctx(None), orphan).unwrap();
        assert!(out.contains("nobody to tell"), "{out}");
        assert!(queued(&k).is_empty());
        let sous = k.agent(Role::Sous, "ps");
        answer(&k.ctx(None), id, Some(1), None).unwrap();
        let (to, text) = queued(&k).pop().unwrap();
        assert_eq!(to, sous);
        assert!(text.contains("sent by cook-pc on T-1"), "{text}");
    }

    #[test]
    fn the_list_is_newest_first_and_keeps_to_the_tenant() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.api.add_pane("p9", "w9", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Sous),
                pane_id: "p9".into(),
                name: "other".into(),
                ..Default::default()
            })
            .unwrap();
        let a = post(&k, "ps", &[]);
        let b = post(&k, "ps", &["Wait"]);
        let u = post(&k, "p9", &[]);
        answer(&k.ctx(None), b, Some(1), None).unwrap();
        let ids = |pane, unread| -> Vec<i64> {
            let out = list(&k.ctx(pane), unread).unwrap();
            out.lines()
                .filter_map(|l| l.strip_prefix('#')?.split(' ').next()?.parse().ok())
                .collect()
        };
        assert_eq!(ids(None, false), [u, b, a]);
        assert_eq!(ids(None, true), [u, a]);
        assert_eq!(ids(Some("ps"), false), [b, a]);
        assert!(list(&k.ctx(None), false).unwrap().contains(": Wait"));
        let status = crate::commands::status::status(&k.ctx(Some("ps"))).unwrap();
        assert!(status.contains("UNREAD NOTICES (1)"), "{status}");
        assert!(!status.contains("other"), "{status}");
    }

    #[test]
    fn unread_past_the_tenants_time_is_overdue() {
        let mut k = Kit::new();
        k.agent(Role::Sous, "ps");
        let dflt = post(&k, "ps", &[]);
        k.cfg.tenants[0].notice_remind = Some("30m".into());
        let own = post(&k, "ps", &[]);
        let at = |id, m| {
            let n = k.ledger.notice(id).unwrap().unwrap();
            n.overdue(chrono::Utc::now() + chrono::Duration::minutes(m))
        };
        assert_eq!((at(dflt, 239), at(dflt, 241)), (false, true), "4h");
        assert_eq!((at(own, 29), at(own, 31)), (false, true));
        read(&k.ctx(None), own).unwrap();
        assert!(!at(own, 31), "read");
    }
}
