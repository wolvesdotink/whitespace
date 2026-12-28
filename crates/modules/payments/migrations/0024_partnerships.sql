-- What an organisation pays for a partnership each month: section 9 of
-- docs/decisions/0011-collaborations.md. It repeats as a monthly support does,
-- and each month is a payment for a part, which waits until the month is over.

-- Nobody gives here, so nobody agrees to terms for supporters.
ALTER TABLE monthly ALTER COLUMN terms DROP NOT NULL;

ALTER TABLE parts
    -- Its first month. NULL for a part of a post or a story.
    ADD COLUMN monthly uuid REFERENCES monthly (id) DEFERRABLE INITIALLY DEFERRED,
    -- When the month ends, once the hub knows.
    ADD COLUMN ends_at bigint;
CREATE INDEX parts_monthly ON parts (monthly) WHERE monthly IS NOT NULL;

-- The payments of everything that repeats each month.
CREATE VIEW months AS
    SELECT payment, monthly, giver, checkout_id, expires_at, NULL::bytea AS request
        FROM support WHERE monthly IS NOT NULL
    UNION ALL SELECT payment, monthly, giver, checkout_id, expires_at, request
        FROM parts WHERE monthly IS NOT NULL;
