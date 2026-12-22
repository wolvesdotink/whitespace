-- Posts whose author turned comments off.
--
-- A row means no new comment is accepted under the post, and a waiting
-- comment is not published until the row is gone. Published comments stay.
-- The row goes with the post or the account.
CREATE TABLE comments.closed_posts (
    post_id bytea PRIMARY KEY,
    post_account bytea NOT NULL,
    CHECK (octet_length(post_id) = 33),
    CHECK (octet_length(post_account) = 16)
);

CREATE INDEX closed_posts_by_post_account ON comments.closed_posts (post_account);
