//! Orders (ledger v26, spec 2026-12-30-kitchen-orders): what the human asked a sous for in chat.
//! The sous writes one down and keeps its state; only the human closes it. The answer goes on
//! the pass as a notice tied to the order: settling either settles both.

use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};

use super::{Ledger, NewNotice, now};

/// Log lines kept in an `Order`, the newest.
const LOG_LINES: i64 = 50;
/// An order that waits on someone outside the kitchen may stay silent this long.
const WAITING_SILENCE: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderState {
    New,
    Working,
    Waiting,
    Asks,
    Ready,
}

impl OrderState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Asks => "asks",
            Self::Ready => "ready",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::New,
            Self::Working,
            Self::Waiting,
            Self::Asks,
            Self::Ready,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

/// A part of a big order's plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub n: i64,
    pub title: String,
    pub task_id: Option<String>,
    /// Done by hand, or its task is accepted.
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: i64,
    pub tenant: String,
    pub title: String,
    pub said: String,
    pub state: OrderState,
    pub waits_on: Option<String>,
    pub now: Option<String>,
    pub answer: Option<String>,
    pub task_id: Option<String>,
    pub converting: bool,
    pub created_at: String,
    pub changed_at: String,
    pub reminded_at: Option<String>,
    pub closed_at: Option<String>,
    pub parts: Vec<Part>,
    /// (when, what), oldest first.
    pub log: Vec<(String, String)>,
}

impl Order {
    /// How long nothing was heard of it, once that is too long: `remind`, or a day for one that
    /// waits on somebody else. Never for one that waits on the human.
    pub fn silent(&self, remind: Duration, now: DateTime<Utc>) -> Option<Duration> {
        if self.closed_at.is_some() {
            return None;
        }
        let limit = match self.state {
            // The sous owes the task, whatever the order waits on.
            _ if self.converting => remind,
            OrderState::New | OrderState::Working => remind,
            OrderState::Waiting => remind.max(WAITING_SILENCE),
            OrderState::Asks | OrderState::Ready => return None,
        };
        let since = DateTime::parse_from_rfc3339(&self.changed_at).ok()?;
        let gone = now.signed_duration_since(since).to_std().ok()?;
        (gone >= limit).then_some(gone)
    }

    /// Its own task and its parts' tasks.
    pub fn tasks(&self) -> impl Iterator<Item = &str> {
        self.task_id
            .as_deref()
            .into_iter()
            .chain(self.parts.iter().filter_map(|p| p.task_id.as_deref()))
    }
}

pub struct NewOrder<'a> {
    pub tenant: &'a str,
    pub title: &'a str,
    pub said: &'a str,
    pub task_id: Option<&'a str>,
    pub parts: &'a [String],
}

/// What `change_order` sets; `None` leaves a field as it is. A new state drops `waits_on`
/// unless it is given.
#[derive(Debug, Default)]
pub struct OrderChange<'a> {
    pub state: Option<OrderState>,
    pub waits_on: Option<&'a str>,
    pub now: Option<&'a str>,
    pub task_id: Option<&'a str>,
}

const COLS: &str = "id, tenant, title, said, state, waits_on, now_text, answer, task_id, \
                    converting, created_at, changed_at, reminded_at, closed_at";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Order> {
    let state: String = r.get(4)?;
    Ok(Order {
        id: r.get(0)?,
        tenant: r.get(1)?,
        title: r.get(2)?,
        said: r.get(3)?,
        state: OrderState::parse(&state).unwrap_or(OrderState::New),
        waits_on: r.get(5)?,
        now: r.get(6)?,
        answer: r.get(7)?,
        task_id: r.get(8)?,
        converting: r.get(9)?,
        created_at: r.get(10)?,
        changed_at: r.get(11)?,
        reminded_at: r.get(12)?,
        closed_at: r.get(13)?,
        parts: vec![],
        log: vec![],
    })
}

impl Ledger {
    pub fn add_order(&self, o: &NewOrder) -> anyhow::Result<i64> {
        self.atomic(|| {
            let at = now();
            self.conn.execute(
                "INSERT INTO orders(tenant, title, said, task_id, created_at, changed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                params![o.tenant, o.title, o.said, o.task_id, at],
            )?;
            let id = self.conn.last_insert_rowid();
            self.log_order(id, "written down")?;
            self.insert_parts(id, o.parts)?;
            Ok(id)
        })
    }

