-- The kinds of a request to work together: somebody asked the account, or the
-- other side accepted, wrote terms or signed them. The subject is the
-- request's id. They join whatever kinds the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''collaboration_requested'',
                         ''collaboration_accepted'', ''terms_written'', ''terms_signed''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
