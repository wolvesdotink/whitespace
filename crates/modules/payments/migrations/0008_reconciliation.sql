-- What the provider says moved the platform's balance, beside what the ledger
-- says: "Reconciliation" in section 2 of docs/decisions/0006-money.md. Times
-- are Unix seconds, amounts minor units.

-- The provider's statement. The hub writes down each line and never changes
-- it.
CREATE TABLE movements (
    -- The balance transaction.
    id text PRIMARY KEY,
    kind text NOT NULL,
    -- What it follows from, or itself.
    object text NOT NULL,
    -- By how much it moved the balance, the fee taken off.
    change bigint NOT NULL,
    currency text NOT NULL,
    seen_at bigint NOT NULL
);
CREATE INDEX movements_object ON movements (object);

CREATE TABLE reconciled (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    -- When the worker reads the statement next.
    next_try bigint NOT NULL DEFAULT 0,
    -- When it read it last, or NULL before the first time.
    read_at bigint,
    -- How much the balance lacked then of what is owed to others.
    lacked bigint NOT NULL DEFAULT 0,
    -- What the operator is told of it, rounded up, or 0.
    short bigint NOT NULL DEFAULT 0,
    -- The lines of the view faults after that look. deploy/watch.sh posts
    -- them.
    alerts text[] NOT NULL DEFAULT '{}'
);
INSERT INTO reconciled DEFAULT VALUES;

-- Every object at which the two do not agree, also one that is still on its
-- way. A fee is entered under its line of the statement, so that line says
-- which object it belongs to.
CREATE VIEW differences AS
WITH provider AS (
    SELECT object, currency, min(kind) AS kind, sum(change) AS change, max(seen_at) AS at
    FROM movements GROUP BY object, currency
), ledger AS (
    SELECT coalesce(m.object, e.object_id) AS object, e.currency, max(e.entered_at) AS at,
        sum(CASE e.debit_account WHEN 'provider_balance' THEN e.amount ELSE -e.amount END) AS change
    FROM entries e LEFT JOIN movements m ON m.id = e.object_id
    WHERE 'provider_balance' IN (e.debit_account, e.credit_account)
    GROUP BY coalesce(m.object, e.object_id), e.currency
)
SELECT object, currency, p.kind, greatest(p.at, l.at) AS at,
    coalesce(p.change, 0) AS provider, coalesce(l.change, 0) AS ledger
FROM provider p FULL JOIN ledger l USING (object, currency)
WHERE coalesce(p.change, 0) <> coalesce(l.change, 0);

CREATE FUNCTION in_words(amount numeric, currency text) RETURNS text LANGUAGE sql IMMUTABLE
    RETURN to_char(amount / 100, 'FM999999999999990.00') || ' ' || currency;

-- What the operator has to know, a line for each fault and the same words for
-- as long as it lasts. It adds up all of the ledger.
CREATE VIEW faults AS
WITH late AS (
    -- What moved within the hour before the last look may lack its other half.
    SELECT d.* FROM differences d, reconciled WHERE d.at <= read_at - 3600
)
(SELECT format('payments: the provider and the ledger differ by %s at %s: the provider has %s, the ledger %s',
        in_words(abs(provider - ledger), currency), object,
        in_words(provider, currency), in_words(ledger, currency)) AS line
    FROM late ORDER BY at, object LIMIT 20)
UNION ALL
SELECT 'payments: the provider and the ledger differ at more than 20 objects'
    FROM late HAVING count(*) > 20
UNION ALL
SELECT format('payments: up to %s are missing at the provider to pay what is owed to others: top the balance up',
        in_words(short, 'EUR'))
    FROM reconciled WHERE short > 0
UNION ALL
SELECT format('payments: the bank returned the payout %s of %s of the platform''s share: it goes out again next month',
        object_id, in_words(amount, currency))
    FROM entries back WHERE kind = 'platform_payout_failed' AND NOT EXISTS (
        SELECT FROM entries WHERE kind = 'platform_payout'
            AND entered_at >= back.entered_at AND object_id <> back.object_id);
