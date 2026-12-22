-- A suspension for a breach of the guidelines says how many earlier removals
-- it rests on. The number stays as decided when one of them is reversed later.
-- A closing after an earlier suspension takes either ground, and `grave` stays
-- for illegal content.
ALTER TABLE decisions
    -- When the hub published what the decision withheld, kept here because the
    -- content can go while the removal still counts. Null for a profile, whose
    -- words have no such time, and for decisions stored before.
    ADD COLUMN published_at bigint CHECK (published_at >= 0),
    ADD COLUMN counted_removals integer CHECK (counted_removals > 0),
    DROP CONSTRAINT decisions_check4,
    DROP CONSTRAINT decisions_check8,
    ADD CHECK (suspended_until IS NULL OR ground IS NOT NULL),
    ADD CHECK (closed IS NULL OR (ground IS NOT NULL AND suspended_until IS NULL)),
    ADD CHECK (closed IS DISTINCT FROM 'grave' OR ground = 'illegal'),
    ADD CHECK (counted_removals IS NULL
               OR (ground = 'guideline' AND suspended_until IS NOT NULL));
