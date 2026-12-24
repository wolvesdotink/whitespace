-- The opening of the story's mention: the id of the mentioned account and then
-- the key under which the story commits to it (stories protocol, section 7.6).
-- The hub holds it nowhere else, so that clearing it takes the name out of the
-- story. Null without a mention and once the name is gone.
ALTER TABLE stories.stories
    ADD COLUMN mention bytea CHECK (octet_length(mention) = 48),
    ADD CHECK (mention IS NULL OR NOT deleted);

-- What goes when the mentioned account is deleted, and its export.
CREATE INDEX stories_by_mentioned ON stories.stories (substr(mention, 1, 16), published_at)
WHERE mention IS NOT NULL;
