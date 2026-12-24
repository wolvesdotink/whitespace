-- Whether a member hides their membership. It starts shown, and whoever joined
-- before any page named its members was told nothing of it, so theirs starts
-- hidden.
ALTER TABLE members ADD COLUMN hidden boolean NOT NULL DEFAULT true;
ALTER TABLE members ALTER COLUMN hidden SET DEFAULT false;
