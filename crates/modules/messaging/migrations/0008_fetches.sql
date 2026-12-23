-- How many key packages of one device one other account got on one day by the
-- hub clock (messaging section 6.4). The id is a hash of the two and the day,
-- which whoever knows all accounts and devices can compute. The hourly task
-- deletes past days.
CREATE TABLE messaging.fetches (
    id    BYTEA PRIMARY KEY,
    day   BIGINT NOT NULL,
    taken SMALLINT NOT NULL,
    CONSTRAINT fetches_id_len CHECK (length(id) = 32)
);
