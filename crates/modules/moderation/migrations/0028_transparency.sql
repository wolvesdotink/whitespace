-- The transparency numbers of a finished year as the operator published them:
-- what everybody reads, so with the small numbers left out. A year without a
-- row is not published.
CREATE TABLE transparency_years (
    year integer PRIMARY KEY,
    numbers jsonb NOT NULL,
    published_at bigint NOT NULL CHECK (published_at >= 0)
);
