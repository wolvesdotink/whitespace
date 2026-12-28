-- What a device without an opener at hand asks the account's other devices:
-- to take its opener into the list, section 21.6 of docs/protocol/identity.md.
-- One for each device, as received. opener is the hash of the public key in
-- it, and from ends_at on, in seconds since the Unix epoch, nobody gets it.
CREATE TABLE opener_requests (
    device bytea PRIMARY KEY REFERENCES device_keys (key_id),
    account bytea NOT NULL REFERENCES accounts (account),
    opener bytea NOT NULL CHECK (octet_length(opener) = 32),
    envelope bytea NOT NULL,
    ends_at bigint NOT NULL
);
CREATE INDEX opener_requests_of_account ON opener_requests (account);
CREATE INDEX opener_requests_by_end ON opener_requests (ends_at);
