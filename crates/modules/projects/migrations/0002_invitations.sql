-- Invitations: the owner or an admin of a project invites a person with a
-- role, and the person becomes a member by accepting. The row goes when the
-- person accepts or declines, or when the project withdraws it.

-- At most one open invitation per person and project. The role is
-- 0 = contributor or 1 = admin: a project has one owner, so nobody is
-- invited as owner. invited_by is null once the inviter's account is erased.
CREATE TABLE invitations (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    project bytea NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    role smallint NOT NULL CHECK (role IN (0, 1)),
    invited_by bytea CHECK (octet_length(invited_by) = 16),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project, account)
);

-- The invited person's list, newest first.
CREATE INDEX invitations_by_account
    ON invitations (account, created_at DESC, id DESC);

-- The erasure of an inviter finds the invitations it sent.
CREATE INDEX invitations_by_inviter ON invitations (invited_by);
