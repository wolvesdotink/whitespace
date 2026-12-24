-- Likes of stories, in the tables of the likes of posts. A content id names a
-- post or a story and never both, so post_id holds the id of either, here and
-- in liked_posts.
--
-- story says which of the two a like is of.
ALTER TABLE post_likes ADD COLUMN story boolean NOT NULL DEFAULT false;

-- Reads one account's likes of stories in the order of their ids, without
-- passing its likes of posts.
CREATE INDEX story_likes_by_liker ON post_likes (liker, post_id) WHERE story;
