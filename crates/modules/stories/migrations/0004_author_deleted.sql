-- author_deleted: the author deleted the story while a moderation case needed
-- it. It is deleted for everybody but moderators, its author's export included.
ALTER TABLE stories.stories
    ADD COLUMN author_deleted boolean NOT NULL DEFAULT false,
    ADD CHECK (NOT author_deleted OR (withheld_by IS NOT NULL AND NOT deleted));

-- What a round of the worker's task reads beside the ended stories.
CREATE INDEX stories_author_deleted ON stories.stories (published_at) WHERE author_deleted;
