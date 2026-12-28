-- One row for each version of the terms of a partnership that a side ended.
-- side is as in terms. No month begins under that version any more, and the
-- sides can sign another one. ended_at is a reading of the hub clock.
CREATE TABLE partnership_ends (
    request bytea NOT NULL,
    number integer NOT NULL,
    side smallint NOT NULL CHECK (side IN (1, 2)),
    ended_at bigint NOT NULL,
    PRIMARY KEY (request, number),
    FOREIGN KEY (request, number) REFERENCES terms ON DELETE CASCADE
);
