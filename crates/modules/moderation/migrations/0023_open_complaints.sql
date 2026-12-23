-- A complaint with the code of a report without an account. As in the report,
-- the digest of the code stands for who complains, and nothing else says who
-- that is. A code stands for one report, and so for one decision and at most
-- one complaint.
ALTER TABLE complaints
    ADD COLUMN code_digest bytea UNIQUE CHECK (octet_length(code_digest) = 32),
    ADD CHECK (code_digest IS NULL OR (complainant IS NULL AND party = 'reporter'));
