-- The kind story_mentioned: somebody mentioned the account in a story. The
-- subject is the story id, 33 bytes. It joins whatever kinds the constraint
-- names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind = ''story_mentioned'')',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
ALTER TABLE notifications
    DROP CONSTRAINT notifications_subject,
    ADD CONSTRAINT notifications_subject
        CHECK (octet_length(subject) = CASE WHEN kind IN ('post_commented', 'comment_decided',
                                                          'story_mentioned')
                                            THEN 33 ELSE 16 END);

-- The end of a mention, which names the story alone.
CREATE INDEX notifications_by_story ON notifications (subject) WHERE kind = 'story_mentioned';
