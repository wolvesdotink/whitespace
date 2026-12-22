-- Which text of the operator's terms the person behind an account accepted.

-- Every text of the terms that somebody accepted: the body of the hub's
-- answer to `GET /legal/terms/{language}`, byte for byte, by its SHA-256.
-- It names no account, so it stays when the accounts go.
CREATE TABLE terms_texts (
    version bytea PRIMARY KEY CHECK (version = sha256(body)),
    body bytea NOT NULL
);

-- The acceptance that created an account, inserted with the account by a
-- hub that publishes terms. The request is the creation request: its body
-- names the version and the age, and signature is the value of its
-- Whitespace-Signature header, so with the hub's audience and the device
-- key of the certificate in the body the signature verifies again.
CREATE TABLE terms_acceptances (
    account bytea PRIMARY KEY REFERENCES accounts (account),
    version bytea NOT NULL REFERENCES terms_texts (version),
    minimum_age smallint NOT NULL,
    accepted_at bigint NOT NULL CHECK (accepted_at >= 0),
    request_body bytea NOT NULL,
    request_signature bytea NOT NULL
);
