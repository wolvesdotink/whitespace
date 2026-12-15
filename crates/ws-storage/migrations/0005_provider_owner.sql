-- Which provider and which backend directory this state belongs to, and
-- the fencing epoch of the process that claimed it last. One row. See
-- PgStateStore::claim.
--
-- A first claim writes the row in state 'binding' before it writes the
-- instance id into the directory, and sets it to 'bound' after. So a crash
-- between the two leaves a durable intent that the next claim resumes,
-- instead of a directory whose instance id no state knows.

CREATE TABLE provider_owner (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    provider_id bytea NOT NULL CHECK (length(provider_id) = 32),
    -- The instance id of the backend directory, stored in that directory.
    backend_id bytea NOT NULL CHECK (length(backend_id) = 16),
    -- Raised by every claim. A transaction of a claimed store checks it
    -- under a share lock of this row, so a process whose claim was taken
    -- over changes nothing more.
    epoch bigint NOT NULL CHECK (epoch > 0),
    -- 'binding' while the instance id may not be in the directory yet,
    -- 'bound' once it is.
    state text NOT NULL CHECK (state IN ('binding', 'bound')),
    -- Whether the binding adopted existing state and files, which a
    -- resumed binding validates again, instead of binding empty ones.
    adopted boolean NOT NULL
);
