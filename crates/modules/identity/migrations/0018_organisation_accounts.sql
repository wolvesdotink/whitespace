-- Accounts of organisations, section 20 of docs/protocol/identity.md.

-- The key id of the current voice key of an organisation's account. Null for
-- the account of a person. An account never changes from one to the other.
ALTER TABLE accounts ADD COLUMN voice_key bytea CHECK (octet_length(voice_key) = 32);

-- The voice key that an owner approved and that has not enrolled yet, one for
-- each organisation. root_key is the one the account has or will have. The
-- row goes with the enrolment, with the end of the organisation or of the
-- owner's account, or some time after it expired.
CREATE TABLE voice_approvals (
    account bytea PRIMARY KEY REFERENCES account_ids (account),
    root_key bytea NOT NULL,
    key_id bytea NOT NULL CHECK (octet_length(key_id) = 32),
    owner bytea NOT NULL REFERENCES accounts (account),
    expires_at bigint NOT NULL CHECK (expires_at >= 0)
);
