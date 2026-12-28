-- The places a moderator's decision took off the post, as `topics_removed` keeps
-- the topics: the author can give it none of them again. A reversal takes the id
-- out, and a deletion clears them all.
ALTER TABLE posts.posts ADD COLUMN areas_removed text[] NOT NULL DEFAULT '{}';
