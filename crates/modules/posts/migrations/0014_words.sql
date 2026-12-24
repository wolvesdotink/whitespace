-- The words of the text blocks of a post, for the search. NULL: the hub
-- published the post before it kept them, and the worker still has to read
-- them from the envelope. A deletion clears them with the envelope.
--
-- The new column is empty and the check is NOT VALID, so neither reads the
-- table while it is locked against every read.
ALTER TABLE posts.posts
    ADD COLUMN words tsvector,
    ADD CONSTRAINT posts_deleted_wordless CHECK (NOT deleted OR words IS NULL) NOT VALID;
