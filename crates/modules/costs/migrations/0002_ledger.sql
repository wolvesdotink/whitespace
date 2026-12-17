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

CREATE FUNCTION ledger_entries_stay() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a ledger entry cannot change or go; write a correction';
END
$$;

CREATE TRIGGER ledger_entries_stay BEFORE UPDATE OR DELETE ON ledger_entries
    FOR EACH ROW EXECUTE FUNCTION ledger_entries_stay();

-- How many accounts the hub held when it closed each month: counted once,
-- on counted_on, in the month after, and never changed.
CREATE TABLE month_accounts (
    month date PRIMARY KEY CHECK (extract(day FROM month) = 1),
    accounts bigint NOT NULL CHECK (accounts >= 0),
    counted_on date NOT NULL CHECK (counted_on >= month + interval '1 month')
);
