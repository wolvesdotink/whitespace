-- The organisation that paid for a post, a part of a collaboration with a
-- price: section 6 of docs/decisions/0011-collaborations.md. The publication
-- writes it, and nothing changes it. A row goes with its author's deletion of
-- the post, with their account or with that of the organisation.
--
-- The table is apart from the posts because few are paid for: neither it nor
-- its index reads the posts to begin.
CREATE TABLE posts.paid (
    post_id bytea PRIMARY KEY REFERENCES posts.posts (post_id) ON DELETE CASCADE,
    paid_by bytea NOT NULL CHECK (octet_length(paid_by) = 16)
);

CREATE INDEX paid_by_payer ON posts.paid (paid_by);
