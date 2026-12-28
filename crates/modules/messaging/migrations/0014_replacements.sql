-- The group that takes the place of one that cannot go on (messaging section
-- 8.10).
ALTER TABLE messaging.groups
    -- The group it replaces, then the one that this replaced, and so on. They
    -- can be gone.
    ADD COLUMN replaces BYTEA[],
    -- Whether somebody was left out. It stays after a deletion of the account.
    ADD COLUMN leaves_out BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN left_out BYTEA,
    ADD CONSTRAINT groups_left_out CHECK (
        left_out IS NULL OR (length(left_out) = 16 AND leaves_out)),
    ADD CONSTRAINT groups_leaves_out CHECK (
        NOT leaves_out
        OR (replaces IS NOT NULL AND direct IS NULL AND thread IS NULL)),
    DROP CONSTRAINT groups_thread_key;

CREATE INDEX groups_replaces ON messaging.groups USING gin (replaces);
CREATE INDEX groups_left_out_account ON messaging.groups (left_out)
    WHERE left_out IS NOT NULL;

-- A thread has one group of its own, and those that replace it carry it too.
CREATE UNIQUE INDEX groups_first_of_thread ON messaging.groups (thread)
    WHERE replaces IS NULL;
CREATE INDEX groups_of_thread ON messaging.groups (thread)
    WHERE thread IS NOT NULL;
