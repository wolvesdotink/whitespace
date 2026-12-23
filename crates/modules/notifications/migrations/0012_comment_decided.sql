-- What became of a comment of the account: the review did not publish it, or
-- a moderator decided the account's appeal. The subject is the comment id,
-- 33 bytes.
ALTER TABLE notifications
    DROP CONSTRAINT notifications_kind_check,
    DROP CONSTRAINT activity_subject,
    ADD CONSTRAINT notifications_kind_check
        CHECK (kind IN ('post_removed', 'report_decided', 'comment_removed',
                        'complaint_decided', 'story_removed', 'profile_removed',
                        'account_suspended', 'account_closed', 'organisation_removed',
                        'post_commented', 'followed', 'organisation_invited',
                        'comment_decided')),
    ADD CONSTRAINT notifications_subject
        CHECK (octet_length(subject) = CASE WHEN kind IN ('post_commented', 'comment_decided')
                                            THEN 33 ELSE 16 END);
