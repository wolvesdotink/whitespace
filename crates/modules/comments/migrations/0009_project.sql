-- The private project the post stood in when the comment was sent. Only who is
-- in that project reads the comment, for good: nobody wrote it for everyone.
ALTER TABLE comments.comments
    ADD COLUMN project bytea CHECK (octet_length(project) = 16);
