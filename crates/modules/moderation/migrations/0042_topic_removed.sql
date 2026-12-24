-- A decision can take the topic off a post, which stays: `topic` says which.
-- It rests on a rule of the guidelines and withholds no content.
ALTER TABLE decisions
    ADD COLUMN topic text,
    DROP CONSTRAINT decisions_outcome_check,
    ADD CONSTRAINT decisions_outcome_check
        CHECK (outcome IN ('no_action', 'removed', 'topic_removed', 'appeal_upheld',
                           'appeal_rejected')),
    DROP CONSTRAINT decisions_check,
    ADD CONSTRAINT decisions_check
        CHECK ((outcome IN ('removed', 'topic_removed')) = (ground IS NOT NULL)),
    ADD CONSTRAINT decisions_topic_check
        CHECK ((outcome = 'topic_removed') = (topic IS NOT NULL)
               AND (topic IS NULL OR rule IS NOT NULL AND suspended_until IS NULL AND closed IS NULL));
