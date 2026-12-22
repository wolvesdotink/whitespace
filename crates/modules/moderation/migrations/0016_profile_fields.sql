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
-- A removal of a profile stored before took its handle, whatever the report
-- named, and with it hid the whole profile.
UPDATE decisions SET fields = '{handle}',
    withheld_fields = CASE WHEN withheld THEN '{handle}'::text[] ELSE '{}' END
    FROM cases
    WHERE cases.case_id = decisions.case_id
      AND cases.kind = 'profile' AND decisions.outcome = 'removed';
