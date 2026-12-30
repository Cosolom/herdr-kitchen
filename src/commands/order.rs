//! `kitchen order`: what the human asked a sous for in chat, until the human closes it (spec
//! 2026-12-30-kitchen-orders). The sous writes; closing, converting and reopening are the
//! human's, behind the board's buttons.

use std::fmt::Write as _;
use std::path::Path;

use super::Ctx;
use super::notice::{minute, one_line, read_body};
use crate::ledger::{Agent, NewNotice, NewOrder, Order, OrderChange, OrderState, Role};

/// The calling sous and its tenant.
fn sous(ctx: &Ctx) -> anyhow::Result<(Agent, String)> {
    let me = ctx
        .caller()?
        .filter(|a| a.role == Role::Sous)
        .ok_or_else(|| anyhow::anyhow!("only a sous writes orders, from its pane"))?;
    let tenant = me
        .tenant
        .clone()
        .ok_or_else(|| anyhow::anyhow!("{} has no tenant", me.name))?;
    Ok((me, tenant))
}

/// Order `id`, which must be an open one of the calling sous's tenant.
fn mine(ctx: &Ctx, id: i64) -> anyhow::Result<(Agent, Order)> {
    let (me, tenant) = sous(ctx)?;
    let o = ctx
        .ledger
        .order(id)?
        .filter(|o| o.tenant == tenant)
        .ok_or_else(|| anyhow::anyhow!("no order #{id} in {tenant}"))?;
    anyhow::ensure!(o.closed_at.is_none(), "order #{id} is closed by the human");
    Ok((me, o))
}

fn get(ctx: &Ctx, id: i64) -> anyhow::Result<Order> {
    ctx.ledger
        .order(id)?
        .ok_or_else(|| anyhow::anyhow!("no order #{id}"))
}

fn titles(parts: &[String]) -> anyhow::Result<Vec<String>> {
    parts.iter().map(|p| one_line("a part", p)).collect()
}

fn opt_line(what: &str, v: Option<&str>) -> anyhow::Result<Option<String>> {
    v.map(|v| one_line(what, v)).transpose()
}

pub fn add(
    ctx: &Ctx,
    title: &str,
    said_file: &Path,
    task: Option<&str>,
    parts: &[String],
) -> anyhow::Result<String> {
    let (_, tenant) = sous(ctx)?;
    let id = ctx.ledger.add_order(&NewOrder {
        tenant: &tenant,
        title: &one_line("--title", title)?,
        said: &read_body(ctx, "--said-file", said_file)?,
        task_id: opt_line("--task", task)?.as_deref(),
        parts: &titles(parts)?,
    })?;
    Ok(format!(
        "Order #{id} is on the board. Keep it current with `kitchen order set {id}`; the answer goes \
         with `kitchen order ready {id}`."
    ))
}

pub struct Set<'a> {
    pub state: Option<&'a str>,
    pub on: Option<&'a str>,
    pub now: Option<&'a str>,
    pub task: Option<&'a str>,
}

pub fn set(ctx: &Ctx, id: i64, s: &Set) -> anyhow::Result<String> {
    let (_, o) = mine(ctx, id)?;
    let state = s
        .state
        .map(|v| {
            OrderState::parse(v)
                .filter(|v| *v != OrderState::Ready)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "--state is new, working, waiting or asks (an answer: `kitchen order ready {id}`)"
                    )
                })
        })
        .transpose()?;
    let on = opt_line("--on", s.on)?;
    let task = opt_line("--task", s.task)?;
    let now = s.now.map(str::trim).filter(|n| !n.is_empty());
    anyhow::ensure!(
        now.is_none_or(|n| n.len() <= 4096),
        "--now is a line or a few"
    );
    match state {
        Some(OrderState::Waiting) => {
            anyhow::ensure!(on.is_some(), "waiting needs --on: whom or what it waits on");
        }
        Some(OrderState::Asks) => {
            anyhow::ensure!(on.is_some(), "asks needs --on: what the human must do");
        }
        Some(_) => anyhow::ensure!(on.is_none(), "--on goes with waiting or asks"),
        None => anyhow::ensure!(
            on.is_none() || matches!(o.state, OrderState::Waiting | OrderState::Asks),
            "--on goes with waiting or asks"
        ),
    }
    let mut what: Vec<String> = vec![];
    if let Some(v) = state {
        what.push(match &on {
            Some(on) => format!("{}: {on}", v.as_str()),
            None => v.as_str().into(),
        });
    } else if let Some(on) = &on {
        what.push(on.clone());
    }
    what.extend(task.as_ref().map(|t| format!("task {t}")));
    what.extend(now.map(String::from));
    anyhow::ensure!(!what.is_empty(), "nothing to set");
    let change = OrderChange {
        state,
        waits_on: on.as_deref(),
        now,
        task_id: task.as_deref(),
    };
    ctx.ledger.change_order(id, &change, &what.join(" · "))?;
    line(&get(ctx, id)?)
}

