-- The kind organisation_removed: a decision removed the page of an
-- organisation the account owned then. Its subject is the case id, 16 bytes,
-- which names the statement of reasons.
ALTER TABLE notifications
    DROP CONSTRAINT notifications_kind_check,
    ADD CONSTRAINT notifications_kind_check
        CHECK (kind IN ('post_removed', 'report_decided', 'comment_removed',
                        'complaint_decided', 'story_removed', 'profile_removed',
                        'account_suspended', 'account_closed', 'organisation_removed')),
    ADD CONSTRAINT organisation_removed_subject
        CHECK (kind <> 'organisation_removed' OR octet_length(subject) = 16);
