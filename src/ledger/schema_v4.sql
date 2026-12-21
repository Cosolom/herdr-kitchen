-- v4: subtask lists of cook tasks, printed by each tenant's `subtasks_cmd`.
-- Idempotent: it may run again over a v4 file.
CREATE TABLE IF NOT EXISTS subtask_lists (
    tenant TEXT NOT NULL,
    task_id TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'script',
    ok_at TEXT,
    tried_at TEXT NOT NULL,
    error TEXT,
    PRIMARY KEY (tenant, task_id)
);
CREATE TABLE IF NOT EXISTS subtasks (
    tenant TEXT NOT NULL,
    task_id TEXT NOT NULL,
    idx INTEGER NOT NULL,
    id TEXT NOT NULL,
    parent TEXT NOT NULL,
    title TEXT NOT NULL,
    state TEXT NOT NULL,
    spent_min INTEGER,
    closed TEXT,
    url TEXT,
    PRIMARY KEY (tenant, task_id, idx)
);
