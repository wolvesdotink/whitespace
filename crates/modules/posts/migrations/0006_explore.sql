-- The explore sample: one row per drawn period, and the sample's posts
-- by position. The hub draws a period once, stores the sample, and reads
-- pages of the stored rows.

-- An index for the explore draw: recent posts that the hub serves,
-- scanned by published_at to read a time window without touching the
-- whole table.
CREATE INDEX posts_by_published_at ON posts.posts (published_at DESC)
WHERE NOT deleted AND withheld_by IS NULL;

-- One row per drawn period, keyed by the period number. INSERT ... ON
-- CONFLICT DO NOTHING makes a second draw of the same period a no-op,
-- and an advisory lock serialises the first two requests.
CREATE TABLE posts.explore_draws (
    period BIGINT PRIMARY KEY
);

-- The posts of a drawn sample, in the order the draw chose. A page
-- reads a range of positions and joins to the posts table by post_id.
CREATE TABLE posts.explore_sample (
    period   BIGINT  NOT NULL REFERENCES posts.explore_draws ON DELETE CASCADE,
    position INTEGER NOT NULL,
    post_id  BYTEA   NOT NULL,
    PRIMARY KEY (period, position)
);
