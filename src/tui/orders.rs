//! The orders tab's rows and keys (canvas `Orders`; spec 2026-12-30-kitchen-orders): what the
//! human asked each sous for in chat, until the human closes it. Drawn by `view::orders`.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Color;

use super::app::{Act, App, Input};
use super::editor::Editor;
use super::model::{Inputs, Model, Node, NodeRole, age};
use super::theme::{AMBER, BLUE, DIM, RED, SOUS};
use crate::herdr::AgentStatus;
use crate::ledger::{Agent, Order, OrderState, Role};

/// Where an order stands for the human: the list's order inside a tenant, the cards' columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    You,
    Moving,
    Waiting,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::You, Group::Moving, Group::Waiting];
}

/// An open order as the board shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderRow {
    pub order: Order,
    pub group: Group,
    pub glyph: &'static str,
    pub color: Color,
    /// `cook 9 seo`, `waiting on Sam`.
    pub what: String,
    pub age: String,
    /// How long nothing was heard of it, past its tenant's `order_remind`.
    pub silent: Option<String>,
    /// A cook on it: the one that asks, else one at work.
    pub cook: Option<i64>,
    /// Parts done, of how many.
    pub done: usize,
    pub total: usize,
    /// The numbers of the parts a cook is at work on.
    pub busy: Vec<i64>,
}

/// The open orders, oldest first.
pub fn rows(i: &Inputs) -> Vec<OrderRow> {
    i.orders.iter().map(|o| row(i, o)).collect()
}

fn row(i: &Inputs, o: &Order) -> OrderRow {
    // By kitchen's task id or the tracker number the cook was hired with (`--ref`).
    let works_on = |a: &Agent, task: &str| {
        let reference = i
            .tasks
            .iter()
            .find(|t| t.agent_id == Some(a.id))
            .and_then(|t| t.r#ref.as_deref());
        a.task_id.as_deref() == Some(task) || reference == Some(task)
    };
    let cooks: Vec<&Agent> = i
        .agents
        .iter()
        .filter(|a| a.role == Role::Cook && a.tenant.as_deref() == Some(o.tenant.as_str()))
        .filter(|a| o.tasks().any(|t| works_on(a, t)))
        .collect();
    let asks = cooks
        .iter()
        .find(|a| i.human.iter().any(|q| q.agent_id == a.id));
    let at_work: Vec<&&Agent> = cooks
        .iter()
        .filter(|a| i.statuses.get(&a.pane_id) == Some(&AgentStatus::Working))
        .collect();
    let on = || o.waits_on.clone().unwrap_or_default();
    let (group, glyph, color, what) = if o.converting {
        (Group::Moving, "◌", SOUS, "becoming a task".to_string())
    } else if o.state == OrderState::Ready {
        (Group::You, "◇", BLUE, "answer ready".into())
    } else if o.state == OrderState::Asks {
        (Group::You, "●", RED, on())
    } else if let Some(a) = asks {
        (Group::You, "●", RED, format!("cook {} asks", a.name))
    } else if let [a] = at_work[..] {
        (Group::Moving, "●", AMBER, format!("cook {}", a.name))
    } else if !at_work.is_empty() {
        let n = at_work.len();
        (Group::Moving, "●", AMBER, format!("{n} cooks at work"))
    } else {
        match o.state {
            OrderState::Waiting => (Group::Waiting, "◌", DIM, format!("waiting on {}", on())),
            OrderState::New => (Group::Moving, "○", DIM, "not started".into()),
            _ => (Group::Moving, "●", AMBER, "the sous works on it".into()),
        }
    };
    let remind = i.order_remind.get(&o.tenant).copied();
    let silent = remind
        .filter(|_| group != Group::You)
        .and_then(|r| o.silent(r, i.now))
        .map(|_| age(&o.changed_at, i.now));
    OrderRow {
        group,
        glyph,
        color: if silent.is_some() { AMBER } else { color },
        what,
        age: age(&o.created_at, i.now),
        silent,
        cook: asks.copied().or(at_work.first().map(|a| **a)).map(|a| a.id),
        done: o.parts.iter().filter(|p| p.done).count(),
        total: o.parts.len(),
        busy: o
            .parts
            .iter()
            .filter(|p| {
                let task = p.task_id.as_deref();
                task.is_some_and(|t| at_work.iter().any(|a| works_on(a, t)))
            })
            .map(|p| p.n)
            .collect(),
        order: o.clone(),
    }
}

/// The strip's tenants, in the board settings' order, then any an order names that the config
/// no longer has.
pub fn tenants(app: &App, m: &Model) -> Vec<String> {
    let mut ids: Vec<String> = m
        .tree
        .children
        .iter()
        .filter(|n| matches!(n.role, NodeRole::Sous | NodeRole::Tenant))
        .filter_map(|n| n.tenant.clone())
        .collect();
    let set = &app.toggles.tenant_order;
    ids.sort_by_key(|t| set.iter().position(|o| o == t).unwrap_or(usize::MAX));
    for r in &m.orders {
        if !ids.contains(&r.order.tenant) {
            ids.push(r.order.tenant.clone());
        }
    }
    ids
}

/// The picked tenant, while the strip has it (`None`: all).
pub fn picked(app: &App, m: &Model) -> Option<String> {
    let t = app.toggles.orders_pick.clone()?;
    tenants(app, m).contains(&t).then_some(t)
}

/// The orders on the screen in drawing order: the list's blocks (tenants that need the human
/// first), or the cards' columns.
pub fn shown<'a>(app: &App, m: &'a Model) -> Vec<&'a OrderRow> {
    let pick = picked(app, m);
    let q = app.filter.to_lowercase();
    let mut rows: Vec<&OrderRow> = m
        .orders
        .iter()
        .filter(|r| pick.as_ref().is_none_or(|t| *t == r.order.tenant))
        .filter(|r| {
            q.is_empty()
                || [&r.order.tenant, &r.order.title, &r.order.said]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&q))
        })
        .collect();
    let order = tenants(app, m);
    let place = |t: &str| order.iter().position(|o| o == t);
    if app.toggles.orders_cards {
        rows.sort_by_key(|r| (r.group, r.order.id));
        return rows;
    }
    let needy: std::collections::HashSet<String> = rows
        .iter()
        .filter(|r| r.group == Group::You)
        .map(|r| r.order.tenant.clone())
        .collect();
    rows.sort_by_key(|r| {
        let t = &r.order.tenant;
        (!needy.contains(t), place(t), r.group, r.order.id)
    });
    rows
}

