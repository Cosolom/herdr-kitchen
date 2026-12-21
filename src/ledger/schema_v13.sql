-- v13: worktrees kitchen made (`spawn --worktree`, `kitchen wt add`) and their owner, so
-- `kitchen wt gc` removes only its own. Paths are stored normalized (forward slashes, lower
-- case). Idempotent: it may run again over a v13 file.
CREATE TABLE IF NOT EXISTS worktrees (
    id             INTEGER PRIMARY KEY,
    tenant         TEXT NOT NULL,
    task_id        TEXT NOT NULL,
    agent_id       INTEGER NOT NULL,
    repo           TEXT NOT NULL,
    path           TEXT NOT NULL,
    branch         TEXT NOT NULL,
    created_oid    TEXT NOT NULL,
    is_cwd         INTEGER NOT NULL DEFAULT 0,
    created_at     TEXT NOT NULL,
    removed_at     TEXT,
    removed_reason TEXT
);
CREATE INDEX IF NOT EXISTS worktrees_task ON worktrees(tenant, task_id);
