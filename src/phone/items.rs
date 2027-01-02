//! What the phone lists and what a tap on it means, over the board's own model and acts.

use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

use crate::commands::answer::Reply;
use crate::ledger::{QKind, QStatus, Question};
use crate::tui::app::Act;
use crate::tui::model::{Model, NoticeRow, PassItem, PassRow};

/// How long "later" hides a question.
const LATER_MIN: i64 = 60;

/// An option as a button: agents write `Label (Recommended) — what it means`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Opt {
    pub label: String,
    pub hint: String,
    pub advised: bool,
}

impl Opt {
    fn of(s: &str) -> Self {
        let (label, hint) = s.split_once(" — ").unwrap_or((s, ""));
        let advised = label.contains("(Recommended)");
        Opt {
            label: label.replace("(Recommended)", "").trim().to_string(),
            hint: hint.trim().to_string(),
            advised,
        }
    }
}

/// One line of the phone's pass, with all it needs to answer it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    /// `q12` or `n3`.
    pub key: String,
    /// Changes with the text or the options: an answer names the one it was given to.
    pub rev: String,
    pub notice: bool,
    pub badge: String,
    pub color: String,
    pub who: String,
    pub task: String,
    pub age: String,
    pub title: String,
    pub body: String,
    pub options: Vec<Opt>,
    /// Several options may be checked.
    pub multi: bool,
    pub write: bool,
    pub sous: bool,
    pub later: bool,
    /// Why there is nothing to tap.
    pub note: String,
}

/// A decision made on the phone.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Tap {
    pub key: String,
    pub rev: String,
    pub what: What,
    /// The options picked, from 1.
    #[serde(default)]
    pub options: Vec<u8>,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Answer,
    Sous,
    Later,
}

/// What a tap comes to: an act of the board, or a longer snooze than the board's.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Act(Act),
    Later { qid: i64, minutes: i64 },
}

fn rev(text: &str, options: &[String], state: &str) -> String {
    let mut h = std::hash::DefaultHasher::new();
    (text, options, state).hash(&mut h);
    format!("{:016x}", h.finish())
}

fn hex(c: ratatui::style::Color) -> String {
    match c {
        ratatui::style::Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => "#9195ad".into(),
    }
}

/// How a question takes a decision.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Options or a text, typed into the dialog or sent as the kind wants.
    Reply,
    Plan,
    /// A plan's decision that did not reach the sous.
    PlanAgain,
    /// An `ask`'s answer that came back.
    AskAgain,
    Raw,
}

fn mode(r: &PassRow, q: &Question) -> Mode {
    match q.kind {
        _ if r.undelivered => Mode::PlanAgain,
        QKind::Plan => Mode::Plan,
        QKind::Ask if q.status == QStatus::DeliveryFailed => Mode::AskAgain,
        QKind::Raw => Mode::Raw,
        _ => Mode::Reply,
    }
}

/// The sous may decide it: a dialog or an `ask` of somebody else's.
fn sous_may(m: &Model, r: &PassRow, q: &Question) -> bool {
    let asked_by_sous = (m.tree.children.iter()).any(|t| t.agent_id == Some(r.agent_id));
    !asked_by_sous
        && match q.kind {
            QKind::Dialog | QKind::Multi => !q.options.is_empty(),
            QKind::Ask => true,
            _ => false,
        }
}

fn plain(labels: &[&str]) -> Vec<Opt> {
    labels.iter().map(|s| Opt::of(s)).collect()
}

