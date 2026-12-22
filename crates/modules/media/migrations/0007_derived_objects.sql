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

-- Which objects the hub stored as derived from which original, written
-- before the object is uploaded and never deleted, so delisting an original
-- also finds what no manifest names any more and a provider may still
-- serve. Names no account and no manifest, like the delist list.
CREATE TABLE derived_objects (
    source     bytea NOT NULL CHECK (octet_length(source) = 33),
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    PRIMARY KEY (source, content_id)
);

-- A grant asks whether its object was derived from a delisted original.
CREATE INDEX derived_objects_by_content ON derived_objects (content_id);
