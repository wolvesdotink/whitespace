-- What the lists of a supporter and of a recipient say.

-- Why the charge last had to go back to its supporter, unless their bank
-- took it.
ALTER TABLE payments ADD COLUMN back_reason text
    CHECK (back_reason IN ('account_deleted', 'not_received', 'operator'));
