-- The signed answers the hub serves (section 13 of
-- docs/protocol/directory.md), kept so that the hub serves the same answer
-- to everyone until it signs a new one. Times are whole seconds since the
-- Unix epoch, read from the hub clock of the identity module, the clock
-- that also dates certificates, revocations and root keys.
--
-- A row is a cache: the hub serves it only after it compared it with the
-- identity module's records in the serving transaction (src/store.rs). A
-- row that disagrees with them, that another directory key signed, or that
-- is too old is signed again. Deleting every row of these three tables
-- is always safe.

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

-- The hub key configuration that may serve and sign: the BLAKE3
-- fingerprint of the hub root key, the working keys and their roles, the
-- directory key, the provider settings and the certificate set. Startup
-- holds this row exclusively. A successful activation records the
-- process's fingerprint here. Each fenced operation checks its
-- fingerprint while holding this row shared and returns 503
-- `hub_key_unusable` on mismatch. A response based on a transaction that
-- completed before cutover can arrive after cutover. A working-key
-- refusal that commits new certificates sets the fingerprint to the
-- unusable value if the configuration was previously activated. Before
-- the first successful activation, the row keeps its never-activated
-- value. This table holds one row.
CREATE TABLE configuration (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    fingerprint bytea NOT NULL CHECK (octet_length(fingerprint) = 32),
    activated_at bigint NOT NULL CHECK (activated_at >= 0)
);

-- The last working key of each role that a start activated, by role code
-- of section 6.2 of docs/protocol/directory.md. Only startup writes
-- hub_key_certificates, working_keys and superseded_keys. Omitting a role
-- deactivates it and preserves the identity of its last working key.
-- Activating a different key for that role supersedes the previous key.
CREATE TABLE working_keys (
    role smallint PRIMARY KEY CHECK (role >= 0 AND role <= 255),
    key_id bytea NOT NULL CHECK (octet_length(key_id) = 32)
);

-- The working keys that an activation replaced with another key of the
-- same role. A start that configures one of them for that role refuses,
-- so a restarted older deployment never signs with a key its successor
-- replaced. Never delete these rows.
CREATE TABLE superseded_keys (
    role smallint NOT NULL CHECK (role >= 0 AND role <= 255),
    key_id bytea NOT NULL CHECK (octet_length(key_id) = 32),
    superseded_at bigint NOT NULL CHECK (superseded_at >= 0),
    PRIMARY KEY (role, key_id)
);

-- Every hub key certificate that verified under the hub root key at a
-- start, as the root signed it, with the key id it names, in the order the
-- hub first stored it. Startup verifies the entire combined certificate
-- set before storing any new certificate. A working-key refusal that
-- commits new certificates also marks a previously activated
-- configuration unusable in the same transaction. Startup loads the
-- certificates already committed to the database when it reads them, then
-- adds the configured files. Omitting a file from a sequential restart
-- preserves its stored certificate. Unlike the answers, these rows are
-- not a cache: never delete them.
CREATE TABLE hub_key_certificates (
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    certificate_hash bytea PRIMARY KEY CHECK (octet_length(certificate_hash) = 32),
    key_id bytea NOT NULL CHECK (octet_length(key_id) = 32),
    certificate bytea NOT NULL,
    stored_at bigint NOT NULL CHECK (stored_at >= 0)
);

CREATE INDEX hub_key_certificates_by_key_id ON hub_key_certificates (key_id);
