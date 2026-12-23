-- Keys of an organisation, sealed to the receiving key of a device: section
-- 20.4 of docs/protocol/identity.md. Kind 1 is the current voice key, kind 2
-- the root key. The hub cannot open one. A row goes in the transaction that
-- ends what it rests on: the role, the device, its receiving key, the voice
-- key, the account or the organisation.
CREATE TABLE key_shares (
    device bytea NOT NULL REFERENCES receiving_keys (key_id),
    organisation bytea NOT NULL REFERENCES accounts (account),
    kind smallint NOT NULL CHECK (kind IN (1, 2)),
    share bytea NOT NULL CHECK (octet_length(share) = 1727),
    PRIMARY KEY (device, organisation, kind)
);
CREATE INDEX key_shares_of_organisation ON key_shares (organisation);
