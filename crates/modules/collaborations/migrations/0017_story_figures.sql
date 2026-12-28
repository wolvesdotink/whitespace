-- The figures of a part that is a story.

-- story_id is the story that runs an approved draft, from its publication to its
-- end. Then the hub takes its likes and views, if the terms share them, because
-- afterwards it has none. figures_due is that end. A story that runs already is
-- not known by its id, and gets no figures.
ALTER TABLE drafts
    ADD COLUMN story_id bytea CHECK (octet_length(story_id) = 33),
    ADD CONSTRAINT drafts_story_check CHECK (
        story_id IS NULL OR (kind = 2 AND live_at IS NOT NULL AND figures_at IS NULL)
    );

CREATE UNIQUE INDEX drafts_by_story ON drafts (story_id) WHERE story_id IS NOT NULL;
