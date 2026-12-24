-- The topics that moderators took off a post, which its author cannot give it
-- again while the decisions stand. The moderation module keeps the decisions. A
-- deletion clears them.
ALTER TABLE posts.posts ADD COLUMN topics_removed text[] NOT NULL DEFAULT '{}';
