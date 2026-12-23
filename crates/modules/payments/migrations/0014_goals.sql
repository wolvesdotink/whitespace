-- What a person collects money for: "A goal" in section 3 of
-- docs/decisions/0006-money.md. Times are as in 0002_transfers.sql.

-- A goal over an amount in euro cents. What it is for stands in the profile,
-- which the profiles module keeps.
CREATE TABLE goals (
    id uuid PRIMARY KEY,
    payee uuid NOT NULL REFERENCES payees (payee),
    amount bigint NOT NULL CHECK (amount > 0),
    set_at bigint NOT NULL,
    ended_at bigint
);
CREATE UNIQUE INDEX goals_open ON goals (payee) WHERE ended_at IS NULL;

-- The goal the supporter gave towards.
ALTER TABLE support ADD COLUMN goal uuid REFERENCES goals (id);

-- Whether others see the total raised, or NULL while the person has not said
-- so. Then they do not.
ALTER TABLE payees ADD COLUMN total_public boolean;
