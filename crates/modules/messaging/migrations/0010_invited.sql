-- Whether the device came into the group together with its account, and none of
-- the account's devices took its welcome yet. Otherwise another device of the
-- account was in it before, or the account came back.
ALTER TABLE messaging.members ADD COLUMN invited BOOLEAN NOT NULL DEFAULT FALSE;
