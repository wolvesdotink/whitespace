-- The pictures of pages. A page is a person, an organisation or a project, by
-- its id alone: whose it is, its own module knows. The hosted provider holds
-- the bytes of a row that is `kept` for no account.
CREATE TABLE pictures (
    seq bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    page bytea NOT NULL CHECK (octet_length(page) = 16),
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    size bigint NOT NULL CHECK (size > 0 AND size <= 131072),
    -- Who set it, for their export, until their account is deleted.
    set_by bytea CHECK (octet_length(set_by) = 16),
    -- In seconds since the Unix epoch, by the hub clock.
    set_at bigint NOT NULL,
    -- Whether the page has another picture now, or none.
    ended boolean NOT NULL DEFAULT FALSE,
    -- The moderation cases whose decisions removed it. The page never takes
    -- the same bytes again while there is one.
    removed_by bytea[] NOT NULL DEFAULT '{}',
    -- Whether the hub still has a use for the bytes.
    kept boolean NOT NULL DEFAULT TRUE,
    CHECK (ended OR kept)
);
CREATE UNIQUE INDEX pictures_now ON pictures (page) WHERE NOT ended;
CREATE INDEX pictures_by_page ON pictures (page, content_id);
CREATE INDEX pictures_by_setter ON pictures (set_by) WHERE set_by IS NOT NULL;
-- The hosted provider asks whether a row names an object it would delete.
CREATE INDEX pictures_by_content ON pictures (content_id) WHERE kept;
CREATE INDEX pictures_to_drop ON pictures (seq) WHERE ended AND kept;
