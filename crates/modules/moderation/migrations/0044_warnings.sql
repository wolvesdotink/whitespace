-- A case of messages ends in a warning, `warned`: nothing is withheld, and it
-- has the ground, and the law or the rule, of a removal. `messages` holds the
-- places in the case of the messages it is about, and is empty for every
-- other decision.
ALTER TABLE decisions
    DROP CONSTRAINT decisions_outcome_check,
    ADD CONSTRAINT decisions_outcome_check
        CHECK (outcome IN ('no_action', 'removed', 'topic_removed', 'warned', 'appeal_upheld',
                           'appeal_rejected')),
    DROP CONSTRAINT decisions_check,
    ADD CONSTRAINT decisions_check
        CHECK ((outcome IN ('removed', 'topic_removed', 'warned')) = (ground IS NOT NULL)),
    ADD COLUMN messages smallint[] NOT NULL DEFAULT '{}',
    ADD CHECK ((outcome = 'warned') = (messages <> '{}'));
