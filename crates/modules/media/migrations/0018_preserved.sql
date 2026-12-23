-- What a removal as terrorist content keeps of the media of a post or a story:
-- the objects its manifest listed, and the hub's previews of those at storage
-- nodes. The hosted provider keeps the bytes a row names and serves them to
-- nobody for it. Names no account; the moderation module, whose case it is, says
-- when the rows go.
CREATE TABLE preserved (
    case_id bytea NOT NULL CHECK (octet_length(case_id) = 16),
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    preview_of bytea CHECK (octet_length(preview_of) = 33),
    PRIMARY KEY (content_id, case_id)
);
CREATE INDEX preserved_by_case ON preserved (case_id);
