-- Whom this node serves: one hub and the accounts its operator connected.
-- `ws-node --connect` writes both, and the running node reads the accounts
-- on each upload and each lease.

-- The hub root key id of the first --connect. One row, or none before it.
CREATE TABLE connected_hub (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    root_key_id bytea NOT NULL CHECK (length(root_key_id) = 32)
);

CREATE TABLE served_accounts (
    account bytea PRIMARY KEY CHECK (length(account) = 16)
);

-- A node from before this table served every account a grant named, and the
-- hub renews the leases of what it stored. Refusing those renewals would
-- delete the media for good, so each account the provider state names stays
-- served: by a hold, by an attached object, or by an upload that recovery
-- may still attach. A new node has no provider state yet: its schema comes
-- after this migration.
DO $$
BEGIN
    IF to_regclass('storage.account_holds') IS NOT NULL THEN
        INSERT INTO served_accounts (account)
        SELECT account FROM storage.account_holds
        UNION
        SELECT account FROM storage.objects WHERE account IS NOT NULL
        UNION
        SELECT account FROM storage.grant_records WHERE account IS NOT NULL;
    END IF;
END
$$;
