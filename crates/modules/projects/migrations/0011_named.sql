-- The members of its own that an organisation names to act for it in a project
-- beside its owners and admins. A name ends with the membership of the
-- organisation in the project. That of the person in the organisation is the
-- organisations module's to know: a handler removes the name, and until then
-- nobody who left it counts.
CREATE TABLE named (
    project bytea NOT NULL,
    -- As members.member_kind: only an organisation names anybody.
    member_kind smallint NOT NULL DEFAULT 1 CHECK (member_kind = 1),
    organisation bytea NOT NULL,
    person bytea NOT NULL CHECK (octet_length(person) = 16),
    named_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project, organisation, person),
    FOREIGN KEY (project, member_kind, organisation)
        REFERENCES members (project, member_kind, member) ON DELETE CASCADE
);

-- The projects in which somebody was named, newest first.
CREATE INDEX named_by_person ON named (person, named_at DESC, project DESC);
