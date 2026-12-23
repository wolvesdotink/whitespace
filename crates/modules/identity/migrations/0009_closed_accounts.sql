-- A suspension without an end closes the account: a decision made it for
-- good. Only the reversal of that decision removes the row.
ALTER TABLE suspensions ALTER COLUMN ends_at DROP NOT NULL;
