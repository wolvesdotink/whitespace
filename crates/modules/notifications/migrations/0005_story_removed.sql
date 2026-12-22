-- The kind story_removed: a decision removed one of the account's stories.
-- Its subject is the case id, 16 bytes, which names the statement of
-- reasons.
ALTER TABLE notifications
    DROP CONSTRAINT notifications_kind_check,
    ADD CONSTRAINT notifications_kind_check
        CHECK (kind IN ('post_removed', 'report_decided', 'comment_removed',
                        'complaint_decided', 'story_removed')),
    ADD CONSTRAINT story_removed_subject
        CHECK (kind <> 'story_removed' OR octet_length(subject) = 16);
