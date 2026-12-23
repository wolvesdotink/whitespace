-- A case names a project too, by its id in `project` and the words of its page,
-- as one of an organisation does.
ALTER TABLE cases
    DROP CONSTRAINT cases_kind_check,
    ADD CONSTRAINT cases_kind_check
        CHECK (kind IN ('post', 'comment', 'story', 'profile', 'organisation', 'project')),
    ADD COLUMN project bytea CHECK (octet_length(project) = 16),
    DROP CONSTRAINT cases_page_check,
    ADD CONSTRAINT cases_page_check CHECK (
        (organisation IS NOT NULL) = (kind = 'organisation')
        AND (project IS NOT NULL) = (kind = 'project')
        AND (page IS NOT NULL) = (kind IN ('organisation', 'project'))
        AND (kind NOT IN ('organisation', 'project') OR author IS NULL)
    );
CREATE INDEX cases_by_project ON cases (project) WHERE project IS NOT NULL;
