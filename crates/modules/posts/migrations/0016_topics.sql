-- The topic its author gave a post, a word of `Topic` in src/ordering.rs, which
-- owns the list. A word that is no longer in it reads as no topic. A deletion
-- clears it.
--
-- The new column is empty and the check is NOT VALID, so neither reads the
-- table while it is locked against every read.
ALTER TABLE posts.posts
    ADD COLUMN topic text,
    ADD CONSTRAINT posts_deleted_without_topic CHECK (NOT deleted OR topic IS NULL) NOT VALID;
