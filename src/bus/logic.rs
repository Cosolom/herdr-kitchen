//! Pure decisions of the bus: given what Herdr reported and what the ledger
//! knows, return the actions to apply. No I/O here.

use std::collections::HashMap;

use crate::dialog::Parsed;
use crate::herdr::{AgentStatus, Event, PaneInfo, PaneMeta};
use crate::ledger::{Agent, PassCounts, Role};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    OpenQuestion {
        agent_id: i64,
        tenant: String,
        parsed: Parsed,
    },
    CloseQuestions {
        agent_id: i64,
        reason: &'static str,
    },
    CloseAgent {
        agent_id: i64,
        reason: &'static str,
    },
    /// The cook is gone without `kitchen done`: an unfinished task becomes `canceled`.
    CancelTask {
        agent_id: i64,
    },
    SetCost {
        agent_id: i64,
        usd: f64,
    },
    SetSession {
        agent_id: i64,
        session_id: String,
    },
    SetState {
        agent_id: i64,
        state: AgentStatus,
    },
    /// Wake expired snoozes, then notify every open human question not yet notified
    /// (by qid, after its row exists; marked only when the notification went out).
    NotifyPending,
    /// Recompute the "N on the pass" metadata of sous and chef panes.
    SyncLabels,
}

/// Tenant a question of this agent belongs to (the chef has none).
pub fn tenant_of(agent: &Agent) -> String {
    agent.tenant.clone().unwrap_or_else(|| "orcha".into())
}

/// React to one pushed event for a pane. `agent` is the live kitchen agent bound
/// to the pane (None → not ours, ignore). `screen` is read by the caller only on
/// a transition into `Blocked`.
pub fn on_event(
    ev: &Event,
    agent: Option<&Agent>,
    prev: Option<AgentStatus>,
    screen: Option<&str>,
) -> Vec<Action> {
    let Some(a) = agent else { return vec![] };
    match ev {
        Event::StatusChanged { status, .. } => {
            let mut acts = vec![Action::SetState {
                agent_id: a.id,
                state: *status,
            }];
            let was_blocked = prev == Some(AgentStatus::Blocked);
            if *status == AgentStatus::Blocked && !was_blocked {
                if let Some(screen) = screen {
                    let parsed = crate::agent::parse_screen(&a.kind, screen);
                    acts.push(Action::OpenQuestion {
                        agent_id: a.id,
                        tenant: tenant_of(a),
                        parsed,
                    });
                    acts.push(Action::NotifyPending);
                    acts.push(Action::SyncLabels);
                }
            } else if closes_question(*status) {
                // Also after `blocked → unknown → working`: a settled status means the
                // dialog is gone. Closing is a no-op when nothing is open.
                acts.push(Action::CloseQuestions {
                    agent_id: a.id,
                    reason: "unblocked",
                });
                if was_blocked {
                    acts.push(Action::SyncLabels);
                }
            }
            acts
        }
        Event::PaneClosed { .. } | Event::PaneExited { .. } => {
            let mut acts = gone(a);
            acts.push(Action::SyncLabels);
            acts
        }
        Event::PaneCreated { .. } | Event::Lost | Event::Other => vec![],
    }
}

/// Whether a pane in `status` has left its dialog. `unknown` is a detection gap, not an
/// answer, so it keeps the question; the event path and the reconcile path share this rule.
pub fn closes_question(status: AgentStatus) -> bool {
    matches!(
        status,
        AgentStatus::Idle | AgentStatus::Working | AgentStatus::Done
    )
}

/// Actions for an agent whose pane is gone.
pub fn gone(a: &Agent) -> Vec<Action> {
    let mut acts = vec![Action::CloseQuestions {
        agent_id: a.id,
        reason: "pane_closed",
    }];
    if a.role == Role::Cook {
        acts.push(Action::CancelTask { agent_id: a.id });
    }
    acts.push(Action::CloseAgent {
        agent_id: a.id,
        reason: "pane_closed",
    });
    acts
}

/// Periodic reconciliation from a snapshot pane: cost and session id.
pub fn on_tick(agent: &Agent, pane: &PaneInfo) -> Vec<Action> {
    let mut acts = vec![];
    if let Some(usd) = pane.tokens.get("cost").and_then(|c| parse_cost(c))
        && (usd - agent.cost_usd).abs() > 0.004
    {
        acts.push(Action::SetCost {
            agent_id: agent.id,
            usd,
        });
    }
    if let Some(s) = &pane.agent_session
        && s.kind == "id"
        && agent.session_id.as_deref() != Some(s.value.as_str())
    {
        acts.push(Action::SetSession {
            agent_id: agent.id,
            session_id: s.value.clone(),
        });
    }
    acts
}

