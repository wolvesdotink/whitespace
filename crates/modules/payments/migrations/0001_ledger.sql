-- The record of money: section 2 of docs/decisions/0006-money.md. This runs
-- with search_path set to payments. Amounts are
-- minor units, times Unix seconds.

-- The random id under which the records of money know an account. No other
-- table names an account: without its row, the rest names nobody.
CREATE TABLE payees (
    payee uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account bytea NOT NULL UNIQUE CHECK (octet_length(account) = 16)
);

-- One payment of a supporter. Whoever changes anything about it holds this
-- row's lock. It has no foreign key to payees, whose row a deletion removes.
CREATE TABLE payments (
    id uuid PRIMARY KEY,
    -- NULL for support to the platform.
    payee uuid,
    amount bigint NOT NULL CHECK (amount > 0),
    currency text NOT NULL CHECK (currency IN ('EUR', 'USD', 'GBP', 'CHF')),
    -- The provider's charge, from the first time the hub saw it.
    charge_id text UNIQUE,
    opened_at bigint NOT NULL
);

-- The ledger. Each entry moves one amount from its credit account to its
-- debit account. The unique index lets the same event in once.
CREATE TABLE entries (
    id uuid PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN (
        'charge', 'fee', 'commission', 'transfer', 'transfer_reversal', 'reversal_failed',
        'refund', 'refund_failed', 'refund_settled', 'fee_retained', 'commission_reversal',
        'dispute', 'dispute_fee', 'dispute_excess', 'dispute_won', 'undo',
        'platform_payout', 'platform_payout_failed', 'provider_fee', 'negative_balance', 'top_up'
    )),
    -- What the entry follows from: an id of the provider, or for an undo the
    -- id of the entry it undoes.
    object_id text NOT NULL,
    debit_account text NOT NULL,
    credit_account text NOT NULL,
    amount bigint NOT NULL CHECK (amount > 0),
    currency text NOT NULL CHECK (currency IN ('EUR', 'USD', 'GBP', 'CHF')),
    payment_id uuid REFERENCES payments (id),
    parent uuid REFERENCES entries (id),
    -- The rate in force, in basis points.
    commission_rate smallint CHECK (commission_rate BETWEEN 0 AND 10000),
    entered_at bigint NOT NULL,
    UNIQUE (kind, object_id, debit_account, credit_account),
    CHECK (debit_account <> credit_account),
    CHECK ((kind = 'commission') = (commission_rate IS NOT NULL))
);
CREATE INDEX entries_payment ON entries (payment_id);

-- Entries are append only: the schema refuses every update, delete and
-- truncate. It does not bind the database owner, who can drop a trigger.
CREATE FUNCTION refuse_entry_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'the ledger is append only: a correction is a new entry';
END
$$;
CREATE TRIGGER entries_stay BEFORE UPDATE OR DELETE ON entries
    FOR EACH ROW EXECUTE FUNCTION refuse_entry_change();
CREATE TRIGGER entries_stay_whole BEFORE TRUNCATE ON entries
    FOR EACH STATEMENT EXECUTE FUNCTION refuse_entry_change();

-- The refunds and disputes of a charge, each with the furthest stage the
-- hub saw it in.
CREATE TABLE claims (
    id text PRIMARY KEY,
    payment_id uuid NOT NULL REFERENCES payments (id),
    stage text NOT NULL CHECK (stage IN (
        'pending', 'taken', 'failed', 'inquiry', 'inquiry_closed', 'open', 'lost', 'won'
    ))
);
CREATE INDEX claims_payment ON claims (payment_id);

-- The intents to transfer a payment's rest to its payee.
CREATE TABLE transfer_intents (
    id uuid PRIMARY KEY,
    payment_id uuid NOT NULL REFERENCES payments (id),
    amount bigint NOT NULL CHECK (amount > 0),
    state text NOT NULL CHECK (state IN (
        'scheduled', 'held', 'sent', 'confirmed', 'failed', 'cancelled'
    )),
    -- How often the hub began to call the provider for it.
    attempt integer NOT NULL DEFAULT 0 CHECK (attempt >= 0),
    due_at bigint NOT NULL,
    transfer_id text UNIQUE
);
CREATE INDEX transfer_intents_payment ON transfer_intents (payment_id);

-- The provider's events the hub acted on, so it drops a repeat.
CREATE TABLE events (
    id text PRIMARY KEY,
    received_at bigint NOT NULL
);
