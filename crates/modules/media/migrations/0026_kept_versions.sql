-- What moderators can play of a video or a sound on a storage node
-- (docs/decisions/0005-connect-a-node.md). The hosted provider keeps the bytes
-- of such an object for as long as it would those of a manifest it holds.
ALTER TABLE manifest_objects ADD COLUMN for_moderators boolean NOT NULL DEFAULT false;
