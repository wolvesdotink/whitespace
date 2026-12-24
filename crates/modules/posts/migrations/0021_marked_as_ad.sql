-- Whether a moderator found that the post is an advertisement without its
-- author's label, so that the hub says so beside it. The moderation module
-- keeps the decision. A deletion clears it.
--
-- The new column has a constant default and the check is NOT VALID, so neither
-- reads the table while it is locked against every read.
ALTER TABLE posts.posts
    ADD COLUMN marked_as_ad boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT posts_deleted_without_mark CHECK (NOT (deleted AND marked_as_ad)) NOT VALID;
