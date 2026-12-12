-- Per-account accounting for the abuse limits of
-- docs/protocol/storage-http.md section 10. Rows from before this
-- migration have no account and count for none.

-- The account and size of the grant of each record, noted when it is
-- reserved.
ALTER TABLE grant_records
    ADD COLUMN account bytea CHECK (length(account) = 16),
    ADD COLUMN upload_size bigint CHECK (upload_size > 0);
CREATE INDEX grant_records_account ON grant_records (account)
    WHERE state = 'reserved' OR pending;

-- The account of the grant whose upload attached the generation.
ALTER TABLE objects
    ADD COLUMN account bytea CHECK (length(account) = 16);
CREATE INDEX objects_account ON objects (account) WHERE generation IS NOT NULL;
