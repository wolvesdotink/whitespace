-- A feed reads each followed organisation and project down to the page's size,
-- and keeps one page of them all, as 0030_timeline_index_only.sql says of the
-- timelines. These indexes hold the two columns that the read checks, so it
-- fetches no row that the page does not show.
--
-- A withheld post stays in them, in contrast to posts_by_timeline_seq: the
-- deletion of an organisation or a project, and an author who leaves a project,
-- change such a post too, and find it here. A deleted post is in neither, by
-- posts_deleted_unplaced. `deleted` is here because every read that shows posts
-- asks for it and does not lean on that constraint.
--
-- The old indexes go last, for the reason there.
CREATE INDEX posts_by_organisation_seq_alone
    ON posts.posts (organisation, seq DESC) INCLUDE (deleted, withheld_by)
    WHERE organisation IS NOT NULL;
CREATE INDEX posts_by_project_seq_alone
    ON posts.posts (project, seq DESC) INCLUDE (deleted, withheld_by)
    WHERE project IS NOT NULL;

DROP INDEX posts.posts_by_organisation_seq;
DROP INDEX posts.posts_by_project_seq;
ALTER INDEX posts.posts_by_organisation_seq_alone RENAME TO posts_by_organisation_seq;
ALTER INDEX posts.posts_by_project_seq_alone RENAME TO posts_by_project_seq;
