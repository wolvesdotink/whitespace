-- The records of the organisations module: organisations and their members.
--
-- An organisation is 16 random bytes the hub assigns when it is created.
-- A member has one role, stored as a small integer so that adding roles
-- needs no migration of existing rows.

-- One row per organisation.
CREATE TABLE organisations (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    name text NOT NULL,
    description text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    -- The client-chosen key that makes creation idempotent: the signer
    -- and 16 bytes the client drew at random.
    creation_key bytea NOT NULL,
    UNIQUE (creation_key)
);

-- One row per membership. The role is an integer: 0 = member, 1 = editor,
-- 2 = admin, 3 = owner. Today only 3 is written.
CREATE TABLE members (
    organisation bytea NOT NULL REFERENCES organisations (id) ON DELETE CASCADE,
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    role smallint NOT NULL CHECK (role >= 0 AND role <= 3),
    joined_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organisation, account)
);

-- The memberships of one account, for the list route.
CREATE INDEX members_by_account ON members (account, joined_at DESC);
