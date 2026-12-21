-- An eighth state of a comment:
--
-- - withheld: a moderator removed it, by the decision of the case
--   withheld_by names. It keeps its envelope, record, position and
--   publication time, and withheld_hidden says whether the post's author
--   had hidden it, so a later lifting can put it back in its place and in
--   the state it had. No route serves it to anyone but its writer, at
--   /comments/withheld/{id}.
--
-- withheld_by is the case whose decision withholds the comment, and only
-- a withheld comment has one, and a withheld_hidden.
ALTER TABLE comments
    DROP CONSTRAINT comments_state,
    DROP CONSTRAINT comments_position,
    DROP CONSTRAINT comments_published_at,
    ADD COLUMN withheld_by bytea CHECK (octet_length(withheld_by) = 16),
    ADD COLUMN withheld_hidden boolean,
    ADD CONSTRAINT comments_state CHECK (
        state IN ('waiting', 'published', 'rephrase', 'held', 'unreviewable', 'hidden',
                  'withheld', 'deleted')),
    ADD CONSTRAINT comments_position CHECK (
        (state IN ('published', 'hidden', 'withheld')) = (position IS NOT NULL)),
    ADD CONSTRAINT comments_published_at CHECK (
        (state IN ('published', 'hidden', 'withheld')) = (published_at IS NOT NULL)),
    ADD CONSTRAINT comments_withheld_by CHECK ((state = 'withheld') = (withheld_by IS NOT NULL)),
    ADD CONSTRAINT comments_withheld_hidden CHECK (
        (state = 'withheld') = (withheld_hidden IS NOT NULL));
