-- The kind account_closed: a decision closed the account. Its subject is
-- the case id, 16 bytes, which names the statement of reasons.
ALTER TABLE notifications
    DROP CONSTRAINT notifications_kind_check,
    ADD CONSTRAINT notifications_kind_check
        CHECK (kind IN ('post_removed', 'report_decided', 'comment_removed',
                        'complaint_decided', 'story_removed', 'profile_removed',
                        'account_suspended', 'account_closed')),
    ADD CONSTRAINT account_closed_subject
        CHECK (kind <> 'account_closed' OR octet_length(subject) = 16);
