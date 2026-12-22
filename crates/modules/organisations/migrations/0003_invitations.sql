-- Invitations: an admin or owner invites an account to join the
-- organisation with a role. The invited account accepts or declines.
-- At most one open invitation per account per organisation.

CREATE TABLE invitations (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    organisation bytea NOT NULL REFERENCES organisations (id) ON DELETE CASCADE,
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    role smallint NOT NULL CHECK (role >= 0 AND role <= 3),
    invited_by bytea DEFAULT NULL CHECK (invited_by IS NULL OR octet_length(invited_by) = 16),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organisation, account)
);

-- The invited person's list: their open invitations, newest first.
CREATE INDEX invitations_by_account
    ON invitations (account, created_at DESC, id DESC);
