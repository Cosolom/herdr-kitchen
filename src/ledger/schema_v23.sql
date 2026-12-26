-- v23: indexes for what the board reads every second and the bus every tick; without them each
-- read went through the whole history. Idempotent.
CREATE INDEX IF NOT EXISTS questions_status ON questions(status, owner);
CREATE INDEX IF NOT EXISTS questions_kind ON questions(kind, status);
CREATE INDEX IF NOT EXISTS questions_agent ON questions(agent_id, status);
CREATE INDEX IF NOT EXISTS tasks_agent ON tasks(agent_id);
CREATE INDEX IF NOT EXISTS tasks_reported ON tasks(reported_at, agent_id);
CREATE INDEX IF NOT EXISTS tasks_task ON tasks(tenant, task_id);
CREATE INDEX IF NOT EXISTS events_prompts ON events(json_extract(detail, '$.agent')) WHERE kind = 'prompt';
