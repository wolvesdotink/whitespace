-- How often each story was viewed: a number, and nothing about who looked, as
-- posts.views holds it for a post. A row goes with its author's deletion of
-- the story, or with the story's own row once it ended.
CREATE TABLE stories.views (
    story_id bytea PRIMARY KEY REFERENCES stories.stories (story_id) ON DELETE CASCADE,
    views bigint NOT NULL DEFAULT 0 CHECK (views >= 0)
) WITH (fillfactor = 50);

INSERT INTO stories.views (story_id)
SELECT story_id FROM stories.stories WHERE NOT deleted AND NOT author_deleted;
