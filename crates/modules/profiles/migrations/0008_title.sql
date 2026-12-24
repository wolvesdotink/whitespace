-- What a person says they are, such as their work.
ALTER TABLE profiles ADD COLUMN title text CHECK (title <> '');
ALTER TABLE removed_values
    DROP CONSTRAINT removed_values_field_check,
    ADD CONSTRAINT removed_values_field_check
        CHECK (field IN ('handle', 'display_name', 'bio', 'goal', 'links', 'title'));
