-- What a revocation and a deletion leave of a group.

-- The hub told the group that the device key was revoked, and delivers
-- nothing to the device any more. The row stays until a commit removes the
-- leaf: a deletion of the account later must still find the group and tell
-- it, because the directory then serves no answer about the revoked key.
ALTER TABLE messaging.members ADD COLUMN revoked BOOLEAN NOT NULL DEFAULT FALSE;

-- The direct chats that name an account, also those it is no longer in.
CREATE INDEX groups_direct ON messaging.groups USING gin (direct);
