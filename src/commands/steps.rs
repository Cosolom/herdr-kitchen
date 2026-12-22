//! `kitchen steps`: a cook's plan for its task (spec 2026-12-10-kitchen-names-and-steps §5).
//! The list starts from the template the sous picked at hire; the cook marks steps, adds its
//! own, skips a required one with a reason, or switches the template with a reason.

use super::Ctx;
use crate::config::NO_STEPS;
use crate::ledger::{Role, StepList};

/// `done` exit code while required steps are open.
pub const STEPS_OPEN: i32 = 5;

pub enum StepsCmd {
    Show,
    Add {
        title: String,
        after: Option<u32>,
    },
    Start(u32),
    Done(u32),
    Skip {
        idx: u32,
        why: Option<String>,
    },
    Template {
        name: String,
        why: Option<String>,
    },
    /// Replace a split step with the cook's own concrete steps.
    Split {
        idx: u32,
        titles: Vec<String>,
    },
}

/// One line per step: `[x] 2 fix !` (`!`: required, `⇣ split`: to be split first); a split
/// step's own steps under a `▾ <its title>` line, indented.
pub fn render(list: &StepList) -> String {
    let mut out = match (&list.template, &list.why) {
        (Some(t), Some(w)) => format!("template: {t} (switched: {w})\n"),
        (Some(t), None) => format!("template: {t}\n"),
        (None, _) => "template: —\n".to_string(),
    };
    if list.items.is_empty() {
        out.push_str("no steps\n");
    }
    let mut group: Option<&str> = None;
    for s in &list.items {
        if s.group.is_some() && s.group.as_deref() != group {
            out.push_str(&format!("▾ {}\n", s.group.as_deref().unwrap_or_default()));
        }
        group = s.group.as_deref();
        let b = match s.state.as_str() {
            "done" => "[x]",
            "in progress" => "[~]",
            "skipped" => "[-]",
            _ => "[ ]",
        };
        let mark = if s.required {
            " !"
        } else if s.own && s.group.is_none() {
            " · own"
        } else {
            ""
        };
        let split = if s.split { " ⇣ split" } else { "" };
        let indent = if s.group.is_some() { "  " } else { "" };
        out.push_str(&format!("{b} {} {indent}{}{mark}{split}", s.idx, s.title));
        if let Some(w) = &s.why {
            out.push_str(&format!("  (why: {w})"));
        }
        out.push('\n');
    }
    out.trim_end().to_string()
}

fn why_of(why: Option<String>, what: &str) -> anyhow::Result<String> {
    match why.map(|w| w.trim().to_string()).filter(|w| !w.is_empty()) {
        Some(w) => Ok(w),
        None => anyhow::bail!("{what} needs --why \"<one line>\""),
    }
}

/// A split step is the work itself: it is started and done through the steps it splits into.
fn unsplit(s: &crate::ledger::Step) -> anyhow::Result<()> {
    if s.split {
        anyhow::bail!(
            "step {} \"{}\" is the work itself: split it first into the concrete steps you will take, \
             `kitchen steps split {} \"<step>\" \"<step>\" ...`, then start and finish those",
            s.idx,
            s.title,
            s.idx
        );
    }
    Ok(())
}

