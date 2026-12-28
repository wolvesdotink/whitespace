-- The kinds of a partnership: a month is over, the next one was not charged,
-- or none follows. The subject is the id of the request. They join whatever
-- kinds the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''month_over'', ''month_not_charged'',
                         ''partnership_ended''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
