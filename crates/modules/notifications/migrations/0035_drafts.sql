-- The kinds of the drafts of a request to work together: the other side
-- submitted one, approved one or asked for changes, or one waits and
-- silence is a yes a day later, which nothing sends yet. The subject is the id of
-- the request. They join whatever kinds the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''draft_submitted'', ''draft_approved'',
                         ''draft_changes_asked'', ''draft_answer_due''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
