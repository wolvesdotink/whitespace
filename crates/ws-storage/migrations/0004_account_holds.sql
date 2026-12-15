-- Per-account holds for the stored bytes limit of
-- docs/protocol/storage-http.md sections 10 and 13. An account is charged
-- for a hold while the hold is live: the upload hold of an upload under its
-- grant, or a lease of the account that names the object. A hold charges
-- the size the provider admitted it with, also while the object is absent,
-- so that capacity stays reserved for an object the account uploads again.
-- A hold that ended counts for nobody, so an uploader whose own hold ended
-- stops paying for bytes that another account's lease still keeps.

CREATE TABLE account_holds (
    content_id bytea NOT NULL REFERENCES objects (content_id) ON DELETE CASCADE,
    account bytea NOT NULL CHECK (length(account) = 16),
    -- The retain until this account's grants and leases asked for, encoded
    -- like the other times. Never later than the object's retain until.
    retain_until bigint NOT NULL,
    -- The bytes the hold charges, or NULL for a lease hold on an object
    -- whose size the provider did not know when it admitted the hold. A
    -- lease on an absent object can record retention before the provider
    -- knows the object's size. When an upload would attach those bytes,
    -- the provider admits the resulting live charges together with the
    -- attachment. If a resulting charge exceeds an account's limit, the
    -- upload is refused and the object remains absent. A hold whose
    -- retain until has passed counts as no hold, and a raise overwrites
    -- its size and retain until.
    size bigint CHECK (size > 0),
    PRIMARY KEY (content_id, account)
);
CREATE INDEX account_holds_account ON account_holds (account, retain_until);
CREATE INDEX account_holds_retain_until ON account_holds (retain_until);

-- The content id of the grant of each record, noted when it is reserved,
-- so that an upload of an object the account already holds is not counted
-- twice. The content_id column of migration 1 is set only on completion.
ALTER TABLE grant_records
    ADD COLUMN upload_content_id bytea CHECK (length(upload_content_id) = 33);

-- A retain-until recorded before per-account holds can keep an attached
-- generation live without a charge, including a generation attached later
-- under that deadline. A newer per-account hold charges the object while
-- that hold is live.