/// `n` questions wait for the human, `to_decide` were delegated to this sous.
fn pass_meta(a: &Agent, title: String, display: &str, n: u32, to_decide: u32) -> PaneMeta {
    let mut m = PaneMeta {
        pane_id: a.pane_id.clone(),
        agent: Some(a.kind.clone()),
        title: Some(title),
        display_agent: Some(display.into()),
        ..Default::default()
    };
    let mut parts = vec![];
    if n > 0 {
        parts.push(format!("{n} on the pass"));
    }
    if to_decide > 0 {
        parts.push(format!("{to_decide} to decide"));
    }
    if parts.is_empty() {
        m.clear_state_labels = true;
    } else {
        for state in ["idle", "working"] {
            m.state_labels
                .insert(state.into(), format!("{state} · {}", parts.join(" · ")));
        }
    }
    m.tokens
        .insert("pass".into(), (n > 0).then(|| n.to_string()));
    m
}

/// Metadata for every live sous (its tenant's counts) and the chef (the human total).
/// `reported`: pane → the agent Herdr reports in it. Herdr applies metadata to the agent it
/// names, so a row kitchen has no adapter for is labeled as Herdr knows its CLI.
pub fn labels(
    counts: &PassCounts,
    agents: &[Agent],
    reported: &HashMap<String, String>,
) -> Vec<PaneMeta> {
    let total: u32 = counts.human.values().sum();
    let named = |a: &Agent, m: PaneMeta| match reported.get(&a.pane_id) {
        Some(r) if crate::agent::of(a).name() == "plain" => PaneMeta {
            agent: Some(r.clone()),
            ..m
        },
        _ => m,
    };
    agents
        .iter()
        .filter_map(|a| match a.role {
            Role::Sous => {
                let t = tenant_of(a);
                let n = counts.human.get(&t).copied().unwrap_or(0);
                let d = counts.sous.get(&t).copied().unwrap_or(0);
                Some(named(a, pass_meta(a, format!("sous · {t}"), "sous", n, d)))
            }
            Role::Chef => Some(named(a, pass_meta(a, "chef".into(), "chef", total, 0))),
            Role::Cook | Role::Commis => None,
        })
        .collect()
}

