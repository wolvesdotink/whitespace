-- A report that a moderator found manifestly unfounded when they decided its
-- case of no action (article 23(2) of the Digital Services Act): what followed
-- for its reporter, until when their reports are set aside, and when a
-- complaint lifted it, after which it counts no more.
ALTER TABLE reports
    ADD COLUMN unfounded text CHECK (unfounded IN ('counted', 'warned', 'set_aside')),
    ADD COLUMN set_aside_until bigint,
    ADD COLUMN unfounded_lifted_at bigint,
    ADD CHECK ((unfounded IS NOT DISTINCT FROM 'set_aside') = (set_aside_until IS NOT NULL)),
    ADD CHECK (unfounded_lifted_at IS NULL OR unfounded IS NOT NULL);

-- A complaint of a reporter can lift that alone, while the decision stands.
ALTER TABLE complaints
    DROP CONSTRAINT complaints_outcome_check,
    ADD CONSTRAINT complaints_outcome_check
        CHECK (outcome IN ('upheld', 'reversed', 'unfounded_lifted')),
    ADD CHECK (outcome IS DISTINCT FROM 'unfounded_lifted' OR party = 'reporter');
