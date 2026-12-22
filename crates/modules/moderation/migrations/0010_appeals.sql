-- What started a case: 'report' for a report, 'appeal' for a comment
-- appeal against the reviewer. Existing cases are all reports.
ALTER TABLE moderation.cases ADD COLUMN started_by text NOT NULL DEFAULT 'report';
ALTER TABLE moderation.cases ALTER COLUMN started_by DROP DEFAULT;
ALTER TABLE moderation.cases ADD CONSTRAINT cases_started_by_check
    CHECK (started_by IN ('report', 'appeal'));

-- The writer who lodged the appeal, so the deletion handler finds them.
-- NULL for report cases. Kept after account deletion as author is.
ALTER TABLE moderation.cases ADD COLUMN appellant bytea;

-- Allow appeal outcomes in the decisions table. The inline check on
-- outcome covers only report-case values; find its generated name and
-- replace it.
DO $$
DECLARE
    con_name text;
BEGIN
    SELECT conname INTO con_name
      FROM pg_constraint
     WHERE conrelid = 'moderation.decisions'::regclass
       AND contype = 'c'
       AND pg_get_constraintdef(oid) LIKE '%outcome%no_action%removed%';
    IF con_name IS NOT NULL THEN
        EXECUTE format('ALTER TABLE moderation.decisions DROP CONSTRAINT %I', con_name);
    END IF;
END
$$;
ALTER TABLE moderation.decisions ADD CONSTRAINT decisions_outcome_check
    CHECK (outcome IN ('no_action', 'removed', 'appeal_upheld', 'appeal_rejected'));

-- Allow appeal outcomes in the ground check too: appeal decisions have
-- no ground.
DO $$
DECLARE
    con_name text;
BEGIN
    SELECT conname INTO con_name
      FROM pg_constraint
     WHERE conrelid = 'moderation.decisions'::regclass
       AND contype = 'c'
       AND pg_get_constraintdef(oid) LIKE '%removed%ground IS NOT NULL%';
    IF con_name IS NOT NULL THEN
        EXECUTE format('ALTER TABLE moderation.decisions DROP CONSTRAINT %I', con_name);
    END IF;
END
$$;
ALTER TABLE moderation.decisions ADD CONSTRAINT decisions_outcome_ground_check
    CHECK (
        (outcome = 'removed') = (ground IS NOT NULL)
        OR outcome IN ('appeal_upheld', 'appeal_rejected')
    );
