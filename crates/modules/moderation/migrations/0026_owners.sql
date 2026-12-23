-- Who owned an organisation with an account of its own when a decision withheld
-- what it published, so that a moderator sees how many removals the
-- organisations of one person collected. Emptied 184 days after the decision,
-- and an account that is deleted is taken out.
ALTER TABLE decisions ADD COLUMN owners bytea[] NOT NULL DEFAULT '{}';
CREATE INDEX decisions_with_owners ON decisions (decided_at) WHERE owners <> '{}';
