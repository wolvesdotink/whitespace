-- The kind report_decided: a moderator decided the case of the account's
-- report. Its subject is the report id, 16 bytes, which the account looks
-- up at GET /moderation/reports.
ALTER TABLE notifications
    DROP CONSTRAINT notifications_kind_check,
    ADD CONSTRAINT notifications_kind_check
        CHECK (kind IN ('post_removed', 'report_decided')),
    ADD CONSTRAINT report_decided_subject
        CHECK (kind <> 'report_decided' OR octet_length(subject) = 16);