fn question(m: &Model, r: &PassRow, q: &Question) -> Item {
    let mode = mode(r, q);
    let badge = m.badges.get(&r.tenant);
    let mut body = q.text.clone();
    let options = match mode {
        Mode::Reply => q.options.iter().map(|o| Opt::of(o)).collect(),
        Mode::Plan => {
            for i in m.plan_items.get(&r.qid).into_iter().flatten() {
                let title = i.title.as_deref().unwrap_or_default();
                body.push_str(&format!("\n{}. {} {title} → {}", i.idx, i.task_id, i.name));
            }
            plain(&["Approve all", "Reject"])
        }
        Mode::PlanAgain => plain(&["Send the decision again"]),
        Mode::AskAgain => {
            if let Some(a) = &q.answer {
                body.push_str(&format!("\n\nYour answer did not arrive: {a}"));
            }
            plain(&["Send it again", "Hand it to the sous", "Drop it"])
        }
        Mode::Raw => vec![],
    };
    Item {
        key: format!("q{}", r.qid),
        rev: rev(&q.text, &q.options, &format!("{:?}", q.status)),
        notice: false,
        badge: badge.map_or_else(|| r.tenant.clone(), |b| b.text.clone()),
        color: badge.map_or_else(|| "#9195ad".into(), |b| hex(b.color)),
        who: r.who.clone(),
        task: r.task.clone().unwrap_or_default(),
        age: r.age.clone(),
        title: r.first_line.clone(),
        body,
        options,
        multi: mode == Mode::Reply && q.shown_as() == QKind::Multi,
        write: mode == Mode::Plan || (mode == Mode::Reply && q.type_option.is_some()),
        sous: mode == Mode::Reply && sous_may(m, r, q),
        later: mode != Mode::PlanAgain,
        note: if mode == Mode::Raw {
            "Not a question kitchen can read: answer it at the computer.".into()
        } else {
            String::new()
        },
    }
}

fn notice(m: &Model, r: &NoticeRow) -> Item {
    let n = &r.notice;
    let badge = m.badges.get(&n.tenant);
    let mut body = n.title.clone();
    for part in std::iter::once(&n.body).chain(&n.links) {
        if !part.trim().is_empty() {
            body.push_str("\n\n");
            body.push_str(part);
        }
    }
    Item {
        key: format!("n{}", n.id),
        rev: rev(&body, &n.options, ""),
        notice: true,
        badge: badge.map_or_else(|| n.tenant.clone(), |b| b.text.clone()),
        color: badge.map_or_else(|| "#9195ad".into(), |b| hex(b.color)),
        who: r.who.clone(),
        task: n.task_id.clone(),
        age: r.age.clone(),
        title: n.title.clone(),
        body,
        options: if n.options.is_empty() {
            plain(&[r.lang.notice_read()])
        } else {
            n.options.iter().map(|o| Opt::of(o)).collect()
        },
        multi: false,
        write: true,
        sous: false,
        later: false,
        note: String::new(),
    }
}

/// The pass in the board's order.
pub fn items(m: &Model) -> Vec<Item> {
    m.pass_items()
        .into_iter()
        .filter_map(|i| match i {
            PassItem::Question(id) => {
                let r = m.pass.iter().find(|r| r.qid == id)?;
                Some(question(m, r, m.questions.get(&id)?))
            }
            PassItem::Notice(id) => {
                let r = m.notices.iter().find(|n| n.notice.id == id)?;
                Some(notice(m, r))
            }
        })
        .collect()
}

