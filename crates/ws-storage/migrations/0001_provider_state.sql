-- The state of a storage provider, docs/protocol/storage.md sections 10.3,
-- 10.4 and 16. This runs with search_path set to the storage schema.
--
-- Times are u64 seconds since the Unix epoch. Postgres has no unsigned
-- 64-bit type, so each time is stored as bigint (secs - 2^63): the bigint
-- order is the u64 order, and the largest u64, which means never, is the
-- largest bigint. The Rust code encodes and decodes; SQL only compares.

-- The provider clock: the largest reading ever stored. One row.
CREATE TABLE provider_clock (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    value bigint NOT NULL
);
INSERT INTO provider_clock (value) VALUES (-9223372036854775808);

-- One grant record per reserved grant id. The row is the grant id lock.
CREATE TABLE grant_records (
    grant_id bytea PRIMARY KEY CHECK (length(grant_id) = 16),
    state text NOT NULL CHECK (state IN ('reserved', 'completed')),
    grant_expires_at bigint NOT NULL,
    upload_id bytea NOT NULL CHECK (length(upload_id) = 16),
    -- The staged generation of the upload that holds or held the record.
    generation bytea NOT NULL CHECK (length(generation) = 16),
    -- Noted when the record is completed.
    content_id bytea CHECK (length(content_id) = 33),
    size bigint CHECK (size > 0),
    media_type integer CHECK (media_type BETWEEN 1 AND 65535),
    -- True while the staged generation of a completed record is neither
    -- attached nor discarded, which restart recovery must handle.
    pending boolean NOT NULL DEFAULT false,
    CHECK (
        (state = 'reserved' AND content_id IS NULL AND size IS NULL
            AND media_type IS NULL AND NOT pending)
        OR (state = 'completed' AND content_id IS NOT NULL AND size IS NOT NULL
            AND media_type IS NOT NULL)
    )
);
CREATE INDEX grant_records_expiry ON grant_records (grant_expires_at);
CREATE INDEX grant_records_pending ON grant_records (grant_id) WHERE pending;
CREATE INDEX grant_records_generation ON grant_records (generation);

-- One row per content id with a retain until. The row is the content id
-- lock. A row exists exactly while the content id has a retain until.
CREATE TABLE objects (
    content_id bytea PRIMARY KEY CHECK (length(content_id) = 33),
    retain_until bigint NOT NULL,
    -- The attached generation, the only one the provider serves.
    generation bytea UNIQUE CHECK (length(generation) = 16),
    size bigint CHECK (size > 0),
    media_type integer CHECK (media_type BETWEEN 1 AND 65535),
    CHECK ((generation IS NULL) = (size IS NULL) AND (generation IS NULL) = (media_type IS NULL))
);
CREATE INDEX objects_retain_until ON objects (retain_until);

-- Detached or discarded generations whose bytes the cleanup deletes.
CREATE TABLE generations_to_delete (
    generation bytea PRIMARY KEY CHECK (length(generation) = 16)
);

-- The provider's delist list.
CREATE TABLE delisted (
    content_id bytea PRIMARY KEY CHECK (length(content_id) = 33)
);
