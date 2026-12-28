-- The kind post_collected: staff chose a post of the account for a collection in
-- Explore. The subject is the post id, 33 bytes. It joins whatever kinds the
-- constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind = ''post_collected'')',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
ALTER TABLE notifications
    DROP CONSTRAINT notifications_subject,
    ADD CONSTRAINT notifications_subject
        CHECK (octet_length(subject) = CASE WHEN kind IN ('post_commented', 'comment_decided',
                                                          'story_mentioned', 'post_collected')
                                            THEN 33 ELSE 16 END);
