-- A removal on the ground `illegal` can close the author's account instead
-- of suspending it, and says what that rests on: an earlier suspension, or
-- content so grave that no warning is due. As with `suspended_until`,
-- whether the account is closed now is the identity module's.
ALTER TABLE decisions
    ADD COLUMN closed text CHECK (closed IN ('after_suspension', 'grave')),
    ADD CHECK (closed IS NULL OR (ground IS NOT DISTINCT FROM 'illegal' AND suspended_until IS NULL));
