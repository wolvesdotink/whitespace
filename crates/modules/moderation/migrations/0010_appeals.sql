-- What started a case: 'report' for a report, 'appeal' for a comment
-- appeal against the reviewer. Existing cases default to 'report', so
-- a report's INSERT need not name the column.
ALTER TABLE cases ADD COLUMN started_by text NOT NULL DEFAULT 'report';
ALTER TABLE cases ADD CONSTRAINT cases_started_by_check
    CHECK (started_by IN ('report', 'appeal'));

-- An appeal case names a comment: a post cannot be appealed.
ALTER TABLE cases ADD CONSTRAINT cases_appeal_kind_check
    CHECK (started_by <> 'appeal' OR kind = 'comment');

-- One appeal per comment, ever: a unique index on appeal cases by
-- content, so a second appeal of the same comment finds the first.
-- A report case may share the content id with a closed appeal case.
CREATE UNIQUE INDEX cases_appeal_content
    ON cases (kind, content_id) WHERE started_by = 'appeal';

-- Allow appeal outcomes. The inline check on outcome has the generated
-- name decisions_outcome_check.
ALTER TABLE decisions DROP CONSTRAINT decisions_outcome_check;
ALTER TABLE decisions ADD CONSTRAINT decisions_outcome_check
    CHECK (outcome IN ('no_action', 'removed', 'appeal_upheld', 'appeal_rejected'));

-- The original check (outcome = 'removed') = (ground IS NOT NULL) stays
-- intact: appeal outcomes have no ground, and their outcome is not
-- 'removed', so both sides are false and the check passes. A CHECK
-- cannot see the case's started_by, so the code enforces that an appeal
-- outcome is stored only for an appeal case and the reverse
-- (refuse_outcome_family in store.rs).

-- Allow 'appeal' in the decisions table's started_by.
ALTER TABLE decisions DROP CONSTRAINT decisions_started_by_check;
ALTER TABLE decisions ADD CONSTRAINT decisions_started_by_check
    CHECK (started_by IN ('report', 'appeal'));
