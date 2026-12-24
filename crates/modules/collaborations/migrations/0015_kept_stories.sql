-- The kept version of a story that ran.

-- A story ends after a day, so the draft that the other side approved stays in
-- its place, with its manifest and without its mention, until the hub forgets it.
-- live_at counts for it.
ALTER TABLE drafts
    DROP CONSTRAINT drafts_live_check,
    ADD CONSTRAINT drafts_live_check
        CHECK (live_at IS NULL OR envelope IS NULL OR kind = 2);
