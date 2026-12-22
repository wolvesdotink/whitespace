-- The account left and waits for the commit that removes its leaves.
ALTER TABLE messaging.members ADD COLUMN leaving BOOLEAN NOT NULL DEFAULT FALSE;

-- Grows with each write of the state. A leave writes it without a new epoch.
ALTER TABLE messaging.groups ADD COLUMN revision BIGINT NOT NULL DEFAULT 0;
