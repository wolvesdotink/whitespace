-- A case names a comment too: its writer in `author`, the comment id in
-- `content_id`, and the post it stands under in `post_id`, through which a
-- moderator's client finds it. A case of a post leaves `post_id` null, as
-- every case stored before does, since its `content_id` is the post id.
ALTER TABLE cases DROP CONSTRAINT cases_kind_check;
ALTER TABLE cases
    ADD CONSTRAINT cases_kind_check CHECK (kind IN ('post', 'comment')),
    ADD COLUMN post_id bytea CHECK (octet_length(post_id) = 33),
    ADD CHECK ((kind = 'comment') = (post_id IS NOT NULL));
