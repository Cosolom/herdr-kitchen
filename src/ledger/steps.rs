//! A task's steps (schema v15, spec 2026-12-10-kitchen-names-and-steps §5): the template the
//! sous picked at hire (or the cook switched to), plus the cook's own steps. Keyed by the
//! task row; `kitchen done` waits for every required step to be done or skipped.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};

/// A step as a template gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepIn {
    pub title: String,
    pub required: bool,
    /// The work itself ("fix", "make the changes"): the cook breaks it into its own steps
    /// (`kitchen steps split`) before starting it (v19).
    pub split: bool,
}

/// A stored step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub idx: u32,
    pub title: String,
    pub required: bool,
    /// The cook added it (`kitchen steps add`); never required.
    pub own: bool,
    /// `open`, `in progress`, `done` or `skipped`.
    pub state: String,
    pub why: Option<String>,
    /// Still to be split by the cook: cannot be started or done (v19).
    pub split: bool,
    /// The title of the split step this one came from (v19).
    pub group: Option<String>,
}

impl Step {
    fn new(title: &str, required: bool, own: bool, split: bool, group: Option<String>) -> Self {
        Step {
            idx: 0,
            title: title.to_string(),
            required,
            own,
            state: "open".into(),
            why: None,
            split,
            group,
        }
    }
}

/// A task's list: its template (`none`, a name, or unset before v15) and the last switch's
/// reason.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepList {
    pub template: Option<String>,
    pub why: Option<String>,
    pub items: Vec<Step>,
}

impl StepList {
    /// Required steps still open: what `kitchen done` waits for.
    pub fn open_required(&self) -> Vec<&Step> {
        self.items
            .iter()
            .filter(|s| s.required && s.state != "done" && s.state != "skipped")
            .collect()
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

impl super::Ledger {
    /// The agent's open task row (`ended_at IS NULL`), newest first.
    pub fn open_task_row(&self, agent_id: i64) -> anyhow::Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM tasks WHERE agent_id = ?1 AND ended_at IS NULL ORDER BY id DESC LIMIT 1",
                [agent_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Record a task's tracker number and short.
    pub fn set_task_names(&self, row: i64, r#ref: Option<&str>, short: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE tasks SET ref = ?2, short = ?3 WHERE id = ?1",
            params![row, r#ref, short],
        )?;
        Ok(())
    }

    /// (ref, short) of a task row.
    pub fn task_names(&self, row: i64) -> anyhow::Result<(Option<String>, Option<String>)> {
        Ok(self
            .conn
            .query_row("SELECT ref, short FROM tasks WHERE id = ?1", [row], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?)
    }

    pub fn rename_agent(&self, id: i64, name: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE agents SET name = ?2 WHERE id = ?1",
            params![id, name],
        )?;
        Ok(())
    }

    /// Replace the task's steps with a template's (`none`: no steps).
    pub fn set_steps(&self, row: i64, template: &str, items: &[StepIn]) -> anyhow::Result<()> {
        self.atomic(|| {
            self.conn
                .execute("DELETE FROM steps WHERE task_row = ?1", [row])?;
            self.conn.execute(
                "UPDATE tasks SET steps_template = ?2, steps_why = NULL WHERE id = ?1",
                params![row, template],
            )?;
            for (i, s) in items.iter().enumerate() {
                self.insert_step(
                    row,
                    i as u32 + 1,
                    &Step::new(&s.title, s.required, false, s.split, None),
                )?;
            }
            Ok(())
        })
    }

    /// Store `s` as step `idx` of the task (its own `idx` is ignored).
    fn insert_step(&self, row: i64, idx: u32, s: &Step) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO steps(task_row, idx, title, required, own, state, why, at, split, grp) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                row,
                idx,
                s.title,
                s.required,
                s.own,
                s.state,
                s.why,
                now(),
                s.split,
                s.group
            ],
        )?;
        Ok(())
    }

