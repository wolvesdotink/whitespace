-- A migration of its own: building an index holds up who publishes, and must
-- not hold up who reads, as the lock of the new column does.

-- The posts with a word. Whatever nobody finds is not in it.
CREATE INDEX posts_by_words ON posts.posts USING gin (words)
WHERE words IS NOT NULL AND NOT deleted AND withheld_by IS NULL;

-- The posts whose words the worker still has to read. Empty after that.
CREATE INDEX posts_without_words ON posts.posts (seq)
WHERE words IS NULL AND NOT deleted;
