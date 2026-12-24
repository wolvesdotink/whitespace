-- The kinds website_unproven and verification_ended: the hub found no code at
-- the website of an organisation the account owns, or took its verification
-- back. The subject is the organisation's id. They join whatever kinds the
-- constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''website_unproven'', ''verification_ended''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
