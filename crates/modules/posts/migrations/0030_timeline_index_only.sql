-- A feed reads the timeline of each followed account down to the page's size,
-- and keeps one page of them all. This index answers that read alone: it holds
-- every column that the read names, and no row that it passes over. Before, the
-- read fetched each row, most of them for nothing.
--
-- The key stays an expression, for the reason in 0011_timelines.sql. Postgres
-- reads an index alone only if it also holds the columns in the expression.
--
-- The old index goes last: dropping it holds up who reads, and building the new
-- one holds up only who publishes.
CREATE INDEX posts_by_timeline_seq_alone
    ON posts.posts ((CASE WHEN on_timeline THEN account END), seq DESC)
    INCLUDE (account, on_timeline)
    WHERE NOT deleted AND withheld_by IS NULL;

-- Postgres reads an index alone only for pages that a vacuum has seen since
-- their last change. New posts are the ones a feed asks for, and by default a
-- table that only grows waits for a fifth more rows. A hundredth is a vacuum of
-- the new pages and nothing else.
ALTER TABLE posts.posts SET (autovacuum_vacuum_insert_scale_factor = 0.01);

DROP INDEX posts.posts_by_timeline_seq;
ALTER INDEX posts.posts_by_timeline_seq_alone RENAME TO posts_by_timeline_seq;
