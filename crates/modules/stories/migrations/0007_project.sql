-- The project the story is in: its page and its followers' rows show it, and its
-- author's do not. One sent while the project was private is for its members
-- alone, until it ends. One that an owner or admin of the project took off it
-- shows nowhere.
ALTER TABLE stories.stories
    ADD COLUMN project bytea CHECK (octet_length(project) = 16),
    ADD COLUMN for_members boolean NOT NULL DEFAULT false,
    ADD COLUMN taken_off boolean NOT NULL DEFAULT false,
    ADD CHECK (project IS NOT NULL OR NOT (for_members OR taken_off));

CREATE INDEX stories_by_project ON stories.stories (project, published_at DESC)
WHERE project IS NOT NULL;
