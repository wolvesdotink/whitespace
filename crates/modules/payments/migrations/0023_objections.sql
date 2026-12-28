-- A part to which its payer objected, whose money waits for a decision:
-- section 8 of docs/decisions/0011-collaborations.md.
ALTER TABLE parts DROP CONSTRAINT parts_stage_check,
    ADD CONSTRAINT parts_stage_check
        CHECK (stage IN ('waits', 'live', 'objected', 'done', 'back'));
