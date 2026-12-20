-- Whether the decision withheld the post, in its own transaction: false
-- for no action and for a removal of a post that was gone before it.
-- Before this, a removal withheld the post when the posts module handled
-- its event, so a removal stored before is taken as one that withheld.
ALTER TABLE decisions ADD COLUMN withheld boolean NOT NULL DEFAULT false;
UPDATE decisions SET withheld = (outcome = 'removed');
ALTER TABLE decisions ALTER COLUMN withheld DROP DEFAULT;
ALTER TABLE decisions ADD CHECK (NOT withheld OR outcome = 'removed');
