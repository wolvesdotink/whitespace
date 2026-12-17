-- Likes of posts. A like is a statement the liker makes to the post's
-- author, and these two tables hold it. Nothing else of the hub records
-- the pair of liker and post: no event, no log line, no metric. A like of
-- something other than a post would get tables of its own.

-- One row for every post that someone has liked, kept when its last like
-- is taken back and removed with the post or its author. Every write of a like of the post locks this
-- row (SELECT ... FOR UPDATE, after inserting it if it is missing), and
-- changes the post's likes and the total only while it holds the lock.
--
-- author is the post's account as the posts module answered it when the
-- row was inserted. A post id names one post, and a post's account never
-- changes, so the copy cannot drift. It lets the erasure of the author
-- remove the likes of every post of the author after the posts module has
-- already removed the posts.
--
-- like_total is the exact number of rows of post_likes of the post.
-- likes_issued is the last position given out in the post's list of
-- likes. A position only grows, and it is given out under this row's
-- lock, so a newer like of the post has a larger position.
CREATE TABLE liked_posts (
    post_id bytea PRIMARY KEY CHECK (octet_length(post_id) = 33),
    author bytea NOT NULL CHECK (octet_length(author) = 16),
    like_total bigint NOT NULL DEFAULT 0 CHECK (like_total >= 0),
    likes_issued bigint NOT NULL DEFAULT 0 CHECK (likes_issued >= like_total)
);

-- The erasure of an author finds the author's posts through this index.
CREATE INDEX liked_posts_by_author ON liked_posts (author, post_id);

-- One row for each like: liker likes post_id. position orders the post's
-- list of likes, newest first, through the unique index. The primary key
-- answers whether an account likes a post, and reads one account's likes
-- for the export and for its erasure.
CREATE TABLE post_likes (
    liker bytea NOT NULL CHECK (octet_length(liker) = 16),
    post_id bytea NOT NULL REFERENCES liked_posts (post_id),
    position bigint NOT NULL CHECK (position > 0),
    PRIMARY KEY (liker, post_id),
    UNIQUE (post_id, position)
);
