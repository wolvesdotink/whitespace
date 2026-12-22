-- A case names an organisation too: its id in `organisation`, and in `page`
-- the words its page had at the case's first report, since its owners can
-- change them at any time. `content_id` is the content id of both, so a
-- report of changed words opens a case of its own. Such a case names no
-- author: a page belongs to whoever owns the organisation.
ALTER TABLE cases
    DROP CONSTRAINT cases_kind_check,
    ADD CONSTRAINT cases_kind_check
        CHECK (kind IN ('post', 'comment', 'story', 'profile', 'organisation')),
    ADD COLUMN organisation bytea CHECK (octet_length(organisation) = 16),
    ADD COLUMN page jsonb,
    ADD CONSTRAINT cases_page_check CHECK (
        (organisation IS NOT NULL) = (kind = 'organisation')
        AND (page IS NOT NULL) = (kind = 'organisation')
        AND (kind <> 'organisation' OR author IS NULL)
    );
