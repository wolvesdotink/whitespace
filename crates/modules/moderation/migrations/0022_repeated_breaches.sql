-- A suspension for repeated breaches says how many earlier removals it rests
-- on, on either ground. The number stays as decided when one of them is
-- reversed later. A closing after an earlier suspension takes either ground,
-- and `grave` stays for illegal content.
ALTER TABLE decisions
    ADD COLUMN counted_removals integer CHECK (counted_removals > 0),
    DROP CONSTRAINT decisions_check4,
    DROP CONSTRAINT decisions_check8,
    ADD CHECK (suspended_until IS NULL OR ground IS NOT NULL),
    ADD CHECK (closed IS NULL OR (ground IS NOT NULL AND suspended_until IS NULL)),
    ADD CHECK (closed IS DISTINCT FROM 'grave' OR ground = 'illegal'),
    ADD CHECK (counted_removals IS NULL OR suspended_until IS NOT NULL);

-- When the author sent what the case is about, read at its first report,
-- because the content can go while its removal still counts. For a profile the
-- last change of any field by its owner. Null for an organisation, for an
-- appeal and for cases opened before.
ALTER TABLE cases ADD COLUMN sent_at bigint CHECK (sent_at >= 0);
