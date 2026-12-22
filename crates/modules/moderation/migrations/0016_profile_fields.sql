-- A removal of a profile names the fields at fault in `fields`, and
-- `withheld_fields` says which of them the profile still had the words of,
-- so that the decision withheld them. Both are empty for every other
-- decision.
ALTER TABLE decisions
    ADD COLUMN fields text[] NOT NULL DEFAULT '{}'
        CHECK (fields <@ ARRAY['handle', 'display_name', 'bio']),
    ADD COLUMN withheld_fields text[] NOT NULL DEFAULT '{}',
    ADD CHECK (outcome = 'removed' OR fields = '{}'),
    ADD CHECK (withheld_fields <@ fields),
    ADD CHECK (withheld OR withheld_fields = '{}');
