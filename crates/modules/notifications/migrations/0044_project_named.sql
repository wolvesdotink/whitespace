-- The kind of a project in which an organisation named the account to act for
-- it. The subject is the id of the project. It joins whatever kinds the
-- constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind = ''project_named'')',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
