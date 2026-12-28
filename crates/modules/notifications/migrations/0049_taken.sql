-- The kinds of a website that another organisation took over, whose subject is the
-- organisation that lost it, and of a post or story that was taken off a page.
-- The subject of these is the id of the content, 33 bytes, and then that of the
-- page, so a post has one for each page. They join whatever kinds the
-- constraints name.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''website_taken'', ''post_off_organisation'',
                                           ''post_off_project'', ''story_off_project''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_subject,
                 ADD CONSTRAINT notifications_subject
                     CHECK (CASE WHEN kind IN (''post_off_organisation'', ''post_off_project'',
                                               ''story_off_project'')
                                 THEN octet_length(subject) = 49 ELSE %s END)',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_subject');
END $$;
