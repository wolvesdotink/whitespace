-- The terms a supporter agrees to. No hub took a payment before this
-- migration, so there is no support without them.

-- The operator's texts that a supporter agreed to: the whole answer to
-- `GET /legal/support/{language}`. They name nobody and stay for good.
CREATE TABLE terms_texts (
    -- The SHA-256 of the body in lowercase hex.
    version text PRIMARY KEY,
    body text NOT NULL
);
ALTER TABLE support ADD COLUMN terms text NOT NULL REFERENCES terms_texts (version);
