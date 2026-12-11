-- The transactional outbox. The crate docs in src/lib.rs describe the
-- delivery rules these tables implement. This runs with search_path set to
-- ws_core, so unqualified names land in that schema.

CREATE TABLE events (
    id uuid PRIMARY KEY,
    topic text NOT NULL,
    payload jsonb NOT NULL,
    occurred_at timestamptz NOT NULL
);

-- Which handlers want which topics. publish() copies the matching rows into
-- deliveries inside the publishing transaction.
CREATE TABLE subscriptions (
    topic text NOT NULL,
    handler text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (topic, handler)
);

-- One row per event and handler, so each handler's progress is independent.
-- While a dispatcher works on a row, next_attempt_at holds the end of its
-- lease. Afterwards it holds the time of the next retry.
CREATE TABLE deliveries (
    event_id uuid NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    handler text NOT NULL,
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'done', 'dead')),
    attempts integer NOT NULL DEFAULT 0,
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    last_error text,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (event_id, handler)
);

CREATE INDEX deliveries_due_idx ON deliveries (next_attempt_at) WHERE status = 'pending';