/// The answer: on the pass as a notice, one thing with the order.
pub fn ready(ctx: &Ctx, id: i64, body_file: &Path) -> anyhow::Result<String> {
    let (me, o) = mine(ctx, id)?;
    let n = ctx.ledger.ready_order(
        id,
        &NewNotice {
            remind_after: ctx.cfg.notice_remind(&o.tenant),
            agent_id: me.id,
            task_id: o.task_id.unwrap_or_else(|| format!("order #{id}")),
            tenant: o.tenant,
            title: o.title,
            body: read_body(ctx, "--body-file", body_file)?,
            options: vec![],
            links: vec![],
        },
    )?;
    ctx.ledger.log_event(
        "notice_sent",
        &serde_json::json!({"id": n, "agent": me.id, "order": id}),
    )?;
    Ok(format!(
        "Order #{id}: the answer is on the pass (notice #{n}). Do not wait: a message comes when the \
         human reads it, which closes the order, or answers it."
    ))
}

pub fn plan(ctx: &Ctx, id: i64, parts: &[String]) -> anyhow::Result<String> {
    mine(ctx, id)?;
    ctx.ledger.add_parts(id, &titles(parts)?)?;
    detail(&get(ctx, id)?)
}

pub fn part(
    ctx: &Ctx,
    id: i64,
    n: i64,
    title: Option<&str>,
    task: Option<&str>,
    done: bool,
) -> anyhow::Result<String> {
    let (_, o) = mine(ctx, id)?;
    let (title, task) = (opt_line("--title", title)?, opt_line("--task", task)?);
    anyhow::ensure!(
        done || title.is_some() || task.is_some(),
        "give --task, --done or --title"
    );
    let found = ctx
        .ledger
        .change_part(id, n, title.as_deref(), task.as_deref(), done)?;
    anyhow::ensure!(found, "order #{id} has {} parts", o.parts.len());
    detail(&get(ctx, id)?)
}

/// The tracker task the human asked for is there: the order leaves the board.
pub fn tasked(ctx: &Ctx, id: i64, task: &str) -> anyhow::Result<String> {
    let (_, o) = mine(ctx, id)?;
    anyhow::ensure!(
        o.converting,
        "the human did not ask to turn order #{id} into a task; to note its task: \
         `kitchen order set {id} --task ID`"
    );
    let task = one_line("--task", task)?;
    ctx.ledger
        .close_order(id, &format!("now {task}"), Some(&task), None)?;
    Ok(format!("Order #{id} is {task} now and off the board."))
}

/// The human is done with it.
pub fn close(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    ctx.require_human()?;
    let o = get(ctx, id)?;
    let sous = ctx.ledger.sous_of(&o.tenant)?;
    let text = format!(
        "The human closed order #{id} ({}). Nothing more to do on it.",
        o.title
    );
    let closed = ctx.ledger.close_order(
        id,
        "closed",
        None,
        sous.as_ref().map(|s| (s.id, text.as_str())),
    )?;
    anyhow::ensure!(closed, "order #{id} is closed already");
    crate::bus::wake(&ctx.state_dir);
    Ok(format!("order #{id} closed · u brings it back"))
}

