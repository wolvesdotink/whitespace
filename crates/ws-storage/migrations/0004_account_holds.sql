-- Per-account holds for the stored bytes limit of
-- docs/protocol/storage-http.md section 10. An account is charged for an
-- attached object while one of its holds keeps it: the upload hold of an
-- upload under its grant, or a lease that names it. A hold that ended
-- counts for nobody, so an uploader whose own hold ended stops paying for
-- bytes that another account's lease still keeps.

CREATE TABLE account_holds (
    content_id bytea NOT NULL REFERENCES objects (content_id) ON DELETE CASCADE,
    account bytea NOT NULL CHECK (length(account) = 16),
    -- The retain until this account's grants and leases asked for, encoded
    -- like the other times. Never later than the object's retain until.
    retain_until bigint NOT NULL,
    PRIMARY KEY (content_id, account)
);
CREATE INDEX account_holds_account ON account_holds (account, retain_until);

-- Objects attached before this migration keep charging their uploader
-- until their current retain until.
INSERT INTO account_holds (content_id, account, retain_until)
SELECT content_id, account, retain_until FROM objects
WHERE account IS NOT NULL AND generation IS NOT NULL;
