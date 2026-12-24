-- How many of the counted accounts had a storage node connected when the hub
-- closed the month. Null for a month closed before the hub counted them.
ALTER TABLE month_accounts
    ADD COLUMN with_node bigint CHECK (with_node BETWEEN 0 AND accounts);
