-- What the person collects money for, and whether others may see it. The
-- payments module keeps the rest of the goal and says when it ends.
ALTER TABLE profiles
    ADD COLUMN goal text CHECK (goal <> ''),
    ADD COLUMN goal_public boolean NOT NULL DEFAULT false;
ALTER TABLE removed_values
    DROP CONSTRAINT removed_values_field_check,
    ADD CONSTRAINT removed_values_field_check
        CHECK (field IN ('handle', 'display_name', 'bio', 'goal'));
