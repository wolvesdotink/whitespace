-- Account deletion. When the hub deletes an account, the module removes
-- its profile and its row in accounts, and keeps each handle it used or
-- held as a hold for no account: account becomes NULL, and the hold ends
-- when it would have, or 30 days after the deletion for the handle the
-- profile used. Nobody can take the handle meanwhile, so nobody can pass
-- for the person under it at once. The normal cleanup then removes the
-- row.
ALTER TABLE handles ALTER COLUMN account DROP NOT NULL;
ALTER TABLE handles ADD CONSTRAINT handles_owner_or_hold
    CHECK (account IS NOT NULL OR held_until IS NOT NULL);