pub fn selected<'a>(app: &App, m: &'a Model) -> Option<&'a OrderRow> {
    shown(app, m)
        .into_iter()
        .find(|r| Some(r.order.id) == app.sel_order)
}

fn tenant_node<'a>(m: &'a Model, tenant: &str) -> Option<&'a Node> {
    m.tree
        .children
        .iter()
        .find(|n| n.tenant.as_deref() == Some(tenant))
}

/// The live sous of `tenant`.
fn sous(m: &Model, tenant: &str) -> Option<i64> {
    tenant_node(m, tenant)
        .filter(|n| n.role == NodeRole::Sous)
        .and_then(|n| n.agent_id)
}

/// `text` with `prefix` in front, in place of another order's bare prefix.
fn prefixed(prefix: &str, text: &str) -> String {
    let other = text.strip_prefix("order #").and_then(|r| {
        let rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
        (rest.trim() == ":").then_some("")
    });
    let text = other.unwrap_or(text);
    if text.contains(prefix.trim_end()) {
        text.to_string()
    } else {
        format!("{prefix}{text}")
    }
}

/// Picks the strip's next or previous item, `all` first.
fn step_tenant(app: &mut App, m: &Model, back: bool) {
    let items: Vec<Option<String>> = std::iter::once(None)
        .chain(tenants(app, m).into_iter().map(Some))
        .collect();
    let at = picked(app, m);
    let i = items.iter().position(|t| *t == at).unwrap_or(0);
    let n = items.len();
    app.toggles.orders_pick = items[if back { i + n - 1 } else { i + 1 } % n].clone();
    app.sync(m);
}

/// Moves the selection `by` rows, within its column when the orders are cards.
fn step(app: &mut App, m: &Model, by: isize) {
    let rows = shown(app, m);
    let Some(at) = rows.iter().position(|r| Some(r.order.id) == app.sel_order) else {
        return;
    };
    let to = at.saturating_add_signed(by).min(rows.len() - 1);
    if !app.toggles.orders_cards || rows[to].group == rows[at].group {
        app.sel_order = Some(rows[to].order.id);
    }
    app.sync(m);
}

/// Cards: to the nearest column on that side with a card, at the same height.
fn step_column(app: &mut App, m: &Model, back: bool) {
    let rows = shown(app, m);
    let Some(cur) = rows.iter().find(|r| Some(r.order.id) == app.sel_order) else {
        return;
    };
    let column = |g: Group| -> Vec<i64> {
        rows.iter()
            .filter(|r| r.group == g)
            .map(|r| r.order.id)
            .collect()
    };
    let height = column(cur.group)
        .iter()
        .position(|id| *id == cur.order.id)
        .unwrap_or(0);
    let mut side: Vec<Group> = Group::ALL
        .into_iter()
        .filter(|g| if back { *g < cur.group } else { *g > cur.group })
        .collect();
    if back {
        side.reverse();
    }
    if let Some(ids) = side.into_iter().map(column).find(|c| !c.is_empty()) {
        app.sel_order = Some(ids[height.min(ids.len() - 1)]);
        app.sync(m);
    }
}

