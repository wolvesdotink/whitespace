-- What was said about a member of an organisation and the thread of a request.
-- side is as in terms: 1 = the sender of the request, 2 = who was asked.
-- named: an owner or admin added them, who belong to it without that. agreed:
-- they said themselves that they take part, which whoever hides the membership
-- has to. A row older than the membership counts for nothing.
CREATE TABLE thread_people (
    request bytea NOT NULL REFERENCES requests ON DELETE CASCADE,
    side smallint NOT NULL CHECK (side IN (1, 2)),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    named boolean NOT NULL,
    agreed boolean NOT NULL,
    -- A lock can hold up the statement, so not the start of its transaction.
    said_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (request, side, account),
    CHECK (named OR agreed)
);
CREATE INDEX thread_people_by_account ON thread_people (account);
