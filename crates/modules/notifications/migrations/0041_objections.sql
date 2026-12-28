-- The kinds of an objection to a part: the side that paid objected, and staff
-- decided. The subject is the id of the request. They join whatever kinds the
-- constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''part_objected'', ''objection_decided''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
