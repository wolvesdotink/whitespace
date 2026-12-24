-- The sealed attachments of private messages (section 10 of
-- docs/protocol/messaging.md). Times are seconds since the Unix epoch, read
-- from the hub clock. A row holds all the hub knows of an attachment, and
-- goes with the last lease.
CREATE TABLE attachments (
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    -- The conversation it was uploaded for.
    group_id bytea NOT NULL CHECK (octet_length(group_id) = 32),
    -- Of the sealed bytes.
    size bigint NOT NULL CHECK (size > 0),
    -- When the hub signed the first grant for it.
    granted_at bigint NOT NULL CHECK (granted_at >= 0),
    -- The end of the last lease the hosted provider took.
    retain_until bigint NOT NULL CHECK (retain_until >= 0),
    next_attempt_at bigint NOT NULL CHECK (next_attempt_at >= 0),
    -- Failed renewals in a row.
    failures integer NOT NULL DEFAULT 0 CHECK (failures >= 0),
    -- When the uploader or the hub ended the renewals.
    ended_at bigint CHECK (ended_at >= 0),
    PRIMARY KEY (account, content_id)
);
CREATE INDEX attachments_due ON attachments (next_attempt_at) WHERE ended_at IS NULL;
CREATE INDEX attachments_ended ON attachments (retain_until) WHERE ended_at IS NOT NULL;
CREATE INDEX attachments_content ON attachments (content_id);
