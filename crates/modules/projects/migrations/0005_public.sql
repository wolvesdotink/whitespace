-- Publishing: from this time on everyone may read the project. Before it, the
-- time is an announcement, which its owner can call off. NULL: private.
--
-- It takes the place of is_private, which nothing ever set to false.
ALTER TABLE projects ADD COLUMN public_at timestamptz;
ALTER TABLE projects DROP COLUMN is_private;
