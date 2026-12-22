-- The appeal state of a comment, so the writer's view says whether an
-- appeal is open or was rejected. NULL when no appeal was lodged, and
-- absent once the comment is published (after appeal_upheld). Only a
-- comment in held or rephrase state can carry an appeal.
ALTER TABLE comments.comments ADD COLUMN appeal text;

ALTER TABLE comments.comments ADD CONSTRAINT comments_appeal_check
    CHECK (appeal IS NULL OR (appeal IN ('open', 'rejected') AND state IN ('held', 'rephrase')));
