-- What authors keep out of the collections in Explore: one post, or all of an
-- account, later ones too. No collection holds one of them. A deletion clears
-- both.
--
-- The new column has a constant default and the check is NOT VALID, so neither
-- reads the table while it is locked against every read.
ALTER TABLE posts.posts
    ADD COLUMN not_in_collections boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT posts_deleted_without_choice
        CHECK (NOT (deleted AND not_in_collections)) NOT VALID;

CREATE TABLE posts.kept_out (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16)
);
