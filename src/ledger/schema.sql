-- Kitchen ledger, schema version 2 (for a new, empty database); migrate.rs then applies
-- schema_v3.sql and the v3 columns on top. Existing v1 files are upgraded by migrate.rs.
-- Timestamps are UTC RFC 3339 text.

CREATE TABLE tenants (
    id       TEXT PRIMARY KEY,
    priority INTEGER NOT NULL,
    autonomy TEXT                          -- from kitchen.toml; runtime override in tenant_overrides
);

CREATE TABLE agents (
    id           INTEGER PRIMARY KEY,
    tenant       TEXT,
    role         TEXT NOT NULL,            -- chef | sous | cook | commis
    parent_id    INTEGER,
    pane_id      TEXT NOT NULL,            -- commis: "commis:<cook pane>:<agent id>"
    session_id   TEXT,
    name         TEXT NOT NULL,
    task_id      TEXT,
    title        TEXT,
    state        TEXT NOT NULL DEFAULT 'unknown',  -- herdr status, or starting | stopping
    cost_usd     REAL NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL,
    closed_at    TEXT,
    close_reason TEXT,
    tokens       INTEGER,
    ctx_k        INTEGER,
    ctx_peak_k   INTEGER
);
CREATE UNIQUE INDEX agents_live_pane ON agents(pane_id) WHERE closed_at IS NULL;

CREATE TABLE tasks (
    id         INTEGER PRIMARY KEY,
    tenant     TEXT NOT NULL,
    task_id    TEXT NOT NULL,
    title      TEXT,
    status     TEXT NOT NULL,              -- in progress | done | failed | canceled
    agent_id   INTEGER,
    started_at TEXT NOT NULL,
    ended_at   TEXT,
    cost_usd   REAL,
    tokens     INTEGER,
    ctx_peak_k INTEGER,
    retro      TEXT
);

CREATE TABLE questions (
    id                    INTEGER PRIMARY KEY,
    tenant                TEXT NOT NULL,
    agent_id              INTEGER NOT NULL,
    owner                 TEXT NOT NULL DEFAULT 'human',   -- human | sous
    kind                  TEXT NOT NULL,                   -- dialog | raw | plan
    text                  TEXT NOT NULL,
    options_json          TEXT NOT NULL DEFAULT '[]',
    type_option           INTEGER,
    raw                   TEXT,
    status                TEXT NOT NULL DEFAULT 'open',    -- open | delivery_failed | answered | closed
    answer                TEXT,
    asked_at              TEXT NOT NULL,
    answered_at           TEXT,
    closed_reason         TEXT,
    snooze_until          TEXT,
    notified_at           TEXT,
    decision_delivered_at TEXT
);
-- One open dialog per agent; plans are separate (a sous may have both).
CREATE UNIQUE INDEX questions_one_open ON questions(agent_id)
    WHERE status IN ('open', 'delivery_failed') AND kind IN ('dialog', 'raw');
CREATE UNIQUE INDEX plans_one_open ON questions(tenant) WHERE kind = 'plan' AND status = 'open';

CREATE TABLE assignments (
    id           INTEGER PRIMARY KEY,
    tenant       TEXT NOT NULL,
    task_id      TEXT NOT NULL,
    source       TEXT NOT NULL,             -- human | plan
    created_at   TEXT NOT NULL,
    consumed_by  INTEGER,
    plan_item_id INTEGER
);
CREATE UNIQUE INDEX assignments_plan_item ON assignments(plan_item_id) WHERE plan_item_id IS NOT NULL;

CREATE TABLE plan_items (
    id          INTEGER PRIMARY KEY,
    question_id INTEGER NOT NULL,
    idx         INTEGER NOT NULL,
    task_id     TEXT NOT NULL,
    title       TEXT,
    name        TEXT NOT NULL,
    model       TEXT,
    note        TEXT,
    approved    INTEGER
);

CREATE TABLE spend_days (
    agent_id     INTEGER NOT NULL,
    day          TEXT NOT NULL,
    cost_start   REAL,
    tokens_start INTEGER,
    PRIMARY KEY (agent_id, day)
);

CREATE TABLE tenant_overrides (
    tenant   TEXT PRIMARY KEY,
    autonomy TEXT NOT NULL,
    set_at   TEXT NOT NULL
);

CREATE TABLE retros (
    agent_id   INTEGER PRIMARY KEY,
    path       TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE events (
    id     INTEGER PRIMARY KEY,
    at     TEXT NOT NULL,
    kind   TEXT NOT NULL,
    detail TEXT NOT NULL
);
