-- A decision can take the place off a post, which stays: `area` says which. As
-- for a topic it rests on a rule of the guidelines and withholds no content.
ALTER TABLE decisions
    ADD COLUMN area text,
    DROP CONSTRAINT decisions_outcome_check,
    ADD CONSTRAINT decisions_outcome_check
        CHECK (outcome IN ('no_action', 'removed', 'topic_removed', 'area_removed',
                           'marked_as_ad', 'warned', 'appeal_upheld', 'appeal_rejected')),
    DROP CONSTRAINT decisions_check,
    ADD CONSTRAINT decisions_check
        CHECK ((outcome IN ('removed', 'topic_removed', 'area_removed', 'marked_as_ad', 'warned'))
               = (ground IS NOT NULL)),
    ADD CONSTRAINT decisions_area_check
        CHECK ((outcome = 'area_removed') = (area IS NOT NULL)
               AND (area IS NULL OR rule IS NOT NULL AND suspended_until IS NULL AND closed IS NULL));
