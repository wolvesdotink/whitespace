-- The moderation cases whose decisions withhold the page: while there is one,
-- only members read it. Each is lifted on its own.
ALTER TABLE organisations
    ADD COLUMN removed_by bytea[] NOT NULL DEFAULT '{}';
