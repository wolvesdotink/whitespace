-- What started a case: 'report' for a report, 'appeal' for a comment
-- appeal against the reviewer. Existing cases default to 'report', so
-- a report's INSERT need not name the column.
ALTER TABLE cases ADD COLUMN started_by text NOT NULL DEFAULT 'report';
ALTER TABLE cases ADD CONSTRAINT cases_started_by_check
    CHECK (started_by IN ('report', 'appeal'));

-- The writer who lodged the appeal, so the deletion handler finds them.
-- NULL for report cases. Kept after account deletion as author is.
ALTER TABLE cases ADD COLUMN appellant bytea;

-- Allow appeal outcomes. The inline check on outcome has the generated
-- name decisions_outcome_check.
ALTER TABLE decisions DROP CONSTRAINT decisions_outcome_check;
ALTER TABLE decisions ADD CONSTRAINT decisions_outcome_check
    CHECK (outcome IN ('no_action', 'removed', 'appeal_upheld', 'appeal_rejected'));

-- Allow appeal outcomes to have no ground. The table-level check on
-- outcome and ground has the generated name decisions_check.
ALTER TABLE decisions DROP CONSTRAINT decisions_check;
ALTER TABLE decisions ADD CONSTRAINT decisions_outcome_ground_check
    CHECK (
        outcome IN ('appeal_upheld', 'appeal_rejected')
        OR (outcome = 'removed') = (ground IS NOT NULL)
    );

-- Allow 'appeal' in the decisions table's started_by.
ALTER TABLE decisions DROP CONSTRAINT decisions_started_by_check;
ALTER TABLE decisions ADD CONSTRAINT decisions_started_by_check
    CHECK (started_by IN ('report', 'appeal'));
