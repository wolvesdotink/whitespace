-- A case about a profile keeps its links too, one to a line, and a removal can
-- name them.
ALTER TABLE cases
    ADD COLUMN links text,
    ADD CONSTRAINT cases_links_check CHECK (links IS NULL OR handle IS NOT NULL);
ALTER TABLE decisions
    DROP CONSTRAINT decisions_fields_check,
    ADD CONSTRAINT decisions_fields_check
        CHECK (fields <@ ARRAY['handle', 'display_name', 'bio', 'goal', 'links']);
