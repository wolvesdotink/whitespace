-- Comments on posts. One row for each comment id the hub ever accepted,
-- in one of six states:
--
-- - waiting: received and signed for, not reviewed yet. Only its writer
--   sees it.
-- - published: the reviewer passed it. Everyone sees it under its post,
--   in the order of position.
-- - rephrase: the reviewer sent it back with a reason. Only its writer
--   sees it, and can send a new comment in its place.
-- - held: the reviewer kept it from publication with a reason. Only its
--   writer sees it.
-- - unreviewable: its reviews failed while the reviewer answered about
--   other comments, so the hub gave up on it. No reason: it is no
--   judgement of its manner. Only its writer sees it, and can send a new
--   comment in its place.
-- - deleted: its writer deleted it, or replaced it. The row keeps only its
--   id, its writer, its post, the post's account and its receipt time:
--   what the hub needs to refuse the comment id again, to erase the row
--   with its writer, its post or the post's author, and to order the
--   writer's export. Every other column is NULL or 0.
--
-- post_account is the post's account as the posts module answered it
-- when the comment arrived. A post id names one post and its account
-- never changes, so the copy cannot drift. It lets the erasure of the
-- author remove the comments on every post of the author after the posts
-- module has already removed the posts.
--
-- envelope is the comment exactly as the writer's device signed it,
-- record the comment record the hub media key signed when the hub
-- received it (section 7 of docs/protocol/comments.md). The hub serves
-- the record only while the comment is published.
--
-- review_attempts and review_after belong to the review (src/review.rs):
-- how many failed reviews count against the comment, and the hub clock
-- time before which no review loop asks about it. A loop claims a waiting
-- comment by moving review_after past the time its review may take.
CREATE TABLE comments (
    comment_id bytea PRIMARY KEY CHECK (octet_length(comment_id) = 33),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    post_id bytea NOT NULL CHECK (octet_length(post_id) = 33),
    post_account bytea NOT NULL CHECK (octet_length(post_account) = 16),
    state text NOT NULL
        CHECK (state IN ('waiting', 'published', 'rephrase', 'held', 'unreviewable',
                         'deleted')),
    received_at bigint NOT NULL CHECK (received_at >= 0),
    envelope bytea,
    signer_key_id bytea CHECK (octet_length(signer_key_id) = 32),
    record bytea,
    media_key_id bytea CHECK (octet_length(media_key_id) = 32),
    reason text CHECK (reason IN ('personal_attack', 'mockery', 'demeaning_language',
                                  'threat', 'sexual_remark')),
    position bigint CHECK (position > 0),
    published_at bigint CHECK (published_at >= received_at),
    replaces bytea CHECK (octet_length(replaces) = 33),
    review_attempts integer NOT NULL DEFAULT 0 CHECK (review_attempts >= 0),
    review_after bigint NOT NULL DEFAULT 0,
    CHECK ((state = 'deleted') = (envelope IS NULL)),
    CHECK ((envelope IS NULL) = (signer_key_id IS NULL)),
    CHECK ((envelope IS NULL) = (record IS NULL)),
    CHECK ((envelope IS NULL) = (media_key_id IS NULL)),
    CHECK ((state IN ('rephrase', 'held')) = (reason IS NOT NULL)),
    CHECK ((state = 'published') = (position IS NOT NULL)),
    CHECK ((state = 'published') = (published_at IS NOT NULL)),
    CHECK (state <> 'deleted' OR replaces IS NULL),
    CHECK (state <> 'deleted' OR (review_attempts = 0 AND review_after = 0))
);

-- The published comments of a post, oldest first: the public read.
CREATE UNIQUE INDEX comments_published_by_post ON comments (post_id, position)
    WHERE state = 'published';

-- A writer's comments, oldest first: the export and the erasure of the
-- writer. And the writer's comments that are not published, newest first:
-- the writer's list.
CREATE INDEX comments_by_account ON comments (account, received_at, comment_id);
CREATE INDEX comments_unpublished_by_account
    ON comments (account, received_at DESC, comment_id DESC)
    WHERE state IN ('waiting', 'rephrase', 'held', 'unreviewable');

-- The review queue. A claim reads every due row to take turns across
-- accounts.
CREATE INDEX comments_waiting ON comments (review_after, received_at, comment_id)
    WHERE state = 'waiting';

-- The removal of a post's comments, and of the comments on an author's
-- posts.
CREATE INDEX comments_by_post ON comments (post_id);
CREATE INDEX comments_by_post_account ON comments (post_account);

-- One row for each post with a published comment. last_position is the
-- last position given out under the post. The review takes this row
-- with SELECT ... FOR UPDATE, after inserting it if it is missing, gives
-- the next position and holds the row until it commits. So the comments
-- of one post commit in the order of their positions, and a reader that
-- sees position n sees every position below n.
CREATE TABLE commented_posts (
    post_id bytea PRIMARY KEY CHECK (octet_length(post_id) = 33),
    post_account bytea NOT NULL CHECK (octet_length(post_account) = 16),
    last_position bigint NOT NULL DEFAULT 0 CHECK (last_position >= 0)
);

CREATE INDEX commented_posts_by_post_account ON commented_posts (post_account);
