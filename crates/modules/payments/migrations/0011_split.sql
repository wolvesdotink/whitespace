-- The split of a project's money: section 4 of docs/decisions/0006-money.md.
-- Times are as in 0002_transfers.sql.

-- What a project's owner declared and its members accepted. A row holds from
-- `since` until the next one and never changes, so what was paid before a
-- change keeps the split it was paid under.
CREATE TABLE splits (
    project uuid NOT NULL,
    version integer NOT NULL,
    since bigint NOT NULL,
    -- The declared share of the project's own purpose.
    fund bigint NOT NULL CHECK (fund >= 0),
    -- By payee: the declared share, and when they accepted it, or null.
    shares jsonb NOT NULL,
    PRIMARY KEY (project, version)
);

ALTER TABLE payments
    -- For a payment to a project, which has no payee.
    ADD COLUMN project uuid,
    -- The shares that count for it, from when the hub hears of its charge.
    ADD COLUMN split jsonb,
    ADD CHECK (payee IS NULL OR project IS NULL);

-- Who an intent pays, and whether it pays them the fund of the project. The
-- fund's payee is the project's owner when the worker last looked. It names a
-- row of payees without a foreign key, like that of payments: the key would lock
-- that row after the payment, and others lock the two the other way round.
ALTER TABLE transfer_intents
    ADD COLUMN payee uuid,
    ADD COLUMN fund boolean NOT NULL DEFAULT false;
UPDATE transfer_intents i SET payee = p.payee FROM payments p WHERE p.id = i.payment_id;
ALTER TABLE transfer_intents ADD CHECK (fund OR payee IS NOT NULL);

ALTER TABLE entries DROP CONSTRAINT entries_kind_check, ADD CONSTRAINT entries_kind_check
    CHECK (kind IN (
        'charge', 'fee', 'commission', 'split', 'split_reversal', 'transfer',
        'transfer_reversal', 'reversal_failed', 'refund', 'refund_failed', 'refund_settled',
        'fee_retained', 'commission_reversal', 'dispute', 'dispute_fee', 'dispute_excess',
        'dispute_won', 'undo', 'platform_payout', 'platform_payout_failed', 'provider_fee',
        'negative_balance', 'top_up'
    ));
