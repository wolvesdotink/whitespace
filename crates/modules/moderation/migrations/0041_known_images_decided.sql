-- Whether a removal says that the pictures of its case are those that a list of
-- known pictures knows. Null for every other decision. The author of a removal
-- that says so reads nothing of it until told_at (docs/decisions/0010-known-images.md).
ALTER TABLE decisions
    ADD COLUMN matched boolean,
    ADD COLUMN told_at bigint,
    ADD COLUMN untold boolean NOT NULL GENERATED ALWAYS AS (matched IS TRUE AND told_at IS NULL) STORED;
CREATE INDEX decisions_untold ON decisions (decided_at) WHERE untold;
