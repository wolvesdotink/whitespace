-- The kinds payout_bank_changed and organisation_payout_bank_changed: the money
-- of the account, or of an organisation that it owns, goes to another bank
-- account. The subject is the account whose money it is. They join whatever kinds
-- the constraint names.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind IN (''payout_bank_changed'',
                                           ''organisation_payout_bank_changed''))',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
END $$;