/// What a tap does, checked against the pass as it is now.
pub fn act(m: &Model, t: &Tap) -> anyhow::Result<Do> {
    let item = items(m)
        .into_iter()
        .find(|i| i.key == t.key)
        .ok_or_else(|| anyhow::anyhow!("it is not on the pass any more"))?;
    anyhow::ensure!(
        item.rev == t.rev,
        "the question changed since you saw it: read it again"
    );
    let text = Some(t.text.trim().to_string()).filter(|s| !s.is_empty());
    anyhow::ensure!(
        (t.options.iter()).all(|&n| n >= 1 && usize::from(n) <= item.options.len()),
        "no such option"
    );
    anyhow::ensure!(text.is_none() || item.write, "it takes no text");
    let one = match t.options[..] {
        [] => None,
        [n] => Some(n),
        _ => {
            anyhow::ensure!(item.multi, "it takes one option");
            None
        }
    };
    anyhow::ensure!(
        t.what != What::Answer || !t.options.is_empty() || text.is_some(),
        "nothing picked"
    );
    let id: i64 = t.key[1..].parse()?;
    if item.notice {
        anyhow::ensure!(t.what == What::Answer, "a notice is read or answered");
        let plain = (m.notices.iter()).any(|n| n.notice.id == id && n.notice.options.is_empty());
        return Ok(Do::Act(if plain && text.is_none() {
            Act::NoticeRead(id)
        } else {
            Act::NoticeAnswer {
                id,
                option: one.filter(|_| !plain),
                text,
            }
        }));
    }
    match t.what {
        What::Later => {
            anyhow::ensure!(item.later, "it cannot wait");
            return Ok(Do::Later {
                qid: id,
                minutes: LATER_MIN,
            });
        }
        What::Sous => {
            anyhow::ensure!(item.sous, "the sous cannot decide it");
            return Ok(Do::Act(Act::Delegate(id)));
        }
        What::Answer => {}
    }
    let (Some(r), Some(q)) = (m.pass.iter().find(|r| r.qid == id), m.questions.get(&id)) else {
        anyhow::bail!("it is not on the pass any more");
    };
    Ok(Do::Act(match (mode(r, q), one) {
        (Mode::Plan, _) if text.is_some() => Act::PlanReturn {
            qid: id,
            comment: text.unwrap_or_default(),
        },
        (Mode::Plan, Some(1)) => Act::PlanApprove {
            qid: id,
            items: (m.plan_items.get(&id).into_iter().flatten())
                .map(|i| i.idx)
                .collect(),
        },
        (Mode::Plan, _) => Act::PlanReject { qid: id },
        (Mode::PlanAgain, _) => Act::PlanDeliver(id),
        (Mode::AskAgain, Some(1)) => Act::ResendAsk(id),
        (Mode::AskAgain, Some(2)) => Act::Delegate(id),
        (Mode::AskAgain, _) => Act::DropAsk(id),
        (Mode::Raw, _) => anyhow::bail!("answer it at the computer"),
        (Mode::Reply, _) if item.multi => Act::Answer {
            qid: id,
            reply: Reply::Many {
                options: t.options.clone(),
                text,
            },
        },
        (Mode::Reply, one) => {
            anyhow::ensure!(
                one.is_none() || text.is_none(),
                "an option or a text, not both"
            );
            Act::Answer {
                qid: id,
                reply: match (one, text) {
                    (Some(n), _) => Reply::Option(n),
                    (None, t) => Reply::Text(t.unwrap_or_default()),
                },
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::testkit::Kit;
    use crate::ledger::{NewQuestion, Role};
    use crate::tui::model::build_model;
    use crate::tui::runtime::load_inputs;

    fn model(k: &Kit) -> Model {
        build_model(&load_inputs(&k.ledger, &k.cfg, Some(&k.api)).0, true, None)
    }

    fn ask(k: &Kit, agent_id: i64, kind: QKind, options: &[&str], type_option: Option<u8>) -> i64 {
        k.ledger
            .open_question(NewQuestion {
                tenant: "t".into(),
                agent_id,
                kind,
                text: "Block the IPs?\nThree hosts.".into(),
                options: options.iter().map(|s| s.to_string()).collect(),
                type_option,
                raw: None,
            })
            .unwrap()
    }

    fn tap(i: &Item, what: What, options: &[u8], text: &str) -> Tap {
        Tap {
            key: i.key.clone(),
            rev: i.rev.clone(),
            what,
            options: options.to_vec(),
            text: text.into(),
        }
    }

    #[test]
    fn a_dialog_reads_as_a_card_and_takes_an_option_a_text_the_sous_or_later() {
        let k = Kit::new();
        k.agent(Role::Sous, "ps");
        let cook = k.agent(Role::Cook, "p1");
        let opts = ["Yes (Recommended) — all three", "No"];
        let q = ask(&k, cook, QKind::Dialog, &opts, Some(3));
        let m = model(&k);
        let i = items(&m).remove(0);
        assert_eq!(i.key, format!("q{q}"));
        assert_eq!(i.title, "Block the IPs?");
        assert!(i.body.ends_with("Three hosts."));
        assert_eq!(
            i.options[0],
            Opt {
                label: "Yes".into(),
                hint: "all three".into(),
                advised: true
            }
        );
        assert!(i.write && i.sous && i.later && !i.multi && !i.notice);
        let answer = |reply| Do::Act(Act::Answer { qid: q, reply });
        let go = |what, o: &[u8], t: &str| act(&m, &tap(&i, what, o, t));
        assert_eq!(
            go(What::Answer, &[2], "").unwrap(),
            answer(Reply::Option(2))
        );
        assert_eq!(
            go(What::Answer, &[], " only two ").unwrap(),
            answer(Reply::Text("only two".into()))
        );
        assert_eq!(go(What::Sous, &[], "").unwrap(), Do::Act(Act::Delegate(q)));
        assert_eq!(
            go(What::Later, &[], "").unwrap(),
            Do::Later {
                qid: q,
                minutes: 60
            }
        );
        for (o, t) in [
            (&[3u8][..], ""),
            (&[0], ""),
            (&[1, 2], ""),
            (&[], " "),
            (&[1], "x"),
        ] {
            assert!(go(What::Answer, o, t).is_err(), "{o:?} {t:?}");
        }
    }

    #[test]
    fn a_changed_or_closed_question_takes_no_answer() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let q = ask(&k, cook, QKind::Dialog, &["Yes", "No"], None);
        let i = items(&model(&k)).remove(0);
        let mut old = tap(&i, What::Answer, &[1], "");
        assert!(!i.write);
        old.rev = "0".into();
        let e = act(&model(&k), &old).unwrap_err().to_string();
        assert!(e.contains("changed"), "{e}");
        k.ledger.mark_answered(q, "x").unwrap();
        let e = act(&model(&k), &tap(&i, What::Answer, &[1], "")).unwrap_err();
        assert!(e.to_string().contains("not on the pass"), "{e}");
    }

    #[test]
    fn the_sous_does_not_decide_its_own_question() {
        let k = Kit::new();
        let sous = k.agent(Role::Sous, "ps");
        ask(&k, sous, QKind::Dialog, &["Yes", "No"], None);
        let m = model(&k);
        let i = items(&m).remove(0);
        assert!(!i.sous);
        assert!(act(&m, &tap(&i, What::Sous, &[], "")).is_err());
    }

    #[test]
    fn several_options_go_together_with_a_text() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        let q = ask(&k, cook, QKind::Multi, &["a", "b", "c"], Some(4));
        let m = model(&k);
        let i = items(&m).remove(0);
        assert!(i.multi);
        assert_eq!(
            act(&m, &tap(&i, What::Answer, &[1, 3], "and d")).unwrap(),
            Do::Act(Act::Answer {
                qid: q,
                reply: Reply::Many {
                    options: vec![1, 3],
                    text: Some("and d".into())
                }
            })
        );
    }

    #[test]
    fn a_raw_screen_can_only_wait() {
        let k = Kit::new();
        let cook = k.agent(Role::Cook, "p1");
        ask(&k, cook, QKind::Raw, &[], None);
        let m = model(&k);
        let i = items(&m).remove(0);
        assert!(i.options.is_empty() && !i.write && !i.sous && i.later);
        assert!(i.note.contains("at the computer"));
        assert!(act(&m, &tap(&i, What::Answer, &[], "x")).is_err());
    }

    #[test]
    fn a_notice_is_read_or_answered_and_never_snoozed() {
        let k = Kit::new();
        let agent_id = k.agent(Role::Sous, "ps");
        let send = |title: &str, options: &[String]| {
            k.ledger
                .add_notice(&crate::ledger::NewNotice {
                    tenant: "t".into(),
                    agent_id,
                    task_id: "T-1".into(),
                    title: title.into(),
                    body: "Details".into(),
                    options: options.to_vec(),
                    links: vec![],
                    remind_after: std::time::Duration::from_secs(3600),
                })
                .unwrap();
        };
        send("It works", &[]);
        send("Done", &["Ship it".into(), "Wait".into()]);
        let m = model(&k);
        let all = items(&m);
        let by = |t: &str| all.iter().find(|i| i.title == t).unwrap();
        let (plain, opts) = (by("It works"), by("Done"));
        assert!(plain.notice && plain.write && !plain.later && !plain.sous);
        assert_eq!(plain.options.len(), 1);
        let id = |i: &Item| i.key[1..].parse::<i64>().unwrap();
        assert_eq!(
            act(&m, &tap(plain, What::Answer, &[1], "")).unwrap(),
            Do::Act(Act::NoticeRead(id(plain)))
        );
        assert_eq!(
            act(&m, &tap(plain, What::Answer, &[], "thanks")).unwrap(),
            Do::Act(Act::NoticeAnswer {
                id: id(plain),
                option: None,
                text: Some("thanks".into())
            })
        );
        assert_eq!(
            act(&m, &tap(opts, What::Answer, &[2], "")).unwrap(),
            Do::Act(Act::NoticeAnswer {
                id: id(opts),
                option: Some(2),
                text: None
            })
        );
        assert!(act(&m, &tap(plain, What::Later, &[], "")).is_err());
    }
}
