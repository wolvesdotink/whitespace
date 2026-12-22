-- The records of the projects module: projects and their members.
--
-- A project is 16 random bytes the hub assigns when it is created.
-- A member has one role, stored as a small integer so that adding roles
-- needs no migration of existing rows. The member_kind column tells
-- whether a member is a person (0) or an organisation (1); only persons
-- are written today.

-- One row per project.
CREATE TABLE projects (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    name text NOT NULL,
    description text NOT NULL,
    is_private boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- Creation keys: the account and 16 client bytes, naming the project.
-- A retry with the same key returns the existing project.
CREATE TABLE creation_keys (
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    client_key bytea NOT NULL CHECK (octet_length(client_key) = 16),
    project bytea NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    PRIMARY KEY (account, client_key)
);

-- Closing a project cascades to creation_keys by project.
CREATE INDEX creation_keys_by_project ON creation_keys (project);

-- One row per membership. The role is an integer: 0 = contributor,
-- 1 = admin, 2 = owner. Today only 2 is written. member_kind is 0 for
-- a person and 1 for an organisation; only 0 is written today.
CREATE TABLE members (
    project bytea NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    member_kind smallint NOT NULL DEFAULT 0 CHECK (member_kind IN (0, 1)),
    member bytea NOT NULL CHECK (octet_length(member) = 16),
    role smallint NOT NULL CHECK (role >= 0 AND role <= 2),
    joined_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project, member_kind, member)
);

-- One owner per project.
CREATE UNIQUE INDEX one_owner_per_project ON members (project) WHERE role = 2;

-- The memberships of one person, for the list route: newest first,
-- project as tiebreaker for a strict total order.
CREATE INDEX members_by_person
    ON members (member, joined_at DESC, project DESC) WHERE member_kind = 0;
