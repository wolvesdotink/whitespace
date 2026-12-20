-- A seventh state of a comment:
--
-- - hidden: the post's author took it out of the post's list. It keeps
--   its position and publication time, so showing it again puts it back
--   in its place. No reason: hiding is the author's choice, no judgement
--   of its manner. Only its writer sees it, and the post's author in the
--   list of what they hid.
--
-- The checks that name 'published' are dropped by what they say, since
-- the first migration left them unnamed, and come back named.
DO $$
DECLARE
    name text;
BEGIN
    FOR name IN
        SELECT conname FROM pg_constraint
        WHERE conrelid = 'comments'::regclass AND contype = 'c'
          AND pg_get_constraintdef(oid) LIKE '%''published''%'
    LOOP
        EXECUTE format('ALTER TABLE comments DROP CONSTRAINT %I', name);
    END LOOP;
END $$;

ALTER TABLE comments
    ADD CONSTRAINT comments_state CHECK (
        state IN ('waiting', 'published', 'rephrase', 'held', 'unreviewable', 'hidden',
                  'deleted')),
    ADD CONSTRAINT comments_position CHECK (
        (state IN ('published', 'hidden')) = (position IS NOT NULL)),
    ADD CONSTRAINT comments_published_at CHECK (
        (state IN ('published', 'hidden')) = (published_at IS NOT NULL));

-- The writer's list holds hidden comments too.
DROP INDEX comments_unpublished_by_account;
CREATE INDEX comments_unpublished_by_account
    ON comments (account, received_at DESC, comment_id DESC)
    WHERE state IN ('waiting', 'rephrase', 'held', 'unreviewable', 'hidden');
