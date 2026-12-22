-- Derived objects: what the hub made from an original of a manifest, such
-- as the segments and playlists of a video (section 9 of
-- docs/protocol/storage.md). They are rows of manifest_objects beside the
-- manifest's own, so the same leases keep them, the same renewals find
-- them lost, and they end with the manifest.
ALTER TABLE manifest_objects
    -- The original of the same manifest that a derived object was made
    -- from, or NULL for an object the manifest lists.
    ADD COLUMN source bytea CHECK (octet_length(source) = 33),
    -- On an original: the derivation the hub signed for it (section 9.2),
    -- whose objects are the rows with this original as their source.
    ADD COLUMN derivation bytea,
    ADD CHECK (derivation IS NULL OR (role = 1 AND source IS NULL)),
    -- A derivation has up to 2048 objects, listed after the manifest's own.
    DROP CONSTRAINT manifest_objects_position_check,
    ADD CONSTRAINT manifest_objects_position_check
        CHECK (position >= 0 AND (source IS NOT NULL OR position < 64));

-- Delisting an original finds every object derived from it, on every
-- manifest.
CREATE INDEX manifest_objects_by_source ON manifest_objects (source)
    WHERE source IS NOT NULL;
