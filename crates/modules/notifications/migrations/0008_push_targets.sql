-- Where the hub wakes a device, one row per device key, registered by a
-- request that key signed. The row goes when the device asks for it, at its
-- sign-out, after the last push that a revocation gives it, at the deletion
-- of its account, or when the push service says that the address reaches
-- nobody.
CREATE TABLE push_targets (
    device bytea PRIMARY KEY CHECK (octet_length(device) = 32),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    kind text NOT NULL CHECK (kind IN ('web', 'apple', 'google')),
    -- Whoever holds the address and the hub's key can wake the device.
    address text NOT NULL CHECK (octet_length(address) BETWEEN 1 AND 2048),
    -- The wake-up the device still has to get, by a random id that each
    -- event replaces, or null. A send ends only the one it started with.
    wake uuid,
    -- How often the hub tried to send since the last one it settled.
    tries integer NOT NULL DEFAULT 0 CHECK (tries >= 0),
    -- No send starts before this time.
    not_before timestamptz NOT NULL DEFAULT '-infinity',
    -- Whether the device was revoked: the row goes with its last push.
    ending boolean NOT NULL DEFAULT false,
    -- One installation is one device: the last to register an address has it.
    UNIQUE (kind, address)
);
CREATE INDEX push_targets_account ON push_targets (account);
CREATE INDEX push_targets_due ON push_targets (not_before) WHERE wake IS NOT NULL;
