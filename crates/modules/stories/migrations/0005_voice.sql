-- The member who published a story of the organisation in `account`. It goes
-- with the story's bytes, and with the member's account.
ALTER TABLE stories.stories
    ADD COLUMN published_by bytea CHECK (octet_length(published_by) = 16 AND published_by <> account),
    ADD CHECK (published_by IS NULL OR NOT deleted);

-- What one member published: their export and their erasure.
CREATE INDEX stories_by_published_by ON stories.stories (published_by, published_at)
WHERE published_by IS NOT NULL;
