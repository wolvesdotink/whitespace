-- The kind comment_removed: a moderator's decision removed one of the
-- account's comments. Its subject is the case id, 16 bytes, whose
-- statement of reasons the account reads at GET /moderation/statements.
ALTER TABLE notifications
    DROP CONSTRAINT notifications_kind_check,
    ADD CONSTRAINT notifications_kind_check
        CHECK (kind IN ('post_removed', 'report_decided', 'comment_removed')),
    ADD CONSTRAINT comment_removed_subject
        CHECK (kind <> 'comment_removed' OR octet_length(subject) = 16);
