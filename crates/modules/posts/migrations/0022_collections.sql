-- The collections in Explore: a few posts that staff chose, in their order,
-- with a title and a sentence in both languages, until an end. The staff log
-- says who changed what. This keeps who changed a collection last.
CREATE TABLE posts.collections (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    -- Counted up with each change, so that nobody overwrites one they did not read.
    version integer NOT NULL CHECK (version >= 1),
    title_de text NOT NULL,
    title_en text NOT NULL,
    sentence_de text NOT NULL,
    sentence_en text NOT NULL,
    started_at bigint NOT NULL CHECK (started_at >= 0),
    ends_at bigint NOT NULL CHECK (ends_at >= started_at),
    changed_by bytea NOT NULL CHECK (octet_length(changed_by) = 16)
);

CREATE INDEX collections_by_end ON posts.collections (ends_at);

-- What is in them. The deletion of a post takes its rows along.
CREATE TABLE posts.collection_posts (
    collection bytea NOT NULL REFERENCES posts.collections (id) ON DELETE CASCADE,
    post_id bytea NOT NULL REFERENCES posts.posts (post_id) ON DELETE CASCADE,
    position smallint NOT NULL CHECK (position >= 0),
    PRIMARY KEY (collection, post_id)
);

CREATE INDEX collection_posts_by_post ON posts.collection_posts (post_id);
