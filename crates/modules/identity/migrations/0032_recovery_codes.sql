-- The way back by mail that a code finishes: section 4 of
-- docs/decisions/0016-sign-in.md. Null for every other code. These codes have
-- a count of their own, which only the device that began the attempt can use
-- up. They go with the attempt, and the mails that bring them too.
ALTER TABLE email_codes ADD COLUMN recovery bytea REFERENCES recoveries (id) ON DELETE CASCADE;
CREATE INDEX email_codes_by_recovery ON email_codes (recovery) WHERE recovery IS NOT NULL;

-- recoveries.reminded is also 14: from that day on the attempt can finish.
