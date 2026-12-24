-- A case about a profile or a page keeps the content id of the picture it
-- showed at the case's first report, and a removal can name it. The media
-- module keeps the bytes while the case needs them.
ALTER TABLE cases
    ADD COLUMN picture bytea CHECK (octet_length(picture) = 33),
    ADD CONSTRAINT cases_picture_kind_check
        CHECK (picture IS NULL OR kind IN ('profile', 'organisation', 'project'));
CREATE INDEX cases_by_picture ON cases (picture) WHERE picture IS NOT NULL;
ALTER TABLE decisions
    DROP CONSTRAINT decisions_fields_check,
    ADD CONSTRAINT decisions_fields_check
        CHECK (fields <@ ARRAY['handle', 'display_name', 'bio', 'goal', 'links', 'title',
                               'legal_notice', 'picture']);
