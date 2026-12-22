-- A case names a story too: its author in `author` and the story id in
-- `content_id`. It leaves `post_id` null, as a case of a post does.
ALTER TABLE cases
    DROP CONSTRAINT cases_kind_check,
    ADD CONSTRAINT cases_kind_check CHECK (kind IN ('post', 'comment', 'story'));
