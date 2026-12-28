-- The export pages every post its author deleted with the deleted ones, also one
-- that a removal withholds and not only a kept one, which is one of them.
DROP INDEX posts.posts_deleted_by_account_seq;
CREATE INDEX posts_deleted_by_account_seq ON posts.posts (account, seq)
    WHERE deleted OR delete_on_lift;
