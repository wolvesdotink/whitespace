-- A moderator can end a suspension while it runs: when, why, for the person
-- who was suspended, and who did. `suspended_until` stays as decided.
ALTER TABLE decisions
    ADD COLUMN suspension_ended_at bigint CHECK (suspension_ended_at >= decided_at),
    ADD COLUMN suspension_end_reasons text CHECK (char_length(suspension_end_reasons) BETWEEN 1 AND 2000),
    ADD COLUMN suspension_end_staff bytea CHECK (octet_length(suspension_end_staff) = 16),
    ADD CHECK (num_nulls(suspension_ended_at, suspension_end_reasons, suspension_end_staff) IN (0, 3)),
    ADD CHECK (suspension_ended_at IS NULL OR suspended_until IS NOT NULL);
