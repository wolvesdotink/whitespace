-- The cost ledger and the number of accounts at the end of each month.
-- src/ledger/store.rs describes how they are written. This runs with
-- search_path set to costs. No table here holds an account id or anything
-- about a person.

-- The ledger's one currency: the first entry taken in sets it, and it
-- never changes, so every amount of the ledger is in it.
CREATE TABLE ledger_currency (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    currency text NOT NULL CHECK (currency IN ('EUR', 'USD', 'GBP', 'CHF'))
);

-- What the platform paid. An entry never changes and never goes: the
-- trigger below refuses both. A correction is a later entry that names the
-- cost it corrects and carries the difference; the foreign key holds its
-- month and category equal to that cost's. Amounts are minor units of the
-- ledger currency. The note is private: no route serves it.
CREATE TABLE ledger_entries (
    source text NOT NULL CHECK (source IN ('manual')),
    id text NOT NULL CHECK (id ~ '^[A-Za-z0-9._:-]{1,64}$'),
    month date NOT NULL CHECK (extract(day FROM month) = 1),
    category text NOT NULL CHECK (category IN (
        'infrastructure', 'comment_review', 'payment_fees', 'app_store_fees', 'salaries', 'other'
    )),
    amount bigint NOT NULL
        CHECK (amount <> 0 AND amount BETWEEN -1000000000000 AND 1000000000000),
    corrects text,
    note text NOT NULL CHECK (char_length(note) <= 500),
    entered_on date NOT NULL,
    PRIMARY KEY (source, id),
    UNIQUE (source, id, month, category),
    FOREIGN KEY (source, corrects, month, category)
        REFERENCES ledger_entries (source, id, month, category),
    CHECK (corrects IS NOT NULL OR amount > 0)
);
CREATE INDEX ledger_entries_month ON ledger_entries (month);
-- A take-in reads the latest day of the ledger: its day is never before it.
CREATE INDEX ledger_entries_entered_on ON ledger_entries (entered_on);
-- A take-in sums the corrections of each cost its file corrects.
CREATE INDEX ledger_entries_corrects ON ledger_entries (source, corrects)
    WHERE corrects IS NOT NULL;

-- The UTC day by the database's clock at the moment of the call, not at
-- the start of the transaction, and whatever the session's time zone. A
-- take-in enters its entries on this day, or on the latest day the ledger
-- holds if that is later. Only here does the ledger read a clock for the
-- day of its entries, so every take-in reads the same one.
CREATE FUNCTION ledger_today() RETURNS date LANGUAGE sql VOLATILE AS $$
    SELECT (clock_timestamp() AT TIME ZONE 'UTC')::date
$$;

-- The ledger's rows stay as they were taken in: an entry, the currency and
-- a month's count of accounts never change and never go. The triggers
-- below refuse UPDATE, DELETE and TRUNCATE on all three tables, for every
-- statement of the hub. They do not bind the database owner, who can
-- disable or drop a trigger, drop a table, or set session_replication_role
-- to replica.
CREATE FUNCTION ledger_stays() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a row of costs.% cannot change or go; a ledger entry is fixed by a correction',
        TG_TABLE_NAME;
END
$$;

CREATE TRIGGER ledger_entries_stay BEFORE UPDATE OR DELETE ON ledger_entries
    FOR EACH ROW EXECUTE FUNCTION ledger_stays();
CREATE TRIGGER ledger_entries_stay_whole BEFORE TRUNCATE ON ledger_entries
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_stays();

-- How many accounts the hub held when it closed each month: counted once,
-- on counted_on, in the month after, and never changed.
CREATE TABLE month_accounts (
    month date PRIMARY KEY CHECK (extract(day FROM month) = 1),
    accounts bigint NOT NULL CHECK (accounts >= 0),
    counted_on date NOT NULL CHECK (counted_on >= month + interval '1 month')
);

CREATE TRIGGER ledger_currency_stays BEFORE UPDATE OR DELETE ON ledger_currency
    FOR EACH ROW EXECUTE FUNCTION ledger_stays();
CREATE TRIGGER ledger_currency_stays_whole BEFORE TRUNCATE ON ledger_currency
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_stays();
CREATE TRIGGER month_accounts_stay BEFORE UPDATE OR DELETE ON month_accounts
    FOR EACH ROW EXECUTE FUNCTION ledger_stays();
CREATE TRIGGER month_accounts_stay_whole BEFORE TRUNCATE ON month_accounts
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_stays();
