-- The posts on an author's timeline, for their page and the feeds of their
-- followers, which posts_by_account_seq would lead past every post the author
-- keeps off it. That one stays for the author's own list, the export and the
-- deletion of the account.
--
-- The key is an expression, so that no other index can answer for it: Postgres
-- knows how many posts of the hub are off a timeline, not how many of one
-- author, and would take either index.
CREATE INDEX posts_by_timeline_seq
    ON posts.posts ((CASE WHEN on_timeline THEN account END), seq DESC)
    WHERE NOT deleted;
