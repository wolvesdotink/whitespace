-- The people of a project, newest first, with the role beside them: a page
-- reads the index alone.
CREATE INDEX members_by_joining
    ON members (project, joined_at DESC, member DESC) INCLUDE (role)
    WHERE member_kind = 0;
