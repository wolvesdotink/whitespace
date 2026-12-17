-- The media manifest a post names (section 10 of docs/protocol/posts.md),
-- copied from its envelope at publication, or NULL for a post without
-- media. The envelope stays the record of what the creator signed; this
-- column lets a read find the manifest's receipt and hints without
-- parsing every envelope, and lets the media module ask whether a post
-- the hub serves names a manifest before it deletes one (ManifestUsers of
-- ws-core). A deletion clears it with the envelope.
ALTER TABLE posts
    ADD COLUMN manifest_id bytea CHECK (octet_length(manifest_id) = 33),
    ADD CHECK (NOT deleted OR manifest_id IS NULL);

-- The media module's question before it deletes a manifest.
CREATE INDEX posts_by_manifest ON posts (manifest_id) WHERE manifest_id IS NOT NULL;
