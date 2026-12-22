-- How a payee sets up to receive money. Times are as in 0002_transfers.sql.

-- NULL once the account is deleted. The row stays: the README says why.
ALTER TABLE payees ALTER COLUMN account DROP NOT NULL;
ALTER TABLE payees
    ADD COLUMN deleted_at bigint,
    -- The person's statement: when they first made it, and in which version
    -- of the words. The country is the one the provider is asked for.
    ADD COLUMN stated_at bigint,
    ADD COLUMN words integer,
    ADD COLUMN country text,
    -- The current attempt to create the connected account, and when it began.
    ADD COLUMN attempt integer NOT NULL DEFAULT 0,
    ADD COLUMN asked_at bigint NOT NULL DEFAULT 0,
    -- What the provider last said of the connected account, the number of the
    -- read that says so, and of the last read that began.
    ADD COLUMN state text NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'in_review', 'enabled', 'disabled')),
    ADD COLUMN state_read bigint NOT NULL DEFAULT 0,
    ADD COLUMN reads bigint NOT NULL DEFAULT 0,
    ADD CHECK (account IS NULL OR deleted_at IS NULL),
    ADD CHECK (num_nulls(stated_at, words, country) IN (0, 3));
