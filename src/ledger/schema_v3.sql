-- Kitchen ledger, schema version 3: scheduled jobs (inspector). Applied over v2 by
-- migrate.rs (fresh files get schema.sql first). Every statement is idempotent.
-- Timestamps are UTC RFC 3339 text. `check` is an SQL keyword: columns use `check_id`.

-- A tenant's job file and its last parse error (an error can exist before any job does).
CREATE TABLE IF NOT EXISTS job_files (
    tenant     TEXT PRIMARY KEY,
    path       TEXT NOT NULL,
    error      TEXT,
    checked_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS jobs (
    tenant        TEXT NOT NULL,
    id            TEXT NOT NULL,
    kind          TEXT NOT NULL,              -- check | checkup | routine
    schedule      TEXT NOT NULL,
    paused        INTEGER NOT NULL DEFAULT 0,
    run_requested INTEGER NOT NULL DEFAULT 0,
    next_due      TEXT,
    last_run_at   TEXT,
    last_verdict  TEXT,
    PRIMARY KEY (tenant, id)
);

CREATE TABLE IF NOT EXISTS check_runs (
    id             INTEGER PRIMARY KEY,
    tenant         TEXT NOT NULL,
    job            TEXT NOT NULL,
    purpose        TEXT NOT NULL,             -- script | investigate | agent | deliver | runbook
    phase          TEXT NOT NULL,             -- queued | script | agent | done | skipped
    started_at     TEXT NOT NULL,
    ended_at       TEXT,
    script_verdict TEXT,
    verdict        TEXT,
    reason         TEXT,
    path           TEXT,
    agent_id       INTEGER,
    check_id       TEXT                       -- investigate runs: the check
);
CREATE INDEX IF NOT EXISTS check_runs_job ON check_runs(tenant, job, id);
CREATE INDEX IF NOT EXISTS check_runs_phase ON check_runs(phase);

CREATE TABLE IF NOT EXISTS check_results (
    id       INTEGER PRIMARY KEY,
    run_id   INTEGER NOT NULL,
    tenant   TEXT NOT NULL,
    job      TEXT NOT NULL,
    check_id TEXT NOT NULL,
    verdict  TEXT NOT NULL,
    message  TEXT NOT NULL,
    accepted INTEGER NOT NULL,
    streak   INTEGER NOT NULL,
    reaction TEXT
);
CREATE INDEX IF NOT EXISTS check_results_run ON check_results(run_id);

CREATE TABLE IF NOT EXISTS check_state (
    tenant       TEXT NOT NULL,
    job          TEXT NOT NULL,
    check_id     TEXT NOT NULL,
    verdict      TEXT NOT NULL,
    streak       INTEGER NOT NULL,
    warned       INTEGER NOT NULL,
    question_id  INTEGER,
    escalated_at TEXT,
    cook_id      INTEGER,
    paged_at     TEXT,
    acked_at     TEXT,
    since        TEXT,
    PRIMARY KEY (tenant, job, check_id)
);

-- One open escalation per tenant/job/check; dialogs keep `questions_one_open`.
CREATE UNIQUE INDEX IF NOT EXISTS checks_one_open ON questions(check_key)
    WHERE kind = 'check' AND status IN ('open', 'delivery_failed');