    pub fn steps(&self, row: i64) -> anyhow::Result<StepList> {
        let (template, why) = self
            .conn
            .query_row(
                "SELECT steps_template, steps_why FROM tasks WHERE id = ?1",
                [row],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or((None, None));
        let mut st = self.conn.prepare(
            "SELECT idx, title, required, own, state, why, split, grp FROM steps WHERE task_row = ?1 ORDER BY idx",
        )?;
        let items = st
            .query_map([row], |r| {
                Ok(Step {
                    idx: r.get(0)?,
                    title: r.get(1)?,
                    required: r.get(2)?,
                    own: r.get(3)?,
                    state: r.get(4)?,
                    why: r.get(5)?,
                    split: r.get(6)?,
                    group: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(StepList {
            template,
            why,
            items,
        })
    }

    /// Rewrite a task's list in the given order, numbered from 1.
    fn rewrite_steps(&self, row: i64, items: &[Step]) -> anyhow::Result<()> {
        self.conn
            .execute("DELETE FROM steps WHERE task_row = ?1", [row])?;
        for (i, s) in items.iter().enumerate() {
            self.insert_step(row, i as u32 + 1, s)?;
        }
        Ok(())
    }

    /// A cook's own step, after step `after` (0: first; none: last). Returns its number. Put
    /// right after a split step's own step, it joins that group.
    pub fn add_step(&self, row: i64, title: &str, after: Option<u32>) -> anyhow::Result<u32> {
        let mut items = self.steps(row)?.items;
        let at = after.map_or(items.len(), |a| (a as usize).min(items.len()));
        let group = after
            .filter(|_| at > 0)
            .and_then(|_| items[at - 1].group.clone());
        items.insert(at, Step::new(title, false, true, false, group));
        self.atomic(|| self.rewrite_steps(row, &items))?;
        Ok(at as u32 + 1)
    }

    /// Replace split step `idx` with the cook's own steps, grouped under its title; they are
    /// required when it was. False for an unknown step.
    pub fn split_step(&self, row: i64, idx: u32, titles: &[String]) -> anyhow::Result<bool> {
        let mut items = self.steps(row)?.items;
        let Some(at) = items.iter().position(|s| s.idx == idx) else {
            return Ok(false);
        };
        let parent = items.remove(at);
        let subs = titles
            .iter()
            .map(|t| Step::new(t, parent.required, true, false, Some(parent.title.clone())));
        items.splice(at..at, subs);
        self.atomic(|| self.rewrite_steps(row, &items))?;
        Ok(true)
    }

    /// Set a step's state (and why); false for an unknown step.
    pub fn mark_step(
        &self,
        row: i64,
        idx: u32,
        state: &str,
        why: Option<&str>,
    ) -> anyhow::Result<bool> {
        let n = self.conn.execute(
            "UPDATE steps SET state = ?3, why = ?4, at = ?5 WHERE task_row = ?1 AND idx = ?2",
            params![row, idx, state, why, now()],
        )?;
        Ok(n > 0)
    }

    /// Switch the template: the cook's own steps first, in their order, then the new
    /// template's; a template step keeps the state and why of an old template step with the
    /// same title, each old step used once, in order.
    pub fn switch_steps(
        &self,
        row: i64,
        template: &str,
        why: &str,
        items: &[StepIn],
    ) -> anyhow::Result<()> {
        let old = self.steps(row)?.items;
        let mut out: Vec<Step> = old.iter().filter(|s| s.own).cloned().collect();
        let mut used = vec![false; old.len()];
        for s in items {
            let prev = old
                .iter()
                .enumerate()
                .find(|(i, o)| !used[*i] && !o.own && o.title == s.title)
                .map(|(i, o)| {
                    used[i] = true;
                    o
                });
            out.push(Step {
                state: prev.map_or("open".into(), |p| p.state.clone()),
                why: prev.and_then(|p| p.why.clone()),
                ..Step::new(&s.title, s.required, false, s.split, None)
            });
        }
        self.atomic(|| {
            self.rewrite_steps(row, &out)?;
            self.conn.execute(
                "UPDATE tasks SET steps_template = ?2, steps_why = ?3 WHERE id = ?1",
                params![row, template, why],
            )?;
            Ok(())
        })
    }

    /// Steps of each agent's open task, for the board: keyed by agent, since two live cooks
    /// may share a task id.
    pub fn steps_of_agents(&self, agents: &[i64]) -> anyhow::Result<HashMap<i64, StepList>> {
        let mut out = HashMap::new();
        for &agent in agents {
            if let Some(row) = self.open_task_row(agent)? {
                let list = self.steps(row)?;
                if list.template.is_some() || !list.items.is_empty() {
                    out.insert(agent, list);
                }
            }
        }
        Ok(out)
    }

    /// Run `f` as one unit: a savepoint, so it nests inside a caller's transaction.
    fn atomic<T>(&self, f: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
        self.conn.execute_batch("SAVEPOINT steps_write")?;
        match f() {
            Ok(v) => {
                self.conn.execute_batch("RELEASE steps_write")?;
                Ok(v)
            }
            Err(e) => {
                self.conn
                    .execute_batch("ROLLBACK TO steps_write; RELEASE steps_write")?;
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{Ledger, NewAgent, Role};

    fn task(l: &Ledger) -> i64 {
        let id = l
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Cook),
                pane_id: "p1".into(),
                name: "T-1 fix".into(),
                task_id: Some("T-1".into()),
                ..Default::default()
            })
            .unwrap();
        l.create_task("t", "T-1", "Fix", id).unwrap();
        l.open_task_row(id).unwrap().unwrap()
    }

    fn step(title: &str, required: bool) -> StepIn {
        StepIn {
            title: title.into(),
            required,
            split: false,
        }
    }

    fn view(l: &StepList) -> Vec<(String, bool, bool, String)> {
        l.items
            .iter()
            .map(|s| (s.title.clone(), s.required, s.own, s.state.clone()))
            .collect()
    }

    #[test]
    fn steps_roundtrip() {
        let l = Ledger::open_memory().unwrap();
        let row = task(&l);
        l.set_steps(
            row,
            "bugfix",
            &[step("a", false), step("b", true), step("c", false)],
        )
        .unwrap();
        assert!(l.mark_step(row, 2, "done", None).unwrap());
        assert!(!l.mark_step(row, 9, "done", None).unwrap(), "no step 9");
        assert_eq!(l.add_step(row, "repro", Some(0)).unwrap(), 1);
        let s = l.steps(row).unwrap();
        assert_eq!(s.template.as_deref(), Some("bugfix"));
        let idx: Vec<u32> = s.items.iter().map(|x| x.idx).collect();
        assert_eq!(idx, [1, 2, 3, 4]);
        assert_eq!(
            view(&s),
            [
                ("repro".into(), false, true, "open".into()),
                ("a".into(), false, false, "open".into()),
                ("b".into(), true, false, "done".into()),
                ("c".into(), false, false, "open".into()),
            ]
        );
        assert_eq!(l.add_step(row, "last", None).unwrap(), 5);
    }

    /// A failed hire deletes its task row; SQLite may hand the id to the next task (another
    /// tenant's): it must not inherit the steps.
    #[test]
    fn a_reused_task_row_has_no_steps() {
        let l = Ledger::open_memory().unwrap();
        let row = task(&l);
        l.set_steps(row, "bugfix", &[step("deploy", true)]).unwrap();
        let agent: i64 = l
            .conn
            .query_row("SELECT agent_id FROM tasks WHERE id = ?1", [row], |r| {
                r.get(0)
            })
            .unwrap();
        l.conn
            .execute(
                "UPDATE agents SET state = 'starting' WHERE id = ?1",
                [agent],
            )
            .unwrap();
        l.delete_starting_agent(agent).unwrap();
        let other = l
            .register_agent(NewAgent {
                tenant: Some("u".into()),
                role: Some(Role::Cook),
                pane_id: "p2".into(),
                name: "U-1 x".into(),
                ..Default::default()
            })
            .unwrap();
        l.create_task("u", "U-1", "x", other).unwrap();
        let again = l.open_task_row(other).unwrap().unwrap();
        assert_eq!(again, row, "the test needs the id reused");
        let s = l.steps(again).unwrap();
        assert!(s.items.is_empty() && s.template.is_none(), "{s:?}");
    }

    #[test]
    fn task_names_and_rename() {
        let l = Ledger::open_memory().unwrap();
        let row = task(&l);
        l.set_task_names(row, Some("ACME-1"), "fix-it").unwrap();
        assert_eq!(
            l.task_names(row).unwrap(),
            (Some("ACME-1".into()), Some("fix-it".into()))
        );
        let id = l.live_agents().unwrap()[0].id;
        l.rename_agent(id, "ACME-1 fix-it").unwrap();
        assert_eq!(l.agent(id).unwrap().unwrap().name, "ACME-1 fix-it");
        let t = l.task_of(id).unwrap().unwrap();
        assert_eq!(
            (t.r#ref.as_deref(), t.short.as_deref()),
            (Some("ACME-1"), Some("fix-it"))
        );
    }

    #[test]
    fn switch_keeps_marks_by_title() {
        let l = Ledger::open_memory().unwrap();
        let row = task(&l);
        l.set_steps(row, "bugfix", &[step("fix", false), step("deploy", true)])
            .unwrap();
        l.mark_step(row, 1, "done", None).unwrap();
        l.add_step(row, "repro", None).unwrap();
        l.mark_step(row, 3, "done", None).unwrap();
        l.switch_steps(
            row,
            "listing",
            "no code",
            &[step("deploy", true), step("close", true)],
        )
        .unwrap();
        let s = l.steps(row).unwrap();
        assert_eq!(
            (s.template.as_deref(), s.why.as_deref()),
            (Some("listing"), Some("no code"))
        );
        assert_eq!(
            view(&s),
            [
                ("repro".into(), false, true, "done".into()),
                ("deploy".into(), true, false, "open".into()),
                ("close".into(), true, false, "open".into()),
            ]
        );
        assert_eq!(s.items.iter().map(|x| x.idx).collect::<Vec<_>>(), [1, 2, 3]);
    }

    #[test]
    fn steps_of_a_task_without_rows_is_empty() {
        let l = Ledger::open_memory().unwrap();
        let row = task(&l);
        let s = l.steps(row).unwrap();
        assert!(s.items.is_empty() && s.template.is_none());
        assert!(s.open_required().is_empty());
    }

    /// Two live cooks on the same task id each show their own steps (review 2026-12-10).
    #[test]
    fn steps_of_agents_by_agent() {
        let l = Ledger::open_memory().unwrap();
        let row = task(&l);
        l.set_steps(row, "bugfix", &[step("deploy", true)]).unwrap();
        let first: i64 = l
            .conn
            .query_row("SELECT agent_id FROM tasks WHERE id = ?1", [row], |r| {
                r.get(0)
            })
            .unwrap();
        let other = l
            .register_agent(NewAgent {
                tenant: Some("t".into()),
                role: Some(Role::Cook),
                pane_id: "p2".into(),
                name: "T-1 other".into(),
                task_id: Some("T-1".into()),
                ..Default::default()
            })
            .unwrap();
        l.create_task("t", "T-1", "Other", other).unwrap();
        let m = l.steps_of_agents(&[first, other, 999]).unwrap();
        assert_eq!(m.len(), 1, "only the cook with steps");
        assert_eq!(m[&first].items[0].title, "deploy");
    }

    /// A template switch moves each old step's state to one new step of that title, in order.
    #[test]
    fn switch_carries_duplicate_titles_one_to_one() {
        let l = Ledger::open_memory().unwrap();
        let row = task(&l);
        l.set_steps(row, "a", &[step("check", false), step("check", false)])
            .unwrap();
        l.mark_step(row, 1, "done", None).unwrap();
        l.switch_steps(
            row,
            "b",
            "why",
            &[step("check", false), step("check", false)],
        )
        .unwrap();
        let states: Vec<_> = l
            .steps(row)
            .unwrap()
            .items
            .into_iter()
            .map(|s| s.state)
            .collect();
        assert_eq!(states, ["done", "open"]);
    }

    /// A failed write leaves the old list whole (review 2026-12-10: the writes were not atomic).
    #[test]
    fn a_failed_switch_keeps_the_old_steps() {
        let l = Ledger::open_memory().unwrap();
        let row = task(&l);
        l.set_steps(row, "a", &[step("x", false), step("y", true)])
            .unwrap();
        l.conn
            .execute_batch(
                "CREATE TEMP TRIGGER boom BEFORE INSERT ON steps WHEN NEW.title = 'boom' \
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )
            .unwrap();
        assert!(
            l.switch_steps(row, "b", "why", &[step("ok", false), step("boom", false)])
                .is_err()
        );
        let s = l.steps(row).unwrap();
        assert_eq!(s.template.as_deref(), Some("a"));
        assert_eq!(
            s.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(),
            ["x", "y"]
        );
        assert!(l.set_steps(row, "c", &[step("boom", false)]).is_err());
        assert_eq!(l.steps(row).unwrap().items.len(), 2);
    }
}
