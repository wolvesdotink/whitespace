-- Who may bring people into a group and take them out.

-- The account that created a group of more than two. Null for a direct chat,
-- and once that account is deleted.
ALTER TABLE messaging.groups ADD COLUMN founder BYTEA;
CREATE INDEX groups_founder ON messaging.groups (founder);

-- The accounts that a commit took out of a group for another reason than the
-- founder's wish.
CREATE TABLE messaging.former (
    group_id  BYTEA NOT NULL REFERENCES messaging.groups ON DELETE CASCADE,
    account   BYTEA NOT NULL,
    -- Whether it left, and nobody brings it back. Otherwise it lost its last
    -- device, and any member may.
    by_itself BOOLEAN NOT NULL,
    PRIMARY KEY (group_id, account),
    CONSTRAINT former_account_len CHECK (length(account) = 16)
);
CREATE INDEX former_account ON messaging.former (account);
