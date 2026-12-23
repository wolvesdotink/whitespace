-- The moderation cases whose decisions withhold the page of a public project:
-- while there is one, only members read it. Each is lifted on its own.
ALTER TABLE projects ADD COLUMN removed_by bytea[] NOT NULL DEFAULT '{}';
