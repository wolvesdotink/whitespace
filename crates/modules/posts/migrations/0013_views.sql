-- How often each post was viewed: a number, and nothing about who looked.
-- The table is apart from the posts, so that counting never locks or rewrites
-- a post's row. Every post has its row from its publication until its author
-- deletes it, so counting only ever updates one, and a view that arrives after
-- the deletion finds none.
CREATE TABLE posts.views (
    post_id bytea PRIMARY KEY REFERENCES posts.posts (post_id) ON DELETE CASCADE,
    views bigint NOT NULL DEFAULT 0 CHECK (views >= 0)
) WITH (fillfactor = 50);

INSERT INTO posts.views (post_id)
SELECT post_id FROM posts.posts WHERE NOT deleted AND NOT delete_on_lift;
