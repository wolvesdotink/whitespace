-- Events published before the outbox recorded the accounts an event names.
-- Each topic of this module names the manifest's account in "account", as
-- 32 lowercase hex digits. Recording it lets the erasure of that account
-- find and remove these events and their deliveries, whatever state the
-- deliveries are in. The deliveries stay as they were.
INSERT INTO ws_core.event_accounts (event_id, account)
SELECT id, decode(payload ->> 'account', 'hex')
FROM ws_core.events
WHERE topic IN ('media.manifest_registered', 'media.manifest_deleted')
    AND payload ->> 'account' ~ '^[0-9a-f]{32}$'
ON CONFLICT DO NOTHING;
