-- v15: a task's steps (spec 2026-12-10-kitchen-names-and-steps §5), keyed by the task row.
-- `own`: the cook added it; `state`: open | in progress | done | skipped. Idempotent.
CREATE TABLE IF NOT EXISTS steps (
    task_row INTEGER NOT NULL,
    idx      INTEGER NOT NULL,
    title    TEXT NOT NULL,
    required INTEGER NOT NULL,
    own      INTEGER NOT NULL DEFAULT 0,
    state    TEXT NOT NULL DEFAULT 'open',
    why      TEXT,
    at       TEXT,
    PRIMARY KEY (task_row, idx)
);
