-- The records of the social module: the follow graph.
--
-- The module knows an account only by its id. It cannot tell whether an
-- account exists, so a row here does not mean that it does.

-- One row for every account that follows or was followed. Every write
-- locks the rows of both accounts it touches, in the order of their ids
-- (SELECT ... FOR UPDATE, after inserting a row that is missing), and
-- changes the counts and the edge only while it holds both locks. So the
-- counts change in the same transaction as the edges they count.
--
-- following_count and follower_count are the exact number of rows of
-- follows with this account as follower and as followee.
-- following_issued and follower_issued are the last position given out in
-- the account's following list and in its followers list. A position only
-- grows, and it is given out under the lock of the account whose list it
-- orders, so in one list a newer follow has a larger position.
CREATE TABLE accounts (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    following_count integer NOT NULL DEFAULT 0 CHECK (following_count >= 0),
    follower_count bigint NOT NULL DEFAULT 0 CHECK (follower_count >= 0),
    following_issued bigint NOT NULL DEFAULT 0 CHECK (following_issued >= following_count),
    follower_issued bigint NOT NULL DEFAULT 0 CHECK (follower_issued >= follower_count)
);

-- One row for each follow: follower follows followee. following_position
-- orders the follower's following list, follower_position orders the
-- followee's followers list. Each list is read newest first, by position,
-- through its unique index.
CREATE TABLE follows (
    follower bytea NOT NULL REFERENCES accounts (account),
    followee bytea NOT NULL REFERENCES accounts (account),
    following_position bigint NOT NULL CHECK (following_position > 0),
    follower_position bigint NOT NULL CHECK (follower_position > 0),
    PRIMARY KEY (follower, followee),
    CHECK (follower <> followee),
    UNIQUE (follower, following_position),
    UNIQUE (followee, follower_position)
);
