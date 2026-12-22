-- The kind complaint_decided: a moderator decided one of the account's
-- complaints. Its subject is the complaint id, 16 bytes, whose outcome
-- the account reads in its statements or its reports.
ALTER TABLE notifications
    DROP CONSTRAINT notifications_kind_check,
    ADD CONSTRAINT notifications_kind_check
        CHECK (kind IN ('post_removed', 'report_decided', 'comment_removed',
                        'complaint_decided')),
    ADD CONSTRAINT complaint_decided_subject
        CHECK (kind <> 'complaint_decided' OR octet_length(subject) = 16);
