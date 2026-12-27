-- The groups that carry the thread of a request to work together.

-- The request. Its people are the ones the collaborations module names, so
-- such a group has neither a founder nor the two accounts of a direct chat.
-- One request has one group at a time.
ALTER TABLE messaging.groups
    ADD COLUMN thread BYTEA UNIQUE,
    ADD CONSTRAINT groups_thread CHECK (
        thread IS NULL
        OR (length(thread) = 16 AND direct IS NULL AND founder IS NULL));