/// Lines PgUp / PgDn scroll the details by.
const PAGE: usize = 8;

pub fn on_key(app: &mut App, m: &Model, k: KeyEvent) -> Option<Act> {
    match k.code {
        KeyCode::Up | KeyCode::Char('k') => step(app, m, -1),
        KeyCode::Down | KeyCode::Char('j') => step(app, m, 1),
        KeyCode::Left | KeyCode::Char('h') if app.toggles.orders_cards => step_column(app, m, true),
        KeyCode::Right | KeyCode::Char('l') if app.toggles.orders_cards => {
            step_column(app, m, false)
        }
        KeyCode::Char('[') => step_tenant(app, m, true),
        KeyCode::Char(']') => step_tenant(app, m, false),
        KeyCode::Char('v') => app.toggles.orders_cards = !app.toggles.orders_cards,
        KeyCode::Char('d') => app.toggles.orders_right = !app.toggles.orders_right,
        KeyCode::PageUp => app.scroll_order(true, PAGE),
        KeyCode::PageDown => app.scroll_order(false, PAGE),
        KeyCode::Char('u') => {
            let Some(id) = app.order_undo.pop() else {
                app.status = "nothing to undo".into();
                return None;
            };
            app.sel_order = Some(id);
            return Some(Act::OrderReopen(id));
        }
        _ => return on_order(app, m, k),
    }
    None
}

/// How long after the selection moved by itself a close or a `t` is taken for a double press.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(700);

