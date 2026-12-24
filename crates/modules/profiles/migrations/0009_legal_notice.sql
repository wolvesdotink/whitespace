-- Who answers for what a person publishes, in their own words.
ALTER TABLE profiles ADD COLUMN legal_notice text CHECK (legal_notice <> '');
ALTER TABLE removed_values
    DROP CONSTRAINT removed_values_field_check,
    ADD CONSTRAINT removed_values_field_check
        CHECK (field IN ('handle', 'display_name', 'bio', 'goal', 'links', 'title',
                         'legal_notice'));
