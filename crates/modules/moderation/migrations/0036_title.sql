-- A case about a profile keeps its title too, and a removal can name it.
ALTER TABLE cases
    ADD COLUMN title text,
    ADD CONSTRAINT cases_title_check CHECK (title IS NULL OR handle IS NOT NULL);
ALTER TABLE decisions
    DROP CONSTRAINT decisions_fields_check,
    ADD CONSTRAINT decisions_fields_check
        CHECK (fields <@ ARRAY['handle', 'display_name', 'bio', 'goal', 'links', 'title']);
