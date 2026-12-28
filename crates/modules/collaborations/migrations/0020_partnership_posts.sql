-- The posts and stories that count for a partnership. kind is that of a part, 1
-- for a post and 2 for a story. published_at is a reading of the hub clock and
-- says for which month one counts. The row stays when its author deletes what it
-- names, so the side that paid sees that it is gone.
CREATE TABLE partnership_posts (
    content_id bytea PRIMARY KEY,
    request bytea NOT NULL REFERENCES requests ON DELETE CASCADE,
    author bytea NOT NULL,
    kind smallint NOT NULL CHECK (kind IN (1, 2)),
    published_at bigint NOT NULL
);
CREATE INDEX partnership_posts_by_request ON partnership_posts (request, published_at);

-- The sides that show a partnership on their own page.
CREATE TABLE partnership_pages (
    account bytea NOT NULL,
    request bytea NOT NULL REFERENCES requests ON DELETE CASCADE,
    PRIMARY KEY (account, request)
);
CREATE INDEX partnership_pages_by_request ON partnership_pages (request);
