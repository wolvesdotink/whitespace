-- Lifting a withholding after a moderator reversed the decision that
-- withheld the post. delete_on_lift records that the author deleted the
-- post while it was withheld: the deletion takes effect when the
-- withholding is lifted, so a reversal never brings back a post its author
-- deleted.
ALTER TABLE posts
    ADD COLUMN delete_on_lift boolean NOT NULL DEFAULT false,
    ADD CHECK (NOT delete_on_lift OR withheld_by IS NOT NULL);

-- Every case whose withholding of a post was lifted, so that a late
-- delivery of any such case's removal event withholds nothing. A post
-- holds a row for each lifted case, not only the last, since a removal
-- event can arrive after a later case was withheld and lifted too. The
-- deletion of the post removes its rows, as nothing withholds a deleted
-- post; the erasure of its account removes them with the post.
CREATE TABLE lifted (
    post_id bytea REFERENCES posts (post_id) ON DELETE CASCADE,
    case_id bytea CHECK (octet_length(case_id) = 16),
    PRIMARY KEY (post_id, case_id)
);