/// `"$6.87"` → 6.87.
pub fn parse_cost(s: &str) -> Option<f64> {
    s.trim().strip_prefix('$')?.replace(',', "").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: i64, role: Role, tenant: Option<&str>, pane: &str) -> Agent {
        Agent {
            id,
            tenant: tenant.map(String::from),
            role,
            parent_id: None,
            pane_id: pane.into(),
            session_id: None,
            name: format!("{}-{id}", role.as_str()),
            task_id: None,
            title: None,
            state: "working".into(),
            cost_usd: 0.0,
            created_at: String::new(),
            closed_at: None,
            tokens: None,
            ctx_k: None,
            ctx_peak_k: None,
            job: None,
            model: None,
            effort: None,
            kind: "claude".into(),
            ctx_window: None,
        }
    }

    fn status(pane: &str, s: AgentStatus) -> Event {
        Event::StatusChanged {
            pane_id: pane.into(),
            status: s,
        }
    }

    const ASK: &str = include_str!("../../tests/fixtures/dialog_ask.txt");

    #[test]
    fn blocked_transition_opens_question_and_notifies() {
        let a = agent(7, Role::Cook, Some("acme"), "p1");
        let acts = on_event(
            &status("p1", AgentStatus::Blocked),
            Some(&a),
            Some(AgentStatus::Working),
            Some(ASK),
        );
        assert!(acts.contains(&Action::SetState {
            agent_id: 7,
            state: AgentStatus::Blocked
        }));
        assert!(acts.iter().any(|x| matches!(
            x,
            Action::OpenQuestion { agent_id: 7, tenant, parsed: Parsed::Dialog(_) } if tenant == "acme"
        )));
        let open = acts
            .iter()
            .position(|x| matches!(x, Action::OpenQuestion { .. }))
            .unwrap();
        let notify = acts
            .iter()
            .position(|x| *x == Action::NotifyPending)
            .unwrap();
        assert!(open < notify, "the row exists before anything is notified");
        assert!(acts.contains(&Action::SyncLabels));
    }

    #[test]
    fn staying_blocked_does_not_reopen() {
        let a = agent(7, Role::Cook, Some("t"), "p1");
        let acts = on_event(
            &status("p1", AgentStatus::Blocked),
            Some(&a),
            Some(AgentStatus::Blocked),
            Some(ASK),
        );
        assert!(
            !acts
                .iter()
                .any(|x| matches!(x, Action::OpenQuestion { .. }))
        );
        assert!(!acts.contains(&Action::NotifyPending));
    }

    #[test]
    fn unblocked_closes_questions() {
        let a = agent(7, Role::Cook, Some("t"), "p1");
        let acts = on_event(
            &status("p1", AgentStatus::Working),
            Some(&a),
            Some(AgentStatus::Blocked),
            None,
        );
        assert!(acts.contains(&Action::CloseQuestions {
            agent_id: 7,
            reason: "unblocked"
        }));
        assert!(acts.contains(&Action::SyncLabels));
    }

    #[test]
    fn transient_unknown_keeps_the_question_open() {
        let a = agent(7, Role::Cook, Some("t"), "p1");
        let acts = on_event(
            &status("p1", AgentStatus::Unknown),
            Some(&a),
            Some(AgentStatus::Blocked),
            None,
        );
        assert!(
            !acts
                .iter()
                .any(|x| matches!(x, Action::CloseQuestions { .. })),
            "{acts:?}"
        );
    }

    #[test]
    fn raw_block_notifies_with_last_line() {
        let a = agent(7, Role::Cook, Some("t"), "p1");
        let acts = on_event(
            &status("p1", AgentStatus::Blocked),
            Some(&a),
            None,
            Some("some output\n\nWaiting for something odd\n───\n"),
        );
        // The question text (first line = notification body) is the raw summary.
        assert!(acts.iter().any(|x| matches!(
            x,
            Action::OpenQuestion { parsed: Parsed::Raw(s), .. } if crate::dialog::raw_summary(s) == "Waiting for something odd"
        )), "{acts:?}");
        assert!(acts.contains(&Action::NotifyPending));
    }

    #[test]
    fn pane_closed_closes_question_and_agent() {
        let a = agent(7, Role::Cook, Some("t"), "p1");
        for ev in [
            Event::PaneClosed {
                pane_id: "p1".into(),
            },
            Event::PaneExited {
                pane_id: "p1".into(),
            },
        ] {
            let acts = on_event(&ev, Some(&a), Some(AgentStatus::Blocked), None);
            assert_eq!(
                acts,
                vec![
                    Action::CloseQuestions {
                        agent_id: 7,
                        reason: "pane_closed"
                    },
                    Action::CancelTask { agent_id: 7 },
                    Action::CloseAgent {
                        agent_id: 7,
                        reason: "pane_closed"
                    },
                    Action::SyncLabels,
                ]
            );
        }
    }

    #[test]
    fn closed_sous_pane_cancels_nothing() {
        let a = agent(3, Role::Sous, Some("t"), "ps");
        let acts = on_event(
            &Event::PaneClosed {
                pane_id: "ps".into(),
            },
            Some(&a),
            None,
            None,
        );
        assert!(
            !acts.iter().any(|x| matches!(x, Action::CancelTask { .. })),
            "{acts:?}"
        );
    }

    #[test]
    fn only_settled_statuses_close_questions() {
        assert!(closes_question(AgentStatus::Idle));
        assert!(closes_question(AgentStatus::Working));
        assert!(closes_question(AgentStatus::Done));
        assert!(!closes_question(AgentStatus::Unknown));
        assert!(!closes_question(AgentStatus::Blocked));
    }

    #[test]
    fn unknown_pane_is_ignored() {
        assert!(on_event(&status("p9", AgentStatus::Blocked), None, None, Some(ASK)).is_empty());
        assert!(
            on_event(
                &Event::PaneClosed {
                    pane_id: "p9".into()
                },
                None,
                None,
                None
            )
            .is_empty()
        );
    }

    #[test]
    fn cost_is_parsed() {
        assert_eq!(parse_cost("$6.87"), Some(6.87));
        assert_eq!(parse_cost(" $0.00 "), Some(0.0));
        assert_eq!(parse_cost("n/a"), None);
    }

    #[test]
    fn tick_updates_cost_and_session_only_when_changed() {
        let mut a = agent(7, Role::Cook, Some("t"), "p1");
        let mut pane = PaneInfo {
            pane_id: "p1".into(),
            workspace_id: "w".into(),
            tab_id: "t".into(),
            agent: Some("claude".into()),
            agent_status: AgentStatus::Working,
            agent_session: Some(crate::herdr::AgentSession {
                source: "herdr:claude".into(),
                kind: "id".into(),
                value: "sess-1".into(),
            }),
            tokens: [("cost".to_string(), "$1.50".to_string())].into(),
            title: None,
            cwd: None,
        };
        let acts = on_tick(&a, &pane);
        assert!(acts.contains(&Action::SetCost {
            agent_id: 7,
            usd: 1.5
        }));
        assert!(acts.contains(&Action::SetSession {
            agent_id: 7,
            session_id: "sess-1".into()
        }));
        a.cost_usd = 1.5;
        a.session_id = Some("sess-1".into());
        assert!(on_tick(&a, &pane).is_empty());
        pane.tokens.clear();
        assert!(on_tick(&a, &pane).is_empty());
    }

    #[test]
    fn metadata_names_the_agent_kind() {
        let mut sous = agent(1, Role::Sous, Some("a"), "ps-a");
        sous.kind = "codex".into();
        let mut chef = agent(2, Role::Chef, None, "pc");
        chef.kind = "opencode".into();
        let metas = labels(&PassCounts::default(), &[sous, chef], &HashMap::new());
        let of = |p: &str| metas.iter().find(|m| m.pane_id == p).unwrap().agent.clone();
        assert_eq!(of("ps-a").as_deref(), Some("codex"));
        assert_eq!(of("pc").as_deref(), Some("opencode"));
    }

    #[test]
    fn metadata_names_herdrs_agent_for_a_plain_row() {
        // The config calls it `myagent`; Herdr knows the CLI as `aider`: labels go to Herdr's.
        let mut sous = agent(1, Role::Sous, Some("a"), "ps-a");
        sous.kind = "myagent".into();
        let chef = agent(2, Role::Chef, None, "pc");
        let reported: HashMap<String, String> = [
            ("ps-a".to_string(), "aider".to_string()),
            ("pc".to_string(), "other".to_string()),
        ]
        .into();
        let metas = labels(&PassCounts::default(), &[sous, chef], &reported);
        let of = |p: &str| metas.iter().find(|m| m.pane_id == p).unwrap().agent.clone();
        assert_eq!(of("ps-a").as_deref(), Some("aider"));
        assert_eq!(
            of("pc").as_deref(),
            Some("claude"),
            "an adapter's row keeps its kind"
        );
    }

    #[test]
    fn labels_show_count_and_clear_at_zero() {
        let agents = vec![
            agent(1, Role::Sous, Some("a"), "ps-a"),
            agent(2, Role::Sous, Some("b"), "ps-b"),
            agent(3, Role::Chef, None, "pc"),
            agent(4, Role::Cook, Some("a"), "pk"),
        ];
        let counts = PassCounts {
            human: [("a".to_string(), 2)].into(),
            ..Default::default()
        };
        let metas = labels(&counts, &agents, &HashMap::new());
        assert_eq!(metas.len(), 3, "sous a, sous b, chef; never cooks");
        let a = metas.iter().find(|m| m.pane_id == "ps-a").unwrap();
        assert_eq!(
            a.state_labels.get("idle").map(String::as_str),
            Some("idle · 2 on the pass")
        );
        assert_eq!(
            a.state_labels.get("working").map(String::as_str),
            Some("working · 2 on the pass")
        );
        assert_eq!(a.tokens.get("pass"), Some(&Some("2".to_string())));
        assert_eq!(a.title.as_deref(), Some("sous · a"));
        assert_eq!(
            a.agent.as_deref(),
            Some("claude"),
            "labels target the Claude agent"
        );
        let b = metas.iter().find(|m| m.pane_id == "ps-b").unwrap();
        assert!(b.clear_state_labels);
        assert!(b.state_labels.is_empty());
        assert_eq!(b.tokens.get("pass"), Some(&None));
        let c = metas.iter().find(|m| m.pane_id == "pc").unwrap();
        assert_eq!(c.tokens.get("pass"), Some(&Some("2".to_string())));
    }
}
