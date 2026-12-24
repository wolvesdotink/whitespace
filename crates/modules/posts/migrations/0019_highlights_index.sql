-- A migration of its own, as 0015_words_indexes.sql is: building an index must
-- not hold up who reads.

-- The highlights of an account, newest first.
CREATE INDEX posts_highlights_by_account_seq ON posts.posts (account, seq DESC)
WHERE highlight;
