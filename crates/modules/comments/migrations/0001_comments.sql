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
-- - unreviewable: its reviews failed while the reviewer was healthy for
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
-- review_after, failed_reviews and counted_failures belong to the review
-- (src/review.rs, whose module docs name who writes each):
-- review_after is the hub clock time before which no review loop asks
-- about the comment; a send sets it to the receipt time, and a loop claims
-- a waiting comment by moving it past the time its review may take.
-- failed_reviews counts every failed review of the comment and sets its
-- back-off; a review of a comment with none is a first review.
-- counted_failures counts the failures that count against it.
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
    review_after bigint NOT NULL DEFAULT 0,
    failed_reviews integer NOT NULL DEFAULT 0 CHECK (failed_reviews >= 0),
    counted_failures integer NOT NULL DEFAULT 0
        CHECK (counted_failures >= 0 AND counted_failures <= failed_reviews),
    CHECK ((state = 'deleted') = (envelope IS NULL)),
    CHECK ((envelope IS NULL) = (signer_key_id IS NULL)),
    CHECK ((envelope IS NULL) = (record IS NULL)),
    CHECK ((envelope IS NULL) = (media_key_id IS NULL)),
    CHECK ((state IN ('rephrase', 'held')) = (reason IS NOT NULL)),
    CHECK ((state = 'published') = (position IS NOT NULL)),
    CHECK ((state = 'published') = (published_at IS NOT NULL)),
    CHECK (state <> 'deleted' OR replaces IS NULL),
    CHECK (state <> 'deleted' OR (review_after = 0 AND failed_reviews = 0
                                  AND counted_failures = 0))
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

-- The review queue in the order comments became due. A claim reads only
-- the first due rows of it, at most the round size times the bound of
-- waiting comments per account.
CREATE INDEX comments_waiting ON comments (review_after, received_at, comment_id)
    WHERE state = 'waiting';

-- A writer's waiting comments: a send counts them against the bound.
CREATE INDEX comments_waiting_by_account ON comments (account) WHERE state = 'waiting';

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

-- The reviewer's health, shared by every review loop: per minute of the
-- hub clock (its seconds divided by 60), how many first reviews gave a
-- verdict and how many failed. A first review is one of a comment that
-- had no failed review when the round claimed it; a retry adds nothing,
-- so comments the reviewer never answers cannot hold the health down by
-- being asked again. Each round adds its first reviews to its minute's
-- row in one statement, which also deletes the rows older than the
-- review reads. A failure counts against its comment only while these
-- rows show the reviewer healthy (src/review.rs). The rows name no
-- comment, writer or post.
CREATE TABLE reviewer_health (
    minute bigint PRIMARY KEY CHECK (minute >= 0),
    verdicts bigint NOT NULL CHECK (verdicts >= 0),
    failures bigint NOT NULL CHECK (failures >= 0)
);
