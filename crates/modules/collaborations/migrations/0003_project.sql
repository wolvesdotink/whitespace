-- The project that the second signature under the first terms that hold
-- created. It stays here after the project is gone, so no other is made.
ALTER TABLE requests
    ADD COLUMN project bytea CHECK (octet_length(project) = 16);
