-- A member of staff can take a decision back that nobody's complaint reversed:
-- when, why, for the person whom it restricted, and who did. The decision stays
-- as decided.
ALTER TABLE decisions
    ADD COLUMN taken_back_at bigint CHECK (taken_back_at >= decided_at),
    ADD COLUMN take_back_reasons text CHECK (char_length(take_back_reasons) BETWEEN 1 AND 2000),
    ADD COLUMN take_back_staff bytea CHECK (octet_length(take_back_staff) = 16),
    ADD CHECK (num_nulls(taken_back_at, take_back_reasons, take_back_staff) IN (0, 3)),
    ADD CHECK (taken_back_at IS NULL
               OR outcome NOT IN ('no_action', 'appeal_upheld', 'appeal_rejected'));

-- Every decision that no longer holds, and since when: a moderator reversed it
-- on a complaint, the order it rested on fell, or a member of staff took it back.
CREATE OR REPLACE VIEW reversals AS
    SELECT case_id, decided_at AS reversed_at FROM complaints WHERE outcome = 'reversed'
    UNION ALL
    SELECT case_id, fell_at FROM decisions WHERE fell_at IS NOT NULL
    UNION ALL
    SELECT case_id, taken_back_at FROM decisions WHERE taken_back_at IS NOT NULL;
