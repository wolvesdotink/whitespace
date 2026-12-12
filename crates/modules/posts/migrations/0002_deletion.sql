-- Account deletion: the handler of identity.account_deleted removes
-- every row of the deleted account, and the account export reads them all,
-- deleted posts too. posts_by_account_seq covers the posts that are not
-- deleted. This index covers the deleted ones, so both read an account's
-- rows in bounded pages, each through an index of its own. It leaves the
-- plans of the list pages, which read only posts that are not deleted,
-- as they were.
CREATE INDEX posts_deleted_by_account_seq ON posts (account, seq) WHERE deleted;

-- Events published before the outbox recorded the accounts an event names.
-- Each topic of this module names the post's author in "account".
-- Recording it lets the erasure of that account find and remove these
-- events and their deliveries, whatever state the deliveries are in. The
-- deliveries stay as they were.
INSERT INTO ws_core.event_accounts (event_id, account)
SELECT id, decode(payload ->> 'account', 'hex')
FROM ws_core.events
WHERE topic IN ('posts.post_published', 'posts.post_deleted')
    AND payload ->> 'account' ~ '^[0-9a-f]{32}$'
ON CONFLICT DO NOTHING;
