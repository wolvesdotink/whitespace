-- How far a part is, which says what becomes of its money: sections 6 and 8 of
-- docs/decisions/0011-collaborations.md. Only the ledger's rules read it.
ALTER TABLE parts ADD COLUMN stage text NOT NULL DEFAULT 'waits'
    CHECK (stage IN ('waits', 'live', 'done', 'back'));
-- The money of parts whose time the worker watches.
CREATE INDEX transfer_intents_at_rest ON transfer_intents (next_try)
    WHERE state IN ('held', 'failed');
