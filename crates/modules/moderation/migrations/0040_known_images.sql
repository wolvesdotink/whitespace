-- The pictures of a case's post or story that a list of known pictures of child
-- abuse knows (docs/decisions/0010-known-images.md), and what the list said when
-- the hub withheld the content for the case.
CREATE TABLE known_images (
    case_id bytea NOT NULL REFERENCES cases,
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    list text NOT NULL,
    category text NOT NULL,
    exact boolean NOT NULL,
    -- In seconds since the Unix epoch.
    held_at bigint NOT NULL,
    PRIMARY KEY (case_id, content_id)
);

ALTER TABLE cases DROP CONSTRAINT cases_started_by_check;
ALTER TABLE cases ADD CONSTRAINT cases_started_by_check
    CHECK (started_by IN ('report', 'appeal', 'order', 'scan'));
ALTER TABLE decisions DROP CONSTRAINT decisions_started_by_check;
ALTER TABLE decisions ADD CONSTRAINT decisions_started_by_check
    CHECK (started_by IN ('report', 'appeal', 'order', 'scan'));
