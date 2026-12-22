-- What the transfer worker needs: section 2 of docs/decisions/0006-money.md,
-- "Transfer intents". Times are Unix seconds of the database's clock.

-- The provider's id of the payee's connected account, or NULL while the
-- payee has none.
ALTER TABLE payees ADD COLUMN connected_account text UNIQUE;

-- Why staff must look at the payment. It stays until staff clear it.
ALTER TABLE payments ADD COLUMN staff text;

ALTER TABLE transfer_intents
    -- When the hub first stored `sent` for the current attempt.
    ADD COLUMN sent_at bigint NOT NULL DEFAULT 0,
    -- Since when the transfer has to go back, or NULL while it need not.
    ADD COLUMN reverse_from bigint,
    -- Before when the worker leaves the intent alone. Only the worker reads
    -- and moves it.
    ADD COLUMN next_try bigint NOT NULL DEFAULT 0;
-- An intent from before this migration waits until it is due too.
UPDATE transfer_intents SET next_try = due_at;
CREATE INDEX transfer_intents_work ON transfer_intents (next_try)
    WHERE state IN ('scheduled', 'sent') OR reverse_from IS NOT NULL;
