-- Organisations own and join projects, so the two indexes hold every member.
DROP INDEX members_by_person;
CREATE INDEX members_by_member
    ON members (member, joined_at DESC, project DESC);

DROP INDEX members_by_joining;
CREATE INDEX members_by_joining
    ON members (project, joined_at DESC, member DESC) INCLUDE (role, member_kind);

-- As members.member_kind: 0 for a person, 1 for an organisation.
ALTER TABLE invitations
    ADD COLUMN account_kind smallint NOT NULL DEFAULT 0 CHECK (account_kind IN (0, 1));
