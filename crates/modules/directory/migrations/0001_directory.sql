-- The signed answers the hub serves (section 13 of
-- docs/protocol/directory.md), kept so that the hub serves the same answer
-- to everyone until it signs a new one. Times are whole seconds since the
-- Unix epoch, read from the hub clock of the identity module, the clock
-- that also dates certificates, revocations and root keys.
--
-- A row is a cache: the hub serves it only after it compared it with the
-- identity module's records in the serving transaction (src/store.rs). A
-- row that disagrees with them, that another directory key signed, or that
-- is too old is signed again. Deleting every row is always safe.

-- The latest key standing answer of each device key, with what it states:
-- the account, when the hub recorded the certificate, the BLAKE3 hash of
-- the certificate envelope, and R and the hash of the revocation envelope
-- if it carries one.
CREATE TABLE key_standings (
    key_id bytea PRIMARY KEY CHECK (octet_length(key_id) = 32),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    signer_key_id bytea NOT NULL CHECK (octet_length(signer_key_id) = 32),
    answered_at bigint NOT NULL CHECK (answered_at >= 0),
    certified_at bigint NOT NULL CHECK (certified_at >= 0 AND certified_at <= answered_at),
    certificate_hash bytea NOT NULL CHECK (octet_length(certificate_hash) = 32),
    revoked_at bigint CHECK (revoked_at >= certified_at AND revoked_at <= answered_at),
    revocation_hash bytea CHECK (octet_length(revocation_hash) = 32),
    answer bytea NOT NULL,
    CHECK ((revoked_at IS NULL) = (revocation_hash IS NULL))
);

-- The latest root key statement of each account, with the hash of the root
-- key it names and when the hub recorded that key.
CREATE TABLE root_key_statements (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    signer_key_id bytea NOT NULL CHECK (octet_length(signer_key_id) = 32),
    answered_at bigint NOT NULL CHECK (answered_at >= 0),
    recorded_at bigint NOT NULL CHECK (recorded_at >= 0 AND recorded_at <= answered_at),
    root_key_hash bytea NOT NULL CHECK (octet_length(root_key_hash) = 32),
    answer bytea NOT NULL
);

-- The latest provider entry of each provider in the hub's settings, with
-- the hash of what it states: the identity key and the addresses.
CREATE TABLE provider_entries (
    provider bytea PRIMARY KEY CHECK (octet_length(provider) = 32),
    signer_key_id bytea NOT NULL CHECK (octet_length(signer_key_id) = 32),
    answered_at bigint NOT NULL CHECK (answered_at >= 0),
    entry_hash bytea NOT NULL CHECK (octet_length(entry_hash) = 32),
    answer bytea NOT NULL
);
