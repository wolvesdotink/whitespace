-- The bank account that a payee's money goes to, by the provider's id, and
-- since when the hub knows it: section 7 of docs/decisions/0006-money.md. No
-- payout goes to it in the first 14 days. Both are NULL until the provider has
-- one. A payee from before this migration has NULL too, so the first look finds
-- a new bank account, waits 14 days and tells them. That keeps money that was
-- due a little longer and loses none, and no hub takes payments yet.
ALTER TABLE payees
    ADD COLUMN bank text,
    ADD COLUMN bank_since bigint,
    ADD CONSTRAINT payees_bank CHECK ((bank IS NULL) = (bank_since IS NULL)),
    DROP CONSTRAINT payees_payout_wait_check,
    ADD CONSTRAINT payees_payout_wait_check CHECK (payout_wait IN
        ('sum', 'month', 'disputed', 'held', 'small', 'bank', 'new_bank', 'account'));
