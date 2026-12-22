-- A report without an account. The code its reporter holds stands for them,
-- as a signature does for an account, and the hub stores its digest alone.
ALTER TABLE reports
    ADD COLUMN code_digest bytea UNIQUE CHECK (octet_length(code_digest) = 32),
    ADD CHECK (reporter IS NULL OR code_digest IS NULL);
