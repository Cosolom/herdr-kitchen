-- v8: pauses above and below a job (all checks, a tenant, one check); `tenant = '*'` is all,
-- a tenant hold has empty job and check. Idempotent: it may run again over a v8 file.
CREATE TABLE IF NOT EXISTS holds (
    tenant   TEXT NOT NULL,
    job      TEXT NOT NULL DEFAULT '',
    check_id TEXT NOT NULL DEFAULT '',
    at       TEXT NOT NULL,
    PRIMARY KEY (tenant, job, check_id)
);
