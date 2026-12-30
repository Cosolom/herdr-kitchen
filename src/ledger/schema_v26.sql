-- v26: orders: what the human asked a sous for in chat, from the sous writing it down to the
-- human closing it (`kitchen order`). Idempotent.
CREATE TABLE IF NOT EXISTS orders (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant      TEXT NOT NULL,
    title       TEXT NOT NULL,
    said        TEXT NOT NULL,                -- the human's words as written
    state       TEXT NOT NULL DEFAULT 'new',  -- new | working | waiting | asks | ready
    waits_on    TEXT,                         -- whom it waits on, or what it asks
    now_text    TEXT,
    answer      TEXT,                         -- markdown, with `ready`
    task_id     TEXT,
    converting  INTEGER NOT NULL DEFAULT 0,   -- the human wants it as a task; the sous looks for one
    created_at  TEXT NOT NULL,
    changed_at  TEXT NOT NULL,
    reminded_at TEXT,                         -- in this silent stretch
    closed_at   TEXT
);
CREATE INDEX IF NOT EXISTS orders_open ON orders(tenant) WHERE closed_at IS NULL;
CREATE INDEX IF NOT EXISTS orders_closed ON orders(closed_at);
CREATE TABLE IF NOT EXISTS order_parts (
    order_id INTEGER NOT NULL,
    n        INTEGER NOT NULL,
    title    TEXT NOT NULL,
    task_id  TEXT,
    done_at  TEXT,                            -- by hand; a part with a task follows its acceptance
    PRIMARY KEY (order_id, n)
);
CREATE TABLE IF NOT EXISTS order_log (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    order_id INTEGER NOT NULL,
    at       TEXT NOT NULL,
    text     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS order_log_order ON order_log(order_id);
-- A part's task may be named by its tracker number (`spawn --ref`).
CREATE INDEX IF NOT EXISTS tasks_ref ON tasks(tenant, ref);
CREATE INDEX IF NOT EXISTS notices_order ON notices(order_id) WHERE state = 'unread';
