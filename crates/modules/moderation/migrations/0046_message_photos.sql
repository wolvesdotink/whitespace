-- A reported message can have a photo: what the message says of it, as its
-- reporter proved it. The sealed bytes stay where the hub's own storage holds
-- them, which keeps them while a row here names them.
ALTER TABLE messages
    -- The code of its media type (section 7.1 of docs/protocol/storage.md),
    -- for every message with a photo.
    ADD COLUMN photo_type integer CHECK (photo_type > 0),
    -- The content id of the sealed bytes, what opens them and the size of the
    -- photo itself. Null when the sender uploaded no such bytes to the hub:
    -- then no moderator can see it, and the hub keeps nobody else's bytes.
    ADD COLUMN photo bytea CHECK (octet_length(photo) = 33),
    ADD COLUMN photo_key bytea CHECK (octet_length(photo_key) = 32),
    ADD COLUMN photo_size bigint CHECK (photo_size > 0),
    ADD CHECK ((photo IS NULL) = (photo_key IS NULL) AND (photo IS NULL) = (photo_size IS NULL)),
    ADD CHECK (photo IS NULL OR photo_type IS NOT NULL);
-- The hub's storage asks whether a case needs bytes it would delete.
CREATE INDEX messages_photo ON messages (photo) WHERE photo IS NOT NULL;
