-- The appeal state of a comment, so the writer's view says whether an
-- appeal is open or was rejected. NULL when no appeal was lodged. After
-- appeal_upheld the comment is published, so no appeal state is shown.
ALTER TABLE comments.comments ADD COLUMN appeal text;

ALTER TABLE comments.comments ADD CONSTRAINT comments_appeal_check
    CHECK (appeal IS NULL OR appeal IN ('open', 'rejected'));