    pub fn order(&self, id: i64) -> anyhow::Result<Option<Order>> {
        let found = self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM orders WHERE id = ?1"),
                [id],
                row,
            )
            .optional()?;
        found.map(|o| self.fill_order(o)).transpose()
    }

    /// Oldest first; of one tenant or of all.
    pub fn open_orders(&self, tenant: Option<&str>) -> anyhow::Result<Vec<Order>> {
        self.orders_where("closed_at IS NULL AND (?1 IS NULL OR tenant = ?1)", tenant)
    }

    /// Closed at `since` (UTC, RFC 3339) or later, oldest first.
    pub fn orders_closed_since(&self, since: &str) -> anyhow::Result<Vec<Order>> {
        self.orders_where("closed_at >= ?1", Some(since))
    }

    /// Open and closed, oldest first.
    pub fn all_orders(&self, tenant: Option<&str>) -> anyhow::Result<Vec<Order>> {
        self.orders_where("(?1 IS NULL OR tenant = ?1)", tenant)
    }

    fn orders_where(&self, cond: &str, arg: Option<&str>) -> anyhow::Result<Vec<Order>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLS} FROM orders WHERE {cond} ORDER BY id"
        ))?;
        let rows = st.query_map([arg], row)?.collect::<Result<Vec<_>, _>>()?;
        rows.into_iter().map(|o| self.fill_order(o)).collect()
    }

    fn fill_order(&self, mut o: Order) -> anyhow::Result<Order> {
        let mut st = self.conn.prepare_cached(
            "SELECT p.n, p.title, p.task_id, p.done_at IS NOT NULL OR COALESCE(
                 (SELECT t.accepted_at IS NOT NULL FROM tasks t
                  WHERE (t.tenant = ?2 AND t.task_id = p.task_id)
                     OR (t.tenant = ?2 AND t.ref = p.task_id) ORDER BY t.id DESC LIMIT 1), 0)
             FROM order_parts p WHERE p.order_id = ?1 ORDER BY p.n",
        )?;
        o.parts = st
            .query_map(params![o.id, o.tenant], |r| {
                Ok(Part {
                    n: r.get(0)?,
                    title: r.get(1)?,
                    task_id: r.get(2)?,
                    done: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut st = self.conn.prepare_cached(
            "SELECT at, text FROM order_log WHERE order_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        o.log = st
            .query_map(params![o.id, LOG_LINES], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        o.log.reverse();
        Ok(o)
    }

    fn log_order(&self, id: i64, text: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO order_log(order_id, at, text) VALUES (?1, ?2, ?3)",
            params![id, now(), text],
        )?;
        Ok(())
    }

    fn insert_parts(&self, id: i64, parts: &[String]) -> anyhow::Result<()> {
        for p in parts {
            self.conn.execute(
                "INSERT INTO order_parts(order_id, n, title)
                 VALUES (?1, (SELECT COALESCE(MAX(n), 0) + 1 FROM order_parts WHERE order_id = ?1), ?2)",
                params![id, p],
            )?;
        }
        Ok(())
    }

    /// Something was heard of it: the silence starts over. The order must be open.
    fn touch_order(&self, id: i64, log: &str) -> anyhow::Result<()> {
        let n = self.conn.execute(
            "UPDATE orders SET changed_at = ?2, reminded_at = NULL
             WHERE id = ?1 AND closed_at IS NULL",
            params![id, now()],
        )?;
        anyhow::ensure!(n == 1, "order #{id} is closed");
        self.log_order(id, log)
    }

    pub fn change_order(&self, id: i64, c: &OrderChange, log: &str) -> anyhow::Result<()> {
        self.atomic(|| {
            self.touch_order(id, log)?;
            self.conn.execute(
                "UPDATE orders SET
                     waits_on = CASE WHEN ?2 IS NULL THEN COALESCE(?3, waits_on) ELSE ?3 END,
                     state = COALESCE(?2, state), now_text = COALESCE(?4, now_text),
                     task_id = COALESCE(?5, task_id)
                 WHERE id = ?1",
                params![
                    id,
                    c.state.map(OrderState::as_str),
                    c.waits_on,
                    c.now,
                    c.task_id
                ],
            )?;
            Ok(())
        })
    }

    /// The answer is here: `ready`, and `notice` puts it on the pass in place of an earlier one
    /// still unread. The notice's number.
    pub fn ready_order(&self, id: i64, notice: &NewNotice) -> anyhow::Result<i64> {
        self.atomic(|| {
            self.touch_order(id, "answer ready")?;
            self.conn.execute(
                "UPDATE orders SET state = 'ready', waits_on = NULL, answer = ?2 WHERE id = ?1",
                params![id, notice.body],
            )?;
            self.retire_order_notice(id)?;
            let n = self.add_notice(notice)?;
            self.conn.execute(
                "UPDATE notices SET order_id = ?2 WHERE id = ?1",
                params![n, id],
            )?;
            Ok(n)
        })
    }

    fn retire_order_notice(&self, id: i64) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE notices SET state = 'read', settled_at = ?2
             WHERE order_id = ?1 AND state = 'unread'",
            params![id, now()],
        )?;
        Ok(())
    }

    pub fn add_parts(&self, id: i64, parts: &[String]) -> anyhow::Result<()> {
        self.atomic(|| {
            self.touch_order(id, &format!("plan: {} more parts", parts.len()))?;
            self.insert_parts(id, parts)
        })
    }

    /// Changes part `n`; false when the order has no such part.
    pub fn change_part(
        &self,
        id: i64,
        n: i64,
        title: Option<&str>,
        task_id: Option<&str>,
        done: bool,
    ) -> anyhow::Result<bool> {
        self.atomic(|| {
            let found = self.conn.execute(
                "UPDATE order_parts SET title = COALESCE(?3, title), task_id = COALESCE(?4, task_id),
                     done_at = CASE WHEN ?5 THEN COALESCE(done_at, ?6) ELSE done_at END
                 WHERE order_id = ?1 AND n = ?2",
                params![id, n, title, task_id, done, now()],
            )?;
            if found == 0 {
                return Ok(false);
            }
            let what = match (done, task_id) {
                (true, _) => format!("part {n} done"),
                (_, Some(t)) => format!("part {n} is {t}"),
                _ => format!("part {n} renamed"),
            };
            self.touch_order(id, &what)?;
            Ok(true)
        })
    }

    /// The human wants it as a tracker task: `ask` (agent, text) finds or makes one, and the order
    /// stays until then.
    pub fn convert_order(&self, id: i64, ask: (i64, &str)) -> anyhow::Result<()> {
        self.atomic(|| {
            self.touch_order(id, "to a task")?;
            self.conn
                .execute("UPDATE orders SET converting = 1 WHERE id = ?1", [id])?;
            // Reading its answer now would close it before it has a task.
            self.retire_order_notice(id)?;
            self.queue_prompt(ask.0, "you", ask.1)?;
            Ok(())
        })
    }

    /// Off the board, its unread notice read, and `tell` (agent, text) hears of it. False when it
    /// was closed already.
    pub fn close_order(
        &self,
        id: i64,
        log: &str,
        task_id: Option<&str>,
        tell: Option<(i64, &str)>,
    ) -> anyhow::Result<bool> {
        self.atomic(|| {
            let n = self.conn.execute(
                "UPDATE orders SET closed_at = ?2, changed_at = ?2, converting = 0,
                     task_id = COALESCE(?3, task_id)
                 WHERE id = ?1 AND closed_at IS NULL",
                params![id, now(), task_id],
            )?;
            if n == 0 {
                return Ok(false);
            }
            self.log_order(id, log)?;
            self.retire_order_notice(id)?;
            if let Some((agent, text)) = tell {
                self.queue_prompt(agent, "you", text)?;
            }
            Ok(true)
        })
    }

    /// Undo of a close or a conversion; false when it is open and not becoming a task.
    pub fn reopen_order(&self, id: i64, tell: Option<(i64, &str)>) -> anyhow::Result<bool> {
        self.atomic(|| {
            let n = self.conn.execute(
                "UPDATE orders SET closed_at = NULL, converting = 0, changed_at = ?2,
                     reminded_at = NULL
                 WHERE id = ?1 AND (closed_at IS NOT NULL OR converting)",
                params![id, now()],
            )?;
            if n == 0 {
                return Ok(false);
            }
            self.log_order(id, "back on the board")?;
            // Its answer waits for the human again, on the pass too.
            self.conn.execute(
                "UPDATE notices SET state = 'unread', settled_at = NULL
                 WHERE state = 'read' AND id = (SELECT MAX(id) FROM notices WHERE order_id = ?1)
                   AND EXISTS (SELECT 1 FROM orders WHERE id = ?1 AND state = 'ready')",
                [id],
            )?;
            if let Some((agent, text)) = tell {
                self.queue_prompt(agent, "you", text)?;
            }
            Ok(true)
        })
    }

    /// The silence since `changed_at` has had its reminder; news since then begins another.
    pub fn mark_order_reminded(&self, id: i64, changed_at: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE orders SET reminded_at = ?2 WHERE id = ?1 AND changed_at = ?3",
            params![id, now(), changed_at],
        )?;
        Ok(())
    }

    /// The human settled the notice of an order's answer: read, the order is over; answered, the
    /// sous has more to do. Nothing when the order moved on since.
    pub(super) fn settle_order_answer(&self, id: i64, answer: Option<&str>) -> anyhow::Result<()> {
        let Some(o) = self.order(id)? else {
            return Ok(());
        };
        if o.closed_at.is_some() || o.state != OrderState::Ready {
            return Ok(());
        }
        match answer {
            None => self
                .close_order(id, "read and closed", None, None)
                .map(|_| ()),
            Some(a) => {
                let c = OrderChange {
                    state: Some(OrderState::Working),
                    ..Default::default()
                };
                self.change_order(id, &c, &format!("you answered: {a}"))
            }
        }
    }

    /// Tests: every open order was last heard of `hours` ago.
    #[cfg(test)]
    pub fn age_orders(&self, hours: i64) {
        let at = (Utc::now() - chrono::Duration::hours(hours)).to_rfc3339();
        self.conn
            .execute("UPDATE orders SET changed_at = ?1", [at])
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{NewAgent, NoticeState, Role};

    fn add(l: &Ledger, tenant: &str, task: Option<&str>, parts: &[&str]) -> i64 {
        let parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
        l.add_order(&NewOrder {
            tenant,
            title: "headline variants",
            said: "give me\nthree variants",
            task_id: task,
            parts: &parts,
        })
        .unwrap()
    }

    fn notice(body: &str) -> NewNotice {
        NewNotice {
            tenant: "t".into(),
            agent_id: 1,
            task_id: "order #1".into(),
            title: "headline variants".into(),
            body: body.into(),
            options: vec![],
            links: vec![],
            remind_after: Duration::from_secs(60),
        }
    }

    #[test]
    fn an_order_keeps_its_words_parts_and_log() {
        let l = Ledger::open_memory().unwrap();
        let id = add(&l, "t", None, &["one", "two"]);
        l.add_parts(id, &["three".into()]).unwrap();
        let o = l.order(id).unwrap().unwrap();
        assert_eq!(o.said, "give me\nthree variants");
        assert_eq!(o.state, OrderState::New);
        let parts: Vec<_> = o.parts.iter().map(|p| (p.n, p.title.as_str())).collect();
        assert_eq!(parts, [(1, "one"), (2, "two"), (3, "three")]);
        assert_eq!(o.log[0].1, "written down");
        assert_eq!(o.log.len(), 2);
        assert!(!l.change_part(id, 9, Some("x"), None, false).unwrap());
        assert!(l.change_part(id, 2, None, None, true).unwrap());
        assert!(l.order(id).unwrap().unwrap().parts[1].done);
    }

    #[test]
    fn a_part_follows_the_acceptance_of_its_task() {
        let l = Ledger::open_memory().unwrap();
        let cook = l
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Cook),
                pane_id: "p".into(),
                name: "c".into(),
                ..Default::default()
            })
            .unwrap();
        let id = add(&l, "t", None, &["one"]);
        l.change_part(id, 1, None, Some("T-1"), false).unwrap();
        let done = || l.order(id).unwrap().unwrap().parts[0].done;
        assert!(!done(), "no such task yet");
        l.create_task("t", "T-1", "x", cook).unwrap();
        l.finish_task(cook, "done", None, None, "none").unwrap();
        assert!(!done(), "not accepted");
        l.accept_task("t", "T-1").unwrap();
        assert!(done());
        // The tracker number the cook was hired with names the task as well.
        l.set_task_names(1, Some("ACME-7"), "x").unwrap();
        l.change_part(id, 1, None, Some("ACME-7"), false).unwrap();
        assert!(done());
        l.lift_acceptance(cook).unwrap();
        assert!(!done(), "lifted");
    }

    #[test]
    fn closed_orders_leave_the_list_and_come_back() {
        let l = Ledger::open_memory().unwrap();
        let (a, b) = (add(&l, "t", None, &[]), add(&l, "u", None, &[]));
        let open = |t| -> Vec<i64> { l.open_orders(t).unwrap().iter().map(|o| o.id).collect() };
        assert_eq!((open(None), open(Some("u"))), (vec![a, b], vec![b]));
        let before = now();
        assert!(l.close_order(a, "closed", None, None).unwrap());
        assert!(!l.close_order(a, "closed", None, None).unwrap(), "once");
        assert_eq!(open(None), [b]);
        assert_eq!(l.orders_closed_since(&before).unwrap().len(), 1);
        assert_eq!(l.all_orders(Some("t")).unwrap().len(), 1);
        let c = OrderChange::default();
        assert!(l.change_order(a, &c, "x").is_err(), "closed");
        assert!(l.reopen_order(a, None).unwrap());
        assert!(!l.reopen_order(a, None).unwrap(), "open already");
        assert_eq!(open(None), [a, b]);
    }

    #[test]
    fn a_change_starts_the_silence_over_and_a_new_state_drops_whom_it_waited_on() {
        let l = Ledger::open_memory().unwrap();
        let id = add(&l, "t", None, &[]);
        let get = || l.order(id).unwrap().unwrap();
        let four = Duration::from_secs(4 * 3600);
        let set = |state, waits_on| {
            let c = OrderChange {
                state,
                waits_on,
                ..Default::default()
            };
            l.change_order(id, &c, "x").unwrap();
        };
        l.age_orders(5);
        l.mark_order_reminded(id, "before the news").unwrap();
        assert!(l.order(id).unwrap().unwrap().reminded_at.is_none());
        let at = l.order(id).unwrap().unwrap().changed_at;
        l.mark_order_reminded(id, &at).unwrap();
        assert!(get().silent(four, Utc::now()).is_some());
        set(Some(OrderState::Waiting), Some("Sam"));
        assert_eq!(get().waits_on.as_deref(), Some("Sam"));
        assert_eq!(get().reminded_at, None);
        assert_eq!(get().silent(four, Utc::now()), None);
        l.age_orders(5);
        assert_eq!(get().silent(four, Utc::now()), None, "waits on another");
        l.age_orders(25);
        assert!(get().silent(four, Utc::now()).is_some());
        set(None, None);
        assert_eq!(get().waits_on.as_deref(), Some("Sam"));
        set(Some(OrderState::Asks), None);
        assert_eq!(get().waits_on, None);
        l.age_orders(100);
        assert_eq!(get().silent(four, Utc::now()), None, "waits on the human");
    }

    #[test]
    fn the_answers_notice_and_the_order_settle_together() {
        let l = Ledger::open_memory().unwrap();
        let id = add(&l, "t", None, &[]);
        let state = |n| l.notice(n).unwrap().unwrap().state;
        let get = || l.order(id).unwrap().unwrap();
        let first = l.ready_order(id, &notice("a")).unwrap();
        let second = l.ready_order(id, &notice("b")).unwrap();
        assert_eq!(state(first), NoticeState::Read, "replaced");
        assert_eq!(get().answer.as_deref(), Some("b"));
        l.settle_notice(second, Some("shorter"), None).unwrap();
        assert_eq!((get().state, get().closed_at), (OrderState::Working, None));
        let third = l.ready_order(id, &notice("c")).unwrap();
        l.settle_notice(third, None, None).unwrap();
        assert!(get().closed_at.is_some());
        l.reopen_order(id, None).unwrap();
        let fourth = l.ready_order(id, &notice("d")).unwrap();
        // The sous went on before the human read the answer: reading it does not close the order.
        let c = OrderChange {
            state: Some(OrderState::Working),
            ..Default::default()
        };
        l.change_order(id, &c, "more to do").unwrap();
        l.settle_notice(fourth, None, None).unwrap();
        assert!(get().closed_at.is_none());
        let fifth = l.ready_order(id, &notice("e")).unwrap();
        l.close_order(id, "closed", None, None).unwrap();
        assert_eq!(state(fifth), NoticeState::Read);
    }
}
