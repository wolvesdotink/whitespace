-- The payouts from a payee's account at the provider to their bank: section
-- 8 of docs/decisions/0006-money.md. Times are Unix seconds, amounts euro
-- cents. No balance is kept here: the provider has it.

-- What the provider last said of each payout.
CREATE TABLE payouts (
    payout text PRIMARY KEY,
    -- The notification of a failure names it.
    id uuid NOT NULL UNIQUE DEFAULT gen_random_uuid(),
    payee uuid NOT NULL REFERENCES payees (payee),
    amount bigint NOT NULL CHECK (amount > 0),
    status text NOT NULL CHECK (status IN ('in_transit', 'paid', 'failed')),
    -- The bank account it went to, by the provider's id. NULL if the hub
    -- learned of the payout only after it failed.
    bank text,
    made_at bigint NOT NULL
);
CREATE INDEX payouts_payee ON payouts (payee, made_at);

ALTER TABLE payees
    -- When the worker looks at the payee's account next, or NULL while no
    -- money can be there.
    ADD COLUMN payout_try bigint,
    -- What the last look found: why the money waits, when it leaves if
    -- nothing else happens, and the oldest payment whose money is there.
    ADD COLUMN payout_wait text CHECK (payout_wait IN
        ('sum', 'month', 'disputed', 'held', 'small', 'bank', 'account')),
    ADD COLUMN payout_at bigint,
    ADD COLUMN payout_oldest uuid;
UPDATE payees SET payout_try = 0 WHERE connected_account IS NOT NULL;
CREATE INDEX payees_payout_try ON payees (payout_try);

-- Whether the hub took the money back from the payee's account because the
-- payment was still disputed when it had to leave there.
ALTER TABLE transfer_intents
    ADD COLUMN recalled boolean NOT NULL DEFAULT false,
    -- When a look at the account last found that the money had to stay. What a
    -- payout before that took was not this.
    ADD COLUMN held_at bigint;
CREATE INDEX transfer_intents_payee ON transfer_intents (payee);
