-- The kind of a paid part that was published. Its subject is the id of the request,
-- 16 bytes, the key of the part, 32, and until when the side that paid can object,
-- 8, so each part has one. It joins whatever kinds the constraints name.
DO $$
BEGIN
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check,
                 ADD CONSTRAINT notifications_kind_check
                     CHECK (%s OR kind = ''part_live'')',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_kind_check');
    EXECUTE (
        SELECT format('ALTER TABLE notifications DROP CONSTRAINT notifications_subject,
                 ADD CONSTRAINT notifications_subject
                     CHECK (CASE WHEN kind = ''part_live''
                                 THEN octet_length(subject) = 56 ELSE %s END)',
            pg_get_expr(conbin, conrelid))
        FROM pg_constraint
        WHERE conrelid = 'notifications'::regclass AND conname = 'notifications_subject');
END $$;
