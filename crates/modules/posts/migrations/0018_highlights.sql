-- Whether the post is a highlight of its author: it shows in that row of their
-- profile and nowhere else. A deletion clears it.
--
-- The new column has a constant default and the check is NOT VALID, so neither
-- reads the table while it is locked against every read.
ALTER TABLE posts.posts
    ADD COLUMN highlight boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT posts_highlight_alone CHECK (
        NOT highlight
        OR NOT deleted AND NOT on_timeline AND num_nonnulls(organisation, project, published_by) = 0
    ) NOT VALID;
