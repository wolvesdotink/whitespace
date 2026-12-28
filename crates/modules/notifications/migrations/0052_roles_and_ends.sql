-- The kinds of a role that somebody else changed, whose subject is the id of the
-- organisation or the project, and of a project that got another owner or was
-- archived, whose subject is its id. They join whatever kinds the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''organisation_role_changed'', ''project_role_changed'',
                                           ''project_passed_on'', ''project_archived''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
