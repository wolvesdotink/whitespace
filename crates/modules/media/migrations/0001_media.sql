-- The records of the media module: the upload grants the hub signed, the
-- objects it fetched and verified, the media manifests it accepted, and
-- the leases that keep their objects at the hosted provider. Times are
-- whole seconds since the Unix epoch, read from the hub clock of the
-- identity module, the clock that also dates revocations.

-- Every upload grant the hub signed (section 10.2 of
-- docs/protocol/storage.md), kept while it may still be used. The grant
-- id comes from a secure random source, so the primary key only guards
-- against a broken one. The renewal loop removes a row once the grant has
-- expired by the hub clock, with the clock skew, so the table holds at
-- most the grants still in their validity window, and an account may have
-- only a bounded number of those at once.
CREATE TABLE grants (
    grant_id bytea PRIMARY KEY CHECK (octet_length(grant_id) = 16),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    device_key_id bytea NOT NULL CHECK (octet_length(device_key_id) = 32),
    provider_id bytea NOT NULL CHECK (octet_length(provider_id) = 32),
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    size bigint NOT NULL CHECK (size > 0),
    media_type integer NOT NULL CHECK (media_type > 0 AND media_type <= 65535),
    issued_at bigint NOT NULL CHECK (issued_at >= 0),
    expires_at bigint NOT NULL CHECK (expires_at > issued_at)
);
CREATE INDEX grants_by_account ON grants (account, expires_at);
CREATE INDEX grants_by_expiry ON grants (expires_at);

-- Objects the hub fetched from the hosted provider and verified against
-- their content id and size: steps 1 and 2 of the publish gate of section
-- 8. A content id names exact bytes, so the result holds for every entry
-- with that content id and size, at any later time. Step 4, the lease and
-- its acknowledgement, runs for every manifest anew.
CREATE TABLE checked_objects (
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    size bigint NOT NULL CHECK (size > 0),
    checked_at bigint NOT NULL CHECK (checked_at >= 0),
    PRIMARY KEY (content_id, size)
);

-- One row for every manifest id the hub accepted. A deleted manifest
-- keeps its row without its envelope, so its id is never accepted again,
-- and its receipt time stays, because a retry is verified with it before
-- it is refused.
--
-- A writer of a row first takes the transaction-scoped advisory lock of
-- its manifest id, exclusively, so one manifest id has one writer at a
-- time. src/store.rs explains the locks.
CREATE TABLE manifests (
    manifest_id bytea PRIMARY KEY CHECK (octet_length(manifest_id) = 33),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    signer_key_id bytea NOT NULL CHECK (octet_length(signer_key_id) = 32),
    -- When the hub received the manifest: the hub clock read after every
    -- acknowledgement arrived, under the shared lock of the signing key.
    received_at bigint NOT NULL CHECK (received_at >= 0),
    -- The story's expiry time by the creator's clock, or NULL for a
    -- manifest that does not expire.
    expires_at bigint CHECK (expires_at > 0),
    -- The envelope exactly as the hub accepted it, or NULL once deleted.
    envelope bytea,
    deleted_at bigint CHECK (deleted_at >= received_at),
    CHECK ((envelope IS NULL) = (deleted_at IS NOT NULL))
);
CREATE INDEX manifests_by_account ON manifests (account);

-- The objects of each manifest, in the manifest's order.
CREATE TABLE manifest_objects (
    manifest_id bytea NOT NULL REFERENCES manifests (manifest_id),
    position integer NOT NULL CHECK (position >= 0 AND position < 64),
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    size bigint NOT NULL CHECK (size > 0),
    media_type integer NOT NULL CHECK (media_type > 0 AND media_type <= 65535),
    role smallint NOT NULL CHECK (role > 0 AND role <= 255),
    -- When a renewal's acknowledgement first reported the object absent,
    -- by the hub clock, or NULL while the provider reports it present.
    -- The hub names no location for a lost object.
    lost_at bigint CHECK (lost_at >= 0),
    PRIMARY KEY (manifest_id, position)
);
CREATE INDEX manifest_objects_by_content ON manifest_objects (content_id);

-- The latest acknowledged lease of each manifest at the hosted provider.
-- retain_until is the retention the provider last acknowledged, so a read
-- names no location once it has passed without a newer acknowledgement.
-- A manifest
-- has at most 64 objects, so one lease lists them all (a lease may list
-- 2048). renew is true while the hub renews the lease: for a manifest
-- without an expiry time that is not deleted and whose signing key was
-- not revoked at or before its receipt time. A story's lease ends at the
-- story's expiry time and is never renewed (section 17).
CREATE TABLE leases (
    manifest_id bytea PRIMARY KEY REFERENCES manifests (manifest_id),
    provider_id bytea NOT NULL CHECK (octet_length(provider_id) = 32),
    issued_at bigint NOT NULL CHECK (issued_at >= 0),
    retain_until bigint NOT NULL CHECK (retain_until > issued_at),
    renew boolean NOT NULL,
    envelope bytea NOT NULL,
    -- When the renewal loop next tries to renew the lease, by the hub
    -- clock. After a renewal with every object present it lies the
    -- scheduling margin before half the term remains; after a failed or
    -- incomplete attempt it lies a backoff after that attempt, apart from
    -- retain_until, so failing leases never hold back the others.
    next_attempt_at bigint NOT NULL CHECK (next_attempt_at >= 0),
    -- Failed or incomplete attempts since the last complete renewal.
    failures integer NOT NULL DEFAULT 0 CHECK (failures >= 0),
    -- Counts the renewal attempts that recorded an outcome. A failure
    -- noted after its attempt ended applies only if no other attempt
    -- recorded an outcome since.
    attempt bigint NOT NULL DEFAULT 0 CHECK (attempt >= 0)
);
CREATE INDEX leases_due ON leases (next_attempt_at, manifest_id) WHERE renew;
