//! Ledger schema versions. `migrate` runs on every open, under `BEGIN IMMEDIATE`, so two
//! processes opening a v1 file at once migrate it exactly once.

use rusqlite::Connection;

pub const SCHEMA_VERSION: i64 = 28;

pub(crate) fn migrate(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    match step(conn) {
        Ok(()) => Ok(conn.execute_batch("COMMIT")?),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

fn step(conn: &Connection) -> anyhow::Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version > SCHEMA_VERSION {
        anyhow::bail!(
            "ledger schema v{version} is newer than this kitchen (v{SCHEMA_VERSION}); update the plugin"
        );
    }
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    if version < 2 {
        if has_table(conn, "agents")? {
            v1_to_v2(conn)?;
        } else {
            conn.execute_batch(include_str!("schema.sql"))?;
        }
    }
    v2_to_v3(conn)?;
    v3_to_v4(conn)?;
    v4_to_v5(conn)?;
    conn.execute_batch(include_str!("schema_v6.sql"))?;
    v6_to_v7(conn)?;
    conn.execute_batch(include_str!("schema_v8.sql"))?;
    // Its fill only when the file passes through v9: over a later file it would mark a done
    // task the sous has not heard of yet as reported.
    if version < 9 {
        v8_to_v9(conn)?;
    }
    v9_to_v10(conn)?;
    add_column(conn, "check_state", "triage", "TEXT")?;
    v11_to_v12(conn)?;
    conn.execute_batch(include_str!("schema_v13.sql"))?;
    v13_to_v14(conn)?;
    v14_to_v15(conn)?;
    // v16: when the sous accepted a finished task (`kitchen accept`). Done tasks start
    // unaccepted: a live cook shows done only once its sous accepts it.
    add_column(conn, "tasks", "accepted_at", "TEXT")?;
    // v17: the model and reasoning effort of an agent's newest turn, from its transcript.
    add_column(conn, "agents", "model", "TEXT")?;
    add_column(conn, "agents", "effort", "TEXT")?;
    // v18: messages waiting for an agent's dialog to be answered.
    conn.execute_batch(include_str!("schema_v18.sql"))?;
    // v19: a template step the cook splits before starting it, and a step's split parent.
    add_column(conn, "steps", "split", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(conn, "steps", "grp", "TEXT")?;
    // v20: any agent. The agent's kind and its model's context window; an assignment's
    // session kind; a multi question flag; an outbox row's question, session, task and state.
    add_column(conn, "agents", "kind", "TEXT NOT NULL DEFAULT 'claude'")?;
    add_column(conn, "agents", "ctx_window", "INTEGER")?;
    add_column(conn, "assignments", "session_kind", "TEXT")?;
    add_column(conn, "questions", "multi", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(conn, "outbox", "question_id", "INTEGER")?;
    add_column(conn, "outbox", "session_id", "TEXT")?;
    add_column(conn, "outbox", "task_id", "TEXT")?;
    add_column(conn, "outbox", "state", "TEXT NOT NULL DEFAULT 'queued'")?;
    conn.execute_batch(include_str!("schema_v20.sql"))?;
    // v21: an `ask` records the session and task it was asked in; its answer goes there. Its
    // fill of the outbox states above re-runs over a v20 file of phase 1, which left delivered
    // rows `queued`.
    add_column(conn, "questions", "ask_session", "TEXT")?;
    add_column(conn, "questions", "ask_task", "TEXT")?;
    // v22: notices (`kitchen notice`).
    conn.execute_batch(include_str!("schema_v22.sql"))?;
    // v23: indexes for the board's and the bus's repeated reads.
    conn.execute_batch(include_str!("schema_v23.sql"))?;
    // v24: why the sous keeps an accepted cook open; when it was reminded of a cook it has not
    // accepted.
    add_column(conn, "tasks", "keep", "TEXT")?;
    add_column(conn, "tasks", "accept_reminded_at", "TEXT")?;
    // v25: the context threshold a cook was last warned of; the branch a worktree started from.
    add_column(conn, "agents", "ctx_warned_k", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(conn, "worktrees", "base", "TEXT")?;
    // v26: orders (`kitchen order`); the order a notice carries the answer of.
    add_column(conn, "notices", "order_id", "INTEGER")?;
    conn.execute_batch(include_str!("schema_v26.sql"))?;
    // v27: since when an agent's pane rests; when its sous was told that it rests with its task
    // open. Live agents get theirs from the bus's first look.
    add_column(conn, "agents", "rest_since", "TEXT")?;
    add_column(conn, "agents", "rest_told_at", "TEXT")?;
    // v28: the profile a cook started with (NULL: `full`), the one its sous asked for while that
    // profile was on trial, and the trials.
    add_column(conn, "agents", "profile", "TEXT")?;
    add_column(conn, "agents", "profile_asked", "TEXT")?;
    conn.execute_batch(include_str!("schema_v28.sql"))?;
    // Last: a crash before this line leaves the old version and the steps re-run.
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

fn has_table(conn: &Connection, name: &str) -> anyhow::Result<bool> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |r| r.get::<_, i64>(0),
    )? > 0)
}

fn add_column(conn: &Connection, table: &str, column: &str, decl: &str) -> anyhow::Result<()> {
    if !has_column(conn, table, column)? {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
    }
    Ok(())
}

fn has_column(conn: &Connection, table: &str, column: &str) -> anyhow::Result<bool> {
    let n: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
        [column],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// v3: scheduled jobs (inspector). Schema only, every statement idempotent: a v2 binary
/// re-stamps `user_version = 2` on open, so this may run again over a v3 file.
fn v2_to_v3(conn: &Connection) -> anyhow::Result<()> {
    add_column(conn, "agents", "job", "TEXT")?;
    add_column(conn, "questions", "check_key", "TEXT")?;
    conn.execute_batch(include_str!("schema_v3.sql"))?;
    Ok(())
}

/// v4: subtask lists of cook tasks. Schema only, idempotent.
fn v3_to_v4(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch(include_str!("schema_v4.sql"))?;
    Ok(())
}

/// v5: an assignment may carry an existing Claude session to adopt as the cook (session id,
/// cook name, the session's cwd). Schema only, idempotent; fresh files get the columns here
/// too.
fn v4_to_v5(conn: &Connection) -> anyhow::Result<()> {
    for column in ["session_id", "cook_name", "cwd"] {
        add_column(conn, "assignments", column, "TEXT")?;
    }
    Ok(())
}

/// v9: `tasks.reported_at`, when the sous was told the cook finished it. Earlier tasks count
/// as told, except the last finished task of each live cook: those cooks hang done now and
/// their sous hears of them once. Idempotent.
fn v8_to_v9(conn: &Connection) -> anyhow::Result<()> {
    add_column(conn, "tasks", "reported_at", "TEXT")?;
    conn.execute_batch(
        "UPDATE tasks SET reported_at = ended_at
         WHERE ended_at IS NOT NULL AND reported_at IS NULL
           AND (agent_id IS NULL
                OR agent_id IN (SELECT id FROM agents WHERE closed_at IS NOT NULL)
                OR EXISTS (SELECT 1 FROM tasks later WHERE later.agent_id = tasks.agent_id AND later.id > tasks.id))",
    )?;
    Ok(())
}

/// v10: verification runs. `jobs.verify_requested` marks a run request as a check of a fix;
/// the run that takes it has `check_runs.verify`. Schema only, idempotent.
fn v9_to_v10(conn: &Connection) -> anyhow::Result<()> {
    add_column(
        conn,
        "jobs",
        "verify_requested",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column(conn, "check_runs", "verify", "INTEGER NOT NULL DEFAULT 0")?;
    Ok(())
}

/// v14: incident keys (spec 2026-12-05-kitchen-incident-keys). `check_state.keys`: the keys
/// seen in the incident, NULL until a keyed result; `check_results.new_keys`: the keys that
/// started a new incident on that run. A sous report question gets its own key
/// (`<t>/<j>/<c> report`): open ones are moved to it, once. Idempotent.
/// v15: a task's tracker number and short (a cook is named `<ref> <short>`), its step
/// template and the last switch's reason, the `steps` table, and the same names on a queued
/// handoff. Idempotent.
fn v14_to_v15(conn: &Connection) -> anyhow::Result<()> {
    add_column(conn, "tasks", "ref", "TEXT")?;
    add_column(conn, "tasks", "short", "TEXT")?;
    add_column(conn, "tasks", "steps_template", "TEXT")?;
    add_column(conn, "tasks", "steps_why", "TEXT")?;
    add_column(conn, "handoffs", "ref", "TEXT")?;
    add_column(conn, "handoffs", "short", "TEXT")?;
    add_column(conn, "handoffs", "steps", "TEXT")?;
    conn.execute_batch(include_str!("schema_v15.sql"))?;
    Ok(())
}

fn v13_to_v14(conn: &Connection) -> anyhow::Result<()> {
    let fresh = !has_column(conn, "check_state", "keys")?;
    add_column(conn, "check_state", "keys", "TEXT")?;
    add_column(conn, "check_results", "new_keys", "TEXT")?;
    if fresh {
        conn.execute_batch(
            "UPDATE questions SET check_key = check_key || ' report'
             WHERE id IN (SELECT report_qid FROM check_state WHERE report_qid IS NOT NULL)
               AND status IN ('open', 'delivery_failed') AND check_key IS NOT NULL
               AND check_key NOT LIKE '% report'",
        )?;
    }
    Ok(())
}

/// v12: `tasks.fix_checked_at`: a finished `fix-<job>` task was looked at for a verification
/// run. Fix tasks that ended before the upgrade count as looked at. Idempotent.
fn v11_to_v12(conn: &Connection) -> anyhow::Result<()> {
    // Backfill only when the column is new: over a v12 file this re-runs, and a fix task
    // that ended since must stay pending for the bus.
    if !has_column(conn, "tasks", "fix_checked_at")? {
        add_column(conn, "tasks", "fix_checked_at", "TEXT")?;
        conn.execute_batch(
            "UPDATE tasks SET fix_checked_at = ended_at WHERE ended_at IS NOT NULL",
        )?;
    }
    // `check_state.told_at`: the sous got the ladder's hand-off. Earlier hand-offs (the
    // author's) count as told.
    let fresh = !has_column(conn, "check_state", "told_at")?;
    add_column(conn, "check_state", "told_at", "TEXT")?;
    if fresh {
        conn.execute_batch(
            "UPDATE check_state SET told_at = handed_at WHERE handed_at IS NOT NULL",
        )?;
    }
    Ok(())
}

/// v7: the escalation's path on `check_state`: the sous's report (note, when, its pass
/// question) and when the author handed it to the sous. Schema only, idempotent.
fn v6_to_v7(conn: &Connection) -> anyhow::Result<()> {
    for (column, decl) in [
        ("note", "TEXT"),
        ("noted_at", "TEXT"),
        ("report_qid", "INTEGER"),
        ("handed_at", "TEXT"),
    ] {
        add_column(conn, "check_state", column, decl)?;
    }
    Ok(())
}

/// Upgrade a v1 file. Every step is idempotent: a v1 binary re-stamps `user_version = 1`
/// on open, so this may run again over an already migrated file.
fn v1_to_v2(conn: &Connection) -> anyhow::Result<()> {
    // `notified_at` exists only after a completed v1 → v2 run: it marks the data steps done.
    let first_time: i64 = conn.query_row(
        "SELECT COUNT(*) = 0 FROM pragma_table_info('questions') WHERE name = 'notified_at'",
        [],
        |r| r.get(0),
    )?;
    let first_time = first_time != 0;
    for (table, column, decl) in [
        ("tenants", "autonomy", "TEXT"),
        ("agents", "tokens", "INTEGER"),
        ("agents", "ctx_k", "INTEGER"),
        ("agents", "ctx_peak_k", "INTEGER"),
        ("questions", "notified_at", "TEXT"),
        ("questions", "decision_delivered_at", "TEXT"),
        ("assignments", "plan_item_id", "INTEGER"),
    ] {
        add_column(conn, table, column, decl)?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS plan_items (
             id INTEGER PRIMARY KEY, question_id INTEGER NOT NULL, idx INTEGER NOT NULL,
             task_id TEXT NOT NULL, title TEXT, name TEXT NOT NULL, model TEXT, note TEXT,
             approved INTEGER);
         CREATE TABLE IF NOT EXISTS spend_days (
             agent_id INTEGER NOT NULL, day TEXT NOT NULL, cost_start REAL, tokens_start INTEGER,
             PRIMARY KEY (agent_id, day));
         CREATE TABLE IF NOT EXISTS tenant_overrides (
             tenant TEXT PRIMARY KEY, autonomy TEXT NOT NULL, set_at TEXT NOT NULL);
         DROP INDEX IF EXISTS questions_one_open;
         CREATE UNIQUE INDEX questions_one_open ON questions(agent_id)
             WHERE status IN ('open', 'delivery_failed') AND kind IN ('dialog', 'raw');
         CREATE UNIQUE INDEX IF NOT EXISTS plans_one_open ON questions(tenant)
             WHERE kind = 'plan' AND status = 'open';
         CREATE UNIQUE INDEX IF NOT EXISTS assignments_plan_item ON assignments(plan_item_id)
             WHERE plan_item_id IS NOT NULL;",
    )?;
    if !first_time {
        // Re-run over a file a v1 binary re-stamped: schema repairs only. The data steps
        // below already ran and must not touch rows v2 wrote since.
        return Ok(());
    }
    conn.execute_batch(
        "UPDATE questions SET notified_at = asked_at
             WHERE notified_at IS NULL AND status IN ('open', 'delivery_failed');",
    )?;
    // `plan` mode was never usable in v1: no approval backs these rows.
    let dropped = conn.execute(
        "DELETE FROM assignments WHERE source = 'plan' AND plan_item_id IS NULL AND consumed_by IS NULL",
        [],
    )?;
    if dropped > 0 {
        conn.execute(
            "INSERT INTO events(at, kind, detail) VALUES (?1, 'plan_assignments_dropped', ?2)",
            rusqlite::params![
                chrono::Utc::now().to_rfc3339(),
                format!("{{\"count\":{dropped}}}")
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Ledger;
    use rusqlite::Connection;

    const V1: &str = include_str!("../../tests/fixtures/ledger_v1.sql");

    fn v1_file(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("ledger.sqlite");
        Connection::open(&path).unwrap().execute_batch(V1).unwrap();
        path
    }

    fn version(path: &std::path::Path) -> i64 {
        Connection::open(path)
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap()
    }

    fn columns(path: &std::path::Path, table: &str) -> Vec<String> {
        let c = Connection::open(path).unwrap();
        let mut st = c
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn v3_ledger_upgrades_to_v4_and_keeps_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "DROP TABLE IF EXISTS subtasks; DROP TABLE IF EXISTS subtask_lists;
             INSERT INTO agents(tenant, role, pane_id, name, created_at) VALUES ('nova', 'cook', 'p1', 'seo', '2026-11-26T10:00:00+00:00');
             PRAGMA user_version = 3;",
        )
        .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let t = tables(&path);
        assert!(
            t.contains(&"subtasks".to_string()) && t.contains(&"subtask_lists".to_string()),
            "{t:?}"
        );
        let n: i64 = Connection::open(&path)
            .unwrap()
            .query_row("SELECT count(*) FROM agents WHERE name = 'seo'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn migrates_v4_to_v5_adding_session_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "CREATE TABLE a2 AS SELECT id, tenant, task_id, source, created_at, consumed_by, plan_item_id FROM assignments;
             DROP INDEX IF EXISTS assignments_plan_item; DROP TABLE assignments; ALTER TABLE a2 RENAME TO assignments;
             INSERT INTO assignments(tenant, task_id, source, created_at) VALUES ('t', 'T-1', 'human', 'x');
             PRAGMA user_version = 4;",
        )
        .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let cols = columns(&path, "assignments");
        for col in ["session_id", "cook_name", "cwd"] {
            assert!(cols.contains(&col.to_string()), "{cols:?}");
        }
    }

    #[test]
    fn v6_file_gains_the_v7_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "CREATE TABLE s2 AS SELECT tenant, job, check_id, verdict, streak, warned, question_id, escalated_at,
                 cook_id, paged_at, acked_at, since FROM check_state;
             DROP TABLE check_state; ALTER TABLE s2 RENAME TO check_state;
             INSERT INTO check_state(tenant, job, check_id, verdict, streak, warned) VALUES ('t', 'j', 'c', 'FAIL', 1, 0);
             PRAGMA user_version = 6;",
        )
        .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let cols = columns(&path, "check_state");
        for col in ["note", "noted_at", "report_qid", "handed_at"] {
            assert!(cols.contains(&col.to_string()), "{cols:?}");
        }
    }

    #[test]
    fn v12_file_migrates_to_v13_with_an_empty_worktrees_table() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "DROP TABLE IF EXISTS worktrees; PRAGMA user_version = 12;
             INSERT INTO tasks(tenant, task_id, status, started_at, ended_at)
             VALUES ('t', 'fix-x', 'done', '2026-12-01T00:00:00Z', '2026-12-01T01:00:00Z');",
        )
        .unwrap();
        drop(c);
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(tables(&path).contains(&"worktrees".to_string()));
        assert!(l.live_worktrees(None).unwrap().is_empty());
        let c = Connection::open(&path).unwrap();
        let pending: i64 = c
            .query_row(
                "SELECT count(*) FROM tasks WHERE fix_checked_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            pending, 1,
            "a fix check pending at the upgrade stays pending"
        );
    }

    #[test]
    fn v13_file_gains_keys_and_keeps_pending_verify() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "ALTER TABLE check_state DROP COLUMN keys; ALTER TABLE check_results DROP COLUMN new_keys;
             INSERT INTO check_state(tenant, job, check_id, verdict, streak, warned, acked_at)
             VALUES ('t', 'server', 'disk', 'FAIL', 3, 0, '2026-12-05T10:00:00+00:00');
             INSERT INTO tasks(tenant, task_id, status, started_at, ended_at)
             VALUES ('t', 'fix-server', 'done', '2026-12-05T09:00:00Z', '2026-12-05T09:30:00Z');
             PRAGMA user_version = 13;",
        )
        .unwrap();
        drop(c);
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(columns(&path, "check_results").contains(&"new_keys".to_string()));
        let s = l.check_state("t", "server", "disk").unwrap().unwrap();
        assert!(s.acked_at.is_some(), "the ack survives the upgrade");
        assert_eq!(s.keys, None, "no keyed result yet");
        let c = Connection::open(&path).unwrap();
        let pending: i64 = c
            .query_row(
                "SELECT count(*) FROM tasks WHERE fix_checked_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            pending, 1,
            "a fix check pending at the upgrade stays pending"
        );
    }

    #[test]
    fn migrates_v14_to_v15() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "DROP TABLE IF EXISTS steps; DROP INDEX tasks_ref;
             ALTER TABLE tasks DROP COLUMN ref; ALTER TABLE tasks DROP COLUMN short;
             ALTER TABLE tasks DROP COLUMN steps_template; ALTER TABLE tasks DROP COLUMN steps_why;
             ALTER TABLE handoffs DROP COLUMN ref; ALTER TABLE handoffs DROP COLUMN short;
             ALTER TABLE handoffs DROP COLUMN steps;
             INSERT INTO tasks(tenant, task_id, status, started_at) VALUES ('t', 'T-1', 'in progress', '2026-12-10T09:00:00Z');
             PRAGMA user_version = 14;",
        )
        .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let cols = columns(&path, "tasks");
        for c in ["ref", "short", "steps_template", "steps_why"] {
            assert!(cols.contains(&c.to_string()), "tasks.{c}: {cols:?}");
        }
        let cols = columns(&path, "handoffs");
        for c in ["ref", "short", "steps"] {
            assert!(cols.contains(&c.to_string()), "handoffs.{c}: {cols:?}");
        }
        assert!(tables(&path).contains(&"steps".to_string()));
        let n: i64 = Connection::open(&path)
            .unwrap()
            .query_row("SELECT count(*) FROM tasks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "rows are kept");
    }

    #[test]
    fn a_v25_file_gains_orders_and_keeps_its_notices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "DROP TABLE orders; DROP TABLE order_parts; DROP TABLE order_log;
                 DROP INDEX notices_order; ALTER TABLE notices DROP COLUMN order_id;
                 INSERT INTO notices(tenant, agent_id, task_id, title, body, created_at, remind_at)
                 VALUES ('t', 1, 'T-1', 'x', 'b', 'x', 'x');
                 PRAGMA user_version = 25;",
            )
            .unwrap();
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(l.open_orders(None).unwrap().is_empty());
        let n = l.notices(None, true).unwrap();
        assert_eq!((n.len(), n[0].order_id), (1, None));
    }

    #[test]
    fn a_v27_file_gains_the_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        let l = Ledger::open(&path).unwrap();
        let old = l
            .register_agent(crate::ledger::NewAgent {
                tenant: Some("t".into()),
                role: Some(crate::ledger::Role::Cook),
                pane_id: "p1".into(),
                name: "old".into(),
                ..Default::default()
            })
            .unwrap();
        drop(l);
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "ALTER TABLE agents DROP COLUMN profile;
                 ALTER TABLE agents DROP COLUMN profile_asked;
                 DROP TABLE trials; PRAGMA user_version = 27;",
            )
            .unwrap();
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert_eq!(l.profile_of(old).unwrap(), None, "a cook from before: full");
        assert!(l.trial("lean").unwrap().is_none());
    }

    #[test]
    fn a_v26_file_gains_the_rest_times() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "ALTER TABLE agents DROP COLUMN rest_since;
                 ALTER TABLE agents DROP COLUMN rest_told_at; PRAGMA user_version = 26;",
            )
            .unwrap();
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let cols = columns(&path, "agents");
        for c in ["rest_since", "rest_told_at"] {
            assert!(cols.contains(&c.to_string()), "{c}: {cols:?}");
        }
    }

    #[test]
    fn v13_open_report_questions_get_their_own_key() {
        // Codex #8: a report opened before v14 keeps `<t>/<j>/<c>`; the next escalation of the
        // check would get it back.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        let l = Ledger::open(&path).unwrap();
        let report = l
            .open_check_question("t", 1, "t/server/disk", "sous: lock", &["Ack".into()])
            .unwrap();
        let old = l
            .open_check_question("t", 1, "t/server/cpu", "sous: old", &["Ack".into()])
            .unwrap();
        l.close_question(old, "recovered").unwrap();
        let s = crate::ledger::CheckState {
            report_qid: Some(report),
            ..crate::ledger::CheckState::new("t", "server", "disk")
        };
        l.put_check_state(&s).unwrap();
        let c2 = crate::ledger::CheckState {
            report_qid: Some(old),
            ..crate::ledger::CheckState::new("t", "server", "cpu")
        };
        l.put_check_state(&c2).unwrap();
        drop(l);
        Connection::open(&path)
            .unwrap()
            .execute_batch("ALTER TABLE check_state DROP COLUMN keys; ALTER TABLE check_results DROP COLUMN new_keys; PRAGMA user_version = 13;")
            .unwrap();
        let l = Ledger::open(&path).unwrap();
        assert_eq!(
            l.check_key(report).unwrap().as_deref(),
            Some("t/server/disk report")
        );
        assert_eq!(
            l.check_key(old).unwrap().as_deref(),
            Some("t/server/cpu"),
            "closed questions stay as they were"
        );
        let esc = l
            .open_check_question("t", 1, "t/server/disk", "disk FAIL", &["a".into()])
            .unwrap();
        assert_ne!(esc, report);
    }

    #[test]
    fn a_later_upgrade_does_not_mark_unreported_tasks_reported() {
        // Codex #9: the v9 fill ran on every upgrade and dropped a done task the sous had not
        // heard of yet when its cook already had the next one.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "INSERT INTO agents(id, tenant, role, pane_id, name, created_at) VALUES (5, 't', 'cook', 'p1', 'seo', '2026-12-05T08:00:00+00:00');
             INSERT INTO tasks(tenant, task_id, status, started_at, ended_at, agent_id) VALUES ('t', 'T-1', 'done', 'a', 'b', 5);
             INSERT INTO tasks(tenant, task_id, status, started_at, agent_id) VALUES ('t', 'T-2', 'in progress', 'c', 5);
             ALTER TABLE check_state DROP COLUMN keys; ALTER TABLE check_results DROP COLUMN new_keys;
             PRAGMA user_version = 13;",
        )
        .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        let n: i64 = Connection::open(&path)
            .unwrap()
            .query_row(
                "SELECT count(*) FROM tasks WHERE task_id = 'T-1' AND reported_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn v7_file_gains_holds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch("DROP TABLE holds; PRAGMA user_version = 7;")
            .unwrap();
        drop(c);
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(tables(&path).contains(&"holds".to_string()));
        l.set_hold(&crate::ledger::Hold::All, true).unwrap();
        assert!(l.holds().unwrap().all().is_some());
    }

    #[test]
    fn v18_file_gains_split_steps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "ALTER TABLE steps DROP COLUMN split; ALTER TABLE steps DROP COLUMN grp;
             INSERT INTO steps(task_row, idx, title, required) VALUES (1, 1, 'fix', 0);
             PRAGMA user_version = 18;",
        )
        .unwrap();
        drop(c);
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let s = &l.steps(1).unwrap().items[0];
        assert_eq!(
            (s.title.as_str(), s.split, s.group.as_deref()),
            ("fix", false, None),
            "old steps are plain"
        );
    }

    #[test]
    fn v16_file_gains_model_and_effort() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "ALTER TABLE agents DROP COLUMN model; ALTER TABLE agents DROP COLUMN effort; PRAGMA user_version = 16;",
        )
        .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let cols = columns(&path, "agents");
        assert!(
            cols.contains(&"model".to_string()) && cols.contains(&"effort".to_string()),
            "{cols:?}"
        );
    }

    #[test]
    fn v10_file_gains_the_triage_column() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch("ALTER TABLE check_state DROP COLUMN triage; PRAGMA user_version = 10;")
            .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(columns(&path, "check_state").contains(&"triage".to_string()));
    }

    #[test]
    fn v11_file_marks_ended_fix_tasks_checked() {
        // Fix tasks that ended before the upgrade never request a verification run.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "ALTER TABLE tasks DROP COLUMN fix_checked_at;
             INSERT INTO tasks(tenant, task_id, status, started_at, ended_at) VALUES ('t', 'fix-server', 'done', 'a', 'b');
             INSERT INTO tasks(tenant, task_id, status, started_at) VALUES ('t', 'fix-web', 'in progress', 'a');
             ALTER TABLE check_state DROP COLUMN told_at;
             INSERT INTO check_state(tenant, job, check_id, verdict, streak, warned, handed_at) VALUES ('t', 'server', 'disk', 'FAIL', 2, 0, '2026-12-01T10:00:00+00:00');
             PRAGMA user_version = 11;",
        )
        .unwrap();
        drop(c);
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(l.fix_tasks_ended().unwrap().is_empty());
        assert!(
            l.check_state("t", "server", "disk")
                .unwrap()
                .unwrap()
                .told_at
                .is_some(),
            "an earlier hand-off counts as told"
        );
    }

    #[test]
    fn v9_file_gains_the_verify_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "ALTER TABLE jobs DROP COLUMN verify_requested; ALTER TABLE check_runs DROP COLUMN verify;
             PRAGMA user_version = 9;",
        )
        .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(columns(&path, "jobs").contains(&"verify_requested".to_string()));
        assert!(columns(&path, "check_runs").contains(&"verify".to_string()));
    }

    #[test]
    fn v8_file_reports_only_the_last_task_of_live_cooks() {
        // After the upgrade the sous hears of the cooks that hang done now, not of history.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        let l = Ledger::open(&path).unwrap();
        let cook = |pane: &str| {
            l.register_agent(crate::ledger::NewAgent {
                tenant: Some("t".into()),
                role: Some(crate::ledger::Role::Cook),
                pane_id: pane.into(),
                name: pane.into(),
                ..Default::default()
            })
            .unwrap()
        };
        let (live, gone) = (cook("p1"), cook("p2"));
        for (agent, task) in [(live, "T-1"), (live, "T-2"), (gone, "T-3")] {
            l.create_task("t", task, "x", agent).unwrap();
            l.finish_task(agent, "done", None, None, "—").unwrap();
        }
        l.close_agent(gone, "pane_gone").unwrap();
        drop(l);
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "DROP INDEX tasks_reported; ALTER TABLE tasks DROP COLUMN reported_at;
             PRAGMA user_version = 8;",
        )
        .unwrap();
        drop(c);
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let left: Vec<String> = l
            .finished_unreported()
            .unwrap()
            .into_iter()
            .map(|f| f.task_id)
            .collect();
        assert_eq!(left, ["T-2"]);
    }

    #[test]
    fn migrates_v5_to_v6_adding_handoffs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch("DROP TABLE IF EXISTS handoffs; PRAGMA user_version = 5;")
            .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let cols = columns(&path, "handoffs");
        for col in [
            "agent_id",
            "task_id",
            "title",
            "brief",
            "sender",
            "delivered_at",
            "dropped_at",
        ] {
            assert!(cols.contains(&col.to_string()), "{cols:?}");
        }
    }

    #[test]
    fn empty_db_gets_v2() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(columns(&path, "plan_items").contains(&"task_id".to_string()));
        assert!(columns(&path, "agents").contains(&"ctx_peak_k".to_string()));
    }

    #[test]
    fn v1_file_migrates_with_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = v1_file(dir.path());
        let l = Ledger::open(&path).unwrap();
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert_eq!(l.live_agents().unwrap().len(), 2);
        assert_eq!(l.task_of(2).unwrap().unwrap().status, "in progress");
        let q = l.question(1).unwrap().unwrap();
        assert_eq!(q.options, vec!["red".to_string(), "blue".to_string()]);
        let c = Connection::open(&path).unwrap();
        let notified: Option<String> = c
            .query_row("SELECT notified_at FROM questions WHERE id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(notified.as_deref(), Some("2026-11-20T10:06:00+00:00"));
        let plan_rows: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM assignments WHERE source = 'plan'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(plan_rows, 0, "unbacked plan assignments are dropped");
        assert!(l.has_assignment("t", "T-1", "human").is_ok());
    }

    #[test]
    fn migration_is_idempotent_after_downgrade_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = v1_file(dir.path());
        drop(Ledger::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 1)
            .unwrap();
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        let cols = columns(&path, "agents");
        assert_eq!(cols.iter().filter(|c| *c == "tokens").count(), 1);
    }

    #[test]
    fn backfill_runs_once_even_after_a_v1_restamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = v1_file(dir.path());
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute(
            "INSERT INTO questions(tenant, agent_id, kind, text, asked_at) VALUES ('t', 2, 'plan', 'p', '2026-11-21T12:00:00+00:00')",
            [],
        )
        .unwrap();
        let qid = c.last_insert_rowid();
        c.pragma_update(None, "user_version", 1).unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        let n: Option<String> = Connection::open(&path)
            .unwrap()
            .query_row(
                "SELECT notified_at FROM questions WHERE id = ?1",
                [qid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            n, None,
            "a v2 question filed after the migration still gets its notification"
        );
    }

    #[test]
    fn concurrent_first_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = v1_file(dir.path());
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let p = path.clone();
                std::thread::spawn(move || Ledger::open(&p).map(|_| ()))
            })
            .collect();
        for h in handles {
            h.join().unwrap().unwrap();
        }
        assert_eq!(version(&path), super::SCHEMA_VERSION);
    }

    /// A v19 file with live rows: a Claude agent with a session, an open dialog, assignments
    /// with and without a session, outbox rows delivered, dropped and pending.
    fn v19_file(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "DROP INDEX IF EXISTS outbox_question;
             ALTER TABLE agents DROP COLUMN kind; ALTER TABLE agents DROP COLUMN ctx_window;
             ALTER TABLE assignments DROP COLUMN session_kind; ALTER TABLE questions DROP COLUMN multi;
             ALTER TABLE outbox DROP COLUMN question_id; ALTER TABLE outbox DROP COLUMN session_id;
             ALTER TABLE outbox DROP COLUMN task_id; ALTER TABLE outbox DROP COLUMN state;
             ALTER TABLE questions DROP COLUMN ask_session; ALTER TABLE questions DROP COLUMN ask_task;
             INSERT INTO agents(tenant, role, pane_id, session_id, name, created_at) VALUES ('t', 'cook', 'p1', 's-1', 'seo', 'a');
             INSERT INTO questions(tenant, agent_id, kind, text, asked_at) VALUES ('t', 1, 'dialog', 'q?', 'a');
             INSERT INTO assignments(tenant, task_id, source, created_at, session_id) VALUES ('t', 'T-1', 'human', 'a', 's-2');
             INSERT INTO assignments(tenant, task_id, source, created_at) VALUES ('t', 'T-2', 'human', 'a');
             INSERT INTO outbox(agent_id, sender, text, created_at, delivered_at) VALUES (1, 'you', 'one', 'a', 'b');
             INSERT INTO outbox(agent_id, sender, text, created_at, dropped_at) VALUES (1, 'you', 'two', 'a', 'b');
             INSERT INTO outbox(agent_id, sender, text, created_at) VALUES (1, 'you', 'three', 'a');
             PRAGMA user_version = 19;",
        )
        .unwrap();
        path
    }

    fn strings(path: &std::path::Path, sql: &str) -> Vec<Option<String>> {
        let c = Connection::open(path).unwrap();
        let mut st = c.prepare(sql).unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn migrates_a_populated_v19() {
        let dir = tempfile::tempdir().unwrap();
        let path = v19_file(dir.path());
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert_eq!(
            strings(&path, "SELECT kind FROM agents"),
            [Some("claude".into())]
        );
        assert_eq!(strings(&path, "SELECT ctx_window FROM agents"), [None]);
        assert_eq!(
            strings(&path, "SELECT session_id FROM agents"),
            [Some("s-1".into())]
        );
        assert_eq!(
            strings(&path, "SELECT CAST(multi AS TEXT) FROM questions"),
            [Some("0".into())]
        );
        assert_eq!(
            strings(&path, "SELECT status FROM questions"),
            [Some("open".into())]
        );
        assert_eq!(
            strings(&path, "SELECT session_kind FROM assignments ORDER BY id"),
            [Some("claude".into()), None]
        );
        assert_eq!(
            strings(&path, "SELECT state FROM outbox ORDER BY id"),
            [
                Some("delivered".into()),
                Some("dropped".into()),
                Some("queued".into())
            ]
        );
        assert_eq!(
            strings(&path, "SELECT text FROM outbox ORDER BY id"),
            [Some("one".into()), Some("two".into()), Some("three".into())]
        );
        assert_eq!(
            strings(
                &path,
                "SELECT question_id FROM outbox WHERE question_id IS NOT NULL"
            ),
            Vec::<Option<String>>::new()
        );
    }

    #[test]
    fn v20_runs_twice() {
        let dir = tempfile::tempdir().unwrap();
        let path = v19_file(dir.path());
        drop(Ledger::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 19)
            .unwrap();
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert_eq!(
            strings(&path, "SELECT state FROM outbox ORDER BY id"),
            [
                Some("delivered".into()),
                Some("dropped".into()),
                Some("queued".into())
            ]
        );
    }

    #[test]
    fn a_v20_file_of_phase_one_is_mended() {
        // Phase 1 code set only `delivered_at` / `dropped_at` on a v20 file: its rows were left
        // `queued` and would be sent again. v21 fills the states again and adds the asks'
        // recipient columns.
        let dir = tempfile::tempdir().unwrap();
        let path = v19_file(dir.path());
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "ALTER TABLE questions DROP COLUMN ask_session; ALTER TABLE questions DROP COLUMN ask_task;
             INSERT INTO outbox(agent_id, sender, text, created_at, delivered_at) VALUES (1, 'you', 'four', 'a', 'b');
             PRAGMA user_version = 20;",
        )
        .unwrap();
        drop(c);
        drop(Ledger::open(&path).unwrap());
        assert_eq!(version(&path), super::SCHEMA_VERSION);
        assert!(tables(&path).contains(&"notices".to_string()), "v22");
        assert_eq!(
            strings(&path, "SELECT state FROM outbox WHERE text = 'four'"),
            [Some("delivered".into())]
        );
        let cols = columns(&path, "questions");
        assert!(
            cols.contains(&"ask_session".to_string()) && cols.contains(&"ask_task".to_string()),
            "{cols:?}"
        );
    }

    #[test]
    fn outbox_question_is_unique() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        let ins = |q: Option<i64>| {
            c.execute(
                "INSERT INTO outbox(agent_id, sender, text, created_at, question_id) VALUES (1, 'you', 'x', 'a', ?1)",
                [q],
            )
        };
        ins(Some(7)).unwrap();
        assert!(
            ins(Some(7)).is_err(),
            "a second answer to the same question"
        );
        ins(None).unwrap();
        ins(None).unwrap();
    }

    #[test]
    fn newer_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        drop(Ledger::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", super::SCHEMA_VERSION + 1)
            .unwrap();
        let err = format!("{:#}", Ledger::open(&path).err().expect("must refuse"));
        assert!(err.contains("newer than this kitchen"), "{err}");
    }

    /// A v2 file as v2 kitchen left it: the v1 fixture upgraded by v1 → v2 only, plus a
    /// staffing plan.
    fn v2_file(dir: &std::path::Path) -> std::path::PathBuf {
        let path = v1_file(dir);
        let c = Connection::open(&path).unwrap();
        super::v1_to_v2(&c).unwrap();
        c.pragma_update(None, "user_version", 2).unwrap();
        c.execute(
            "INSERT INTO questions(tenant, agent_id, kind, text, asked_at) VALUES ('t', 1, 'plan', 'p', '2026-11-22T12:00:00+00:00')",
            [],
        )
        .unwrap();
        path
    }

    fn tables(path: &std::path::Path) -> Vec<String> {
        let c = Connection::open(path).unwrap();
        let mut st = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// The v3 tables are there (and the file went on to the current version).
    fn assert_v3(path: &std::path::Path) {
        assert_eq!(version(path), super::SCHEMA_VERSION);
        let t = tables(path);
        for name in [
            "job_files",
            "jobs",
            "check_runs",
            "check_results",
            "check_state",
            "subtask_lists",
            "subtasks",
        ] {
            assert!(t.contains(&name.to_string()), "{name} missing: {t:?}");
        }
        assert!(columns(path, "agents").contains(&"job".to_string()));
        assert!(columns(path, "questions").contains(&"check_key".to_string()));
    }

    #[test]
    fn empty_db_gets_v3() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger.sqlite");
        Ledger::open(&path).unwrap();
        assert_v3(&path);
    }

    #[test]
    fn v2_file_with_data_migrates_to_v3() {
        let dir = tempfile::tempdir().unwrap();
        let path = v2_file(dir.path());
        let l = Ledger::open(&path).unwrap();
        assert_v3(&path);
        assert_eq!(l.live_agents().unwrap().len(), 2);
        assert_eq!(
            l.question(1).unwrap().unwrap().options,
            vec!["red".to_string(), "blue".to_string()]
        );
        assert_eq!(
            l.open_questions().unwrap().len(),
            2,
            "the dialog and the plan survive"
        );
    }

    #[test]
    fn v1_file_migrates_through_to_v3() {
        let dir = tempfile::tempdir().unwrap();
        let path = v1_file(dir.path());
        Ledger::open(&path).unwrap();
        assert_v3(&path);
    }

    #[test]
    fn v3_rerun_is_harmless() {
        let dir = tempfile::tempdir().unwrap();
        let path = v2_file(dir.path());
        {
            let l = Ledger::open(&path).unwrap();
            l.sync_jobs("t", &[("a", "check", "every 1m")]).unwrap();
        }
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 2)
            .unwrap();
        let l = Ledger::open(&path).unwrap();
        assert_v3(&path);
        assert_eq!(l.jobs(None).unwrap().len(), 1);
        assert_eq!(
            columns(&path, "agents")
                .iter()
                .filter(|c| *c == "job")
                .count(),
            1
        );
    }

    #[test]
    fn immediate_rolls_back_on_error() {
        let l = Ledger::open_memory().unwrap();
        let r: anyhow::Result<()> = l.immediate(|l| {
            l.log_event("x", &serde_json::json!({}))?;
            anyhow::bail!("boom")
        });
        assert!(r.is_err());
        let n: i64 = l
            .conn
            .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
