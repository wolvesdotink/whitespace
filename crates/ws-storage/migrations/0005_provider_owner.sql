-- Which provider and which backend directory this state belongs to, and
-- the fencing epoch of the process that claimed it last. One row, written
-- by the first claim. See PgStateStore::claim.

CREATE TABLE provider_owner (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    provider_id bytea NOT NULL CHECK (length(provider_id) = 32),
    -- The instance id of the backend directory, stored in that directory.
    backend_id bytea NOT NULL CHECK (length(backend_id) = 16),
    -- Raised by every claim. A transaction of a claimed store checks it
    -- under a share lock of this row, so a process whose claim was taken
    -- over changes nothing more.
    epoch bigint NOT NULL CHECK (epoch > 0)
);
