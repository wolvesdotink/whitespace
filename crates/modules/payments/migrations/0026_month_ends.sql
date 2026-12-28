-- The balance of each account of the ledger at the end of a month, so that the
-- accounts of a month need not add up everything before it. A read of the month
-- fills it from the entries, and nothing else writes it.
CREATE TABLE month_ends (
    -- When the next month begins, in seconds as in `entries.entered_at`.
    ends bigint NOT NULL,
    -- The account without its payee or payment, such as `payable`.
    account text NOT NULL,
    -- The debits of all entries before `ends` less the credits.
    balance bigint NOT NULL,
    PRIMARY KEY (ends, account)
);

-- An entry from before an end that is stored takes that end away, and the next
-- read adds it up again.
CREATE FUNCTION forget_month_ends() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM payments.month_ends WHERE ends > (SELECT min(entered_at) FROM entered);
    RETURN NULL;
END
$$;
CREATE TRIGGER entries_move_month_ends AFTER INSERT ON entries
    REFERENCING NEW TABLE AS entered
    FOR EACH STATEMENT EXECUTE FUNCTION forget_month_ends();
