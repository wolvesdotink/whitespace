-- The comment that a post's author pinned, at most one for a post.
--
-- A pin points to a published comment. It falls when the comment leaves the
-- post's list, for whatever reason, and does not come back with it. So the
-- trigger watches the state, which every way out of the list changes, and
-- the foreign key takes the pin with a comment that is erased.
CREATE TABLE comments.pins (
    post_id bytea PRIMARY KEY,
    comment_id bytea NOT NULL UNIQUE
        REFERENCES comments.comments (comment_id) ON DELETE CASCADE
);

CREATE FUNCTION comments.pin_falls() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM comments.pins WHERE comment_id = NEW.comment_id;
    RETURN NULL;
END $$;

CREATE TRIGGER pin_falls AFTER UPDATE OF state ON comments.comments
    FOR EACH ROW WHEN (OLD.state = 'published' AND NEW.state <> 'published')
    EXECUTE FUNCTION comments.pin_falls();
