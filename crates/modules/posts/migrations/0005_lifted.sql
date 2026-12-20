-- Lifting a withholding after a moderator reversed the decision that
-- withheld the post. lifted_by names the last case whose withholding was
-- lifted, so that a late delivery of that case's removal event withholds
-- nothing. delete_on_lift records that the author deleted the post while
-- it was withheld: the deletion takes effect when the withholding is
-- lifted, so a reversal never brings back a post its author deleted.
ALTER TABLE posts
    ADD COLUMN lifted_by bytea CHECK (octet_length(lifted_by) = 16),
    ADD COLUMN delete_on_lift boolean NOT NULL DEFAULT false,
    ADD CHECK (NOT delete_on_lift OR withheld_by IS NOT NULL);