/// The human wants it in the tracker, not on the board.
pub fn to_task(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    ctx.require_human()?;
    let o = get(ctx, id)?;
    anyhow::ensure!(o.closed_at.is_none(), "order #{id} is closed already");
    if let Some(task) = &o.task_id {
        ctx.ledger
            .close_order(id, &format!("left for {task}"), None, None)?;
        return Ok(format!("order #{id} is {task} · u brings it back"));
    }
    anyhow::ensure!(!o.converting, "order #{id} is becoming a task already");
    let sous = ctx.ledger.sous_of(&o.tenant)?.ok_or_else(|| {
        anyhow::anyhow!(
            "{} has no live sous to make the task; the order stays",
            o.tenant
        )
    })?;
    let text = format!(
        "The human wants order #{id} ({}) as a tracker task. Find the task it belongs to, or create \
         one with the human's words and the plan (`kitchen order list` shows both), then run \
         `kitchen order tasked {id} --task <ID>`. Work in progress goes on.",
        o.title
    );
    ctx.ledger.convert_order(id, (sous.id, &text))?;
    crate::bus::wake(&ctx.state_dir);
    Ok(format!(
        "order #{id}: {} finds or makes its task",
        sous.name
    ))
}

/// Undo of a close or a conversion.
pub fn reopen(ctx: &Ctx, id: i64) -> anyhow::Result<String> {
    ctx.require_human()?;
    let o = get(ctx, id)?;
    let sous = ctx.ledger.sous_of(&o.tenant)?;
    let text = format!(
        "The human put order #{id} ({}) back on the board: it is an open order again.",
        o.title
    );
    let back = ctx
        .ledger
        .reopen_order(id, sous.as_ref().map(|s| (s.id, text.as_str())))?;
    anyhow::ensure!(back, "order #{id} is open");
    crate::bus::wake(&ctx.state_dir);
    Ok(format!("order #{id} is back"))
}

/// An agent sees its own tenant's orders, the chef and the human all.
pub fn list(ctx: &Ctx, all: bool) -> anyhow::Result<String> {
    let scope = ctx
        .caller()?
        .filter(|a| a.role != Role::Chef)
        .map(|a| a.tenant.unwrap_or_default());
    let orders = if all {
        ctx.ledger.all_orders(scope.as_deref())?
    } else {
        ctx.ledger.open_orders(scope.as_deref())?
    };
    if orders.is_empty() {
        return Ok(if all { "no orders" } else { "no open orders" }.into());
    }
    let details = orders.iter().map(detail).collect::<Result<Vec<_>, _>>()?;
    Ok(details.join("\n\n"))
}

/// `#7 acme › working · 3/7 · ACME-1 · since 2026-12-30 10:00 · Headline variants`.
pub(crate) fn line(o: &Order) -> anyhow::Result<String> {
    let mut out = format!("#{} {} › {}", o.id, o.tenant, o.state.as_str());
    if let Some(on) = &o.waits_on {
        write!(out, " ({on})")?;
    }
    if o.converting {
        write!(out, " · to become a task")?;
    }
    if !o.parts.is_empty() {
        let done = o.parts.iter().filter(|p| p.done).count();
        write!(out, " · {done}/{}", o.parts.len())?;
    }
    if let Some(t) = &o.task_id {
        write!(out, " · {t}")?;
    }
    match &o.closed_at {
        Some(at) => write!(out, " · closed {}", minute(at))?,
        None => write!(out, " · since {}", minute(&o.created_at))?,
    }
    write!(out, " · {}", o.title)?;
    Ok(out)
}

