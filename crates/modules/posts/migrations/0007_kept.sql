-- kept: the author deleted the post while a moderation case needed it. It is
-- deleted for everybody but moderators, its author's export included.
ALTER TABLE posts.posts
    ADD COLUMN kept boolean NOT NULL DEFAULT false,
    ADD CHECK (NOT kept OR delete_on_lift);

-- What a round of the task that deletes such posts reads.
CREATE INDEX posts_delete_on_lift ON posts.posts (post_id) WHERE delete_on_lift;

-- The export pages the kept posts with the deleted ones.
DROP INDEX posts.posts_deleted_by_account_seq;
CREATE INDEX posts_deleted_by_account_seq ON posts.posts (account, seq) WHERE deleted OR kept;
