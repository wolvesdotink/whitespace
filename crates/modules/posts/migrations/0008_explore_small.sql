-- The explore sample of a hub with few posts is drawn again within the hour.
-- `period` is the minute of the draw since then: a period lasts from its draw
-- to the next one, an hour at most.

-- The publication counter when a small sample was drawn: once the counter is
-- past it, the sample may be drawn again. NULL for a sample that holds until
-- the hour ends.
ALTER TABLE posts.explore_draws ADD COLUMN small_at BIGINT;
