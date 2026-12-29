-- Whether an account has an email address and what it is for, as its root key
-- signed it: section 23.1 of docs/protocol/identity.md.
--
-- The last consent under the current root key of an account. It stays when the
-- address goes, because an older "way back" would otherwise count again. A new
-- root key replaces it or ends it.
CREATE TABLE recovery_consents (
    account bytea PRIMARY KEY REFERENCES accounts (account),
    envelope bytea NOT NULL,
    -- What the envelope says of the way back, for the worker, which verifies
    -- nothing. The same statement writes both.
    way_back boolean NOT NULL
);

-- The salt of the hash in the consent, sealed and bound as the address is:
-- whoever has it and a consent can try addresses. No hub has an address yet,
-- because no root key could sign for one.
ALTER TABLE emails ADD COLUMN salt bytea NOT NULL;