pub fn steps(ctx: &Ctx, cmd: StepsCmd) -> anyhow::Result<String> {
    let me = ctx
        .caller()?
        .filter(|a| a.role == Role::Cook)
        .ok_or_else(|| anyhow::anyhow!("must run inside a kitchen cook's pane (HERDR_PANE_ID)"))?;
    let row = ctx
        .ledger
        .open_task_row(me.id)?
        .ok_or_else(|| anyhow::anyhow!("you have no open task"))?;
    let l = ctx.ledger;
    let list = l.steps(row)?;
    let step = |idx: u32| {
        list.items
            .iter()
            .find(|s| s.idx == idx)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("no step {idx}: see `kitchen steps`"))
    };
    let ev = |name: &str, extra: serde_json::Value| {
        let mut v = serde_json::json!({"agent": me.id, "task": me.task_id});
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        l.log_event(name, &v)
    };
    match cmd {
        StepsCmd::Show => {}
        StepsCmd::Add { title, after } => {
            let title = title.trim();
            if title.is_empty() {
                anyhow::bail!("a step needs a title");
            }
            let idx = l.add_step(row, title, after)?;
            ev(
                "step_added",
                serde_json::json!({"step": idx, "title": title}),
            )?;
        }
        StepsCmd::Start(idx) => {
            unsplit(&step(idx)?)?;
            l.mark_step(row, idx, "in progress", None)?;
        }
        StepsCmd::Done(idx) => {
            unsplit(&step(idx)?)?;
            l.mark_step(row, idx, "done", None)?;
            ev("step_done", serde_json::json!({"step": idx}))?;
        }
        StepsCmd::Skip { idx, why } => {
            let s = step(idx)?;
            if !s.required {
                anyhow::bail!("step {idx} is optional: just leave it or mark it done");
            }
            let why = why_of(why, "skipping a required step")?;
            l.mark_step(row, idx, "skipped", Some(&why))?;
            ev("step_skipped", serde_json::json!({"step": idx, "why": why}))?;
        }
        StepsCmd::Template { name, why } => {
            let why = why_of(why, "switching the template")?;
            let tenant = me.tenant.as_deref().unwrap_or_default();
            let items = if name == NO_STEPS {
                Vec::new()
            } else {
                let all = ctx.cfg.templates(tenant);
                let t = all.get(&name).ok_or_else(|| {
                    let names: Vec<_> = all.keys().map(String::as_str).collect();
                    anyhow::anyhow!(
                        "no step template {name:?}; known: {}, none",
                        names.join(", ")
                    )
                })?;
                t.steps.clone()
            };
            l.switch_steps(row, &name, &why, &items)?;
            ev(
                "steps_template_changed",
                serde_json::json!({"from": list.template, "to": name, "why": why}),
            )?;
        }
        StepsCmd::Split { idx, titles } => {
            if !step(idx)?.split {
                anyhow::bail!(
                    "step {idx} is not a split step: add your own with `kitchen steps add`"
                );
            }
            let titles: Vec<String> = titles.iter().map(|t| t.trim().to_string()).collect();
            if titles.iter().any(String::is_empty) {
                anyhow::bail!("a step needs a title");
            }
            if titles.len() < 2 {
                anyhow::bail!("split step {idx} into at least 2 concrete steps");
            }
            l.split_step(row, idx, &titles)?;
            ev(
                "step_split",
                serde_json::json!({"step": idx, "into": titles}),
            )?;
        }
    }
    Ok(render(&l.steps(row)?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::commands::testkit::{Kit, exit_code};
    use crate::ledger::StepIn;

    /// Cook `p1` on T-1 with bugfix: 1 red test, 2 fix, 3 green, 4 deploy!, 5 close!.
    pub(crate) fn cook(k: &mut Kit) -> (i64, i64) {
        let tpl: crate::config::StepTemplate = toml::from_str(
            "when = \"bug\"\nsteps = [\"red test\", \"fix\", \"green\", { title = \"deploy\", required = true }, { title = \"close\", required = true }]",
        )
        .unwrap();
        k.cfg.defaults.step_templates.insert("bugfix".into(), tpl);
        let tpl: crate::config::StepTemplate = toml::from_str(
            "when = \"listing\"\nsteps = [\"edit\", { title = \"close\", required = true }]",
        )
        .unwrap();
        k.cfg.defaults.step_templates.insert("listing".into(), tpl);
        let a = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", a).unwrap();
        let row = k.ledger.open_task_row(a).unwrap().unwrap();
        let items: Vec<StepIn> = ["red test", "fix", "green", "deploy", "close"]
            .iter()
            .map(|t| StepIn {
                title: t.to_string(),
                required: ["deploy", "close"].contains(t),
                split: false,
            })
            .collect();
        k.ledger.set_steps(row, "bugfix", &items).unwrap();
        (a, row)
    }

    #[test]
    fn show_lists_steps() {
        let mut k = Kit::new();
        let (_, row) = cook(&mut k);
        k.ledger.mark_step(row, 2, "done", None).unwrap();
        let out = steps(&k.ctx(Some("p1")), StepsCmd::Show).unwrap();
        assert!(out.starts_with("template: bugfix"), "{out}");
        assert!(
            out.contains("[x] 2 fix\n") && out.contains("[ ] 4 deploy !"),
            "{out}"
        );
        assert_eq!(out.lines().count(), 6, "{out}");
    }

    #[test]
    fn skip_needs_why() {
        let mut k = Kit::new();
        let (_, row) = cook(&mut k);
        let e = steps(&k.ctx(Some("p1")), StepsCmd::Skip { idx: 4, why: None }).unwrap_err();
        assert!(e.to_string().contains("--why"), "{e}");
        steps(
            &k.ctx(Some("p1")),
            StepsCmd::Skip {
                idx: 4,
                why: Some("config only".into()),
            },
        )
        .unwrap();
        let s = &k.ledger.steps(row).unwrap().items[3];
        assert_eq!(
            (s.state.as_str(), s.why.as_deref()),
            ("skipped", Some("config only"))
        );
    }

    #[test]
    fn skip_only_required() {
        let mut k = Kit::new();
        cook(&mut k);
        let e = steps(
            &k.ctx(Some("p1")),
            StepsCmd::Skip {
                idx: 1,
                why: Some("x".into()),
            },
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("just leave it or mark it done"),
            "{e}"
        );
    }

    #[test]
    fn template_switch_needs_why_and_known_name() {
        let mut k = Kit::new();
        let (_, row) = cook(&mut k);
        k.ledger.mark_step(row, 5, "done", None).unwrap();
        let ctx = k.ctx(Some("p1"));
        let e = steps(
            &ctx,
            StepsCmd::Template {
                name: "listing".into(),
                why: None,
            },
        )
        .unwrap_err();
        // A plain error: 2 is `answer`'s UNDELIVERED (review 2026-12-10).
        assert_eq!(exit_code(&e), None, "{e}");
        assert!(e.to_string().contains("needs --why"), "{e}");
        let e = steps(
            &ctx,
            StepsCmd::Template {
                name: "nope".into(),
                why: Some("x".into()),
            },
        )
        .unwrap_err();
        assert!(e.to_string().contains("bugfix, listing"), "{e}");
        steps(
            &ctx,
            StepsCmd::Template {
                name: "listing".into(),
                why: Some("no code".into()),
            },
        )
        .unwrap();
        let l = k.ledger.steps(row).unwrap();
        assert_eq!(
            (l.template.as_deref(), l.why.as_deref(), l.items.len()),
            (Some("listing"), Some("no code"), 2)
        );
        assert_eq!(l.items[1].state, "done", "close kept its state by title");
        steps(
            &ctx,
            StepsCmd::Template {
                name: "none".into(),
                why: Some("a question".into()),
            },
        )
        .unwrap();
        assert!(k.ledger.steps(row).unwrap().items.is_empty());
    }

    /// Cook `p1` on T-1 with config: 1 change (split), 2 check!, 3 close!.
    fn split_cook(k: &mut Kit) -> i64 {
        let tpl: crate::config::StepTemplate = toml::from_str(
            "when = \"no code\"\nsteps = [{ title = \"change\", split = true }, { title = \"check\", required = true }, { title = \"close\", required = true }]",
        )
        .unwrap();
        assert!(
            tpl.steps[0].split && !tpl.steps[1].split,
            "the template keeps split"
        );
        let a = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", a).unwrap();
        let row = k.ledger.open_task_row(a).unwrap().unwrap();
        k.ledger.set_steps(row, "config", &tpl.steps).unwrap();
        row
    }

    /// A split step is the work itself: it cannot be started or done until the cook breaks it
    /// into its own concrete steps (2026-12-16; found live: ACME-3794 sat at 0/4 for an hour).
    #[test]
    fn a_split_step_refuses_start_and_done() {
        let mut k = Kit::new();
        let row = split_cook(&mut k);
        let ctx = k.ctx(Some("p1"));
        for cmd in [StepsCmd::Start(1), StepsCmd::Done(1)] {
            let e = steps(&ctx, cmd).unwrap_err().to_string();
            assert!(e.contains("kitchen steps split 1"), "{e}");
        }
        assert_eq!(k.ledger.steps(row).unwrap().items[0].state, "open");
        let out = steps(&ctx, StepsCmd::Show).unwrap();
        assert!(out.contains("[ ] 1 change ⇣ split"), "{out}");
    }

    #[test]
    fn split_puts_own_steps_in_its_place() {
        let mut k = Kit::new();
        let row = split_cook(&mut k);
        let ctx = k.ctx(Some("p1"));
        let e = steps(
            &ctx,
            StepsCmd::Split {
                idx: 2,
                titles: vec!["a".into(), "b".into()],
            },
        )
        .unwrap_err();
        assert!(e.to_string().contains("not a split step"), "{e}");
        let e = steps(
            &ctx,
            StepsCmd::Split {
                idx: 1,
                titles: vec!["only".into()],
            },
        )
        .unwrap_err();
        assert!(e.to_string().contains("at least 2"), "{e}");
        steps(
            &ctx,
            StepsCmd::Split {
                idx: 1,
                titles: vec!["read rows".into(), " ".into(), "edit".into(), "sync".into()],
            },
        )
        .unwrap_err();
        let out = steps(
            &ctx,
            StepsCmd::Split {
                idx: 1,
                titles: vec!["read rows".into(), "edit".into(), "sync".into()],
            },
        )
        .unwrap();
        let l = k.ledger.steps(row).unwrap();
        let got: Vec<_> = l
            .items
            .iter()
            .map(|s| (s.idx, s.title.as_str(), s.own, s.split, s.group.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                (1, "read rows", true, false, Some("change")),
                (2, "edit", true, false, Some("change")),
                (3, "sync", true, false, Some("change")),
                (4, "check", false, false, None),
                (5, "close", false, false, None),
            ]
        );
        assert!(
            out.contains("▾ change\n") && out.contains("[ ] 1   read rows"),
            "{out}"
        );
        // A step added after one of the group joins it; after the last plain step, not.
        steps(
            &ctx,
            StepsCmd::Add {
                title: "verify".into(),
                after: Some(3),
            },
        )
        .unwrap();
        steps(
            &ctx,
            StepsCmd::Add {
                title: "note".into(),
                after: None,
            },
        )
        .unwrap();
        let l = k.ledger.steps(row).unwrap();
        assert_eq!(l.items[3].group.as_deref(), Some("change"));
        assert_eq!(l.items[6].group, None);
        steps(&ctx, StepsCmd::Done(1)).unwrap();
        assert_eq!(k.ledger.steps(row).unwrap().items[0].state, "done");
    }

    /// A required split step's own steps are required too: `done` still waits for the work.
    #[test]
    fn a_required_split_step_passes_it_on() {
        let k = Kit::new();
        let tpl: crate::config::StepTemplate = toml::from_str(
            "when = \"x\"\nsteps = [{ title = \"work\", split = true, required = true }]",
        )
        .unwrap();
        let a = k.agent(Role::Cook, "p1");
        k.ledger.create_task("t", "T-1", "x", a).unwrap();
        let row = k.ledger.open_task_row(a).unwrap().unwrap();
        k.ledger.set_steps(row, "w", &tpl.steps).unwrap();
        steps(
            &k.ctx(Some("p1")),
            StepsCmd::Split {
                idx: 1,
                titles: vec!["a".into(), "b".into()],
            },
        )
        .unwrap();
        assert_eq!(k.ledger.steps(row).unwrap().open_required().len(), 2);
    }

    #[test]
    fn add_and_done() {
        let mut k = Kit::new();
        let (_, row) = cook(&mut k);
        let ctx = k.ctx(Some("p1"));
        steps(
            &ctx,
            StepsCmd::Add {
                title: "read logs".into(),
                after: Some(0),
            },
        )
        .unwrap();
        steps(&ctx, StepsCmd::Done(1)).unwrap();
        let l = k.ledger.steps(row).unwrap();
        assert_eq!(
            (
                l.items[0].title.as_str(),
                l.items[0].own,
                l.items[0].state.as_str()
            ),
            ("read logs", true, "done")
        );
        assert!(steps(&ctx, StepsCmd::Done(9)).is_err());
        assert!(steps(&k.ctx(None), StepsCmd::Show).is_err(), "only a cook");
    }
}
