-- The moderation case whose decision withholds the post, or NULL. A
-- withheld post keeps its envelope, record and manifest; no route serves
-- it and no other module finds it published. Lifting the decision, a later
-- change, clears the column. A deleted post is never withheld: the
-- deletion of a withheld post changes nothing.
ALTER TABLE posts
    ADD COLUMN withheld_by bytea CHECK (octet_length(withheld_by) = 16),
    ADD CHECK (NOT deleted OR withheld_by IS NULL);
