-- A migration of its own, as 0015_words_indexes.sql is: building an index must
-- not hold up who reads.

-- The posts of one topic, newest first.
CREATE INDEX posts_by_topic_seq ON posts.posts (topic, seq DESC)
WHERE topic IS NOT NULL AND NOT deleted AND withheld_by IS NULL;
