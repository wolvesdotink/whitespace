-- The key id of the owner's device that asked for the approval. The approval
-- ends with that device. An open approval is deleted, and the owner asks again.
DELETE FROM voice_approvals;
ALTER TABLE voice_approvals
    ADD COLUMN device bytea NOT NULL CHECK (octet_length(device) = 32);
