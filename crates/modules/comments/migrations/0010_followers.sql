-- Comments of followers under a post whose comments are otherwise off.
--
-- A hub that does not know the column takes such a post for one whose
-- comments are off, so it lets nobody in whom the author left out.
ALTER TABLE comments.closed_posts
    ADD COLUMN open_to_followers boolean NOT NULL DEFAULT false;
