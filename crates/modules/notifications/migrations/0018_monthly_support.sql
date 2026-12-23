-- What the giver of a monthly support has to know. The subject is the id of
-- the support. The kinds join whatever the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''monthly_charge_failed'', ''monthly_ended'',
                         ''monthly_terms_changed'', ''monthly_commission_changed''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
