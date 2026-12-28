-- The first paid part of a collaboration takes its project public. Whoever was
-- a member before the terms had a price has 7 days from then on, so no part
-- takes it public before part_from. NULL: nobody has to wait, or no price is
-- agreed.
--
-- is_final: a paid part went live. public_at stands from then on, also while it
-- lies ahead, and the owner cannot call it off.
ALTER TABLE projects
    ADD COLUMN part_from timestamptz,
    ADD COLUMN is_final boolean NOT NULL DEFAULT FALSE;
