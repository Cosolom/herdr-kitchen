-- v18: messages to an agent that waits on a dialog (Herdr refuses a prompt to a blocked
-- pane). The bus sends them, oldest first, once the dialog is answered. Idempotent: it may
-- run again over a v18 file.
CREATE TABLE IF NOT EXISTS outbox (
    id           INTEGER PRIMARY KEY,
    agent_id     INTEGER NOT NULL,
    sender       TEXT NOT NULL,
    text         TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    delivered_at TEXT,
    dropped_at   TEXT
);
CREATE INDEX IF NOT EXISTS outbox_open ON outbox(agent_id) WHERE delivered_at IS NULL AND dropped_at IS NULL;
