-- v28: trials of a cook profile against `full` (spec 2027-01-01-kitchen-cook-profiles).
-- Idempotent.
CREATE TABLE IF NOT EXISTS trials (
    profile     TEXT PRIMARY KEY,
    started_at  TEXT NOT NULL,              -- the first hire that asked for it
    due_at      TEXT NOT NULL,              -- when the report is due
    periods     INTEGER NOT NULL DEFAULT 1, -- how many it has run, this one included
    reported_at TEXT
);
