-- v20: any agent. A question answered by `kitchen ask` is delivered once (one outbox row per
-- question); outbox rows carry their delivery state. Idempotent: it may run again over a v20
-- file.
CREATE UNIQUE INDEX IF NOT EXISTS outbox_question ON outbox(question_id) WHERE question_id IS NOT NULL;
UPDATE outbox SET state = 'delivered' WHERE delivered_at IS NOT NULL AND state = 'queued';
UPDATE outbox SET state = 'dropped' WHERE dropped_at IS NOT NULL AND delivered_at IS NULL AND state = 'queued';
UPDATE assignments SET session_kind = 'claude' WHERE session_id IS NOT NULL AND session_kind IS NULL;
