-- Drafts that are stories.

-- kind is that of the part: 1 a post, 2 a story. mention is the opening of the
-- mention that a story was signed with, as the stories module stores it: the id
-- of the mentioned account, then the key. It goes with the signed envelope, and
-- once that account is deleted.
ALTER TABLE drafts
    ADD COLUMN kind smallint NOT NULL DEFAULT 1 CHECK (kind IN (1, 2)),
    ADD COLUMN mention bytea CHECK (octet_length(mention) = 48),
    ADD CHECK (mention IS NULL OR (kind = 2 AND envelope IS NOT NULL));
ALTER TABLE drafts ALTER COLUMN kind DROP DEFAULT;

CREATE INDEX drafts_by_mentioned ON drafts (substr(mention, 1, 16))
WHERE mention IS NOT NULL;
