-- The moderator's choice to delist the media of a post removed as
-- illegal (section 16 of docs/protocol/storage.md). Decisions stored
-- before the choice existed delisted nothing.
ALTER TABLE decisions ADD COLUMN delist_media boolean NOT NULL DEFAULT false;
ALTER TABLE decisions ADD CHECK (NOT delist_media OR ground = 'illegal');
