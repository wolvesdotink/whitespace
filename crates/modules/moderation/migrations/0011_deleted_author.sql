-- The author's account id goes when the account is deleted, as a reporter's
-- and a complainant's does; the case stays. `docs/data-export-and-deletion.md`
-- has the statement for accounts deleted before this migration, since the
-- identity module alone knows them.
ALTER TABLE cases ALTER COLUMN author DROP NOT NULL;
