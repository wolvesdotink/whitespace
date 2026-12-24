-- A case about a profile keeps its legal notice too, and a removal can name it.
ALTER TABLE cases
    ADD COLUMN legal_notice text,
    ADD CONSTRAINT cases_legal_notice_check
        CHECK (legal_notice IS NULL OR handle IS NOT NULL);
ALTER TABLE decisions
    DROP CONSTRAINT decisions_fields_check,
    ADD CONSTRAINT decisions_fields_check
        CHECK (fields <@ ARRAY['handle', 'display_name', 'bio', 'goal', 'links', 'title',
                               'legal_notice']);
