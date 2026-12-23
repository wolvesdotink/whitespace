-- The kinds organisation_payout_failed, the bank returned a payout of an
-- organisation that the account owns, and organisation_login_open, somebody
-- stopped owning it who may still have a login at the payment provider. The
-- subject of both is the organisation's id. They join whatever kinds the
-- constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''organisation_payout_failed'',
                                           ''organisation_login_open''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
