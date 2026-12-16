-- The revocation list of grants whose account the hub ended, see
-- end_account in src/state/postgres.rs. A reservation of a grant id on the
-- list is refused, and step 2 of an upload under one attaches nothing. A
-- row names a grant id and the grant's expires at, and no account. The
-- sweep removes a row once the grant's completion deadline has passed,
-- when the provider would refuse the grant as expired anyway.

CREATE TABLE revoked_grants (
    grant_id bytea PRIMARY KEY CHECK (length(grant_id) = 16),
    grant_expires_at bigint NOT NULL
);
CREATE INDEX revoked_grants_expiry ON revoked_grants (grant_expires_at);
