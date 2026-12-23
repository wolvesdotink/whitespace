-- An organisation receives money: section 7 of docs/decisions/0006-money.md.
-- Its account is the payee, and one of its owners made the statement.
ALTER TABLE payees
    ADD COLUMN organisation boolean NOT NULL DEFAULT false,
    -- NULL once that owner's account is deleted, or the organisation's.
    ADD COLUMN stated_by bytea,
    ADD CHECK (stated_by IS NULL OR (organisation AND account IS NOT NULL));
CREATE INDEX payees_stated_by ON payees (stated_by) WHERE stated_by IS NOT NULL;
