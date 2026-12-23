-- The links of a profile, one to a line.
ALTER TABLE profiles ADD COLUMN links text CHECK (links <> '');
ALTER TABLE removed_values
    DROP CONSTRAINT removed_values_field_check,
    ADD CONSTRAINT removed_values_field_check
        CHECK (field IN ('handle', 'display_name', 'bio', 'goal', 'links'));
