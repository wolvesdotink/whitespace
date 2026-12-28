-- What an approved draft of a part with a price became, while its money can still
-- go either way.

-- While is_watched, the hub looks whether everybody can read it. A post has the id
-- of its draft, and story_id names a story until its end. gone_at is set while not
-- everybody can, and says since when.
ALTER TABLE drafts
    ADD COLUMN is_watched boolean NOT NULL DEFAULT false,
    ADD COLUMN gone_at bigint,
    ADD CONSTRAINT drafts_watched_check CHECK (
        live_at IS NOT NULL OR gone_at IS NULL AND NOT is_watched
    );

CREATE INDEX drafts_watched ON drafts (content_id) WHERE is_watched;
