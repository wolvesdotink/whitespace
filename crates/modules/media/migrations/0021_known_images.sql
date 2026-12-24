-- What a list of known pictures said about a picture
-- (docs/decisions/0010-known-images.md). Written before the verdict of the
-- picture's scan, and only by a hub with such a list. Names no account and no
-- manifest.
CREATE TABLE known_images (
    content_id bytea PRIMARY KEY CHECK (octet_length(content_id) = 33),
    -- waiting: the list did not answer, the hub asks again. match: served to
    -- nobody. refuted: a match of which a person said that it is none.
    state text NOT NULL CHECK (state IN ('waiting', 'clear', 'match', 'refuted')),
    -- Since when it waits, or when the list answered.
    since timestamptz NOT NULL DEFAULT now(),
    -- When the hub last asked in vain, null if it did not ask yet.
    asked timestamptz,
    -- One or two of 32 bytes, for as long as the hub has to ask again.
    fingerprints bytea CHECK (octet_length(fingerprints) IN (32, 64)),
    list text,
    category text,
    exact boolean,
    CHECK ((state = 'waiting') = (fingerprints IS NOT NULL)),
    CHECK ((state IN ('match', 'refuted')) = (num_nulls(list, category, exact) = 0))
);
CREATE INDEX known_images_waiting ON known_images (asked NULLS FIRST, since) WHERE state = 'waiting';
