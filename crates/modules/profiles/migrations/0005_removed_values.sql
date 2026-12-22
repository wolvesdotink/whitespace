-- The value of a profile's field that a moderation decision removed, and
-- the case id of the decision: the one record of a removal, in place of
-- handles.removed_by. While the profile has the value, only its owner reads
-- it, and nobody can save it on that account again. Several cases can each
-- remove one value. A row goes when a moderator reverses the decision or
-- the account is deleted; it stays when the owner saves another value or
-- deletes the profile. A removed handle stays taken: its row in handles has
-- no held_until, also when the profile no longer uses it.
CREATE TABLE removed_values (
    account bytea NOT NULL REFERENCES accounts (account),
    field text NOT NULL CHECK (field IN ('handle', 'display_name', 'bio')),
    value text NOT NULL CHECK (value <> ''),
    removed_by bytea NOT NULL CHECK (octet_length(removed_by) = 16),
    PRIMARY KEY (account, field, removed_by)
);
INSERT INTO removed_values (account, field, value, removed_by)
    SELECT account, 'handle', handle, removed_by FROM handles WHERE removed_by IS NOT NULL;
ALTER TABLE handles DROP COLUMN removed_by;
