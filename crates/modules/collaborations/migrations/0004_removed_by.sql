-- The cases of the moderation module whose decision withholds the request. It
-- is shown again once a moderator reversed each of them. A column and not a
-- table of its own: whoever locks the row of a request to accept it then reads
-- this with it.
ALTER TABLE requests ADD COLUMN removed_by bytea[] NOT NULL DEFAULT '{}';
