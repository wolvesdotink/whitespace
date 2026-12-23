-- The smaller versions of videos (docs/decisions/0008-transcoding-service.md):
-- one row for each original and recipe that a claim came to. A video without
-- a post yet has one with no try.
-- src/store/renditions.rs says more.
CREATE TABLE renditions (
    original bytea NOT NULL CHECK (octet_length(original) = 33),
    recipe   text NOT NULL CHECK (octet_length(recipe) BETWEEN 1 AND 64),
    state    text NOT NULL CHECK (state IN ('working', 'done', 'stopped')),
    -- Whose post the job is for, who also pays for what it makes. What is
    -- done names no account.
    account  bytea CHECK (octet_length(account) = 16),
    -- How many jobs began and were not taken back, and when the last did.
    tries    integer NOT NULL CHECK (tries >= 0),
    begun_at timestamptz,
    -- How often a job was taken back, because no server took it or the hub
    -- could not read or store.
    postponed integer NOT NULL DEFAULT 0,
    -- When the next job may begin. The process that has one moves this on
    -- while it works, under its claim.
    free_at  timestamptz NOT NULL,
    claim    uuid,
    -- What a derivation of the original lists, in its order.
    object_ids   bytea[],
    object_sizes bigint[],
    object_roles smallint[],
    PRIMARY KEY (original, recipe),
    CHECK ((account IS NULL) = (state = 'done')),
    CHECK (claim IS NULL OR state = 'working'),
    CHECK ((object_ids IS NOT NULL) = (state = 'done')),
    CHECK ((object_ids IS NULL) = (object_sizes IS NULL)
        AND (object_ids IS NULL) = (object_roles IS NULL)),
    CHECK (cardinality(object_ids) = cardinality(object_sizes)
        AND cardinality(object_ids) = cardinality(object_roles))
);
CREATE INDEX renditions_by_account ON renditions (account) WHERE account IS NOT NULL;
CREATE INDEX renditions_by_begin ON renditions (begun_at);

-- The videos of all manifests, among which the next one is found.
CREATE INDEX manifest_videos ON manifest_objects (content_id) WHERE role = 1 AND media_type = 16;
