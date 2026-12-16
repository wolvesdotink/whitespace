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

-- Events published before the outbox recorded the accounts an event names.
-- Each topic of this module names one account, in "account". Recording it
-- lets the erasure of that account find and remove these events and their
-- deliveries, whatever state the deliveries are in. The deliveries stay as
-- they were.
INSERT INTO ws_core.event_accounts (event_id, account)
SELECT id, decode(payload ->> 'account', 'hex')
FROM ws_core.events
WHERE topic IN (
        'profiles.profile_created',
        'profiles.profile_updated',
        'profiles.profile_deleted'
    )
    AND payload ->> 'account' ~ '^[0-9a-f]{32}$'
ON CONFLICT DO NOTHING;
