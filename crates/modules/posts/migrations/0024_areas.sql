-- The place its author says a post is about, an id of `Area` in crates/ws-core,
-- which owns the list. An id that is no longer in it reads as no place. The
-- table holds the current one alone, and a deletion clears it.
--
-- The new column is empty and the check is NOT VALID, so neither reads the
-- table while it is locked against every read.
ALTER TABLE posts.posts
    ADD COLUMN area text,
    ADD CONSTRAINT posts_deleted_without_area CHECK (NOT deleted OR area IS NULL) NOT VALID;
