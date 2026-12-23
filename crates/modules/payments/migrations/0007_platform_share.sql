-- When the worker pays the platform's share to its bank next. What it paid is
-- in the ledger.
CREATE TABLE platform_share (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    next_try bigint NOT NULL
);
INSERT INTO platform_share (next_try) VALUES (0);
