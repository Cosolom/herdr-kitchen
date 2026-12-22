//! Subtask lists of cook tasks (schema v4): the last good list a tenant's script printed and
//! the latest error. Keyed by (tenant, task id); the board reads them, no agent does.

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};

use crate::subtasks::{SubState, SubtaskItem};

/// One task's stored list.
#[derive(Debug, Clone, PartialEq)]
pub struct SubtaskList {
    pub source: String,
    /// Last success; `None` until the script has succeeded once.
    pub ok_at: Option<DateTime<Utc>>,
    /// Last attempt, success or failure.
    pub tried_at: DateTime<Utc>,
    /// The latest failure; cleared by any success.
    pub error: Option<String>,
    pub items: Vec<SubtaskItem>,
}

impl super::Ledger {
    /// Replace a task's list after a good run and clear its error.
    pub fn subtasks_ok(
        &self,
        tenant: &str,
        task: &str,
        source: &str,
        items: &[SubtaskItem],
        at: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM subtasks WHERE tenant = ?1 AND task_id = ?2",
            params![tenant, task],
        )?;
        {
            let mut ins = tx.prepare(
                "INSERT INTO subtasks(tenant, task_id, idx, id, parent, title, state, spent_min, closed, url)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for (i, it) in items.iter().enumerate() {
                ins.execute(params![
                    tenant,
                    task,
                    i as i64,
                    it.id,
                    it.parent,
                    it.title,
                    it.state.as_str(),
                    it.spent_min,
                    it.closed,
                    it.url
                ])?;
            }
        }
        let at = at.to_rfc3339();
        tx.execute(
            "INSERT INTO subtask_lists(tenant, task_id, source, ok_at, tried_at, error) VALUES (?1, ?2, ?3, ?4, ?4, NULL)
             ON CONFLICT(tenant, task_id) DO UPDATE SET source = ?3, ok_at = ?4, tried_at = ?4, error = NULL",
            params![tenant, task, source, at],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Record a failed run; the stored items stay.
    pub fn subtasks_failed(
        &self,
        tenant: &str,
        task: &str,
        error: &str,
        at: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO subtask_lists(tenant, task_id, tried_at, error) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(tenant, task_id) DO UPDATE SET tried_at = ?3, error = ?4",
            params![tenant, task, at.to_rfc3339(), error],
        )?;
        Ok(())
    }

