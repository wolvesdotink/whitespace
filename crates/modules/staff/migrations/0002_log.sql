-- The staff log: one entry per staff action, a hash chain in seq order.
-- The README says what an entry holds and how its hash is computed.
-- An append takes this table's lock in EXCLUSIVE mode, so appends run one
-- at a time and each entry's previous is the hash of the entry before it.
CREATE TABLE log (
    seq bigint PRIMARY KEY CHECK (seq >= 1),
    at bigint NOT NULL CHECK (at >= 0),
    actor bytea CHECK (octet_length(actor) = 16),
    action text NOT NULL CHECK (octet_length(action) BETWEEN 1 AND 255),
    resource bytea NOT NULL CHECK (octet_length(resource) BETWEEN 1 AND 255),
    previous bytea NOT NULL CHECK (octet_length(previous) = 32),
    hash bytea NOT NULL CHECK (octet_length(hash) = 32)
);

-- Entries are append only: the schema refuses every update, delete and
-- truncate. A login that may drop the trigger can still change a row; the
-- hash chain, once its head is copied outside the database, shows it.
CREATE FUNCTION refuse_log_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'the staff log is append only';
END;
$$;
CREATE TRIGGER log_append_only BEFORE UPDATE OR DELETE ON log
    FOR EACH ROW EXECUTE FUNCTION refuse_log_change();
CREATE TRIGGER log_no_truncate BEFORE TRUNCATE ON log
    FOR EACH STATEMENT EXECUTE FUNCTION refuse_log_change();
