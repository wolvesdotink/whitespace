-- The id of the story that ran an approved draft stays after its end: a moderator
-- can remove the story then too, and nobody gets the media of the draft.
ALTER TABLE drafts
    DROP CONSTRAINT drafts_story_check,
    ADD CONSTRAINT drafts_story_check CHECK (
        story_id IS NULL OR (kind = 2 AND live_at IS NOT NULL)
    );
