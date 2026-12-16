-- The verdicts of step 3 of the publish gate of section 8: the scan of an
-- object, after the hub fetched it from the hosted provider and verified
-- it against its content id and size (steps 1 and 2). A verdict depends
-- only on the bytes, the media type the entry declares and the scanner
-- with its limits, so it is kept under those and holds for every entry
-- with the same four, at any later time. It names no account and no
-- manifest. A scanner of another version finds no verdict and scans
-- again. src/scan.rs says more.
--
-- It replaces checked_objects, which recorded steps 1 and 2 alone: an
-- object is now fetched to be scanned, so a verification without a
-- verdict no longer saves a fetch.
DROP TABLE checked_objects;

CREATE TABLE scanned_objects (
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    size bigint NOT NULL CHECK (size > 0),
    media_type integer NOT NULL CHECK (media_type > 0 AND media_type <= 65535),
    scanner text NOT NULL CHECK (octet_length(scanner) BETWEEN 1 AND 1024),
    verdict text NOT NULL CHECK (verdict IN (
        'accepted',
        'media_type_not_supported',
        'image_type_mismatch',
        'image_over_limit',
        'image_truncated',
        'image_trailing_data',
        'image_malformed',
        'image_unsupported_orientation',
        'image_location_metadata',
        'image_personal_metadata'
    )),
    PRIMARY KEY (content_id, size, media_type, scanner)
);
