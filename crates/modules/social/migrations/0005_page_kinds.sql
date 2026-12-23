-- What each follow is of: 0 a person, 1 an organisation, 2 a project. A page
-- never changes its kind, so the copy cannot drift. NULL is a follow from
-- before the kind was recorded, when any id could be followed.
--
-- The check is NOT VALID, so adding it does not read the table while it is
-- locked. Every row that is in it has NULL, which the check allows.
ALTER TABLE follows
    ADD COLUMN kind smallint,
    ADD CONSTRAINT follows_kind_check CHECK (kind IN (0, 1, 2)) NOT VALID;