/// The keys that act on the selected order.
fn on_order(app: &mut App, m: &Model, k: KeyEvent) -> Option<Act> {
    let r = selected(app, m)?;
    let (id, tenant) = (r.order.id, r.order.tenant.clone());
    let undoable = |app: &mut App| {
        app.order_undo.retain(|o| *o != id);
        app.order_undo.push(id);
    };
    if matches!(k.code, KeyCode::Enter | KeyCode::Char('t'))
        && app.order_moved.is_some_and(|at| at.elapsed() < SETTLE)
    {
        app.status = format!("order #{id} is selected now: press again to act on it");
        return None;
    }
    match k.code {
        KeyCode::Enter => {
            undoable(app);
            Some(Act::OrderClose(id))
        }
        KeyCode::Char('t') if r.order.converting => {
            app.status = "the sous finds or makes its task · u takes that back".into();
            None
        }
        KeyCode::Char('t') if r.order.task_id.is_none() && sous(m, &tenant).is_none() => {
            app.status = format!("{tenant} has no live sous to make the task");
            None
        }
        KeyCode::Char('t') => {
            undoable(app);
            Some(Act::OrderToTask(id))
        }
        KeyCode::Char('o') => match r.cook.or(sous(m, &tenant)) {
            Some(a) => Some(Act::Focus(a)),
            None => {
                app.status = format!("{tenant} has no live sous: S on the brigade starts it");
                None
            }
        },
        KeyCode::Char('i') => {
            let Some(agent) = sous(m, &tenant) else {
                app.status = format!("{tenant} has no live sous: S on the brigade starts it");
                return None;
            };
            app.open(Input::Message {
                agent,
                text: Editor::new(true),
            });
            if let Input::Message { text, .. } = &mut app.input {
                *text = Editor::with_text(true, &prefixed(&format!("order #{id}: "), &text.text()));
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::time::Duration;

    use ratatui::crossterm::event::KeyModifiers;

    use super::*;
    use crate::ledger::{Part, QKind};
    use crate::tui::app::{Tab, Toggles, on_key as board_key};
    use crate::tui::model::build_model;
    use crate::tui::view::tests::{inputs, question};

    /// Order `id` of `tenant`, written down and last heard of at 10:00 (the model's now is 11:00).
    pub fn order(id: i64, tenant: &str, state: OrderState) -> Order {
        Order {
            id,
            tenant: tenant.into(),
            title: format!("Order number {id}"),
            said: format!("please do thing {id}"),
            state,
            waits_on: matches!(state, OrderState::Waiting | OrderState::Asks)
                .then(|| "Sam".to_string()),
            now: None,
            answer: None,
            task_id: None,
            converting: false,
            created_at: "2026-11-21T10:00:00+00:00".into(),
            changed_at: "2026-11-21T10:00:00+00:00".into(),
            reminded_at: None,
            closed_at: None,
            parts: vec![],
            log: vec![("2026-11-21T10:00:00+00:00".into(), "written down".into())],
        }
    }

    pub fn with(orders: Vec<Order>) -> Inputs {
        let four = Duration::from_secs(4 * 3600);
        Inputs {
            orders,
            human: vec![],
            order_remind: [("acme".into(), four), ("nova".into(), four)].into(),
            ..inputs()
        }
    }

    pub fn app(m: &Model) -> App {
        let mut a = App::new(Toggles {
            tab: Tab::Orders,
            ..Default::default()
        });
        a.sync(m);
        a
    }

    fn press(a: &mut App, m: &Model, c: KeyCode) -> Option<Act> {
        board_key(a, m, KeyEvent::new(c, KeyModifiers::NONE))
    }

    fn ids(a: &App, m: &Model) -> Vec<i64> {
        shown(a, m).iter().map(|r| r.order.id).collect()
    }

    #[test]
    fn an_order_reads_what_its_cooks_do() {
        let mut o = order(1, "acme", OrderState::Working);
        o.parts = (1..=7)
            .map(|n| Part {
                n,
                title: format!("part {n}"),
                task_id: (n > 5).then(|| format!("T-{}", n + 1)),
                done: n <= 3,
            })
            .collect();
        let mut i = with(vec![o]);
        let one = |i: &Inputs| rows(i).remove(0);
        assert_eq!(one(&i).what, "the sous works on it");
        assert_eq!((one(&i).done, one(&i).total), (3, 7));
        i.statuses.insert("p7".into(), AgentStatus::Working);
        assert_eq!(
            (one(&i).what.as_str(), one(&i).cook),
            ("cook cook7", Some(7))
        );
        assert_eq!(one(&i).busy, [6]);
        i.statuses.insert("p8".into(), AgentStatus::Working);
        assert_eq!(one(&i).what, "2 cooks at work");
        // Hired with the tracker number while kitchen's task id is another.
        i.agents.iter_mut().for_each(|a| {
            if a.id == 8 {
                a.task_id = Some("intake-1".into());
            }
        });
        assert_eq!(one(&i).busy, [6]);
        i.tasks.push(crate::ledger::TaskRow {
            tenant: "acme".into(),
            task_id: "intake-1".into(),
            title: None,
            status: "in progress".into(),
            agent_id: Some(8),
            retro: None,
            started_at: "2026-11-21T10:00:00+00:00".into(),
            ended_at: None,
            cost_usd: None,
            tokens: None,
            ctx_peak_k: None,
            r#ref: Some("T-8".into()),
            short: None,
            accepted_at: None,
        });
        assert_eq!(one(&i).busy, [6, 7]);
        i.human = vec![question(1, 8, QKind::Dialog)];
        let r = one(&i);
        assert_eq!((r.group, r.color, r.cook), (Group::You, RED, Some(8)));
        assert_eq!(r.what, "cook cook8 asks");
    }

    #[test]
    fn every_state_has_its_words_and_group() {
        let say = |o: Order| {
            let r = rows(&with(vec![o])).remove(0);
            (r.group, r.what)
        };
        let of = |s| say(order(1, "acme", s));
        assert_eq!(of(OrderState::New), (Group::Moving, "not started".into()));
        assert_eq!(
            of(OrderState::Waiting),
            (Group::Waiting, "waiting on Sam".into())
        );
        assert_eq!(of(OrderState::Asks), (Group::You, "Sam".into()));
        assert_eq!(of(OrderState::Ready), (Group::You, "answer ready".into()));
        let mut o = order(1, "acme", OrderState::Waiting);
        o.converting = true;
        assert_eq!(say(o), (Group::Moving, "becoming a task".into()));
    }

    #[test]
    fn a_silent_order_says_for_how_long() {
        let mut o = order(1, "acme", OrderState::New);
        o.changed_at = "2026-11-21T05:00:00+00:00".into();
        let r = rows(&with(vec![o.clone()])).remove(0);
        assert_eq!((r.silent.as_deref(), r.color), (Some("6h"), AMBER));
        o.state = OrderState::Ready;
        assert_eq!(rows(&with(vec![o])).remove(0).silent, None);
    }

    #[test]
    fn tenants_that_need_the_human_come_first() {
        let m = build_model(
            &with(vec![
                order(1, "acme", OrderState::Waiting),
                order(2, "acme", OrderState::New),
                order(3, "nova", OrderState::New),
                order(4, "nova", OrderState::Ready),
            ]),
            true,
            None,
        );
        let mut a = app(&m);
        assert_eq!(ids(&a, &m), [4, 3, 2, 1]);
        press(&mut a, &m, KeyCode::Char('v'));
        assert_eq!(ids(&a, &m), [4, 2, 3, 1], "by column");
        press(&mut a, &m, KeyCode::Char('['));
        assert_eq!(a.toggles.orders_pick.as_deref(), Some("nova"));
        assert_eq!(ids(&a, &m), [4, 3]);
        press(&mut a, &m, KeyCode::Char(']'));
        assert_eq!(a.toggles.orders_pick, None, "around to all");
    }

    #[test]
    fn keys_act_on_the_selected_order() {
        let m = build_model(&with(vec![order(3, "acme", OrderState::New)]), true, None);
        let mut a = app(&m);
        assert_eq!(a.sel_order, Some(3));
        assert_eq!(press(&mut a, &m, KeyCode::Char('u')), None);
        assert_eq!(
            press(&mut a, &m, KeyCode::Char('t')),
            Some(Act::OrderToTask(3))
        );
        assert_eq!(press(&mut a, &m, KeyCode::Enter), Some(Act::OrderClose(3)));
        assert_eq!(
            press(&mut a, &m, KeyCode::Char('u')),
            Some(Act::OrderReopen(3))
        );
        assert_eq!(press(&mut a, &m, KeyCode::Char('u')), None, "once");
        assert_eq!(press(&mut a, &m, KeyCode::Char('o')), Some(Act::Focus(5)));
        press(&mut a, &m, KeyCode::Char('i'));
        let Input::Message { agent, text } = &a.input else {
            panic!("{:?}", a.input)
        };
        assert_eq!((*agent, text.text().as_str()), (5, "order #3: "));
    }

    #[test]
    fn writing_keeps_the_souss_draft() {
        assert_eq!(
            prefixed("order #3: ", "about the logo"),
            "order #3: about the logo"
        );
        assert_eq!(prefixed("order #3: ", "order #3: about"), "order #3: about");
        assert_eq!(prefixed("order #3: ", "order #12: "), "order #3: ");
        assert_eq!(
            prefixed("order #3: ", "order #12: and"),
            "order #3: order #12: and"
        );
    }

    #[test]
    fn without_a_sous_nothing_is_opened() {
        let m = build_model(&with(vec![order(3, "nova", OrderState::New)]), true, None);
        let mut a = app(&m);
        for c in ['i', 'o', 't'] {
            assert_eq!(press(&mut a, &m, KeyCode::Char(c)), None);
            assert_eq!(a.input, Input::None);
            assert!(a.status.contains("no live sous"), "{}", a.status);
        }
    }

    #[test]
    fn closing_selects_the_neighbour() {
        let all = |ids: &[i64]| {
            let o = ids.iter().map(|i| order(*i, "acme", OrderState::New));
            build_model(&with(o.collect()), true, None)
        };
        let m = all(&[1, 2, 3]);
        let mut a = app(&m);
        press(&mut a, &m, KeyCode::Down);
        assert_eq!(a.sel_order, Some(2));
        assert!(press(&mut a, &m, KeyCode::Enter).is_some());
        let m = all(&[1, 3]);
        a.sync(&m);
        assert_eq!(a.sel_order, Some(3));
        assert_eq!(press(&mut a, &m, KeyCode::Enter), None, "a double press");
        a.order_moved = None;
        assert_eq!(press(&mut a, &m, KeyCode::Enter), Some(Act::OrderClose(3)));
        a.sync(&all(&[1]));
        assert_eq!(a.sel_order, Some(1));
        a.sync(&all(&[]));
        assert_eq!(a.sel_order, None);
        assert_eq!(press(&mut a, &all(&[]), KeyCode::Enter), None);
    }

    #[test]
    fn cards_move_by_column() {
        let m = build_model(
            &with(vec![
                order(1, "acme", OrderState::Ready),
                order(2, "acme", OrderState::Ready),
                order(3, "acme", OrderState::Waiting),
            ]),
            true,
            None,
        );
        let mut a = app(&m);
        press(&mut a, &m, KeyCode::Char('v'));
        press(&mut a, &m, KeyCode::Down);
        assert_eq!(a.sel_order, Some(2));
        press(&mut a, &m, KeyCode::Down);
        assert_eq!(a.sel_order, Some(2), "the column's end");
        press(&mut a, &m, KeyCode::Right);
        assert_eq!(a.sel_order, Some(3), "over the empty column");
        press(&mut a, &m, KeyCode::Left);
        assert_eq!(a.sel_order, Some(1));
    }
}
