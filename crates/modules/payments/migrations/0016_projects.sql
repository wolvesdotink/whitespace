-- Support to a project: section 4 of docs/decisions/0006-money.md.

-- Whether the owner keeps the split from supporters.
ALTER TABLE splits ADD COLUMN hidden boolean NOT NULL DEFAULT false;

ALTER TABLE payments DROP CONSTRAINT payments_back_reason_check,
    ADD CONSTRAINT payments_back_reason_check
    CHECK (back_reason IN ('account_deleted', 'no_owner', 'not_received', 'operator'));
CREATE INDEX payments_project ON payments (project) WHERE project IS NOT NULL;
