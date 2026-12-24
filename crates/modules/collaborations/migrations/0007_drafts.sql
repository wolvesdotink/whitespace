-- The drafts of the parts of terms that hold.

-- One row for each draft that a side submitted. content_id is the id of the
-- signed envelope. part names the part by its words, the hash of kind, side,
-- last day and text, and nth which one of several with the same words, from 0:
-- a new version of the terms that keeps a part keeps its drafts. number counts
-- the drafts of a part from 1. side is who delivers it. envelope holds the
-- exact bytes, manifest_id the media manifest they name. Times are readings of
-- the hub clock, last_day the day of the part since 1970-01-01.
CREATE TABLE drafts (
    content_id bytea PRIMARY KEY CHECK (octet_length(content_id) = 33),
    request bytea NOT NULL REFERENCES requests ON DELETE CASCADE,
    part bytea NOT NULL CHECK (octet_length(part) = 32),
    nth smallint NOT NULL CHECK (nth >= 0),
    number integer NOT NULL CHECK (number > 0),
    side smallint NOT NULL CHECK (side IN (1, 2)),
    last_day integer NOT NULL,
    envelope bytea,
    manifest_id bytea CHECK (octet_length(manifest_id) = 33),
    submitted_at bigint NOT NULL,
    answer_by bigint NOT NULL,
    UNIQUE (request, part, nth, number)
);

CREATE INDEX drafts_by_manifest ON drafts (manifest_id) WHERE manifest_id IS NOT NULL;
