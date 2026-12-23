-- Where a post shows besides its author's own list: at most one organisation,
-- at most one project, and its author's timeline. `placed_with` is the latest
-- signed request in which the author said so.
ALTER TABLE posts.posts
    ADD COLUMN organisation bytea CHECK (octet_length(organisation) = 16 AND organisation <> account),
    ADD COLUMN project bytea CHECK (octet_length(project) = 16),
    ADD COLUMN on_timeline boolean NOT NULL DEFAULT true,
    ADD COLUMN placed_with text,
    ADD CONSTRAINT posts_deleted_unplaced CHECK (
        NOT deleted OR num_nonnulls(organisation, project, placed_with) = 0
    );

-- The posts of one page, as posts_by_account_seq holds those of one account.
CREATE INDEX posts_by_organisation_seq ON posts.posts (organisation, seq DESC)
WHERE organisation IS NOT NULL;
CREATE INDEX posts_by_project_seq ON posts.posts (project, seq DESC)
WHERE project IS NOT NULL;
