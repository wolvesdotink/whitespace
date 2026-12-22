-- The member list of an organisation, newest first, with the role beside
-- it: a page reads the index alone, and so does the look for owners.
CREATE INDEX members_by_joining
    ON members (organisation, joined_at DESC, account DESC) INCLUDE (role);
