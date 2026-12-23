-- Invitations: codes the operator gives out, each good for a number of new
-- accounts until its end. The hub keeps only the SHA-256 of a code, and no
-- record of which account came with which code.
CREATE TABLE invitations (
    code_hash bytea PRIMARY KEY CHECK (octet_length(code_hash) = 32),
    uses_left integer NOT NULL CHECK (uses_left >= 0),
    ends_at bigint NOT NULL CHECK (ends_at >= 0)
);

-- The code a reservation was made with, NULL if it took none. The creation
-- spends one use of it and deletes the reservation.
ALTER TABLE reservations ADD COLUMN invitation bytea;
