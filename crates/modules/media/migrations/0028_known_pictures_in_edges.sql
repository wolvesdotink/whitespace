-- A picture inside plain edges is asked about with and without them, each up to
-- twice (docs/decisions/0010-known-images.md).
ALTER TABLE known_images DROP CONSTRAINT known_images_fingerprints_check;
ALTER TABLE known_images ADD CONSTRAINT known_images_fingerprints_check
    CHECK (octet_length(fingerprints) IN (32, 64, 96, 128));
