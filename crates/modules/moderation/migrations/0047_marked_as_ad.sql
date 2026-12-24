-- A report can say that an advertisement lacks its label, `unlabelled_ad`, and
-- a decision can mark the post or story as one, `marked_as_ad`, which stays. It
-- rests on that rule of the guidelines and withholds no content.
ALTER TABLE reports
    DROP CONSTRAINT reports_category_check,
    ADD CONSTRAINT reports_category_check CHECK (category IN (
        'violence_or_threat', 'harassment', 'hate', 'sexual_content', 'child_sexual_abuse',
        'self_harm', 'fraud', 'intellectual_property', 'privacy', 'spam', 'unlabelled_ad',
        'other'));
ALTER TABLE decisions
    DROP CONSTRAINT decisions_rule_check,
    ADD CONSTRAINT decisions_rule_check CHECK (rule IN (
        'violence_or_threat', 'harassment', 'hate', 'sexual_content', 'child_sexual_abuse',
        'self_harm', 'fraud', 'intellectual_property', 'privacy', 'spam', 'unlabelled_ad',
        'other')),
    DROP CONSTRAINT decisions_outcome_check,
    ADD CONSTRAINT decisions_outcome_check
        CHECK (outcome IN ('no_action', 'removed', 'topic_removed', 'marked_as_ad', 'warned',
                           'appeal_upheld', 'appeal_rejected')),
    DROP CONSTRAINT decisions_check,
    ADD CONSTRAINT decisions_check
        CHECK ((outcome IN ('removed', 'topic_removed', 'marked_as_ad', 'warned'))
               = (ground IS NOT NULL)),
    ADD CONSTRAINT decisions_marked_as_ad_check
        CHECK (outcome <> 'marked_as_ad'
               OR rule IS NOT DISTINCT FROM 'unlabelled_ad' AND NOT withheld
                  AND suspended_until IS NULL AND closed IS NULL);
