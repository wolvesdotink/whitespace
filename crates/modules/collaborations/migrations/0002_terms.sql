-- The terms of an accepted request and the signatures of its two sides.

-- One row for each version, whose number counts from 1. side is who wrote
-- it, as in the terms themselves: 1 = the sender of the request, 2 = who was
-- asked. terms holds the exact bytes that a side signs.
CREATE TABLE terms (
    request bytea NOT NULL REFERENCES requests ON DELETE CASCADE,
    number integer NOT NULL CHECK (number > 0),
    side smallint NOT NULL CHECK (side IN (1, 2)),
    note text NOT NULL,
    terms bytea NOT NULL,
    written_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (request, number)
);

-- One row for each side that signed a version. signer is the person: the
-- side itself, or who signed for the organisation that is the side.
-- received_at is a reading of the hub clock.
CREATE TABLE signatures (
    request bytea NOT NULL,
    number integer NOT NULL,
    side smallint NOT NULL CHECK (side IN (1, 2)),
    signer bytea NOT NULL CHECK (octet_length(signer) = 16),
    envelope bytea NOT NULL,
    received_at bigint NOT NULL,
    PRIMARY KEY (request, number, side),
    FOREIGN KEY (request, number) REFERENCES terms ON DELETE CASCADE
);

-- The versions that both sides signed. Of a request, the one with the highest
-- number holds.
CREATE VIEW agreed AS
    SELECT request, number FROM signatures GROUP BY request, number HAVING count(*) = 2;
