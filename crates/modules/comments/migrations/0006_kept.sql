-- kept_as: the comment is gone, with a moderation case that still needs it.
-- What everybody but moderators sees of it: a 'deleted' one, by its writer,
-- or 'gone', with the post it stood under.
ALTER TABLE comments.comments
    ADD COLUMN kept_as text,
    ADD CONSTRAINT comments_kept_as CHECK (
        kept_as IS NULL OR (kept_as IN ('deleted', 'gone') AND state = 'withheld'));

CREATE INDEX comments_kept ON comments.comments (comment_id) WHERE kept_as IS NOT NULL;
