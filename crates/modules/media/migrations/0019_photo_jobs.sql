-- The photos of posts that wait for their smaller versions, a row for each
-- manifest. A photo that is done, or gets none, has no row.
-- src/store/photos.rs says more.
CREATE TABLE photo_jobs (
    manifest_id bytea NOT NULL REFERENCES manifests (manifest_id) ON DELETE CASCADE,
    original    bytea NOT NULL CHECK (octet_length(original) = 33),
    -- How many jobs began and did not say how they ended.
    tries       integer NOT NULL DEFAULT 0 CHECK (tries >= 0),
    -- When the next job may begin. The latest goes first.
    free_at     timestamptz NOT NULL,
    claim       uuid,
    PRIMARY KEY (manifest_id, original)
);
CREATE INDEX photo_jobs_by_time ON photo_jobs (free_at);

-- The photos that were posted before. They come after every new one, the
-- newest first.
INSERT INTO photo_jobs (manifest_id, original, free_at)
SELECT manifest_id, o.content_id, to_timestamp(m.received_at)
FROM manifest_objects o JOIN manifests m USING (manifest_id) JOIN leases l USING (manifest_id)
WHERE o.role = 1 AND o.source IS NULL AND o.media_type = 1
  AND m.envelope IS NOT NULL AND m.expires_at IS NULL AND l.renew AND NOT l.kept
ON CONFLICT DO NOTHING;
