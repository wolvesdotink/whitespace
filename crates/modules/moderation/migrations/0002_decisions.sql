-- Decisions: a moderator decides a case, which closes it. A closed case
-- leaves the open-case index, so a new report of the same content opens a
-- new case.
ALTER TABLE cases DROP CONSTRAINT cases_state_check;
ALTER TABLE cases ADD CONSTRAINT cases_state_check CHECK (state IN ('open', 'closed'));

-- One decision per case, with the facts article 17(3) of the Digital
-- Services Act asks a statement of reasons to hold. The moderator gives
-- the outcome, for a removal the ground and what it rests on (the law, or
-- the guideline rule), and the explanation for the person who reads it.
-- The hub adds what it knows without being told: what started the case,
-- that no automated means decided, how far the decision reaches and until
-- when, who decided and when.
CREATE TABLE decisions (
    case_id bytea PRIMARY KEY REFERENCES cases,
    outcome text NOT NULL CHECK (outcome IN ('no_action', 'removed')),
    ground text CHECK (ground IN ('illegal', 'guideline')),
    law text CHECK (char_length(law) BETWEEN 1 AND 200),
    -- The guideline rule. The report categories stand for the rules until
    -- the guideline for posts names its own.
    rule text CHECK (rule IN (
        'violence_or_threat', 'harassment', 'hate', 'sexual_content',
        'child_sexual_abuse', 'self_harm', 'fraud', 'intellectual_property',
        'privacy', 'spam', 'other'
    )),
    explanation text NOT NULL CHECK (char_length(explanation) BETWEEN 1 AND 2000),
    started_by text NOT NULL CHECK (started_by IN ('report')),
    automated boolean NOT NULL CHECK (NOT automated),
    reach text NOT NULL CHECK (reach IN ('platform')),
    -- The end of the decision's effect; none so far ends.
    ends_at bigint CHECK (ends_at IS NULL),
    staff bytea NOT NULL CHECK (octet_length(staff) = 16),
    decided_at bigint NOT NULL CHECK (decided_at >= 0),
    CHECK ((outcome = 'removed') = (ground IS NOT NULL)),
    CHECK (CASE ground
        WHEN 'illegal' THEN law IS NOT NULL AND rule IS NULL
        WHEN 'guideline' THEN rule IS NOT NULL AND law IS NULL
        ELSE law IS NULL AND rule IS NULL
    END)
);
