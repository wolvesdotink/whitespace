-- A removal as terrorist content, a kind of illegal content of which article 6
-- of Regulation (EU) 2021/784 asks to keep what was removed.
ALTER TABLE decisions
    ADD COLUMN terrorist boolean NOT NULL DEFAULT false,
    ADD CHECK (NOT terrorist OR ground IS NOT DISTINCT FROM 'illegal');

-- What such a removal keeps, whatever becomes of the content, its author and
-- the case: a copy of the words and the signed records as they were when it was
-- decided, with who wrote them, which is why no foreign key ends it. The bytes
-- of its media are the media module's. The row goes at `until`, in seconds since
-- the Unix epoch, or when a complaint reverses the decision.
CREATE TABLE preserved (
    case_id bytea PRIMARY KEY CHECK (octet_length(case_id) = 16),
    until bigint NOT NULL,
    content jsonb NOT NULL
);
CREATE INDEX preserved_by_end ON preserved (until);