fn detail(o: &Order) -> anyhow::Result<String> {
    let mut out = line(o)?;
    for l in o.said.lines() {
        write!(out, "\n    > {l}")?;
    }
    if let Some(now) = &o.now {
        write!(out, "\n    now: {now}")?;
    }
    for p in &o.parts {
        let mark = if p.done { "x" } else { " " };
        write!(out, "\n    [{mark}] {} {}", p.n, p.title)?;
        if let Some(t) = &p.task_id {
            write!(out, " · {t}")?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::notice;
    use crate::commands::testkit::Kit;
    use crate::ledger::{NewAgent, NoticeState};

    fn write(k: &Kit, text: &str) {
        std::fs::write(k.cfg.tenants[0].root.join("o.md"), text).unwrap();
    }

    fn post(k: &Kit, task: Option<&str>, parts: &[&str]) -> i64 {
        write(k, "please\nthree variants\n");
        let parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
        add(
            &k.ctx(Some("ps")),
            "Variants",
            Path::new("o.md"),
            task,
            &parts,
        )
        .unwrap();
        k.ledger.all_orders(None).unwrap().last().unwrap().id
    }

    fn state(k: &Kit, id: i64, state: &str, on: Option<&str>) -> anyhow::Result<String> {
        let s = Set {
            state: Some(state),
            on,
            now: None,
            task: None,
        };
        set(&k.ctx(Some("ps")), id, &s)
    }

    fn answer(k: &Kit, id: i64, text: &str) -> i64 {
        write(k, text);
        ready(&k.ctx(Some("ps")), id, Path::new("o.md")).unwrap();
        k.ledger.notices(None, false).unwrap()[0].id
    }

    fn queued(k: &Kit) -> Vec<String> {
        let rows = k.ledger.queued_prompts(None).unwrap();
        rows.into_iter().map(|r| r.text).collect()
    }

    fn order(k: &Kit, id: i64) -> Order {
        k.ledger.order(id).unwrap().unwrap()
    }

    #[test]
    fn only_the_tenants_sous_writes_and_only_the_human_closes() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        k.agent(Role::Cook, "pc");
        k.api.add_pane("po", "w1", crate::herdr::AgentStatus::Idle);
        k.ledger
            .register_agent(NewAgent {
                tenant: Some("other".into()),
                role: Some(Role::Sous),
                pane_id: "po".into(),
                name: "sous".into(),
                ..Default::default()
            })
            .unwrap();
        let id = post(&k, None, &[]);
        assert_eq!(order(&k, id).said, "please\nthree variants");
        for pane in [None, Some("pc"), Some("po")] {
            assert!(plan(&k.ctx(pane), id, &["x".into()]).is_err(), "{pane:?}");
        }
        assert_eq!(list(&k.ctx(Some("po")), true).unwrap(), "no orders");
        for f in [close, to_task, reopen] {
            assert!(f(&k.ctx(Some("ps")), id).is_err());
        }
        assert!(tasked(&k.ctx(Some("ps")), id, "T-1").is_err(), "not asked");
        close(&k.ctx(None), id).unwrap();
        assert!(state(&k, id, "working", None).is_err(), "closed");
    }

    #[test]
    fn a_state_says_whom_it_waits_on() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = post(&k, None, &[]);
        assert!(state(&k, id, "waiting", None).is_err());
        assert!(state(&k, id, "asks", None).is_err());
        assert!(state(&k, id, "working", Some("Sam")).is_err());
        assert!(state(&k, id, "ready", None).is_err(), "has its own command");
        assert!(state(&k, id, "asks", Some("a\nb")).is_err());
        let out = state(&k, id, "waiting", Some("Sam")).unwrap();
        assert!(out.contains("waiting (Sam)"), "{out}");
        assert_eq!(order(&k, id).log.last().unwrap().1, "waiting: Sam");
        let nothing = Set {
            state: None,
            on: None,
            now: Some(" "),
            task: None,
        };
        assert!(set(&k.ctx(Some("ps")), id, &nothing).is_err());
    }

    #[test]
    fn a_plan_grows_and_its_parts_get_tasks() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = post(&k, None, &["one"]);
        let c = k.ctx(Some("ps"));
        plan(&c, id, &["two".into()]).unwrap();
        part(&c, id, 1, None, None, true).unwrap();
        let out = part(&c, id, 2, None, Some("T-2"), false).unwrap();
        assert!(out.contains("1/2"), "{out}");
        assert!(out.contains("[x] 1 one"), "{out}");
        assert!(out.contains("[ ] 2 two · T-2"), "{out}");
        assert!(part(&c, id, 3, None, None, true).is_err());
        assert!(part(&c, id, 1, None, None, false).is_err());
    }

    #[test]
    fn reading_the_answer_closes_the_order_and_a_text_keeps_it() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = post(&k, None, &[]);
        let n = answer(&k, id, "**here**");
        assert_eq!(order(&k, id).state, OrderState::Ready);
        notice::answer(&k.ctx(None), n, None, Some("shorter")).unwrap();
        assert_eq!(order(&k, id).state, OrderState::Working);
        let told = queued(&k).pop().unwrap();
        assert!(told.contains(&format!("Order #{id} goes on")), "{told}");
        let n = answer(&k, id, "short");
        notice::read(&k.ctx(None), n).unwrap();
        assert!(order(&k, id).closed_at.is_some());
        let told = queued(&k).pop().unwrap();
        assert!(told.contains(&format!("Order #{id} is closed")), "{told}");
    }

    #[test]
    fn closing_the_order_reads_its_answer() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = post(&k, None, &[]);
        let n = answer(&k, id, "here");
        close(&k.ctx(None), id).unwrap();
        assert_eq!(
            k.ledger.notice(n).unwrap().unwrap().state,
            NoticeState::Read
        );
        assert_eq!(queued(&k).len(), 1, "one message, not two");
        assert!(close(&k.ctx(None), id).is_err(), "once");
        reopen(&k.ctx(None), id).unwrap();
        assert!(order(&k, id).closed_at.is_none());
    }

    #[test]
    fn a_second_answer_replaces_the_first() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = post(&k, None, &[]);
        let first = answer(&k, id, "a");
        answer(&k, id, "b");
        assert_eq!(k.ledger.notices(None, true).unwrap().len(), 1);
        assert!(notice::read(&k.ctx(None), first).is_err(), "gone");
        assert!(order(&k, id).closed_at.is_none());
    }

    #[test]
    fn an_order_with_a_task_leaves_at_once_and_one_without_asks_for_it() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let has = post(&k, Some("T-1"), &[]);
        to_task(&k.ctx(None), has).unwrap();
        assert!(order(&k, has).closed_at.is_some());
        assert!(queued(&k).is_empty());
        let id = post(&k, None, &[]);
        to_task(&k.ctx(None), id).unwrap();
        assert!(order(&k, id).converting && order(&k, id).closed_at.is_none());
        let told = queued(&k).pop().unwrap();
        assert!(told.contains(&format!("order tasked {id}")), "{told}");
        assert!(to_task(&k.ctx(None), id).is_err(), "asked already");
        tasked(&k.ctx(Some("ps")), id, "T-9").unwrap();
        let o = order(&k, id);
        assert_eq!((o.task_id.as_deref(), o.converting), (Some("T-9"), false));
        assert!(o.closed_at.is_some());
        reopen(&k.ctx(None), id).unwrap();
        assert!(!order(&k, id).converting);
    }

    #[test]
    fn a_ready_order_on_its_way_to_a_task_leaves_the_pass_and_comes_back_with_its_answer() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let id = post(&k, None, &[]);
        let n = answer(&k, id, "cheaper there");
        let unread = || k.ledger.notice(n).unwrap().unwrap().state == NoticeState::Unread;
        to_task(&k.ctx(None), id).unwrap();
        assert!(!unread(), "nothing to read while it becomes a task");
        assert!(order(&k, id).converting);
        reopen(&k.ctx(None), id).unwrap();
        assert!(unread());
        close(&k.ctx(None), id).unwrap();
        assert!(!unread());
        reopen(&k.ctx(None), id).unwrap();
        assert!(unread());
        notice::answer(&k.ctx(None), n, None, Some("and the other?")).unwrap();
        assert_eq!(order(&k, id).state, OrderState::Working);
    }

    #[test]
    fn to_task_without_a_sous_changes_nothing() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        let id = post(&k, None, &[]);
        k.ledger.close_agent(sous, "gone").unwrap();
        let e = to_task(&k.ctx(None), id).unwrap_err().to_string();
        assert!(e.contains("no live sous"), "{e}");
        assert!(!order(&k, id).converting);
        close(&k.ctx(None), id).unwrap();
        assert!(queued(&k).is_empty());
    }
}
