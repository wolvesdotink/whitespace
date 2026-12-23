-- `published_by` is the member who published a post of the organisation in
-- `account`. Their erasure clears it with the stored publication request, whose
-- header names them.
ALTER TABLE posts.posts
    ADD COLUMN published_by bytea CHECK (octet_length(published_by) = 16 AND published_by <> account),
    ALTER COLUMN request_key_id DROP NOT NULL,
    ALTER COLUMN request_signature DROP NOT NULL,
    ALTER COLUMN request_method DROP NOT NULL,
    ALTER COLUMN request_path DROP NOT NULL,
    ALTER COLUMN request_query DROP NOT NULL,
    ALTER COLUMN request_body_hash DROP NOT NULL,
    DROP CONSTRAINT posts_check2,
    ADD CONSTRAINT posts_content_whole CHECK (
        (envelope IS NULL) = (signer_key_id IS NULL)
        AND (envelope IS NULL) = (record IS NULL)
        AND (envelope IS NULL) = (media_key_id IS NULL)
    ),
    ADD CONSTRAINT posts_request_whole CHECK (
        num_nulls(request_key_id, request_signature, request_method, request_path,
                  request_query, request_body_hash) IN (0, 6)
        AND (request_body IS NULL) = (envelope IS NULL OR request_key_id IS NULL)
        AND (published_by IS NULL OR request_key_id IS NOT NULL)
    );

-- What one member published: their export and their erasure.
CREATE INDEX posts_by_published_by ON posts.posts (published_by, seq)
WHERE published_by IS NOT NULL;
