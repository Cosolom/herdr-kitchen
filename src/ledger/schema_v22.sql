-- v22: notices: information an agent puts in front of the human (`kitchen notice`). Not a
-- question: nothing waits on it and nothing counts it as one. Idempotent.
CREATE TABLE IF NOT EXISTS notices (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant       TEXT NOT NULL,
    agent_id     INTEGER NOT NULL,
    task_id      TEXT NOT NULL,
    title        TEXT NOT NULL,
    body         TEXT NOT NULL,
    options_json TEXT NOT NULL DEFAULT '[]',
    links_json   TEXT NOT NULL DEFAULT '[]',
    state        TEXT NOT NULL DEFAULT 'unread',  -- unread | read | answered
    answer       TEXT,
    created_at   TEXT NOT NULL,
    remind_at    TEXT NOT NULL,                   -- unread past it: top of the pass
    settled_at   TEXT
);
CREATE INDEX IF NOT EXISTS notices_unread ON notices(tenant) WHERE state = 'unread';
