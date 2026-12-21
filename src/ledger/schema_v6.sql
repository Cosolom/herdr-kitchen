-- v6: tasks the sous handed to a live cook (`kitchen spawn --to`), delivered after the
-- cook's current task. Idempotent: it may run again over a v6 file.
CREATE TABLE IF NOT EXISTS handoffs (
    id           INTEGER PRIMARY KEY,
    tenant       TEXT NOT NULL,
    agent_id     INTEGER NOT NULL,
    task_id      TEXT NOT NULL,
    title        TEXT NOT NULL,
    brief        TEXT NOT NULL,
    sender       TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    delivered_at TEXT,
    dropped_at   TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS handoffs_one_queued ON handoffs(agent_id)
    WHERE delivered_at IS NULL AND dropped_at IS NULL;
