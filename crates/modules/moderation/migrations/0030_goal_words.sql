-- A case about a profile keeps the words of its goal too, if others saw one
-- at the first report, and a removal can name them.
ALTER TABLE cases
    ADD COLUMN goal text,
    ADD CONSTRAINT cases_goal_check CHECK (goal IS NULL OR handle IS NOT NULL);
ALTER TABLE decisions
    DROP CONSTRAINT decisions_fields_check,
    ADD CONSTRAINT decisions_fields_check
        CHECK (fields <@ ARRAY['handle', 'display_name', 'bio', 'goal']);
