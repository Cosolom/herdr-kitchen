-- Kitchen ledger, schema version 1. Timestamps are UTC RFC 3339 text.

CREATE TABLE IF NOT EXISTS tenants (
    id       TEXT PRIMARY KEY,
    priority INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS agents (
    id           INTEGER PRIMARY KEY,
    tenant       TEXT,
    role         TEXT NOT NULL,            -- chef | sous | cook | commis
    parent_id    INTEGER,
    pane_id      TEXT NOT NULL,
    session_id   TEXT,
    name         TEXT NOT NULL,
    task_id      TEXT,
    title        TEXT,
    state        TEXT NOT NULL DEFAULT 'unknown',
    cost_usd     REAL NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL,
    closed_at    TEXT,
    close_reason TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS agents_live_pane ON agents(pane_id) WHERE closed_at IS NULL;

CREATE TABLE IF NOT EXISTS tasks (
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

CREATE TABLE IF NOT EXISTS questions (
    id            INTEGER PRIMARY KEY,
    tenant        TEXT NOT NULL,
    agent_id      INTEGER NOT NULL,
    owner         TEXT NOT NULL DEFAULT 'human',   -- human | sous
    kind          TEXT NOT NULL,                   -- dialog | raw
    text          TEXT NOT NULL,
    options_json  TEXT NOT NULL DEFAULT '[]',
    type_option   INTEGER,
    raw           TEXT,
    status        TEXT NOT NULL DEFAULT 'open',    -- open | delivery_failed | answered | closed
    answer        TEXT,
    asked_at      TEXT NOT NULL,
    answered_at   TEXT,
    closed_reason TEXT,
    snooze_until  TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS questions_one_open
    ON questions(agent_id) WHERE status IN ('open', 'delivery_failed');

CREATE TABLE IF NOT EXISTS assignments (
    id          INTEGER PRIMARY KEY,
    tenant      TEXT NOT NULL,
    task_id     TEXT NOT NULL,
    source      TEXT NOT NULL,             -- human | plan
    created_at  TEXT NOT NULL,
    consumed_by INTEGER
);

CREATE TABLE IF NOT EXISTS retros (
    agent_id   INTEGER PRIMARY KEY,
    path       TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS events (
    id     INTEGER PRIMARY KEY,
    at     TEXT NOT NULL,
    kind   TEXT NOT NULL,
    detail TEXT NOT NULL
);

-- Sample rows, one per table (as phase 1 wrote them).
INSERT INTO tenants(id, priority) VALUES ('t', 1);
INSERT INTO agents(id, tenant, role, pane_id, name, state, cost_usd, created_at)
    VALUES (1, 't', 'sous', 'ps', 'sous-t', 'idle', 0.5, '2026-11-20T10:00:00+00:00');
INSERT INTO agents(id, tenant, role, parent_id, pane_id, session_id, name, task_id, title, state, cost_usd, created_at)
    VALUES (2, 't', 'cook', 1, 'p1', 'sess-1', 'fixer', 'T-1', 'Fix it', 'blocked', 1.25, '2026-11-20T10:05:00+00:00');
INSERT INTO tasks(tenant, task_id, title, status, agent_id, started_at)
    VALUES ('t', 'T-1', 'Fix it', 'in progress', 2, '2026-11-20T10:05:00+00:00');
INSERT INTO questions(tenant, agent_id, kind, text, options_json, asked_at)
    VALUES ('t', 2, 'dialog', 'Pick a color', '["red","blue"]', '2026-11-20T10:06:00+00:00');
INSERT INTO assignments(tenant, task_id, source, created_at, consumed_by)
    VALUES ('t', 'T-1', 'human', '2026-11-20T10:00:00+00:00', 2);
INSERT INTO assignments(tenant, task_id, source, created_at)
    VALUES ('t', 'T-9', 'plan', '2026-11-20T10:00:00+00:00');
INSERT INTO retros(agent_id, path, created_at) VALUES (2, 'r.md', '2026-11-20T11:00:00+00:00');
INSERT INTO events(at, kind, detail) VALUES ('2026-11-20T10:00:00+00:00', 'assigned', '{}');
PRAGMA user_version = 1;
