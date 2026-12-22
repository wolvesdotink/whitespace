-- The explore sample: one row per drawn period, and the sample's posts
-- by position. The hub draws a period once, stores the sample, and reads
-- pages of the stored rows.

-- An index for the explore draw: recent posts that the hub serves,
-- scanned by published_at to read a time window without touching the
-- whole table.
CREATE INDEX posts_by_published_at ON posts.posts (published_at DESC)
WHERE NOT deleted AND withheld_by IS NULL;

-- One row per drawn period, keyed by the period number. The advisory
-- lock serialises the first two requests of a period.
CREATE TABLE posts.explore_draws (
    period BIGINT PRIMARY KEY
);

-- The posts of a drawn sample, in the order the draw chose. A page
-- reads a range of positions and joins to the posts table by post_id.
-- The foreign key cascades deletions: when a post is deleted from
-- posts.posts, its sample rows go with it.
CREATE TABLE posts.explore_sample (
    period   BIGINT  NOT NULL REFERENCES posts.explore_draws ON DELETE CASCADE,
    position INTEGER NOT NULL,
    post_id  BYTEA   NOT NULL REFERENCES posts.posts (post_id) ON DELETE CASCADE,
    PRIMARY KEY (period, position)
);

-- The cascade from a deleted post looks its sample rows up by post_id.
CREATE INDEX explore_sample_by_post ON posts.explore_sample (post_id);
