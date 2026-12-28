-- The kinds of an organisation whose root key is another one: by a planned
-- change, and by a replacement of a lost or stolen one. The subject is the id of
-- the organisation. They join whatever kinds the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''organisation_key_changed'',
                                           ''organisation_key_replaced''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
