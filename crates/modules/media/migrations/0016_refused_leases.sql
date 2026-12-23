-- Whether the node refused the account (`node_refused`) at the last renewal
-- it answered. The next renewal that works, or a new connect code, ends it.
ALTER TABLE leases ADD COLUMN refused boolean NOT NULL DEFAULT false;
