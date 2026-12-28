-- For how long the bank of the payer asked for the money of a part, whose last
-- day waits meanwhile: section 6 of docs/decisions/0011-collaborations.md.
-- `asks_since` is set while it asks, and `asked_days` counts the days that began
-- while it asked before.
ALTER TABLE parts
    ADD COLUMN asks_since bigint,
    ADD COLUMN asked_days integer NOT NULL DEFAULT 0 CHECK (asked_days >= 0);
