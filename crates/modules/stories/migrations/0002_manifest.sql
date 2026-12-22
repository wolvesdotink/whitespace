-- The manifest id of an image story, so that the reads can ask the media
-- module for its envelope, display hints and delisted objects. A text
-- story has no manifest. The column is nullable because a deleted story
-- drops its envelope and cannot be served, so it needs no manifest id.
-- A deleted story must have no manifest id: the deletion clears it.
ALTER TABLE stories.stories ADD COLUMN manifest_id bytea CHECK (
    manifest_id IS NULL OR octet_length(manifest_id) = 33
);
ALTER TABLE stories.stories ADD CHECK (NOT deleted OR manifest_id IS NULL);

-- The media module's question before it deletes a manifest.
CREATE INDEX stories_by_manifest ON stories.stories (manifest_id) WHERE manifest_id IS NOT NULL;
