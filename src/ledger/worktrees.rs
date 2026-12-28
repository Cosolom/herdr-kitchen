//! Worktrees kitchen made (ledger v13): who owns each one, so `kitchen wt gc` removes only its
//! own (spec 2026-12-05-kitchen-worktrees §2).

use chrono::{DateTime, Utc};
use rusqlite::params;

use super::Ledger;

/// A worktree to record. `path` and `repo` are normalized by the ledger.
#[derive(Debug, Clone)]
pub struct NewWorktree {
    pub tenant: String,
    pub task_id: String,
    pub agent_id: i64,
    /// The repo's common git dir.
    pub repo: String,
    pub path: String,
    pub branch: String,
    pub created_oid: String,
    /// The cook's pane starts in it (`spawn --worktree`).
    pub is_cwd: bool,
    /// The branch it started from (`origin/main`, a local `dev`); None: not from a branch.
    pub base: Option<String>,
}

/// A recorded worktree that is not removed.
#[derive(Debug, Clone, PartialEq)]
pub struct WorktreeRow {
    pub id: i64,
    pub tenant: String,
    pub task_id: String,
    pub agent_id: i64,
    pub repo: String,
    pub path: String,
    pub branch: String,
    pub created_oid: String,
    pub is_cwd: bool,
    pub created_at: DateTime<Utc>,
    /// See `NewWorktree::base`; None also for one made before ledger v25.
    pub base: Option<String>,
}

fn norm(p: &str) -> String {
    crate::config::normalize(std::path::Path::new(p))
}

const COLS: &str =
    "id, tenant, task_id, agent_id, repo, path, branch, created_oid, is_cwd, created_at, base";

fn row(r: &rusqlite::Row) -> rusqlite::Result<WorktreeRow> {
    let at: String = r.get(9)?;
    Ok(WorktreeRow {
        id: r.get(0)?,
        tenant: r.get(1)?,
        task_id: r.get(2)?,
        agent_id: r.get(3)?,
        repo: r.get(4)?,
        path: r.get(5)?,
        branch: r.get(6)?,
        created_oid: r.get(7)?,
        is_cwd: r.get::<_, i64>(8)? != 0,
        created_at: DateTime::parse_from_rfc3339(&at)
            .map_or_else(|_| Utc::now(), |t| t.with_timezone(&Utc)),
        base: r.get(10)?,
    })
}

impl Ledger {
    pub fn add_worktree(&self, w: &NewWorktree) -> anyhow::Result<i64> {
        self.conn.execute(
            "INSERT INTO worktrees(tenant, task_id, agent_id, repo, path, branch, created_oid, is_cwd, created_at, base)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                w.tenant,
                w.task_id,
                w.agent_id,
                norm(&w.repo),
                norm(&w.path),
                w.branch,
                w.created_oid,
                i64::from(w.is_cwd),
                Utc::now().to_rfc3339(),
                w.base
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    fn worktrees_where(
        &self,
        cond: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> anyhow::Result<Vec<WorktreeRow>> {
        let sql =
            format!("SELECT {COLS} FROM worktrees WHERE removed_at IS NULL AND {cond} ORDER BY id");
        let mut st = self.conn.prepare(&sql)?;
        Ok(st.query_map(args, row)?.collect::<Result<_, _>>()?)
    }

    /// The live worktree recorded at `path` (compared normalized).
    pub fn worktree_at(&self, path: &str) -> anyhow::Result<Option<WorktreeRow>> {
        Ok(self
            .worktrees_where("path = ?1", &[&norm(path)])?
            .into_iter()
            .next())
    }

    pub fn task_worktrees(&self, tenant: &str, task_id: &str) -> anyhow::Result<Vec<WorktreeRow>> {
        self.worktrees_where("tenant = ?1 AND task_id = ?2", &[&tenant, &task_id])
    }

    pub fn live_worktrees(&self, tenant: Option<&str>) -> anyhow::Result<Vec<WorktreeRow>> {
        match tenant {
            Some(t) => self.worktrees_where("tenant = ?1", &[&t]),
            None => self.worktrees_where("1 = 1", &[]),
        }
    }

    /// A reused worktree passes to the cook that now works in it.
    pub fn worktree_owner(&self, id: i64, agent_id: i64, is_cwd: bool) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE worktrees SET agent_id = ?2, is_cwd = ?3 WHERE id = ?1",
            params![id, agent_id, i64::from(is_cwd)],
        )?;
        Ok(())
    }

    /// Mark a worktree removed and log `worktree_removed`.
    pub fn worktree_removed(&self, id: i64, reason: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "UPDATE worktrees SET removed_at = ?2, removed_reason = ?3 WHERE id = ?1",
            params![id, Utc::now().to_rfc3339(), reason],
        )?;
        self.log_event(
            "worktree_removed",
            &serde_json::json!({"id": id, "reason": reason}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(task: &str, path: &str) -> NewWorktree {
        NewWorktree {
            tenant: "t".into(),
            task_id: task.into(),
            agent_id: 7,
            repo: "c:/code/.git".into(),
            path: path.into(),
            branch: format!("kitchen/{}", task.to_lowercase()),
            created_oid: "abc".into(),
            is_cwd: false,
            base: None,
        }
    }

    #[test]
    fn worktrees_round_trip() {
        let l = Ledger::open_memory().unwrap();
        let a = l
            .add_worktree(&new("T-1", "C:/code/.claude/worktrees/t-1"))
            .unwrap();
        l.add_worktree(&new("T-2", "C:/code/.claude/worktrees/t-2"))
            .unwrap();
        let rows = l.task_worktrees("t", "T-1").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].id,
                rows[0].branch.as_str(),
                rows[0].is_cwd,
                rows[0].agent_id
            ),
            (a, "kitchen/t-1", false, 7)
        );
        // Case is ignored only where the file system ignores it (`config::normalize`).
        let probe = if cfg!(any(windows, target_os = "macos")) {
            r"c:\code\.claude\worktrees\T-1\"
        } else {
            r"C:\code\.claude\worktrees\t-1\"
        };
        let found = l
            .worktree_at(probe)
            .unwrap()
            .expect("slash insensitive, case where the fs ignores it");
        assert_eq!(found.id, a);
        assert_eq!(l.live_worktrees(Some("t")).unwrap().len(), 2);
        assert_eq!(l.live_worktrees(Some("other")).unwrap().len(), 0);
        assert_eq!(l.live_worktrees(None).unwrap().len(), 2);
        l.worktree_removed(a, "merged").unwrap();
        assert!(l.task_worktrees("t", "T-1").unwrap().is_empty());
        assert!(
            l.worktree_at("C:/code/.claude/worktrees/t-1")
                .unwrap()
                .is_none()
        );
        assert_eq!(l.live_worktrees(None).unwrap().len(), 1);
        let n: i64 = l
            .conn
            .query_row(
                "SELECT count(*) FROM events WHERE kind = 'worktree_removed'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }
}