    /// Drop lists last tried before `before`, except the `keep` keys (tasks still polled).
    /// Returns how many lists went.
    pub fn prune_subtasks(
        &self,
        before: DateTime<Utc>,
        keep: &[(String, String)],
    ) -> anyhow::Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let old: Vec<(String, String, String)> = {
            let mut st = tx.prepare("SELECT tenant, task_id, tried_at FROM subtask_lists")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?
        };
        let mut n = 0;
        for (tenant, task, tried) in old {
            let stale = parse_time(&tried).map(|t| t < before).unwrap_or(true);
            if stale && !keep.iter().any(|(t, k)| *t == tenant && *k == task) {
                tx.execute(
                    "DELETE FROM subtasks WHERE tenant = ?1 AND task_id = ?2",
                    params![tenant, task],
                )?;
                tx.execute(
                    "DELETE FROM subtask_lists WHERE tenant = ?1 AND task_id = ?2",
                    params![tenant, task],
                )?;
                n += 1;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    pub fn subtask_list(&self, tenant: &str, task: &str) -> anyhow::Result<Option<SubtaskList>> {
        let head = self
            .conn
            .query_row(
                "SELECT source, ok_at, tried_at, error FROM subtask_lists WHERE tenant = ?1 AND task_id = ?2",
                params![tenant, task],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)),
            )
            .optional()?;
        let Some((source, ok_at, tried_at, error)) = head else {
            return Ok(None);
        };
        let mut st = self.conn.prepare(
            "SELECT id, parent, title, state, spent_min, closed, url FROM subtasks
             WHERE tenant = ?1 AND task_id = ?2 ORDER BY idx",
        )?;
        let items = st
            .query_map(params![tenant, task], |r| {
                let state: String = r.get(3)?;
                Ok(SubtaskItem {
                    id: r.get(0)?,
                    parent: r.get(1)?,
                    title: r.get(2)?,
                    // Rows are written only from parsed states; an unknown one reads as open.
                    state: SubState::parse(&state).unwrap_or(SubState::Open),
                    spent_min: r.get(4)?,
                    closed: r.get(5)?,
                    url: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(SubtaskList {
            source,
            ok_at: ok_at.as_deref().map(parse_time).transpose()?,
            tried_at: parse_time(&tried_at)?,
            error,
            items,
        }))
    }
}

fn parse_time(s: &str) -> anyhow::Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(s)?.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Ledger;
    use crate::subtasks::SubState;

    fn at(min: i64) -> DateTime<Utc> {
        "2026-11-26T10:00:00Z".parse::<DateTime<Utc>>().unwrap() + chrono::Duration::minutes(min)
    }

    fn items() -> Vec<SubtaskItem> {
        vec![
            SubtaskItem {
                id: "HRB-707".into(),
                parent: "HRB-705".into(),
                title: "Семантическое ядро".into(),
                state: SubState::Done,
                spent_min: Some(340),
                closed: Some("2026-11-19".into()),
                url: Some("https://yt.example/issue/HRB-707".into()),
            },
            SubtaskItem {
                id: "HRB-731".into(),
                parent: "HRB-707".into(),
                title: "Кластеры".into(),
                state: SubState::InProgress,
                spent_min: None,
                closed: None,
                url: None,
            },
        ]
    }

    #[test]
    fn ok_then_read_back() {
        let l = Ledger::open_memory().unwrap();
        l.subtasks_ok("nova", "HRB-705", "youtrack", &items(), at(0))
            .unwrap();
        let s = l.subtask_list("nova", "HRB-705").unwrap().unwrap();
        assert_eq!(s.items, items());
        assert_eq!(s.source, "youtrack");
        assert_eq!(s.error, None);
        assert_eq!(s.ok_at, Some(at(0)));
        assert_eq!(s.tried_at, at(0));
        assert_eq!(l.subtask_list("nova", "HRB-1").unwrap(), None);
    }

    #[test]
    fn first_failure_has_a_row_without_items() {
        let l = Ledger::open_memory().unwrap();
        l.subtasks_failed("nova", "HRB-705", "exit 1: 401 Unauthorized", at(1))
            .unwrap();
        let s = l.subtask_list("nova", "HRB-705").unwrap().unwrap();
        assert_eq!(s.error.as_deref(), Some("exit 1: 401 Unauthorized"));
        assert_eq!(s.ok_at, None);
        assert_eq!(s.tried_at, at(1));
        assert!(s.items.is_empty());
    }

    #[test]
    fn failure_keeps_items_and_success_clears_error() {
        let l = Ledger::open_memory().unwrap();
        l.subtasks_ok("nova", "HRB-705", "youtrack", &items(), at(0))
            .unwrap();
        l.subtasks_failed("nova", "HRB-705", "timed out after 60s", at(5))
            .unwrap();
        let s = l.subtask_list("nova", "HRB-705").unwrap().unwrap();
        assert_eq!(s.items.len(), 2);
        assert_eq!(s.error.as_deref(), Some("timed out after 60s"));
        assert_eq!((s.ok_at, s.tried_at), (Some(at(0)), at(5)));
        l.subtasks_ok("nova", "HRB-705", "youtrack", &[], at(10))
            .unwrap();
        let s = l.subtask_list("nova", "HRB-705").unwrap().unwrap();
        assert!(s.items.is_empty());
        assert_eq!(s.error, None);
    }

    #[test]
    fn prune_drops_old_lists_except_kept_keys() {
        let l = Ledger::open_memory().unwrap();
        l.subtasks_ok("nova", "OLD", "s", &items(), at(0)).unwrap();
        l.subtasks_ok("nova", "KEEP", "s", &items(), at(0)).unwrap();
        l.subtasks_ok("nova", "NEW", "s", &items(), at(60 * 24 * 40))
            .unwrap();
        let keep = [("nova".to_string(), "KEEP".to_string())];
        let n = l.prune_subtasks(at(60 * 24 * 31), &keep).unwrap();
        assert_eq!(n, 1);
        assert_eq!(l.subtask_list("nova", "OLD").unwrap(), None);
        let rows: i64 = l
            .conn
            .query_row(
                "SELECT count(*) FROM subtasks WHERE task_id = 'OLD'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0, "its items go too");
        assert!(l.subtask_list("nova", "KEEP").unwrap().is_some());
        assert!(l.subtask_list("nova", "NEW").unwrap().is_some());
    }

    #[test]
    fn lists_are_per_tenant() {
        let l = Ledger::open_memory().unwrap();
        l.subtasks_ok("acme", "T-1", "youtrack", &items(), at(0))
            .unwrap();
        l.subtasks_failed("nova", "T-1", "boom", at(0)).unwrap();
        assert_eq!(
            l.subtask_list("acme", "T-1").unwrap().unwrap().items.len(),
            2
        );
        let v = l.subtask_list("nova", "T-1").unwrap().unwrap();
        assert!(v.items.is_empty() && v.error.is_some());
    }
}
