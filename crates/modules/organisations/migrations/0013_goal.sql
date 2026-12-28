-- What the page collects money for, and whether others may see it. The
-- payments module keeps the rest of the goal and says when it ends.
ALTER TABLE organisations
    ADD COLUMN goal text CHECK (goal <> ''),
    ADD COLUMN goal_public boolean NOT NULL DEFAULT false;
