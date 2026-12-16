-- The display hints of posts section 10.4, kept with the verdict of each
-- object the scan accepted: the size as a viewer shows the image, after
-- the EXIF orientation, which the aspect ratio check of posts section
-- 10.5 uses, the blurhash, the dominant colour and the luminance. The
-- scan derives them from the same decode that checks the image
-- (ws-imaging's derive), so they depend on the same four things as the
-- verdict and name no account and no manifest, as the verdict does.
--
-- The rows kept before hold no hints: the scanners of revisions 1 and 2
-- did not derive them. They are removed, and the scanner's revision is now 3, so
-- a registration scans those objects again. A manifest accepted before
-- this migration keeps its acceptance, and its objects have no hints
-- until the creator registers it, or another manifest that lists them,
-- again: that scans them. Until then the posts module refuses a post that
-- names it with media_not_scanned.
DELETE FROM scanned_objects;

ALTER TABLE scanned_objects
    ADD COLUMN width integer CHECK (width > 0),
    ADD COLUMN height integer CHECK (height > 0),
    ADD COLUMN blurhash text CHECK (octet_length(blurhash) BETWEEN 6 AND 64),
    ADD COLUMN dominant_colour bytea CHECK (octet_length(dominant_colour) = 3),
    ADD COLUMN luminance smallint CHECK (luminance BETWEEN 0 AND 1000),
    -- The order in which verdicts were kept. When scanners of two versions
    -- accepted the same object, the hints of the later one are served.
    ADD COLUMN kept bigint GENERATED ALWAYS AS IDENTITY,
    -- An accepted verdict has every hint, a refused one none.
    ADD CHECK (CASE WHEN verdict = 'accepted'
        THEN num_nulls(width, height, blurhash, dominant_colour, luminance) = 0
        ELSE num_nonnulls(width, height, blurhash, dominant_colour, luminance) = 0 END);
-- The primary key's index serves the lookup of an object's hints by its
-- content id, size and media type.

