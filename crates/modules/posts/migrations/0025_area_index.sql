-- A migration of its own, as 0015_words_indexes.sql is: building an index must
-- not hold up who reads.

-- The posts about one place, newest first.
CREATE INDEX posts_by_area_seq ON posts.posts (area, seq DESC)
WHERE area IS NOT NULL AND NOT deleted AND withheld_by IS NULL;
